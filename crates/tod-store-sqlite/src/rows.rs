//! `read` compares `record` rows from valid log frames with main-file rows at the same rowids.
//! `docs/decisions/493-a-start-refuses-a-record-store-whose-log-and-main-file-hold.md` specifies `first_arm`,
//! `second_arm` and `silent_pages`.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Result};
use std::os::unix::fs::FileExt;

use tod_core::ports::record_store::RecordKind;
use tod_core::records::{ConnectionId, SourceId};

use crate::layout::APPLICATION_ID;
use crate::{LAYOUT, Pair, Run};

const PAGE: usize = 4_096;
/// On a table leaf with 4096 usable bytes, SQLite keeps at least `LOCAL` payload bytes in each overflowing cell.
const LOCAL: usize = 489;
/// `stands` reads at most `LEVELS` pages per rowid, so a loop of child pointers ends as `Unread`.
const LEVELS: usize = 16;
const LEAF: u8 = 13;
const INTERIOR: u8 = 5;
/// Each decoded leaf cell costs `CELL`, plus `row.name.1.len()` when the cell contains a row. In `stands`, each
/// main-file page load costs the page size, and each leaf search costs the leaf's cell count.
pub(crate) const BUDGET: usize = 16 << 20;
pub(crate) const CELL: usize = size_of::<(i64, Option<Row>)>();

const _: () = assert!(
    LAYOUT == 4,
    "`rows` reads the table `record` as layout 4 forms it: a new layout step needs a look at this read"
);
/// At layout 4, `BESIDE_KEY` is at least the length of a row's record header plus 8 bytes each for its kind and version.
const BESIDE_KEY: usize = 64;
const _: () = {
    let mut at = 0;
    while at < RecordKind::ALL.len() {
        assert!(
            longest_key(RecordKind::ALL[at]) + BESIDE_KEY <= LOCAL,
            "`rows` reads a row's kind, key and version in a cell's first `LOCAL` bytes: a longer key needs a look at this read"
        );
        at += 1;
    }
};

const fn longest_key(kind: RecordKind) -> usize {
    match kind {
        RecordKind::SourceCursor => SourceId::MAX_LEN,
        RecordKind::Connection => ConnectionId::MAX_LEN,
        RecordKind::Operation => 32,
        RecordKind::Scope
        | RecordKind::Event
        | RecordKind::Task
        | RecordKind::Wait
        | RecordKind::TraceEntry
        | RecordKind::Subject
        | RecordKind::Link
        | RecordKind::Claim
        | RecordKind::Note
        | RecordKind::Spend => 16,
    }
}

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

pub(crate) fn read(
    header: &[u8; 100],
    pair: &Pair,
    valid: &Run,
    budget: usize,
) -> Result<Option<Counts>> {
    let known = usize::try_from(pair.size) == Ok(PAGE)
        && four(header, 56) == Some(1)
        && four(header, 60).map(i64::from) == Some(LAYOUT)
        && four(header, 68).map(i64::from) == Some(APPLICATION_ID);
    if !known {
        return Ok(None);
    }
    let Some(root) = root(&page_at(&pair.main, 0)?) else {
        return Ok(None);
    };
    let mut table = Table {
        pair,
        root,
        path: Vec::new(),
        budget: Budget(Cell::new(budget)),
    };
    let mut counts = Counts::default();
    let arms = first_arm(&mut table, valid, &mut counts)
        .and_then(|()| second_arm(&mut table, valid, &mut counts));
    match arms {
        Err(error) if error.kind() == ErrorKind::QuotaExceeded => Ok(None),
        arms => arms.map(|()| Some(counts)),
    }
}

fn first_arm(table: &mut Table<'_>, valid: &Run, counts: &mut Counts) -> Result<()> {
    for (rowid, row) in logged(table.pair, &valid.frames, &table.budget)? {
        if let Stands::Same(held) = table.stands(rowid, &row)? {
            counts.found += 1;
            counts.ahead += usize::from(held > row.version);
        }
    }
    Ok(())
}

fn second_arm(table: &mut Table<'_>, valid: &Run, counts: &mut Counts) -> Result<()> {
    let mut odd = BTreeMap::<BTreeSet<u32>, usize>::new();
    for (rowid, row) in logged(table.pair, &valid.frames[..valid.first], &table.budget)? {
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
            *odd.entry(table.pages_read()).or_default() += 1;
        }
    }
    counts.odd = odd.values().sum();
    if !odd.is_empty() {
        let read = odd.keys().flatten().copied().collect();
        let silent = silent_pages(table.pair, valid, &read)?;
        let unjudged = odd.iter().filter(|(pages, _)| !silent.is_disjoint(pages));
        counts.unjudged = unjudged.map(|(_, rows)| rows).sum();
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
            if !pair.strays(&[*image], &[])? {
                holds = true;
                break;
            }
        }
        let is_edge = !holds && !edge && page > 1;
        if holds || is_edge {
            silent.insert(page);
        }
        edge |= is_edge;
    }
    Ok(silent)
}

/// `logged` reads the last image of each page in `frames`. A rowid in two leaf images takes its higher version.
fn logged(pair: &Pair, frames: &[(u32, u64)], budget: &Budget) -> Result<BTreeMap<i64, Row>> {
    let mut last = BTreeMap::new();
    for &(page, at) in frames {
        last.insert(page, at);
    }
    let mut rows = BTreeMap::<i64, Row>::new();
    for at in last.into_values() {
        let image = page_at(&pair.log, at)?;
        if image[0] != LEAF {
            continue;
        }
        let Page::Leaf(cells) = parsed(&image, budget)? else {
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

struct Budget(Cell<usize>);

impl Budget {
    fn spend(&self, bytes: usize) -> Result<()> {
        let left = self.0.get().checked_sub(bytes);
        self.0.set(left.ok_or(ErrorKind::QuotaExceeded)?);
        Ok(())
    }
}

struct Table<'a> {
    pair: &'a Pair,
    root: u32,
    path: Vec<(u32, Page)>,
    budget: Budget,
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
                    self.budget.spend(cells.len())?;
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
        self.budget.spend(PAGE)?;
        let at = before * self.pair.size;
        parsed(&page_at(&self.pair.main, at)?, &self.budget)
    }

    fn pages_read(&self) -> BTreeSet<u32> {
        self.path.iter().map(|one| one.0).chain([1]).collect()
    }
}

pub(crate) fn page_at(file: &File, at: u64) -> Result<[u8; PAGE]> {
    let mut page = [0; PAGE];
    file.read_exact_at(&mut page, at)?;
    Ok(page)
}

fn parsed(page: &[u8], budget: &Budget) -> Result<Page> {
    let Some(cells) = leaf(page, 0) else {
        return Ok(interior(page).unwrap_or(Page::Unread));
    };
    let rows = cells.into_iter().map(|(rowid, at, size)| {
        let row = row(page, at, size);
        budget.spend(CELL + row.as_ref().map_or(0, |row| row.name.1.len()))?;
        Ok((rowid, row))
    });
    Ok(Page::Leaf(rows.collect::<Result<_>>()?))
}

fn root(page: &[u8]) -> Option<u32> {
    leaf(page, 100)?.into_iter().find_map(|(_, at, size)| {
        let [kind, name, _, root] = values(page, at, size)?;
        let named = kind == (23, &b"table"[..]) && name == (25, &b"record"[..]);
        named.then(|| u32::try_from(integer(root)?).ok()).flatten()
    })
}

pub(crate) fn leaf(page: &[u8], at: usize) -> Option<Vec<(i64, usize, u64)>> {
    let cells = pointers(page, at, LEAF, 8)?.into_iter().map(|cell| {
        let (size, behind) = varint(page, cell)?;
        let (rowid, payload) = varint(page, behind)?;
        Some((rowid.cast_signed(), payload, size))
    });
    cells.collect()
}

fn interior(page: &[u8]) -> Option<Page> {
    let mut previous = None;
    let cells = pointers(page, 0, INTERIOR, 12)?.into_iter().map(|cell| {
        let (key, _) = varint(page, cell + 4)?;
        let key = key.cast_signed();
        if previous.replace(key).is_some_and(|last| last >= key) {
            return None;
        }
        Some((key, four(page, cell)?))
    });
    let cells = cells.collect::<Option<_>>()?;
    Some(Page::Interior(cells, four(page, 8)?))
}

pub(crate) fn pointers(page: &[u8], at: usize, kind: u8, array: usize) -> Option<Vec<usize>> {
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

pub(crate) fn integer((kind, bytes): (u64, &[u8])) -> Option<i64> {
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

pub(crate) fn varint(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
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

pub(crate) fn four(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}
