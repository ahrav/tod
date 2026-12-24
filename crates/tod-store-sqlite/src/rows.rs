//! `read` compares `record` rows from valid log frames with main-file rows at the same rowids.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Result;
use std::os::unix::fs::FileExt;

use crate::{LAYOUT, PIECE, Pair, Run};

const PAGE: u64 = 4_096;
/// On a table leaf with 4096 usable bytes, SQLite keeps at least `LOCAL` payload bytes in each overflowing cell.
const LOCAL: usize = 489;
/// `stands` reads at most `LEVELS` pages per rowid, so a loop of child pointers ends as `Unread`.
const LEVELS: usize = 16;
const LEAF: u8 = 13;
const INTERIOR: u8 = 5;

const _: () = assert!(
    LAYOUT == 4,
    "`rows` reads the table `record` as layout 4 forms it: a new layout step needs a look at this read"
);

struct Row {
    name: (i64, Vec<u8>),
    version: i64,
}

enum Page {
    Interior(Vec<(i64, u32)>, u32),
    Leaf(Vec<(i64, Option<Row>)>),
    Unread,
}

enum Stands {
    Same(i64),
    Other,
    Absent,
    Unread,
}

#[derive(Debug, Default)]
pub(crate) struct Counts {
    pub(crate) found: usize,
    pub(crate) ahead: usize,
    pub(crate) odd: usize,
    pub(crate) unjudged: usize,
    pub(crate) unread: usize,
}

impl Counts {
    pub(crate) fn tell(&self) -> bool {
        self.ahead > 0 || (self.odd > self.unjudged && self.unread == 0)
    }
}

/// `read` returns `None` if a file read fails, `root` returns `None`, or the page size, text encoding or layout
/// number differs from `PAGE`, 1 (UTF-8) or `LAYOUT`.
pub(crate) fn read(header: &[u8; 100], pair: &Pair, valid: &Run) -> Option<Counts> {
    let known = pair.size == PAGE
        && four(header, 56) == Some(1)
        && four(header, 60).map(i64::from) == Some(LAYOUT);
    if !known {
        return None;
    }
    let page = page_at(pair, &pair.main, 0).ok()?;
    let mut table = Table {
        pair,
        root: root(&page)?,
        path: Vec::new(),
    };
    let mut counts = Counts::default();
    first_arm(&mut table, valid, &mut counts).ok()?;
    second_arm(&mut table, valid, &mut counts).ok()?;
    Some(counts)
}

fn first_arm(table: &mut Table<'_>, valid: &Run, counts: &mut Counts) -> Result<()> {
    for (rowid, row) in logged(table.pair, &valid.frames)? {
        if let Stands::Same(held) = table.stands(rowid, &row)? {
            counts.found += 1;
            counts.ahead += usize::from(held > row.version);
        }
    }
    Ok(())
}

fn second_arm(table: &mut Table<'_>, valid: &Run, counts: &mut Counts) -> Result<()> {
    let mut odd = Vec::new();
    for (rowid, row) in logged(table.pair, &valid.frames[..valid.first])? {
        let is_odd = match table.stands(rowid, &row)? {
            Stands::Same(held) => row.version.saturating_sub(held) > 1,
            Stands::Other => true,
            Stands::Absent => row.version > 1,
            Stands::Unread => {
                counts.unread += 1;
                false
            }
        };
        if is_odd {
            let pages = table.path.iter().map(|one| one.0);
            odd.push(pages.chain([1]).collect::<BTreeSet<_>>());
        }
    }
    counts.odd = odd.len();
    if !odd.is_empty() {
        let read = odd.iter().flatten().copied().collect();
        let silent = silent_pages(table.pair, valid, &read)?;
        let unjudged = odd.iter().filter(|pages| !silent.is_disjoint(pages));
        counts.unjudged = unjudged.count();
    }
    Ok(())
}

fn silent_pages(pair: &Pair, valid: &Run, read: &BTreeSet<u32>) -> Result<BTreeSet<u32>> {
    let mut frames = valid.frames.clone();
    frames.sort_unstable();
    let (mut silent, mut edge) = (BTreeSet::new(), false);
    for images in frames.chunk_by(|one, other| one.0 == other.0) {
        let page = images[0].0;
        if edge && !read.contains(&page) {
            continue;
        }
        let mut holds = false;
        for image in images.iter().rev() {
            holds = holds || !pair.strays(&[*image], &[])?;
        }
        if holds || (page > 1 && !edge) {
            silent.insert(page);
        }
        edge |= !holds && page > 1;
    }
    Ok(silent)
}

/// `logged` reads the last image of each page in `frames`. A rowid in two leaf images takes its higher version.
fn logged(pair: &Pair, frames: &[(u32, u64)]) -> Result<BTreeMap<i64, Row>> {
    let last: BTreeMap<u32, u64> = frames.iter().copied().collect();
    let mut rows = BTreeMap::<i64, Row>::new();
    for at in last.into_values() {
        let Page::Leaf(cells) = parsed(&page_at(pair, &pair.log, at)?) else {
            continue;
        };
        for (rowid, row) in cells {
            let Some(row) = row else { continue };
            let taken = rows.get(&rowid);
            if taken.is_none_or(|taken| taken.version < row.version) {
                rows.insert(rowid, row);
            }
        }
    }
    Ok(rows)
}

struct Table<'a> {
    pair: &'a Pair,
    root: u32,
    path: Vec<(u32, Page)>,
}

impl Table<'_> {
    fn stands(&mut self, rowid: i64, row: &Row) -> Result<Stands> {
        let mut page = self.root;
        for level in 0..LEVELS {
            if self.path.get(level).is_none_or(|one| one.0 != page) {
                self.path.truncate(level);
                self.path.push((page, self.page(page)?));
            }
            match &self.path[level].1 {
                Page::Interior(cells, right) => {
                    let child = cells.partition_point(|(key, _)| *key < rowid);
                    page = cells.get(child).map_or(*right, |(_, child)| *child);
                }
                Page::Leaf(cells) => {
                    let cell = cells.iter().find(|(held, _)| *held == rowid);
                    return Ok(match cell {
                        None => Stands::Absent,
                        Some((_, None)) => Stands::Unread,
                        Some((_, Some(held))) if held.name == row.name => {
                            Stands::Same(held.version)
                        }
                        Some(_) => Stands::Other,
                    });
                }
                Page::Unread => break,
            }
        }
        Ok(Stands::Unread)
    }

    fn page(&self, page: u32) -> Result<Page> {
        let before = u64::from(page).checked_sub(1);
        let Some(before) = before.filter(|before| *before < self.pair.pages) else {
            return Ok(Page::Unread);
        };
        let at = before * self.pair.size;
        Ok(parsed(&page_at(self.pair, &self.pair.main, at)?))
    }
}

fn page_at(pair: &Pair, file: &File, at: u64) -> Result<Vec<u8>> {
    let mut page = vec![0; usize::try_from(pair.size).unwrap_or(PIECE)];
    file.read_exact_at(&mut page, at)?;
    Ok(page)
}

fn parsed(page: &[u8]) -> Page {
    if let Some(cells) = leaf(page, 0) {
        let rows = cells
            .into_iter()
            .map(|(rowid, at, size)| (rowid, row(page, at, size)));
        return Page::Leaf(rows.collect());
    }
    interior(page).unwrap_or(Page::Unread)
}

fn root(page: &[u8]) -> Option<u32> {
    leaf(page, 100)?.into_iter().find_map(|(_, at, size)| {
        let [kind, name, _, root] = values(page, at, size)?;
        let named = kind == (23, &b"table"[..]) && name == (25, &b"record"[..]);
        named.then(|| u32::try_from(integer(root)?).ok()).flatten()
    })
}

fn leaf(page: &[u8], at: usize) -> Option<Vec<(i64, usize, u64)>> {
    let cells = pointers(page, at, LEAF, 8)?.into_iter().map(|cell| {
        let (size, behind) = varint(page, cell)?;
        let (rowid, payload) = varint(page, behind)?;
        Some((rowid.cast_signed(), payload, size))
    });
    cells.collect()
}

fn interior(page: &[u8]) -> Option<Page> {
    let cells = pointers(page, 0, INTERIOR, 12)?.into_iter().map(|cell| {
        let (key, _) = varint(page, cell + 4)?;
        Some((key.cast_signed(), four(page, cell)?))
    });
    let cells = cells.collect::<Option<_>>()?;
    Some(Page::Interior(cells, four(page, 8)?))
}

fn pointers(page: &[u8], at: usize, kind: u8, array: usize) -> Option<Vec<usize>> {
    if page[at] != kind {
        return None;
    }
    let two = |at: usize| Some(u16::from_be_bytes(*page.get(at..)?.first_chunk()?));
    let pointer = |cell: usize| Some(usize::from(two(at + array + 2 * cell)?));
    (0..usize::from(two(at + 3)?)).map(pointer).collect()
}

fn row(page: &[u8], at: usize, size: u64) -> Option<Row> {
    let [kind, (blob, key), version] = values(page, at, size)?;
    if blob < 12 || blob % 2 == 1 {
        return None;
    }
    Some(Row {
        name: (integer(kind)?, key.to_vec()),
        version: integer(version)?,
    })
}

fn values<const N: usize>(page: &[u8], at: usize, size: u64) -> Option<[(u64, &[u8]); N]> {
    let held = usize::try_from(size).unwrap_or(LOCAL).min(LOCAL);
    let payload = page.get(at..(at + held).min(page.len()))?;
    let (header, mut next) = varint(payload, 0)?;
    let mut from = usize::try_from(header).ok()?;
    let types = payload.get(..from)?;
    let mut found = [(0, &payload[..0]); N];
    for value in &mut found {
        let (kind, behind) = varint(types, next)?;
        let length = match kind {
            1..=4 => kind,
            5 => 6,
            6 | 7 => 8,
            _ => kind.saturating_sub(12) / 2,
        };
        let end = from.checked_add(usize::try_from(length).ok()?)?;
        *value = (kind, payload.get(from..end)?);
        (next, from) = (behind, end);
    }
    Some(found)
}

fn integer((kind, bytes): (u64, &[u8])) -> Option<i64> {
    match kind {
        8 => Some(0),
        9 => Some(1),
        1..=6 => {
            let sign = i64::from(bytes.first()?.cast_signed() >> 7);
            let more = |value: i64, byte: &u8| (value << 8) | i64::from(*byte);
            Some(bytes.iter().fold(sign, more))
        }
        _ => None,
    }
}

fn varint(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut value = 0;
    for (n, byte) in bytes.get(at..)?.iter().take(9).enumerate() {
        if n == 8 {
            return Some(((value << 8) | u64::from(*byte), at + 9));
        }
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((value, at + n + 1));
        }
    }
    None
}

fn four(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}
