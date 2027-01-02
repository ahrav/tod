//! `docs/decisions/609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md` describes the table and index walks.

mod cells;

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{self, ErrorKind};
use std::os::unix::fs::FileExt;

use tod_core::ports::record_store::Record;
use tod_core::records::{ConnectionId, DeliveryKey, Key, MAX_BODY_LEN, SourceId, decode};

pub use cells::{TreeKind, read_cells, read_first_values};

use crate::layout::{APPLICATION_ID, LEAST_POPULATED};
use crate::rows::{four, integer, leaf, pointers, varint};
use crate::{LAYOUT, LOG_HEADER, MAX_FRAMES, PAIR_FRAMES, walk, whole_header};

const PAGE: usize = 4_096;
/// SQLite's `BTCURSOR_MAX_DEPTH`.
const DEPTH: usize = 20;
/// `LOCK_BYTE` is SQLite's `PENDING_BYTE`. `Laid::image` answers `Unread` for the page that holds it, SQLite's
/// `PAGER_SJ_PGNO`.
const LOCK_BYTE: u64 = 1 << 30;
const TABLE_LEAF: u8 = 13;
const TABLE_INTERIOR: u8 = 5;
const INDEX_LEAF: u8 = 10;
const INDEX_INTERIOR: u8 = 2;
/// `ROW_MOST`, `ROW_LEAST` and `ENTRY_MOST` are SQLite's `maxLeaf`, `minLeaf` and `maxLocal` at 4,096 usable bytes.
const ROW_MOST: usize = PAGE - 35;
const ROW_LEAST: usize = (PAGE - 12) * 32 / 255 - 23;
const OVERFLOW_BYTES: usize = PAGE - 4;
const ENTRY_MOST: usize = (PAGE - 12) * 64 / 255 - 23;
/// `CELLS_MOST` is `MX_CELL` of `sqlite3.c`, the most cells that `btreeInitPage` admits on one page.
const CELLS_MOST: usize = (PAGE - 8) / 6;
/// `COLUMNS` is the column count of `record` at layout 4. It bounds per-record decoding memory; `fields` treats records
/// with more values as unread.
const COLUMNS: usize = 19;
const TABLE: usize = 0;
const PRIMARY: usize = 1;
/// `KEYED` is the table of layout 2, which stands in the order of its primary key. Its record holds the kind, the key, the
/// version and, at `KEYED_BODY`, the body.
const KEYED: usize = TREES.len();
const KEYED_BODY: usize = 3;
/// `KIND_COLUMN` and `BODY_COLUMN` index a row's kind code and body in the values that `read_trees` hands to `each_row`.
pub const KIND_COLUMN: usize = 0;
pub const BODY_COLUMN: usize = 17;
/// `read_trees` hands `each_row` the record's key at `KEY_COLUMN`.
pub const KEY_COLUMN: usize = 1;
/// `read_trees` hands `each_row` the record's `delivery` at `DELIVERY_COLUMN`, or `Null` if the record has no delivery.
pub const DELIVERY_COLUMN: usize = 3;
/// `read_trees` hands `each_row` `operation_task` at `OPERATION_TASK_COLUMN`.
pub const OPERATION_TASK_COLUMN: usize = 8;
/// `read_trees` hands `each_row` `claimable_from` at `CLAIMABLE_FROM_COLUMN`.
pub const CLAIMABLE_FROM_COLUMN: usize = 14;
/// `read_trees` hands `each_row` `at_restart_bound` at `AT_RESTART_BOUND_COLUMN`. `STEP_4` of `layout.rs` adds the column,
/// so rows written before `STEP_4` can end before `AT_RESTART_BOUND_COLUMN`.
pub const AT_RESTART_BOUND_COLUMN: usize = 18;

const TREES: [(&str, &[usize]); 15] = [
    ("record", &[]),
    ("sqlite_autoindex_record_1", &[0, 1]),
    ("record_delivery", &[3, 0, 1]),
    ("record_pending_source", &[4, 0, 1, 5]),
    ("record_pending_correlation", &[6, 0, 1]),
    ("record_open_wait_task", &[7, 0, 1]),
    ("record_operation_task", &[8, 0, 1]),
    ("record_owner_link_to", &[9, 0, 1]),
    ("record_result_of", &[10, 0, 1]),
    ("record_child_of", &[11, 0, 1]),
    ("record_pending_event_task", &[12, 0, 1]),
    ("record_wait_task", &[13, 0, 1]),
    ("record_claimable_from", &[14, 1, 0]),
    ("record_open_wait_deadline", &[15, 1, 0]),
    ("record_at_restart_bound", &[18, 1, 0]),
];
const _: () = assert!(
    LAYOUT == 4,
    "`trees` reads the table and the 14 indexes as layout 4 forms them: a new layout step needs a look at `TREES`, `PRIMARY`, `KIND_COLUMN`, `KEY_COLUMN`, `DELIVERY_COLUMN`, `OPERATION_TASK_COLUMN`, `CLAIMABLE_FROM_COLUMN`, `AT_RESTART_BOUND_COLUMN`, `BODY_COLUMN`, `COLUMNS`, the two assertions on lengths below, `Value`, `fields`, `entry_key`, `Reader::row` and the list of indexes of the cases"
);

const DELIVERY: usize = SourceId::MAX_LEN + DeliveryKey::MAX_LEN + 4;
const KEY: usize = SourceId::MAX_LEN;
const _: () = assert!(
    ConnectionId::MAX_LEN <= KEY && DELIVERY + KEY + 2 * 8 + 5 * 4 <= ENTRY_MOST,
    "`trees` follows no chain of an index: a longer entry needs a look at this read"
);
const ROW_LONGEST: usize = MAX_BODY_LEN + PAGE;
const _: () = assert!(
    DELIVERY + 2 * KEY + COLUMNS * (16 + 4) <= PAGE,
    "`trees` reads a row up to the largest body and one page: longer columns need a look at this read"
);

const HEADER: [(u8, u32); 10] = [
    (0, u32::from_be_bytes(*b"SQLi")),
    (4, u32::from_be_bytes(*b"te f")),
    (8, u32::from_be_bytes(*b"orma")),
    (12, u32::from_be_bytes(*b"t 3\0")),
    (16, 0x1000_0202),
    (20, 0x0040_2020),
    (44, 4),
    (52, 0),
    (56, 1),
    (68, APPLICATION_ID as u32),
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum TreeFault {
    /// A key stands outside the bounds its parent gives it.
    Bounds,
    /// The cell's key is less than or equal to the preceding cell's key.
    Order,
    /// The entry fails to match an expected pair of rowid and column digest for its index, or repeats an earlier match.
    Rowless,
    Unreached,
    Twice,
    Unread,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FirstFault {
    pub page: u32,
    tree: usize,
    pub class: TreeFault,
}

impl FirstFault {
    #[must_use]
    pub fn tree(&self) -> &'static str {
        TREES[self.tree].0
    }
}

/// `first` holds the minimum recorded `FirstFault`, or `None` before the first fault. `pages` counts the images read
/// from the main file; `frames` counts the images read from the log.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Trees {
    counts: [u64; 6],
    pub first: Option<FirstFault>,
    pub pages: u64,
    pub frames: u64,
    pub rows: u64,
}

impl Trees {
    #[must_use]
    pub fn count(&self, class: TreeFault) -> u64 {
        self.counts[class as usize]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotJudged {
    PageSize(u32),
    Header {
        at: u8,
        found: u32,
    },
    Layout(u32),
    /// The log's length in bytes.
    Log(u64),
    Read(ErrorKind),
    /// Each schema row that gives an expected tree its root adds 1 to `known`. A row that the reader rejects adds 1 to `other`.
    Schema {
        known: usize,
        other: usize,
    },
    Page(u32),
}

impl From<io::Error> for NotJudged {
    fn from(error: io::Error) -> Self {
        Self::Read(error.kind())
    }
}

type Judged<T> = Result<T, NotJudged>;

/// `lay` returns the laid-over file and the image of its page 1. It takes a log of at most `bound` whole frames.
fn lay<'f>(
    main: &'f File,
    log: Option<&'f File>,
    (application_id, layout): (i64, i64),
    bound: u64,
    takes: fn(usize) -> bool,
) -> Judged<(Laid<'f>, Vec<u8>)> {
    let mut word = [0; 2];
    main.read_exact_at(&mut word, 16)?;
    let size = page_size(word);
    if !takes(size) {
        return Err(NotJudged::PageSize(size as u32));
    }
    let length = main.metadata()?.len();
    let mut reader = Laid {
        main,
        main_count: length / size as u64,
        log,
        frame_at: HashMap::new(),
        page_count: length.div_ceil(size as u64),
        seen: HashSet::new(),
        size,
        counts: [0; 2],
    };
    if let Some(log) = log {
        let held = log.metadata()?;
        if !held.is_file() {
            return Err(NotJudged::Log(held.len()));
        }
        if held.len() > LOG_HEADER {
            #[cfg(test)]
            seam::note(seam::Read::Walk);
            let walked = walk(log, size as u64, bound).ok_or(NotJudged::Log(held.len()))?;
            #[cfg(test)]
            seam::note(seam::Read::Header);
            let mut header = [0; 32];
            log.read_exact_at(&mut header, 0)?;
            if whole_header(&header) && header[4..8] != 3_007_000_u32.to_be_bytes() {
                return Err(NotJudged::Log(held.len()));
            }
            if walked.valid.last > 0 {
                reader.page_count = walked.valid.last.into();
            }
            reader.frame_at.extend(walked.valid.frames);
        }
    }
    let first = reader.image(1)?;
    let first = first.map_err(|_| NotJudged::Read(ErrorKind::UnexpectedEof))?;
    let stated = page_size([first[16], first[17]]);
    if stated != size {
        return Err(NotJudged::PageSize(stated as u32));
    }
    let number = |at: usize| four(&first, at).unwrap_or(0);
    for (at, own) in HEADER {
        let found = number(at.into());
        let matches = match at {
            16 => found == u32::from_be_bytes([word[0], word[1], 2, 2]),
            52 => found == own || application_id != APPLICATION_ID,
            68 => i64::from(found.cast_signed()) == application_id,
            _ => found == own,
        };
        if !matches {
            return Err(NotJudged::Header { at, found });
        }
    }
    if i64::from(number(60)) != layout {
        return Err(NotJudged::Layout(number(60)));
    }
    let (at, found) = (28, number(28));
    let count = u64::from(found);
    if count > 0 && number(24) == number(92) {
        if count > reader.page_count {
            return Err(NotJudged::Header { at, found });
        }
        reader.page_count = count;
    }
    Ok((reader, first))
}

/// `read_trees` uses positional reads for page images from `main` or `log`. It hands the values of each table row that
/// it counts in `Trees::rows` to `each_row`.
pub fn read_trees(
    main: &File,
    log: Option<&File>,
    each_row: &mut dyn FnMut(&[Value<'_>]),
) -> Judged<Trees> {
    let numbers = (APPLICATION_ID, LAYOUT);
    let (laid, first) = lay(main, log, numbers, PAIR_FRAMES, |size| size == PAGE)?;
    let mut reader = Reader {
        laid,
        each_row,
        owed: TREES.map(|_| HashMap::new()),
        found: Trees {
            counts: [0; 6],
            first: None,
            pages: 0,
            frames: 0,
            rows: 0,
        },
    };
    let roots = roots(&first, reader.laid.page_count, TREES.len())?;
    for (tree, root) in roots.into_iter().enumerate() {
        reader.visit(tree, root, None)?;
        for owed in std::mem::take(&mut reader.owed[tree]).into_values() {
            if !owed.reached {
                reader.fault(tree, owed.page, TreeFault::Unreached, owed.rows.into());
            }
        }
    }
    [reader.found.pages, reader.found.frames] = reader.laid.counts;
    Ok(reader.found)
}

/// `Rows` reads one record at a time from a store's main file and the whole commits of its log, by positional reads alone.
pub struct Rows<'f> {
    laid: Laid<'f>,
    roots: [u32; TREES.len()],
}

impl<'f> Rows<'f> {
    /// `of` takes a store at each layout at which an open admits a record.
    pub fn of(main: &'f File, log: Option<&'f File>) -> Result<Self, NotJudged> {
        let takes = |size| size == PAGE;
        let at = |layout| lay(main, log, (APPLICATION_ID, layout), MAX_FRAMES, takes);
        let (laid, first, layout) = match at(LAYOUT) {
            Err(NotJudged::Layout(held)) if (LEAST_POPULATED..LAYOUT).contains(&held.into()) => {
                let (laid, first) = at(held.into())?;
                (laid, first, held.into())
            }
            laid => laid.map(|(laid, first)| (laid, first, LAYOUT))?,
        };
        // The third step adds `PRIMARY` and the fourth the last tree of `TREES`.
        let trees = TREES.len() - (LAYOUT - layout) as usize;
        let roots = roots(&first, laid.page_count, trees)?;
        Ok(Self { laid, roots })
    }

    /// `get` takes one path from the index by kind and key to an entry and one from the table to its row. It answers `None`
    /// where no entry holds `key`. A row that runs on to an overflow page ends as `NotJudged`.
    pub fn get(&mut self, key: &Key) -> Result<Option<Record>, NotJudged> {
        let (kind, bytes) = (key.kind(), key.to_bytes());
        let name = [Value::Integer(kind.code().into()), Value::Blob(&bytes)];
        let (index, body) = match self.roots[PRIMARY] {
            0 => (KEYED, KEYED_BODY),
            _ => (PRIMARY, BODY_COLUMN),
        };
        let Some((page, mut row)) = self.find(index, &name)? else {
            return Ok(None);
        };
        let unread = NotJudged::Page(page);
        if index == PRIMARY {
            let rowid = fields(&row).and_then(|entry| entry.last().copied());
            let found = self.find(TABLE, &[rowid.ok_or(unread)?])?;
            row = found.ok_or(unread)?.1;
        }
        let values = fields(&row).filter(|values| values.starts_with(&name));
        let record = match values.and_then(|values| values.get(body).copied()) {
            Some(Value::Blob(body)) => decode(kind, body).ok(),
            _ => None,
        };
        let own = record.filter(|record| record.key() == *key);
        own.map(Some).ok_or(unread)
    }

    /// `find` answers the page and the record of the cell whose key opens with `name`.
    fn find(&mut self, tree: usize, name: &[Value<'_>]) -> Judged<Option<(u32, Vec<u8>)>> {
        let (root, most) = match tree {
            PRIMARY => (PRIMARY, ENTRY_MOST),
            KEYED => (TABLE, ENTRY_MOST),
            _ => (TABLE, ROW_MOST),
        };
        let mut page = self.roots[root];
        self.laid.seen.clear();
        for _ in 0..DEPTH {
            let unread = NotJudged::Page(page);
            let image = self.laid.image(page)?.map_err(|_| unread)?;
            let (cells, right) = cells(&image, tree).ok_or(unread)?;
            let cell = cells.get(seek(&cells, name));
            let leaf = tree != TABLE || right.is_none();
            if let Some(cell) = cell.filter(|cell| leaf && cell.key.starts_with(name)) {
                let size = usize::try_from(cell.row.1)
                    .ok()
                    .filter(|size| *size <= most);
                let record = size.and_then(|size| image.get(cell.row.0..cell.row.0 + size));
                return Ok(Some((page, record.ok_or(unread)?.to_vec())));
            }
            let Some(right) = right else {
                return Ok(None);
            };
            page = cell.map_or(right, |cell| cell.child);
        }
        Err(NotJudged::Page(page))
    }
}

fn page_size(word: [u8; 2]) -> usize {
    match u16::from_be_bytes(word) {
        1 => 65_536,
        size => size.into(),
    }
}

fn roots(first: &[u8], pages: u64, trees: usize) -> Judged<[u32; TREES.len()]> {
    let (mut roots, mut other) = ([0; TREES.len()], 0);
    let places = pointers(first, 100, TABLE_LEAF, 8).filter(|places| places.len() <= CELLS_MOST);
    let rows = leaf(first, 100);
    for (n, place) in places.unwrap_or_default().into_iter().enumerate() {
        let row = packed(first, place).and_then(|(size, behind)| {
            let at = match &rows {
                Some(rows) => rows[n].1,
                None => varint(first, behind)?.1,
            };
            first.get(at..)?.get(..usize::try_from(size).ok()?)
        });
        let row = row.and_then(fields).unwrap_or_default();
        let [
            Value::Text(kind),
            Value::Text(name),
            _,
            Value::Integer(root),
            ..,
        ] = row[..]
        else {
            other += 1;
            continue;
        };
        let tree = TREES.iter().position(|tree| tree.0.as_bytes() == name);
        let table = tree.is_none_or(|tree| tree == TABLE);
        let own = kind == if table { &b"table"[..] } else { b"index" };
        match (tree, u32::try_from(root)) {
            (Some(tree), Ok(root)) if own && root > 0 && roots[tree] == 0 => roots[tree] = root,
            (None, Ok(root)) if own && (1..=pages).contains(&u64::from(root)) => {}
            _ => other += 1,
        }
    }
    let known = roots.iter().filter(|root| **root > 0).count();
    if (known, other) == (trees, 0) {
        Ok(roots)
    } else {
        Err(NotJudged::Schema { known, other })
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Value<'p> {
    Null,
    Integer(i64),
    Text(&'p [u8]),
    Blob(&'p [u8]),
}

fn packed(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    varint(bytes, at).filter(|_| bytes[at] != 0x80)
}

fn fields(record: &[u8]) -> Option<Vec<Value<'_>>> {
    let (values, whole) = leading(record, COLUMNS)?;
    whole.then_some(values)
}

fn leading(record: &[u8], count: usize) -> Option<(Vec<Value<'_>>, bool)> {
    let (header, mut next) = packed(record, 0)?;
    let mut from = usize::try_from(header).ok()?;
    let types = record.get(..from)?;
    let mut values = Vec::with_capacity(types.len().saturating_sub(next).min(count));
    while next < types.len() && values.len() < count {
        let (kind, behind) = packed(types, next)?;
        let length = match kind {
            0 | 8 | 9 => 0,
            1..=4 => kind,
            5 => 6,
            6 => 8,
            12.. => (kind - 12) / 2,
            _ => return None,
        };
        let end = from.checked_add(usize::try_from(length).ok()?)?;
        let bytes = record.get(from..end)?;
        values.push(match kind {
            0 => Value::Null,
            1..=9 => Value::Integer(integer((kind, bytes))?),
            _ if kind % 2 == 0 => Value::Blob(bytes),
            _ => Value::Text(bytes),
        });
        (next, from) = (behind, end);
    }
    let whole = next >= types.len() && from == record.len();
    Some((values, whole))
}

fn digest<'p>(columns: impl Iterator<Item = Value<'p>>) -> u64 {
    let mut hasher = DefaultHasher::new();
    columns.for_each(|value| value.hash(&mut hasher));
    hasher.finish()
}

struct Cell<'p> {
    key: Vec<Value<'p>>,
    child: u32,
    row: (usize, u64),
}

type Cells<'p> = (Vec<Cell<'p>>, Option<u32>);

fn cells(page: &[u8], tree: usize) -> Option<Cells<'_>> {
    let (leaves, interior) = match tree {
        TABLE => (TABLE_LEAF, TABLE_INTERIOR),
        _ => (INDEX_LEAF, INDEX_INTERIOR),
    };
    let right = four(page, 8).filter(|_| page[0] == interior);
    let (kind, array, ahead) = match right {
        Some(_) => (interior, 12, 4),
        None => (leaves, 8, 0),
    };
    let cells = pointers(page, 0, kind, array)?.into_iter().map(|cell| {
        let (first, at) = varint(page, cell + ahead)?;
        let (key, row) = match (tree, right) {
            (KEYED, _) => (leading(page.get(at..)?, 2)?.0, (at, first)),
            (TABLE, Some(_)) => (vec![Value::Integer(first.cast_signed())], (0, 0)),
            _ if packed(page, cell + ahead).is_none() => return None,
            (TABLE, None) => {
                let (rowid, at) = varint(page, at)?;
                (vec![Value::Integer(rowid.cast_signed())], (at, first))
            }
            _ => (entry_key(page, at, first, tree)?, (at, first)),
        };
        let child = right.map_or(Some(0), |_| four(page, cell))?;
        Some(Cell { key, child, row })
    });
    Some((cells.collect::<Option<_>>()?, right))
}

fn entry_key(page: &[u8], at: usize, size: u64, tree: usize) -> Option<Vec<Value<'_>>> {
    let size = usize::try_from(size)
        .ok()
        .filter(|size| *size <= ENTRY_MOST)?;
    let key = fields(page.get(at..at + size)?)?;
    let whole =
        key.len() == TREES[tree].1.len() + 1 && matches!(key.last(), Some(Value::Integer(_)));
    whole.then_some(key)
}

/// `seek` returns the final `lwr` of the binary search in `sqlite3BtreeIndexMoveto` under `OP_SeekGE`, where an equal
/// cell sends the search left.
fn seek(cells: &[Cell<'_>], key: &[Value<'_>]) -> usize {
    let (mut low, mut high) = (0, cells.len());
    while low < high {
        let middle = (low + high - 1) / 2;
        if cells[middle].key[..] < *key {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

struct Step<'p> {
    cells: &'p [Cell<'p>],
    at: usize,
    above: Option<&'p Step<'p>>,
}

impl<'p> Step<'p> {
    fn depth(&self) -> usize {
        1 + self.above.map_or(0, Step::depth)
    }

    fn low(&self) -> Option<&'p [Value<'p>]> {
        let ahead = self.at.checked_sub(1).map(|at| &self.cells[at].key[..]);
        ahead.or_else(|| self.above?.low())
    }

    fn high(&self) -> Option<&'p [Value<'p>]> {
        let behind = self.cells.get(self.at).map(|cell| &cell.key[..]);
        behind.or_else(|| self.above?.high())
    }

    fn leads(&self, key: &[Value<'_>]) -> bool {
        seek(self.cells, key) == self.at && self.above.is_none_or(|above| above.leads(key))
    }
}

/// `Reader::owed` maps a rowid and the digest of an index's columns to the `Owed` of that index entry.
struct Owed {
    page: u32,
    rows: u16,
    found: bool,
    reached: bool,
}

const _: () = assert!(size_of::<((i64, u64), Owed)>() == 24);

/// `Laid` reads the main file with valid log frames overlaid. `counts[0]` counts page images read from the main file;
/// `counts[1]` counts those read from the log.
struct Laid<'f> {
    main: &'f File,
    main_count: u64,
    log: Option<&'f File>,
    frame_at: HashMap<u32, u64>,
    page_count: u64,
    seen: HashSet<u32>,
    size: usize,
    counts: [u64; 2],
}

impl Laid<'_> {
    /// `image` answers `Unread` for a page outside the laid-over file and `Twice` for a page that it answered before.
    fn image(&mut self, page: u32) -> Judged<Result<Vec<u8>, TreeFault>> {
        let frame = self.log.zip(self.frame_at.get(&page).copied());
        let number = u64::from(page);
        let held = frame.is_some() || number <= self.main_count;
        let lock = LOCK_BYTE / self.size as u64 + 1;
        if [0, lock].contains(&number) || number > self.page_count || !held {
            return Ok(Err(TreeFault::Unread));
        }
        if !self.seen.insert(page) {
            return Ok(Err(TreeFault::Twice));
        }
        #[cfg(test)]
        seam::note(match frame {
            Some(_) => seam::Read::Frame(page),
            None => seam::Read::Main(page),
        });
        let (file, at) = frame.unwrap_or((self.main, (number - 1) * self.size as u64));
        self.counts[usize::from(frame.is_some())] += 1;
        let mut image = vec![0; self.size];
        file.read_exact_at(&mut image, at)?;
        Ok(Ok(image))
    }
}

struct Reader<'f> {
    laid: Laid<'f>,
    each_row: &'f mut dyn FnMut(&[Value<'_>]),
    owed: [HashMap<(i64, u64), Owed>; TREES.len()],
    found: Trees,
}

impl Reader<'_> {
    fn fault(&mut self, tree: usize, page: u32, class: TreeFault, times: u64) {
        let fault = FirstFault { page, tree, class };
        self.found.counts[class as usize] += times;
        self.found.first = Some(self.found.first.map_or(fault, |first| first.min(fault)));
    }

    fn image(&mut self, tree: usize, page: u32) -> Judged<Option<Vec<u8>>> {
        let image = self.laid.image(page)?;
        Ok(image.map_err(|class| self.fault(tree, page, class, 1)).ok())
    }

    /// `visit` returns `true` where the search for the upper bound of `page` leaves the subtree of `page` at its right end.
    fn visit(&mut self, tree: usize, page: u32, path: Option<&Step<'_>>) -> Judged<bool> {
        if path.map_or(0, Step::depth) == DEPTH {
            self.fault(tree, page, TreeFault::Unread, 1);
            return Ok(false);
        }
        let Some(image) = self.image(tree, page)? else {
            return Ok(false);
        };
        let holds = |(cells, right): &Cells<'_>| match cells.len() {
            0 => path.is_none() && right.is_none(),
            count => count <= CELLS_MOST,
        };
        let Some((cells, right)) = cells(&image, tree).filter(holds) else {
            self.fault(tree, page, TreeFault::Unread, 1);
            return Ok(false);
        };
        let (low, high) = (path.and_then(Step::low), path.and_then(Step::high));
        let step = |at| Step {
            cells: &cells,
            at,
            above: path,
        };
        for (at, cell) in cells.iter().enumerate() {
            let child_passes = right.is_none() || self.visit(tree, cell.child, Some(&step(at)))?;
            let key = &cell.key[..];
            if at > 0 && *key <= cells[at - 1].key[..] {
                self.fault(tree, page, TreeFault::Order, 1);
            }
            let below = high.is_none_or(|high| *key < *high || (tree == TABLE && key == high));
            if !below || low.is_some_and(|low| *key <= *low) {
                self.fault(tree, page, TreeFault::Bounds, 1);
            }
            if tree != TABLE {
                self.entry(tree, page, key, child_passes && step(at).leads(key));
            } else if right.is_none() {
                self.row(page, &image, cell)?;
            }
        }
        let end = step(cells.len());
        let last_passes = right.map_or(Ok(true), |right| self.visit(tree, right, Some(&end)))?;
        Ok(last_passes && high.is_none_or(|high| seek(&cells, high) == cells.len()))
    }

    fn entry(&mut self, tree: usize, page: u32, key: &[Value<'_>], reached: bool) {
        let owed = match key {
            [columns @ .., Value::Integer(rowid)] => {
                self.owed[tree].get_mut(&(*rowid, digest(columns.iter().copied())))
            }
            _ => None,
        };
        let first = owed.is_some_and(|owed| {
            owed.reached |= reached;
            !std::mem::replace(&mut owed.found, true)
        });
        if !first {
            self.fault(tree, page, TreeFault::Rowless, 1);
        }
    }

    fn row(&mut self, page: u32, image: &[u8], cell: &Cell<'_>) -> Judged<()> {
        let payload = self.payload(image, cell.row)?;
        let values = payload.as_deref().and_then(fields);
        let ([Value::Integer(rowid)], Some(values)) = (&cell.key[..], values) else {
            self.fault(TABLE, page, TreeFault::Unread, 1);
            return Ok(());
        };
        self.found.rows += 1;
        (self.each_row)(&values);
        let value = |column: &usize| values.get(*column).copied().unwrap_or(Value::Null);
        for (tree, (_, columns)) in TREES.iter().enumerate().skip(PRIMARY) {
            if tree == PRIMARY || value(&columns[0]) != Value::Null {
                let key = (*rowid, digest(columns.iter().map(value)));
                let owed = self.owed[tree].entry(key).or_insert(Owed {
                    page,
                    rows: 0,
                    found: false,
                    reached: false,
                });
                owed.page = owed.page.min(page);
                owed.rows = owed.rows.saturating_add(1);
            }
        }
        Ok(())
    }

    fn payload(&mut self, image: &[u8], (at, size): (usize, u64)) -> Judged<Option<Vec<u8>>> {
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        if size > ROW_LONGEST {
            return Ok(None);
        }
        let surplus = ROW_LEAST + size.saturating_sub(ROW_LEAST) % OVERFLOW_BYTES;
        let kept = match size {
            0..=ROW_MOST => size,
            _ if surplus <= ROW_MOST => surplus,
            _ => ROW_LEAST,
        };
        let Some(held) = image.get(at..at + kept) else {
            return Ok(None);
        };
        let (mut payload, mut next) = (Vec::with_capacity(size), four(image, at + kept));
        payload.extend_from_slice(held);
        while payload.len() < size {
            let Some(page) = next else {
                return Ok(None);
            };
            let Some(image) = self.image(TABLE, page)? else {
                return Ok(None);
            };
            let more = (size - payload.len()).min(OVERFLOW_BYTES);
            payload.extend_from_slice(&image[4..4 + more]);
            next = four(&image, 0);
        }
        if size != kept
            && let Some(page) = next.filter(|page| *page != 0)
        {
            if self.laid.seen.contains(&page) {
                self.fault(TABLE, page, TreeFault::Twice, 1);
            }
            return Ok(None);
        }
        Ok(Some(payload))
    }
}

#[cfg(test)]
pub(crate) mod seam {
    use std::cell::RefCell;

    #[derive(Debug, Eq, PartialEq)]
    pub(crate) enum Read {
        Walk,
        Header,
        Main(u32),
        Frame(u32),
    }

    thread_local! {
        pub(crate) static READS: RefCell<Vec<Read>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note(read: Read) {
        READS.with_borrow_mut(|reads| reads.push(read));
    }
}
