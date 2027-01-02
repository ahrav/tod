use std::cmp::Ordering::{Equal, Greater, Less};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::unix::fs::FileExt;
use std::path::Path;

use rusqlite::types::Value as Cell;
use rusqlite::{Connection, ErrorCode, params_from_iter};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, Claim, ClaimId, ClaimState, CompartmentId, Connection as Connected,
    ConnectionId, ConnectorName, ConnectorVersion, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EvidenceRef, Link, LinkId,
    LinkKind, MAX_BODY_LEN, Note, NoteId, Operation, OperationId, Origin, PayloadRef, RunId, Scope,
    ScopeId, Serves, SourceCursor, SourceId, Spend, Statement, SubjectId, Task, TaskId, Timestamp,
    TraceEntry, TraceId, TraceKind, Trigger, Wait, encode,
};

use super::{clock, connect, fresh, remove, subject};
use crate::trees::seam::{READS, Read};
use crate::{BODY_COLUMN, KIND_COLUMN, Value};
use crate::{
    FILE_NAME, NotJudged, Rows, SqliteStore, TreeFault, Trees, checksum, frame_sum, read_trees,
};

const PAGE: usize = 4_096;
const AT: u64 = 1_700_000_000_000;
const TABLE: &str = "record";
const ALL: &str = "each index";
const NONE: &str = "no index";
const PRIMARY: &str = "sqlite_autoindex_record_1";
const INDEXES: [(&str, &[&str]); 14] = [
    (PRIMARY, &["kind", "key"]),
    ("record_delivery", &["delivery", "kind", "key"]),
    (
        "record_pending_source",
        &["pending_source", "kind", "key", "pending_since"],
    ),
    (
        "record_pending_correlation",
        &["pending_correlation", "kind", "key"],
    ),
    ("record_open_wait_task", &["open_wait_task", "kind", "key"]),
    ("record_operation_task", &["operation_task", "kind", "key"]),
    ("record_owner_link_to", &["owner_link_to", "kind", "key"]),
    ("record_result_of", &["result_of", "kind", "key"]),
    ("record_child_of", &["child_of", "kind", "key"]),
    (
        "record_pending_event_task",
        &["pending_event_task", "kind", "key"],
    ),
    ("record_wait_task", &["wait_task", "kind", "key"]),
    ("record_claimable_from", &["claimable_from", "key", "kind"]),
    (
        "record_open_wait_deadline",
        &["open_wait_deadline", "key", "kind"],
    ),
    (
        "record_at_restart_bound",
        &["at_restart_bound", "key", "kind"],
    ),
];

/// `draw` sets the record's key and `turned` sets its indexed columns.
fn made(kind: RecordKind, draw: u128, turned: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let later = Timestamp::from_millis(AT + u64::try_from(turned).expect("a small draw"));
    let scope = ScopeId::mint(at, 1).expect("a scope");
    let own = CompartmentId::of(scope);
    let task = TaskId::mint(at, turned).expect("a task");
    let about = SubjectId::mint(at, turned).expect("a subject");
    let run = RunId::mint(at, draw).expect("a run");
    let hash = ContentHash::of(b"trees");
    match kind {
        RecordKind::Scope => {
            let id = ScopeId::mint(at, draw).expect("a scope");
            let budget = Budget::capped_at(Cost::from_billionths(0));
            Record::Scope(Scope::new(id, Authority::empty(), budget, own, at))
        }
        RecordKind::Event => {
            let long = |head: &str, most: usize| format!("{head}{turned:0>0$}", most - head.len());
            let source = SourceId::new(&long("source-", SourceId::MAX_LEN)).expect("a source");
            let key = DeliveryKey::new(&long("key-", DeliveryKey::MAX_LEN)).expect("a key");
            let (id, report) = (EventId::mint(at, draw), EventKind::new("report"));
            let delivery = DeliveryId::new(source, key);
            let (id, report) = (id.expect("an event"), report.expect("a label"));
            let mut event = Event::new(id, delivery, report, hash, scope, own, at);
            event.correlation_id = CorrelationId::mint(at, turned);
            event.task = Some(task);
            if draw % 8 < 2 {
                event.subjects = vec![about; 193 + usize::from(draw % 8 == 1) * 512];
            }
            Record::Event(event)
        }
        RecordKind::Task => {
            let id = TaskId::mint(at, draw).expect("a task");
            let mut held = Task::new(id, Serves::Goal, scope, own, later);
            held.parent_task = Some(task);
            held.grants_since_step = tod_core::verbs::RESTART_BOUND;
            Record::Task(held)
        }
        RecordKind::Wait => {
            let id = CorrelationId::mint(at, draw).expect("a wait");
            let (trigger, cancel) = (
                Trigger::CompletionEvent,
                tod_core::records::CancelRule::WithTask,
            );
            Record::Wait(Wait::new(id, task, trigger, later, cancel, scope, own, at))
        }
        RecordKind::Operation => {
            let first = TaskId::mint(at, draw).expect("a task");
            let effect = EffectKind::new("report").expect("a label");
            let destination = DestinationId::new("desk").expect("a destination");
            let id = OperationId::derive(own, first, Serves::Goal, &effect, &destination);
            Record::Operation(Operation::new(id, task, hash, destination, scope, own, at))
        }
        RecordKind::TraceEntry => {
            let id = TraceId::mint(at, draw).expect("a trace");
            let label = TraceKind::new("report").expect("a label");
            let (payload, cost) = (PayloadRef::Stored(hash), Cost::from_billionths(7));
            let entry = TraceEntry::new(id, task, run, label, payload, cost, scope, own, at);
            Record::TraceEntry(entry)
        }
        RecordKind::Subject => subject(draw),
        RecordKind::Link => {
            let id = LinkId::mint(at, draw).expect("a link");
            let label = LinkKind::new("report").expect("a label");
            let from = SubjectId::mint(at, 1).expect("a subject");
            let link = Link::new(id, from, about, label, Origin::Owner, scope, own, at);
            Record::Link(link)
        }
        RecordKind::Claim => {
            let id = ClaimId::mint(at, draw).expect("a claim");
            let statement = Statement::new("a statement").expect("a statement");
            let mut claim = Claim::new(id, about, statement, run, false, scope, own, at);
            claim.state = ClaimState::Verified;
            Record::Claim(claim)
        }
        RecordKind::SourceCursor => {
            let source = SourceId::new(&format!("cursor-{draw:0>40}")).expect("a source");
            Record::SourceCursor(SourceCursor::new(source, 60_000, scope, own, at))
        }
        RecordKind::Note => {
            let id = NoteId::mint(at, draw).expect("a note");
            Record::Note(Note::new(id, hash, scope, own, at))
        }
        RecordKind::Spend => {
            let id = ScopeId::mint(at, draw).expect("a scope");
            Record::Spend(Spend::new(id, own, at))
        }
        RecordKind::Connection => {
            let id = ConnectionId::new(&format!("intake-{draw:0>20}")).expect("an id");
            let name = ConnectorName::new("files").expect("a label");
            let version = ConnectorVersion::new("1").expect("a label");
            Record::Connection(Connected::new(id, name, version, hash, scope, own, at))
        }
    }
}

fn commit(store: &SqliteStore, records: impl IntoIterator<Item = Record>) {
    let mut all = Transaction::new();
    for record in records {
        let held = store.get(&record.key()).expect("a read");
        let expect = held.map_or(Expect::Absent, |held| Expect::Version(held.version()));
        all = all.put(record, expect);
    }
    store.commit(all).expect("a commit of the case");
}

struct Moments {
    dir: std::path::PathBuf,
    earlier: Vec<u8>,
    later: Vec<u8>,
}

fn rest(dir: &Path) -> Vec<u8> {
    let store = SqliteStore::open(dir, clock()).expect("the store opens");
    drop(store);
    let log = dir.join(format!("{FILE_NAME}-wal"));
    assert!(!log.exists(), "a clean close removes the log");
    fs::read(dir.join(FILE_NAME)).expect("the main file")
}

fn write(dir: &Path, records: impl IntoIterator<Item = Record>) -> Vec<u8> {
    let store = SqliteStore::open(dir, clock()).expect("the store opens");
    let records = records.into_iter().collect::<Vec<_>>();
    records
        .chunks(tod_core::ports::record_store::TRANSACTION_BOUND)
        .for_each(|some| commit(&store, some.iter().cloned()));
    drop(store);
    rest(dir)
}

const EACH: u128 = 150;

fn moments(name: &str) -> Moments {
    let dir = fresh(name);
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let all = |draw: u128, turned: u128| RecordKind::ALL.map(|kind| made(kind, draw, turned));
    let first = (1..=EACH).flat_map(|n| all(4 * n, 4 * n));
    let earlier = write(&dir, first);
    let turned = (1..=EACH)
        .step_by(5)
        .flat_map(|n| all(4 * n, 4 * (EACH - n) + 2));
    let added = (1..=EACH).flat_map(|n| all(4 * n + 1, 4 * n + 1));
    let later = write(&dir, turned.chain(added));
    Moments {
        dir,
        earlier,
        later,
    }
}

type Key = Vec<Option<(i64, Vec<u8>)>>;

struct Node {
    page: u32,
    leaf: bool,
    pointers: usize,
    keys: Vec<Key>,
    children: Vec<u32>,
    low: Option<Key>,
    high: Option<Key>,
}

fn start(page: u32) -> usize {
    (usize::try_from(page).expect("a page's number") - 1) * PAGE
}

fn of(file: &[u8], page: u32) -> &[u8] {
    &file[start(page)..start(page) + PAGE]
}

fn two(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([bytes[at], bytes[at + 1]]))
}

fn four(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn varint(bytes: &[u8], at: &mut usize) -> usize {
    let mut value = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value = (value << 7) | usize::from(byte & 0x7f);
        if byte < 0x80 {
            return value;
        }
    }
}

fn number(value: usize) -> Key {
    vec![Some((
        i64::try_from(value).expect("a small number"),
        Vec::new(),
    ))]
}

fn pair(value: usize) -> [u8; 2] {
    assert!(value < 1 << 14, "a number of two bytes");
    [(value >> 7) as u8 | 0x80, value as u8 & 0x7f]
}

fn nine(value: usize) -> Vec<u8> {
    [&[0x80; 7][..], &[(value >> 8) as u8 | 0x80, value as u8]].concat()
}

fn moved(page: &[u8], header: usize, n: usize, cell: &[u8]) -> Vec<u8> {
    let mut page = page.to_vec();
    let array = header + if page[header] > 5 { 8 } else { 12 };
    let at = two(&page, header + 5) - cell.len();
    assert!(at >= array + 2 * two(&page, header + 3), "room for a cell");
    page[at..at + cell.len()].copy_from_slice(cell);
    page[array + 2 * n..array + 2 * n + 2].copy_from_slice(&(at as u16).to_be_bytes());
    page
}

fn key(page: &[u8], mut at: usize) -> Key {
    varint(page, &mut at);
    let mut kinds = at;
    let end = at + varint(page, &mut kinds);
    let (mut key, mut from) = (Vec::new(), end);
    while kinds < end {
        let kind = varint(page, &mut kinds);
        let length = [0, 1, 2, 3, 4, 6, 8, 8, 0, 0]
            .get(kind)
            .copied()
            .unwrap_or(kind.saturating_sub(12) / 2);
        let bytes = &page[from..from + length];
        let whole = bytes
            .iter()
            .fold(0, |value, byte| value << 8 | i64::from(*byte));
        key.push(match kind {
            0 => None,
            8 | 9 => Some((i64::from(kind == 9), Vec::new())),
            1..=6 => Some((whole, Vec::new())),
            _ => Some((i64::MAX, bytes.to_vec())),
        });
        from += length;
    }
    key
}

fn nodes(file: &[u8], page: u32, low: Option<Key>, high: Option<Key>, into: &mut Vec<Node>) {
    let image = of(file, page);
    let (leaf, table) = (image[0] > 5, matches!(image[0], 5 | 13));
    let (pointers, ahead) = if leaf { (8, 0) } else { (12, 4) };
    let cells = (0..two(image, 3)).map(|n| two(image, pointers + 2 * n));
    let keys = cells.clone().map(|cell| {
        let mut at = cell + ahead;
        if table && leaf {
            varint(image, &mut at);
        }
        if table {
            number(varint(image, &mut at))
        } else {
            key(image, at)
        }
    });
    let keys = keys.collect::<Vec<_>>();
    let right = (!leaf).then(|| four(image, 8));
    let children = cells.filter(|_| !leaf).map(|cell| four(image, cell));
    let children = children.chain(right).collect::<Vec<_>>();
    for (n, child) in children.iter().enumerate() {
        let low = n
            .checked_sub(1)
            .map(|n| keys[n].clone())
            .or_else(|| low.clone());
        let high = keys.get(n).cloned().or_else(|| high.clone());
        nodes(file, *child, low, high, into);
    }
    into.push(Node {
        page,
        leaf,
        pointers,
        keys,
        children,
        low,
        high,
    });
}

fn roots(dir: &Path) -> BTreeMap<String, u32> {
    let engine = connect(dir);
    let mut roots = engine
        .prepare("SELECT name, rootpage FROM sqlite_schema")
        .expect("the roots");
    let roots = roots.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    roots
        .expect("the roots")
        .collect::<Result<_, _>>()
        .expect("each root")
}

fn tree(file: &[u8], root: u32) -> BTreeMap<u32, Node> {
    let mut found = Vec::new();
    nodes(file, root, None, None, &mut found);
    found.into_iter().map(|node| (node.page, node)).collect()
}

fn log(pages: usize, commits: &[&[(u32, &[u8])]]) -> Vec<u8> {
    log_of(3_007_000, pages, commits)
}

fn log_of(version: u32, pages: usize, commits: &[&[(u32, &[u8])]]) -> Vec<u8> {
    let salts = [7_u32.to_be_bytes(), 9_u32.to_be_bytes()].concat();
    let words = [0x377f_0682_u32, version, 4_096, 0].map(u32::to_be_bytes);
    let mut log = [words.concat(), salts.clone()].concat();
    let mut sum = checksum([0, 0], &log, false);
    log.extend(sum.map(u32::to_be_bytes).concat());
    for frames in commits {
        for (n, (page, image)) in frames.iter().enumerate() {
            let last = if n + 1 == frames.len() { pages } else { 0 };
            let last = u32::try_from(last).expect("a count of pages");
            let head = [page.to_be_bytes(), last.to_be_bytes()].concat();
            let mut frame = [&head[..], &salts, &[0; 8], *image].concat();
            sum = frame_sum(sum, &frame, false);
            frame[16..24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
            log.extend(frame);
        }
    }
    log
}

struct Root {
    main: Vec<u8>,
    log: Option<Vec<u8>>,
}

impl Root {
    fn new(main: &[u8], log: Option<Vec<u8>>) -> Self {
        let main = main.to_vec();
        Self { main, log }
    }

    fn laid(main: &[u8], pages: &[(u32, &[u8])]) -> Self {
        Self::new(main, Some(log(main.len() / PAGE, &[pages])))
    }

    fn within<T>(&self, ask: impl FnOnce(&Path) -> T) -> T {
        let dir = fresh("trees-root");
        fs::create_dir(&dir).expect("make the root");
        fs::write(dir.join(FILE_NAME), &self.main).expect("the main file");
        if let Some(log) = &self.log {
            fs::write(dir.join(format!("{FILE_NAME}-wal")), log).expect("the log");
        }
        let answer = ask(&dir);
        remove(&dir);
        answer
    }

    fn read(&self) -> Result<Trees, NotJudged> {
        self.within(|dir| {
            let main = File::open(dir.join(FILE_NAME)).expect("the main file");
            let log = self
                .log
                .as_ref()
                .map(|_| File::open(dir.join(format!("{FILE_NAME}-wal"))));
            let log = log.map(|log| log.expect("the log"));
            let [one, two] = [(); 2].map(|()| {
                READS.take();
                let answer = read_trees(&main, log.as_ref(), &mut |_| {});
                (answer, READS.take())
            });
            assert_eq!(one, two, "two runs give one answer by the same reads");
            self.bounded(one.0.as_ref().ok(), &one.1);
            one.0
        })
    }

    fn logged(&self) -> BTreeSet<u32> {
        let Some(log) = self.log.as_deref().filter(|log| log.len() > 32) else {
            return BTreeSet::new();
        };
        let big = log[3] & 1 == 1;
        let mut sum = [four(log, 24), four(log, 28)];
        if checksum([0, 0], &log[..24], big) != sum {
            return BTreeSet::new();
        }
        let (mut named, mut committed) = (Vec::new(), 0);
        for frame in log[32..].as_chunks::<{ PAGE + 24 }>().0 {
            sum = frame_sum(sum, frame, big);
            let stored = [four(frame, 16), four(frame, 20)];
            if frame[8..16] != log[16..24] || stored != sum {
                break;
            }
            named.push(four(frame, 0));
            if four(frame, 4) > 0 {
                committed = named.len();
            }
        }
        named.into_iter().take(committed).collect()
    }

    fn bounded(&self, answer: Option<&Trees>, reads: &[Read]) {
        let logged = self.logged();
        let (mut walks, mut main, mut frames) = (0, BTreeSet::new(), BTreeSet::new());
        let mut headers = 0;
        for read in reads {
            let once = match read {
                Read::Walk => {
                    walks += 1;
                    walks == 1
                }
                Read::Header => {
                    headers += 1;
                    headers == walks
                }
                Read::Main(page) => !logged.contains(page) && main.insert(*page),
                Read::Frame(page) => logged.contains(page) && frames.insert(*page),
            };
            assert!(once, "{read:?} among {} reads", reads.len());
        }
        if let Some(answer) = answer {
            let log = self.log.as_ref().is_some_and(|log| log.len() > 32);
            assert_eq!(walks, usize::from(log), "one walk of a log");
            assert_eq!(headers, walks, "one read of its header behind it");
            let counted = [answer.pages, answer.frames].map(usize::try_from);
            assert_eq!(counted, [Ok(main.len()), Ok(frames.len())]);
        }
    }

    fn engine(&self, among: &str) -> rusqlite::Result<(u64, u64)> {
        self.within(|dir| {
            let engine = Connection::open(dir.join(FILE_NAME))?;
            let rows = "SELECT count(*) FROM record NOT INDEXED";
            let rows = engine.query_row(rows, [], |row| row.get::<_, i64>(0))?;
            let mut missed = 0;
            if among == ALL || among == PRIMARY {
                primary_oracle(&engine)?;
            }
            for (index, columns) in chosen(among) {
                let mut seek = engine.prepare(&seek(index, columns))?;
                let owed = format!(
                    "SELECT {}, rowid FROM record NOT INDEXED WHERE {}",
                    columns.join(", "),
                    owed(index, columns)
                );
                let mut owed = engine.prepare(&owed)?;
                let width = columns.len() + 1;
                let rows = owed.query_map([], |row| {
                    (0..width)
                        .map(|n| row.get(n))
                        .collect::<Result<Vec<Cell>, _>>()
                });
                for row in rows? {
                    let row = row?;
                    let rowid = row[columns.len()].clone();
                    let ends = seek.query_row(params_from_iter(row), |row| row.get::<_, Cell>(0));
                    missed += u64::from(ends.ok() != Some(rowid));
                }
            }
            Ok((rows.cast_unsigned(), missed))
        })
    }

    fn uneven(&self, among: &str) -> rusqlite::Result<Vec<&'static str>> {
        self.within(|dir| {
            let engine = Connection::open(dir.join(FILE_NAME))?;
            let mut uneven = Vec::new();
            for (index, columns) in chosen(among) {
                let owed = owed(index, columns);
                let count = |from: &str| {
                    let ask = format!("SELECT count(*) FROM record {from} WHERE {owed}");
                    engine.query_row(&ask, [], |row| row.get::<_, i64>(0))
                };
                if count(&format!("INDEXED BY {index}"))? != count("NOT INDEXED")? {
                    uneven.push(index);
                }
            }
            Ok(uneven)
        })
    }

    fn judged(&self, among: &str, what: &str) -> Trees {
        let read = self.read().expect(what);
        let (rows, missed) = self.engine(among).expect(what);
        assert_eq!(read.rows, rows, "{what}: the rows");
        assert_eq!(
            read.count(TreeFault::Unreached),
            missed,
            "{what}: the unreached"
        );
        read
    }
}

const CLASSES: [TreeFault; 6] = [
    TreeFault::Bounds,
    TreeFault::Order,
    TreeFault::Rowless,
    TreeFault::Unreached,
    TreeFault::Twice,
    TreeFault::Unread,
];

fn counts(read: &Trees) -> [u64; 6] {
    CLASSES.map(|class| read.count(class))
}

fn first(read: &Trees) -> (u32, &'static str, TreeFault) {
    let first = read.first.expect("a faulted page");
    (first.page, first.tree(), first.class)
}

fn primary_oracle(engine: &Connection) -> rusqlite::Result<()> {
    // The schema edit preserves the autoindex root page while changing the declared constraint to UNIQUE.
    engine.execute_batch(
        "BEGIN; PRAGMA writable_schema = ON;
        UPDATE sqlite_schema SET sql = replace(sql, 'PRIMARY KEY', 'UNIQUE') WHERE name = 'record';
        PRAGMA writable_schema = RESET;",
    )
}

fn owed(index: &str, columns: &[&str]) -> String {
    if index == PRIMARY {
        "1".into()
    } else {
        format!("{} IS NOT NULL", columns[0])
    }
}

fn seek(index: &str, columns: &[&str]) -> String {
    let bound = columns.iter().map(|column| format!("{column} IS ?"));
    let bound = bound.collect::<Vec<_>>().join(" AND ");
    let owed = owed(index, columns);
    format!("SELECT rowid FROM record INDEXED BY {index} WHERE {owed} AND {bound} AND rowid = ?")
}

fn chosen(among: &str) -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    INDEXES
        .into_iter()
        .filter(move |one| among == ALL || among == one.0)
}

#[test]
fn the_seek_of_the_cases_is_the_engine_s_search_by_a_whole_entry() {
    let dir = fresh("trees-plan");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let roots = roots(&dir);
    let engine = connect(&dir);
    primary_oracle(&engine).expect("the primary oracle");
    for (index, columns) in INDEXES {
        let plan = format!("EXPLAIN {}", seek(index, columns));
        let mut plan = engine.prepare(&plan).expect("a plan");
        let bound = params_from_iter((0..=columns.len()).map(|_| 0));
        let rows = plan.query_map(bound, |row| Ok((row.get(1)?, row.get(5)?, row.get(3)?)));
        let rows = rows
            .expect("a plan")
            .collect::<Result<Vec<(String, Cell, i64)>, _>>()
            .expect("a plan");
        let seeks = rows
            .iter()
            .filter(|row| row.0.starts_with("Seek"))
            .collect::<Vec<_>>();
        let width = columns.len() + 1;
        let width = i64::try_from(width).expect("a count of columns");
        let [(name, fields, _)] = seeks[..] else {
            panic!("{index}: {rows:?}")
        };
        let fields = match fields {
            Cell::Text(text) => text.parse().ok(),
            Cell::Integer(count) => Some(*count),
            _ => None,
        };
        assert_eq!((name.as_str(), fields), ("SeekGE", Some(width)), "{index}");
        let opened = rows.iter().filter(|row| row.0 == "OpenRead");
        let original = i64::from(roots[index]);
        assert!(opened.map(|row| row.2).eq([original]), "{index}: root");
        let own = rows.iter().any(|row| row.0 == "IdxRowid");
        assert!(own, "{index}: the rowid is the entry's own");
    }
    drop(engine);
    remove(&dir);
}

fn outside<'k>(node: &Node, keys: &'k [Key]) -> (Vec<&'k Key>, [bool; 4]) {
    let order = |key: &Key| {
        let [low, high] = [&node.low, &node.high].map(|one| one.as_ref().map(|one| key.cmp(one)));
        [
            low == Some(Less),
            high == Some(Greater),
            low == Some(Equal),
            high == Some(Equal),
        ]
    };
    let mut sorts = [false; 4];
    let mut found = Vec::new();
    for key in keys {
        let order = order(key);
        if order != [false; 4] {
            found.push(key);
        }
        (0..4).for_each(|n| sorts[n] |= order[n]);
    }
    (found, sorts)
}

fn kind_of(index: &str, key: &Key) -> i64 {
    let (_, columns) = INDEXES.iter().find(|one| one.0 == index).expect("an index");
    let at = columns.iter().position(|column| *column == "kind");
    key[at.expect("each index holds the kind")]
        .as_ref()
        .expect("a kind")
        .0
}

#[test]
fn a_key_outside_its_bounds_is_told_on_each_index_for_each_kind() {
    let made = moments("trees-bounds");
    let roots = roots(&made.dir);
    let mut equal = [false; 2];
    for (index, _) in INDEXES {
        let sides = [&made.earlier, &made.later].map(|main| (main, tree(main, roots[index])));
        let (mut seen, mut kinds) = ([false; 4], BTreeSet::new());
        for (base, over) in [(0, 1), (1, 0)] {
            let ((main, under), (from, laid)) = (&sides[base], &sides[over]);
            for (page, node) in under.iter().filter(|one| one.1.leaf) {
                let Some(laid) = laid.get(page).filter(|laid| laid.leaf) else {
                    continue;
                };
                let (keys, sorts) = outside(node, &laid.keys);
                let of_kind = keys.iter().map(|key| kind_of(index, key)).collect();
                let new = (0..4).any(|n| sorts[n] && !seen[n]);
                if !new && kinds.is_superset(&of_kind) {
                    continue;
                }
                let what = format!("{index} page {page} over moment {base}");
                let read = Root::laid(main, &[(*page, of(from, *page))]).judged(index, &what);
                assert_eq!(read.count(TreeFault::Bounds), keys.len() as u64, "{what}");
                assert_eq!(read.count(TreeFault::Order), 0, "{what}");
                let extra = laid.keys.iter().filter(|key| !node.keys.contains(key));
                let extra = extra.count() as u64;
                assert_eq!(read.count(TreeFault::Rowless), extra, "{what}");
                assert_eq!(read.first.expect(&what).tree(), index, "{what}");
                (0..4).for_each(|n| seen[n] |= sorts[n]);
                kinds.extend(of_kind);
            }
        }
        let [below, above, low, high] = seen;
        assert!(
            below && above && (low || high),
            "{index}: below, above and equal: {seen:?}"
        );
        equal = [equal[0] || low, equal[1] || high];
        let kinds = kinds.len();
        assert!(
            kinds == if index == PRIMARY { 13 } else { 1 },
            "{index}: {kinds} kinds"
        );
    }
    assert_eq!(equal, [true; 2], "a key equal to each bound");
    remove(&made.dir);
}

#[test]
fn one_entry_with_no_row_and_one_row_that_no_seek_reaches_are_told_on_each_index_for_each_kind() {
    let moments = moments("trees-one-row");
    let roots = roots(&moments.dir);
    let (mut before, mut seen) = (moments.later, BTreeSet::new());
    let mut draws = (1..).map(|n| 4 * n + 2);
    for kind in RecordKind::ALL {
        let owed = |index: &str| {
            let own = tree(&before, roots[index]);
            let holds = |node: &Node| {
                node.keys
                    .iter()
                    .any(|key| kind_of(index, key) == i64::from(kind.code()))
            };
            own.values().any(holds)
        };
        let owed = INDEXES
            .iter()
            .map(|one| one.0)
            .filter(|index| owed(index))
            .collect::<Vec<_>>();
        let mut left = owed.iter().copied().collect::<BTreeSet<_>>();
        while !left.is_empty() {
            let draw = draws.next().expect("a draw");
            let after = write(&moments.dir, [made(kind, draw, draw)]);
            let table = tree(&after, roots[TABLE]);
            let rows = table
                .values()
                .filter(|node| node.leaf)
                .map(|node| (node.keys.last(), node.page));
            let (_, held) = rows.max().expect("the last leaf");
            for index in &owed {
                let [older, newer] = [&before, &after].map(|main| tree(main, roots[*index]));
                let same = |node: &&Node| {
                    older
                        .get(&node.page)
                        .is_some_and(|old| old.keys == node.keys)
                };
                let changed = newer
                    .values()
                    .filter(|node| !same(node))
                    .collect::<Vec<_>>();
                let [
                    Node {
                        page, leaf: true, ..
                    },
                ] = changed[..]
                else {
                    continue;
                };
                if !left.remove(index) {
                    continue;
                }
                let what = format!("{index}: an entry with no row of kind {kind:?}");
                let root = Root::laid(&before, &[(*page, of(&after, *page))]);
                let read = root.judged(index, &what);
                assert_eq!(root.uneven(index), Ok(vec![*index]), "{what}");
                assert_eq!(counts(&read), [0, 0, 1, 0, 0, 0], "{what}");
                assert_eq!(first(&read), (*page, *index, TreeFault::Rowless), "{what}");
                let what = format!("{index}: a row of kind {kind:?} out of reach");
                let read = Root::laid(&after, &[(*page, of(&before, *page))]).judged(index, &what);
                assert_eq!(counts(&read), [0, 0, 0, 1, 0, 0], "{what}");
                assert_eq!(first(&read), (held, *index, TreeFault::Unreached), "{what}");
                seen.insert((*index, kind.code()));
            }
            before = after;
        }
    }
    let primary = seen.iter().filter(|one| one.0 == PRIMARY).count();
    assert_eq!((primary, seen.len()), (13, 26), "{seen:?}");
    remove(&moments.dir);
}

#[test]
fn a_row_whose_indexed_column_changed_since_leaves_an_entry_with_no_row() {
    let moments = moments("trees-changed");
    let roots = roots(&moments.dir);
    let [older, newer] = [&moments.earlier, &moments.later].map(|main| tree(main, roots[TABLE]));
    let mut told = BTreeSet::new();
    for node in older.values().filter(|node| node.leaf) {
        let same = newer
            .get(&node.page)
            .is_some_and(|new| new.keys == node.keys);
        let (then, now) = (
            of(&moments.earlier, node.page),
            of(&moments.later, node.page),
        );
        if !same || then == now || told.len() == INDEXES.len() - 1 {
            continue;
        }
        let root = Root::laid(&moments.later, &[(node.page, then)]);
        let what = format!("the table's leaf {}", node.page);
        let read = root.judged(ALL, &what);
        let [bounds, order, rowless, unreached, twice, unread] = counts(&read);
        assert_eq!([bounds, order, twice, unread], [0; 4], "{what}");
        assert_eq!(
            rowless, unreached,
            "{what}: each changed column counts once on each side"
        );
        for (index, _) in INDEXES {
            if root.engine(index).expect(&what).1 > 0 {
                told.insert(index);
            }
        }
        assert!(read.first.expect(&what).page <= node.page, "{what}");
    }
    assert_eq!(told.len(), INDEXES.len() - 1, "{told:?}");
    remove(&moments.dir);
}

fn exchanged(file: &[u8], node: &Node, n: usize) -> Vec<u8> {
    let mut image = of(file, node.page).to_vec();
    let at = node.pointers + 2 * n;
    image[at..at + 4].rotate_left(2);
    image
}

fn copied(file: &[u8], node: &Node, n: usize) -> Vec<u8> {
    let mut image = of(file, node.page).to_vec();
    let at = node.pointers + 2 * n;
    image.copy_within(at - 2..at, at);
    image
}

fn edited(file: &[u8], page: u32, at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut image = of(file, page).to_vec();
    image[at..at + bytes.len()].copy_from_slice(bytes);
    image
}

fn tells_the_middles(count: usize) -> bool {
    !(count + 1).is_power_of_two()
}

#[test]
fn a_cell_out_of_order_is_told_on_a_leaf_and_on_an_interior_page() {
    let moments = moments("trees-order");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let (mut dividers, mut told) = (0, 0);
    for (index, _) in INDEXES {
        let tree = tree(main, roots[index]);
        let leaf = tree
            .values()
            .find(|node| node.leaf && node.keys.len() > 3)
            .expect("a leaf");
        for n in [0, leaf.keys.len() / 2] {
            let what = format!("{index}: the entries {n} and {} of a leaf", n + 1);
            let read =
                Root::laid(main, &[(leaf.page, &exchanged(main, leaf, n))]).judged(index, &what);
            let [bounds, order, rowless, unreached, twice, unread] = counts(&read);
            assert_eq!(
                [bounds, order, rowless, twice, unread],
                [0, 1, 0, 0, 0],
                "{what}"
            );
            assert!(unreached > 0, "{what}");
            let copied = copied(main, leaf, n + 1);
            let what = format!("{index}: the entry {n} of a leaf over the next");
            let read = Root::laid(main, &[(leaf.page, &copied)]).judged(index, &what);
            assert_eq!(counts(&read), [0, 1, 1, 1, 0, 0], "{what}");
        }
        for node in tree.values().filter(|node| !node.leaf) {
            for n in 0..node.keys.len() - 1 {
                if !tells_the_middles(node.keys.len()) || n > 3 {
                    continue;
                }
                let what = format!(
                    "{index}: the dividers {n} and {} of page {}",
                    n + 1,
                    node.page
                );
                let laid = exchanged(main, node, n);
                let mut copy = main.clone();
                copy[start(node.page)..start(node.page) + PAGE].copy_from_slice(&laid);
                let copy = self::tree(&copy, roots[index]);
                let out = copy
                    .values()
                    .map(|node| outside(node, &node.keys).0.len() as u64);
                let read = Root::laid(main, &[(node.page, &laid)]).judged(index, &what);
                let [bounds, order, rowless, unreached, twice, unread] = counts(&read);
                assert_eq!([order, rowless, twice, unread], [1, 0, 0, 0], "{what}");
                assert_eq!(bounds, out.sum::<u64>(), "{what}");
                assert!(bounds > 0 && unreached > 0, "{what}: {unreached}");
                (dividers, told) = (dividers + 1, told + unreached);
            }
        }
    }
    assert!(
        dividers > 10 && told > 50,
        "{dividers} exchanges, {told} rows"
    );
    remove(&moments.dir);
}

fn placed(image: &mut [u8], entry: &[u8]) -> [u8; 2] {
    let at = two(image, 5) - entry.len();
    assert!(at >= 10 + 2 * two(image, 3), "room on the leaf");
    image[at..at + entry.len()].copy_from_slice(entry);
    let at = u16::try_from(at).expect("a place on the page");
    image[5..7].copy_from_slice(&at.to_be_bytes());
    at.to_be_bytes()
}

#[test]
fn two_entries_of_equal_columns_stand_in_order_by_their_rowids() {
    let moments = moments("trees-rowids");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let tree = tree(main, roots["record_wait_task"]);
    let mut leaves = tree.values().filter(|node| node.leaf);
    let found = leaves.find_map(|node| {
        let image = of(main, node.page);
        let end = node.pointers + 2 * node.keys.len();
        let mut cells = (1..node.keys.len()).map(|n| (n, two(image, node.pointers + 2 * n)));
        let whole = |at: usize| image[at..at + 6] == [40, 5, 44, 1, 44, 2] && image[at + 40] > 0;
        let (n, at) = cells.find(|one| whole(one.1))?;
        (two(image, 5) >= end + 43).then_some((node, n, at, end))
    });
    let (node, n, at, end) = found.expect("a leaf with room for an entry of 41 bytes");
    let mut image = of(main, node.page).to_vec();
    let mut entry = image[at..at + 41].to_vec();
    entry[40] -= 1;
    let place = placed(&mut image, &entry);
    let array = node.pointers + 2 * n;
    image.copy_within(array..end, array + 2);
    image[array..array + 2].copy_from_slice(&place);
    let count = u16::try_from(node.keys.len() + 1).expect("a count of cells");
    image[3..5].copy_from_slice(&count.to_be_bytes());
    let index = "record_wait_task";
    let read = Root::laid(main, &[(node.page, &image)]).judged(index, "an entry more");
    assert_eq!(
        counts(&read),
        [0, 0, 1, 0, 0, 0],
        "a row's columns under the rowid before its own"
    );
    assert_eq!(first(&read), (node.page, index, TreeFault::Rowless));
    remove(&moments.dir);
}

#[test]
fn an_entry_under_another_rowid_has_no_row_and_its_row_is_out_of_reach() {
    let moments = moments("trees-other-rowid");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let index = "record_wait_task";
    let tree = tree(main, roots[index]);
    let mut leaves = tree.values().filter(|node| node.leaf);
    let found = leaves.find_map(|node| {
        let image = of(main, node.page);
        let mut cells = (0..node.keys.len()).map(|n| two(image, node.pointers + 2 * n));
        let whole = |at: &usize| image[*at..at + 6] == [40, 5, 44, 1, 44, 2] && image[at + 40] > 0;
        Some((node.page, cells.find(whole)?))
    });
    let (page, at) = found.expect("an entry of 41 bytes");
    let before = of(main, page)[at + 40] - 1;
    let image = edited(main, page, at + 40, &[before]);
    let read = Root::laid(main, &[(page, &image)]).judged(index, "a rowid less by one");
    assert_eq!(
        counts(&read),
        [0, 0, 1, 1, 0, 0],
        "the entry has no row and the row no entry"
    );
    remove(&moments.dir);
}

#[test]
fn an_entry_whose_kind_is_below_zero_stands_ahead_of_every_other() {
    let moments = moments("trees-signed");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let tree = tree(main, roots[PRIMARY]);
    let ahead = |node: &&Node| node.leaf && node.low.is_none() && node.high.is_some();
    let node = tree.values().find(ahead);
    let node = node.expect("the first leaf of several");
    let mut image = of(main, node.page).to_vec();
    let at = two(&image, node.pointers);
    let size = image[at];
    assert_eq!(image[at + 1..at + 4], [4, 9, 44], "a kind of no byte");
    let head = [size + 1, 4, 1, 44, image[at + 4], 0xff];
    let entry = [&head[..], &image[at + 5..at + 1 + usize::from(size)]].concat();
    let place = placed(&mut image, &entry);
    image[node.pointers..node.pointers + 2].copy_from_slice(&place);
    let read = Root::laid(main, &[(node.page, &image)]).judged(PRIMARY, "a kind of -1");
    assert_eq!(
        counts(&read),
        [0, 0, 1, 1, 0, 0],
        "an entry in its place with no row"
    );
    remove(&moments.dir);
}

#[test]
fn an_entry_s_values_stand_in_the_order_of_null_integer_text_and_blob() {
    let moments = moments("trees-value-order");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let tree = tree(main, roots[PRIMARY]);
    let end = |low: bool| {
        let outer = |node: &Node| if low { &node.low } else { &node.high }.is_none();
        let leaf = tree.values().find(|node| node.leaf && outer(node));
        leaf.expect("a leaf at an end of the index")
    };
    let (first, last) = (end(true), end(false));
    let n = last.keys.len() - 1;
    assert!(first.page != last.page && n > 1, "two leaves");
    let typed = |node: &Node, edits: &[(usize, u8, u8)]| {
        let mut image = of(main, node.page).to_vec();
        for (n, from, to) in edits {
            let at = two(&image, node.pointers + 2 * n);
            assert_eq!(image[at + 1..at + 3], [4, *from], "a kind of type {from}");
            image[at + 2] = *to;
        }
        Root::laid(main, &[(node.page, &image)])
    };
    for (what, root, entries) in [
        (
            "a null ahead of each integer",
            typed(first, &[(0, 9, 0)]),
            1,
        ),
        ("a text behind each integer", typed(last, &[(n, 1, 15)]), 1),
        (
            "a blob behind a text",
            typed(last, &[(n - 1, 1, 15), (n, 1, 14)]),
            2,
        ),
    ] {
        let read = root.judged(PRIMARY, what);
        assert_eq!(counts(&read), [0, 0, entries, entries, 0, 0], "{what}");
    }
    remove(&moments.dir);
}

#[test]
fn a_rowid_out_of_order_or_outside_its_bounds_is_told_on_the_table() {
    let moments = moments("trees-table");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let table = tree(main, roots[TABLE]);
    let leaves = table
        .values()
        .filter(|node| node.leaf && node.keys.len() > 3);
    let [one, other] = leaves.take(2).collect::<Vec<_>>()[..] else {
        panic!("two leaves")
    };
    let read = Root::laid(main, &[(one.page, &exchanged(main, one, 0))]).judged(ALL, "a leaf");
    assert_eq!(counts(&read), [0, 1, 0, 0, 0, 0]);
    assert_eq!(first(&read), (one.page, TABLE, TreeFault::Order));
    let root = &table[&roots[TABLE]];
    let read = Root::laid(main, &[(root.page, &exchanged(main, root, 1))]).judged(ALL, "dividers");
    let [bounds, order, rowless, unreached, twice, unread] = counts(&read);
    assert_eq!([order, rowless, unreached, twice, unread], [1, 0, 0, 0, 0]);
    let under = table[&root.children[1]].keys.len() as u64;
    assert_eq!(bounds, under, "each row whose lower bound rose");
    let laid = [
        (one.page, of(main, other.page)),
        (other.page, of(main, one.page)),
    ];
    let read = Root::laid(main, &laid).judged(ALL, "two leaves exchanged");
    let rows = (one.keys.len() + other.keys.len()) as u64;
    assert_eq!(counts(&read), [rows, 0, 0, 0, 0, 0]);
    let low = one.page.min(other.page);
    assert_eq!(first(&read), (low, TABLE, TreeFault::Bounds));
    let turned = exchanged(main, other, 0);
    let laid = [(one.page, &turned[..]), (other.page, of(main, one.page))];
    let read = Root::laid(main, &laid).judged(ALL, "and one row out of order");
    assert_eq!(counts(&read), [rows, 1, 0, 0, 0, 0], "one row counts twice");
    assert_eq!(first(&read), (low, TABLE, TreeFault::Bounds));
    remove(&moments.dir);
}

#[test]
fn a_divider_that_its_left_child_hides_is_a_row_out_of_reach_and_two_indexes_count_each() {
    let moments = moments("trees-hidden");
    let roots = roots(&moments.dir);
    let (earlier, later) = (&moments.earlier, &moments.later);
    let mut hidden = Vec::new();
    for (index, _) in INDEXES {
        let [older, newer] = [earlier, later].map(|main| tree(main, roots[index]));
        let old = older
            .values()
            .flat_map(|node| &node.keys)
            .collect::<BTreeSet<_>>();
        let of_a_later_row = |node: &&Node| {
            let leaf = older.get(&node.page).filter(|old| old.leaf && node.leaf);
            let high = node.high.as_ref().filter(|high| !old.contains(high));
            leaf.zip(high)
                .is_some_and(|(leaf, high)| leaf.keys.iter().any(|key| key > high))
        };
        hidden.extend(
            newer
                .values()
                .find(of_a_later_row)
                .map(|node| (index, node.page)),
        );
    }
    assert!(hidden.len() > 1, "{hidden:?}");
    let laid = |pages: &[u32]| {
        let pages = pages
            .iter()
            .map(|page| (*page, of(earlier, *page)))
            .collect::<Vec<_>>();
        Root::laid(later, &pages)
    };
    let alone = hidden.iter().map(|(index, page)| {
        let read = laid(&[*page]).judged(ALL, index);
        assert_eq!(read.first.expect(index).tree(), *index);
        read
    });
    let alone = alone.collect::<Vec<_>>();
    for n in 1..hidden.len() {
        let what = format!("{:?} and {:?}", hidden[n - 1], hidden[n]);
        let both = laid(&[hidden[n - 1].1, hidden[n].1]).judged(ALL, &what);
        let [one, other] = [&alone[n - 1], &alone[n]];
        let sum = CLASSES.map(|class| one.count(class) + other.count(class));
        assert_eq!(counts(&both), sum, "{what}");
        let firsts = [one, other].into_iter().filter_map(|read| read.first);
        let lowest = firsts.min_by_key(|first| first.page);
        assert_eq!(both.first, lowest, "{what}: the index ahead in the list");
    }
    let index = "record_delivery";
    let own = tree(later, roots[index]);
    let last_below = |node: &&Node| {
        let mut inner = own.values().filter(|above| above.page != roots[index]);
        let last = inner.any(|above| above.children.last() == Some(&node.page));
        node.leaf && node.high.is_some() && last
    };
    let leaf = own.values().find(last_below).expect("a last leaf");
    let next = own.values().filter(|node| node.leaf);
    let next = next.filter(|node| Some(&node.keys[0]) > leaf.high.as_ref());
    let next = next
        .min_by_key(|node| &node.keys[0])
        .expect("the next leaf");
    let laid = [(leaf.page, of(later, next.page))];
    let read = Root::laid(later, &laid).judged(index, "a last leaf below an inner page");
    let lost = leaf.keys.len() as u64 + 1;
    assert_eq!(
        read.count(TreeFault::Unreached),
        lost,
        "the leaf and the divider above"
    );
    remove(&moments.dir);
}

fn whole(root: &Root, what: &str) -> Trees {
    let read = root.judged(ALL, what);
    assert_eq!((counts(&read), read.first), ([0; 6], None), "{what}");
    assert_eq!(root.uneven(ALL), Ok(vec![]), "{what}: entries and rows");
    read
}

fn live(dir: &Path) -> Root {
    let bytes =
        |end: &str| fs::read(dir.join(format!("{FILE_NAME}{end}"))).expect("a store's file");
    Root::new(&bytes(""), Some(bytes("-wal")))
}

fn kept(size: usize) -> usize {
    let surplus = 489 + size.saturating_sub(489) % 4_092;
    match size {
        0..=4_061 => size,
        _ if surplus <= 4_061 => surplus,
        _ => 489,
    }
}

fn sizes(main: &[u8], table: &BTreeMap<u32, Node>) -> impl Iterator<Item = usize> {
    let leaves = table.values().filter(|node| node.leaf);
    leaves.flat_map(move |node| {
        let image = of(main, node.page);
        (0..node.keys.len()).map(move |n| cell(image, n).2)
    })
}

fn chained(main: &[u8], table: &BTreeMap<u32, Node>) -> usize {
    let cut = |size: &usize| *size > 4_061 && kept(*size) < 1 + 16 + 4 + 2 * SourceId::MAX_LEN;
    sizes(main, table).filter(cut).count()
}

#[test]
fn a_sound_store_passes_at_rest_and_beside_a_log_of_one_filling_or_two() {
    let moments = moments("trees-sound");
    let table = roots(&moments.dir)[TABLE];
    for (main, what) in [(&moments.earlier, "earlier"), (&moments.later, "later")] {
        assert!(chained(main, &tree(main, table)) > 10, "{what}: chains");
        let none = whole(&Root::new(main, None), what);
        assert!(
            none.rows >= 13 * 150 && none.frames == 0 && none.pages > 200,
            "{none:?}"
        );
        let uncommitted = log(
            0,
            &[&[(1, of(main, 1)), (roots(&moments.dir)[PRIMARY], &[0; PAGE])]],
        );
        let sound = log(main.len() / PAGE, &[&[(1, of(main, 1))]]);
        let [mut salted, mut broken] = [sound.clone(), sound];
        salted[32 + 8] ^= 1;
        broken[32 + 16] ^= 1;
        for (log, name) in [
            (Vec::new(), "no byte"),
            (log(1, &[]), "a header alone"),
            (uncommitted, "no commit frame"),
            (salted, "a frame with another salt"),
            (broken, "a frame with a broken sum"),
        ] {
            let read = whole(&Root::new(main, Some(log)), name);
            assert_eq!(read, none, "{what}: a log of {name}");
        }
    }
    let store = SqliteStore::open(&moments.dir, clock()).expect("the store opens");
    for draw in [4 * 7 + 2, 4 * 70 + 2, 4 * 71 + 2] {
        commit(&store, RecordKind::ALL.map(|kind| made(kind, draw, draw)));
    }
    let root = live(&moments.dir);
    let frames = (root.log.as_ref().expect("a log").len() - 32) / (PAGE + 24);
    assert!(
        frames > root.logged().len(),
        "a page has two images in {frames} frames"
    );
    let read = whole(&root, "three commits");
    assert!(read.frames > 20 && read.pages > 200, "{read:?}");
    let peer = connect(&moments.dir);
    let pass = "PRAGMA wal_checkpoint(RESTART)";
    let pass = peer.query_row(pass, [], |row| {
        Ok([row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?])
    });
    let [busy, all, copied] = pass.expect("a whole pass");
    assert!(busy == 0 && all == copied, "{all} frames, {copied} copied");
    commit(&store, [made(RecordKind::Task, 4 * 72 + 2, 4 * 72 + 2)]);
    let root = live(&moments.dir);
    let log = root.log.as_ref().expect("a log");
    let behind = log[32..].as_chunks::<{ PAGE + 24 }>().0.iter();
    let behind = behind.filter(|frame| frame[8..16] != log[16..24]);
    assert!(behind.count() > 20, "frames of the filling before");
    let read = whole(&root, "a second filling");
    assert!(read.frames < 20, "{read:?}");
    drop((peer, store));
    remove(&moments.dir);
}

fn edit_main(main: &Path, edit: &str) {
    let engine = Connection::open(main).expect("the engine opens");
    engine.execute_batch(edit).expect(edit);
    let closed = engine.close().map_err(|(_, error)| error);
    closed.expect("a clean close");
}

#[test]
fn read_cells_matches_the_signed_application_id_exactly() {
    let dir = fresh("trees-application-id");
    fs::create_dir(&dir).expect("make the root");
    let path = dir.join(FILE_NAME);
    edit_main(
        &path,
        "PRAGMA journal_mode=WAL; CREATE TABLE sample(value); PRAGMA application_id=-1;",
    );
    let main = File::open(path).expect("the main file");
    let read = |id| {
        crate::read_cells(
            &main,
            None,
            (id, 0),
            &[("sample", crate::TreeKind::Rowid)],
            &mut |_, _| true,
        )
    };
    assert_eq!(read(-1), Ok(()));
    for alias in [-1 + (1_i64 << 32), -1 - (1_i64 << 32)] {
        assert_eq!(
            read(alias),
            Err(NotJudged::Header {
                at: 68,
                found: u32::MAX
            })
        );
    }
    remove(&dir);
}

fn raised(from: &Path) -> std::path::PathBuf {
    let dir = fresh("trees-raised");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = dir.join(FILE_NAME);
    let rows = fs::read(from.join(FILE_NAME)).expect("the rows");
    fs::write(&main, rows).expect("lay the rows");
    let back =
        "DROP INDEX record_at_restart_bound; ALTER TABLE record DROP COLUMN at_restart_bound;
        UPDATE meta SET layout = 3; PRAGMA user_version = 3; PRAGMA wal_checkpoint(TRUNCATE);";
    edit_main(&main, back);
    dir
}

fn width(main: &[u8], node: &Node) -> usize {
    let image = of(main, node.page);
    let (_, mut at, _) = cell(image, 0);
    let from = at;
    let end = from + varint(image, &mut at);
    let kinds = std::iter::from_fn(|| (at < end).then(|| varint(image, &mut at)));
    kinds.count()
}

#[test]
fn a_store_raised_from_layout_3_passes_with_its_rows_of_18_values() {
    let moments = moments("trees-eighteen");
    let dir = raised(&moments.dir);
    let store = SqliteStore::open(&dir, clock()).expect("the open raises the store");
    commit(
        &store,
        RecordKind::ALL.map(|kind| made(kind, 4 * 9 + 2, 4 * 9 + 2)),
    );
    let beside = whole(&live(&dir), "the raise's log and a commit behind it");
    drop(store);
    let main = rest(&dir);
    let table = tree(&main, roots(&dir)[TABLE]);
    let widths = table
        .values()
        .filter(|node| node.leaf)
        .map(|node| width(&main, node));
    let widths = widths.collect::<BTreeSet<_>>();
    assert_eq!(widths, [18, 19].into(), "the rows' counts of values");
    let read = whole(&Root::new(&main, None), "at rest");
    assert_eq!(read.rows, beside.rows);
    remove(&dir);
    remove(&moments.dir);
}

#[test]
fn a_row_whose_kind_is_null_owes_the_primary_key_s_index_an_entry() {
    let dir = fresh("trees-null-kind");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, [made(RecordKind::Scope, 4, 4)]);
    let roots = roots(&dir);
    let (table, primary) = (roots[TABLE], roots[PRIMARY]);
    let row_kind = cell(of(&main, table), 0).1 + 1;
    let index_kind = two(of(&main, primary), 8) + 2;
    assert_eq!(
        [of(&main, table)[row_kind], of(&main, primary)[index_kind]],
        [9; 2]
    );
    let row = edited(&main, table, row_kind, &[0]);
    let root = Root::laid(&main, &[(table, &row)]);
    let read = root.judged(PRIMARY, "a null kind");
    assert_eq!(root.uneven(PRIMARY), Ok(vec![]));
    assert_eq!(counts(&read), [0, 0, 1, 1, 0, 0], "{read:?}");
    assert_eq!(first(&read).1, PRIMARY, "{read:?}");
    let index = edited(&main, primary, index_kind, &[0]);
    let root = Root::laid(&main, &[(table, &row), (primary, &index)]);
    assert_eq!(counts(&root.judged(PRIMARY, "matching null kinds")), [0; 6]);
    remove(&dir);
}

fn leaf_of(table: &BTreeMap<u32, Node>, entry: &Key) -> u32 {
    let rowid = vec![entry.last().expect("a rowid").clone()];
    let holds = |node: &&Node| node.leaf && node.keys.contains(&rowid);
    table.values().find(holds).expect("the row").page
}

fn led(file: &[u8], node: &Node, n: usize, child: u32) -> Vec<u8> {
    let at = two(of(file, node.page), node.pointers + 2 * n);
    edited(file, node.page, at, &child.to_be_bytes())
}

#[test]
fn a_child_pointer_that_leads_astray_ends_as_a_counted_fault() {
    let moments = moments("trees-astray");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let last = u32::try_from(main.len() / PAGE).expect("a count of pages");
    let mut longer = main.clone();
    let table = self::tree(main, roots[TABLE]);
    let index = "record_delivery";
    let tree = tree(main, roots[index]);
    let inner = tree
        .values()
        .filter(|node| !node.leaf && node.page != roots[index]);
    let inner = inner
        .map(|node| (&node.keys, node))
        .collect::<BTreeMap<_, _>>();
    let [other, .., one] = inner.into_values().collect::<Vec<_>>()[..] else {
        panic!("two interior pages")
    };
    longer.extend_from_slice(of(main, one.children[0]));
    let shapes = [
        ("its own page", one.page, TreeFault::Twice),
        (
            "a leaf of another parent",
            other.children[1],
            TreeFault::Twice,
        ),
        (
            "a page past the last commit's count",
            last + 1,
            TreeFault::Unread,
        ),
        ("page 0", 0, TreeFault::Unread),
        ("a page of another type", roots["meta"], TreeFault::Unread),
    ];
    let mut counted = of(main, 1).to_vec();
    counted[27] ^= 1;
    for (what, child, class) in shapes {
        for main in [main, &longer] {
            let laid = led(main, one, 0, child);
            let log = log(last as usize, &[&[(1, &counted), (one.page, &laid)]]);
            let read = Root::new(main, Some(log)).read().expect(what);
            let of_class = CLASSES.map(|one| u64::from(one == class));
            assert_eq!(counts(&read)[4..], of_class[4..], "{what}");
            let hidden = tree[&one.children[0]].keys.iter().chain([&one.keys[0]]);
            let held = hidden.map(|key| leaf_of(&table, key)).collect::<Vec<_>>();
            let beside = [0, 0, 0, held.len() as u64];
            assert_eq!(counts(&read)[..4], beside, "{what}: a leaf and its divider");
            let row = (
                held.into_iter().min().expect("a row"),
                index,
                TreeFault::Unreached,
            );
            assert_eq!(first(&read), row.min((child, index, class)), "{what}");
        }
    }
    let head = edited(main, 1, 28, &(last + 1).to_be_bytes());
    let hole = led(main, one, 0, last + 1);
    for main in [main.clone(), [&main[..], &[0]].concat()] {
        let what = format!(
            "a page of which the main file holds {} bytes",
            main.len() % PAGE
        );
        let log = log(last as usize + 1, &[&[(1, &head), (one.page, &hole)]]);
        let read = Root::new(&main, Some(log)).read().expect(&what);
        assert_eq!(counts(&read)[4..], [0, 1], "{what}");
    }
    remove(&moments.dir);
}

#[test]
fn on_one_page_a_row_out_of_reach_stands_ahead_of_a_second_reach_and_that_ahead_of_a_failed_read() {
    let moments = moments("trees-class-ties");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let table = self::tree(main, roots[TABLE]);
    let index = "record_delivery";
    let tree = tree(main, roots[index]);
    let above = |node: &&Node| !node.leaf && node.keys.len() > 1 && tree[&node.children[0]].leaf;
    let node = tree.values().find(above).expect("the parent of two leaves");
    let rows = |children: usize| {
        let leaves = node.children[..children].iter();
        let hidden = leaves.flat_map(|page| &tree[page].keys);
        let hidden = hidden.chain(&node.keys[..children]);
        hidden.map(|key| leaf_of(&table, key)).collect::<Vec<_>>()
    };
    let held = rows(1);
    let lowest = held.iter().copied().min().expect("a row");
    let laid = led(main, node, 0, lowest);
    let read = Root::laid(main, &[(node.page, &laid)]).read();
    let read = read.expect("a child in the table");
    assert_eq!(counts(&read), [0, 0, 0, held.len() as u64, 1, 0]);
    assert_eq!(
        first(&read),
        (lowest, index, TreeFault::Unreached),
        "a row out of reach ahead of the second reach of its leaf"
    );
    let (held, other) = (rows(2), roots["meta"]);
    let mut laid = led(main, node, 0, other);
    let second = two(&laid, node.pointers + 2);
    laid[second..second + 4].copy_from_slice(&other.to_be_bytes());
    let read = Root::laid(main, &[(node.page, &laid)]).read();
    let read = read.expect("two children in another table");
    assert_eq!(counts(&read), [0, 0, 0, held.len() as u64, 1, 1]);
    assert!(
        held.iter().all(|page| *page > other),
        "each row stands behind page {other}"
    );
    assert_eq!(
        first(&read),
        (other, index, TreeFault::Twice),
        "the second reach of a page ahead of its failed read"
    );
    remove(&moments.dir);
}

#[test]
fn a_tree_that_names_the_engine_s_lock_page_is_unread() {
    let moments = moments("trees-lock-page");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let index = "record_delivery";
    let tree = tree(main, roots[index]);
    let above = |node: &&Node| !node.leaf && tree[&node.children[0]].leaf;
    let node = tree.values().find(above).expect("the parent of a leaf");
    let leaf = of(main, node.children[0]);
    let count = 262_146_u32;
    let head = edited(main, 1, 28, &count.to_be_bytes());
    for (page, unread) in [(262_144, 0), (262_145, 1), (count, 0)] {
        let what = format!("a leaf at page {page}");
        let parent = led(main, node, 0, page);
        let laid = [(1, &head[..]), (node.page, &parent), (page, leaf)];
        let root = Root::new(main, Some(log(count as usize, &[&laid])));
        let read = root.judged(index, &what);
        assert_eq!(counts(&read)[4..], [0, unread], "{what}");
        assert_eq!(read.frames, 3 - unread, "{what}");
        assert_eq!(read.first.is_some(), unread > 0, "{what}");
    }
    remove(&moments.dir);
}

fn interior(cells: &[(u32, usize)], right: u32) -> Vec<u8> {
    let mut page = vec![0; PAGE];
    (page[0], page[4]) = (5, u8::try_from(cells.len()).expect("a count of cells"));
    page[8..12].copy_from_slice(&right.to_be_bytes());
    for (n, (child, rowid)) in cells.iter().enumerate() {
        let at = PAGE - 8 * (n + 1);
        page[at..at + 4].copy_from_slice(&child.to_be_bytes());
        page[at + 4..at + 6].copy_from_slice(&pair(*rowid));
        let at = u16::try_from(at)
            .expect("a place on the page")
            .to_be_bytes();
        page[12 + 2 * n..14 + 2 * n].copy_from_slice(&at);
    }
    page
}

fn deep(main: &[u8], root: &Node, levels: usize) -> Root {
    let rowid =
        |n: usize| usize::try_from(root.keys[n][0].as_ref().expect("a rowid").0).expect("small");
    let cells = (0..root.keys.len())
        .map(|n| (root.children[n], rowid(n)))
        .collect::<Vec<_>>();
    let (single, rest) = cells.split_at(levels - 2);
    let end = u32::try_from(main.len() / PAGE).expect("a count of pages");
    let numbers = std::iter::once(root.page)
        .chain(end + 1..)
        .take(levels - 1)
        .collect::<Vec<_>>();
    let mut pages = single
        .iter()
        .zip(&numbers[1..])
        .map(|(cell, next)| interior(&[*cell], *next))
        .collect::<Vec<_>>();
    pages.push(interior(
        rest,
        *root.children.last().expect("a right child"),
    ));
    let count = main.len() / PAGE + levels - 2;
    let stated = u32::try_from(count).expect("a count").to_be_bytes();
    let head = edited(main, 1, 28, &stated);
    let laid = numbers
        .iter()
        .copied()
        .zip(pages.iter().map(|page| &page[..]))
        .chain([(1, &head[..])])
        .collect::<Vec<_>>();
    let log = Some(log(count, &[&laid]));
    Root::new(main, log)
}

#[test]
fn a_tree_of_20_levels_passes_and_each_page_at_level_21_is_unread() {
    let moments = moments("trees-deep");
    let main = &moments.earlier;
    let root = roots(&moments.dir)[TABLE];
    let root = tree(main, root).remove(&root).expect("the table's root");
    let read = whole(&deep(main, &root, 20), "20 levels");
    assert_eq!(read.rows, 13 * 150);
    let deeper = deep(main, &root, 21);
    assert!(deeper.engine(ALL).is_err(), "the engine's own bound");
    let read = deeper.read().expect("21 levels");
    let (single, under) = (19, root.children.len() as u64 - 19);
    assert_eq!(
        (read.count(TreeFault::Unread), read.count(TreeFault::Twice)),
        (under, 0)
    );
    let rows = root.children[..single]
        .iter()
        .map(|page| two(of(main, *page), 3) as u64);
    assert_eq!(
        read.rows,
        rows.sum::<u64>(),
        "the rows ahead of the last interior page"
    );
    remove(&moments.dir);
}

fn cell(image: &[u8], n: usize) -> (usize, usize, usize) {
    let from = two(image, 8 + 2 * n);
    let mut at = from;
    let size = varint(image, &mut at);
    varint(image, &mut at);
    (from, at, size)
}

#[test]
fn a_row_whose_chain_or_record_does_not_read_is_unread_at_its_leaf() {
    let moments = moments("trees-rows");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let table = tree(main, roots[TABLE]);
    let long = table.values().filter(|node| node.leaf).find_map(|node| {
        let image = of(main, node.page);
        let cells = (0..node.keys.len()).map(|n| cell(image, n));
        let (_, at, size) = cells.into_iter().find(|one| one.2 > 12_000)?;
        Some((node.page, four(image, at + kept(size))))
    });
    let (leaf, one) = long.expect("a row with three pages in its chain");
    let two = four(of(main, one), 0);
    let mut terminal = two;
    while four(of(main, terminal), 0) != 0 {
        terminal = four(of(main, terminal), 0);
    }
    let last = u32::try_from(main.len() / PAGE).expect("a count of pages");
    let next = |page: u32, next: u32| edited(main, page, 0, &next.to_be_bytes());
    let owed = [0, 0, 5, 0];
    let own = |page: u32| (page, TABLE, TreeFault::Twice).min((leaf, TABLE, TreeFault::Unread));
    for (what, page, to, faults, at) in [
        ("a loop of two pages", two, one, [1, 1], own(one)),
        ("a page led to itself", one, one, [1, 1], own(one)),
        ("a loop at the chain's end", terminal, one, [1, 1], own(one)),
        (
            "a nonzero link after the last payload byte",
            terminal,
            last + 1,
            [0, 1],
            (leaf, TABLE, TreeFault::Unread),
        ),
        (
            "a chain past the last page",
            one,
            last + 1,
            [0, 2],
            (leaf, TABLE, TreeFault::Unread),
        ),
        (
            "a chain that ends early",
            one,
            0,
            [0, 2],
            (0, TABLE, TreeFault::Unread),
        ),
    ] {
        let read = Root::laid(main, &[(page, &next(page, to))])
            .read()
            .expect(what);
        assert_eq!(
            counts(&read)[..4],
            owed,
            "{what}: an event's five entries have no row"
        );
        assert_eq!(counts(&read)[4..], faults, "{what}");
        let (page, _, class) = first(&read);
        let ahead = page < at.0 && class == TreeFault::Rowless;
        assert!(ahead || first(&read) == at, "{what}: {read:?}");
    }
    let spills =
        |one: &(usize, usize, usize)| (34..3_600).contains(&one.1) && (128..4_061).contains(&one.2);
    let mut leaves = table.values().filter(|node| node.leaf);
    let found = leaves.find_map(|node| {
        let image = of(main, node.page);
        let mut cells = (0..node.keys.len()).map(|n| cell(image, n));
        Some((node, cells.find(spills)?))
    });
    let (node, (size, at, _)) =
        found.expect("a cell with a size of two bytes ahead of the page's end");
    let types = at + usize::from(of(main, node.page)[at]);
    let cut = pair(PAGE - 2 - at + 4_092);
    for (what, place, bytes) in [
        ("a header past the payload", at, &[0x9f, 0x7f][..]),
        ("a header of no byte", at, &[0]),
        ("a value past the payload", at, &[0x81, 0x00]),
        ("a type past the header", types - 1, &[0x81]),
        ("a payload of no byte", size, &[0]),
        ("a payload past the page", size, &[0x9f, 0x50]),
        ("a chain's number past the page", size, &cut),
        ("a payload past the longest row", size, &[0xff, 0xff]),
    ] {
        let image = edited(main, node.page, place, bytes);
        let read = Root::laid(main, &[(node.page, &image)]).read().expect(what);
        assert_eq!(read.count(TreeFault::Unread), 1, "{what}: {read:?}");
        assert_eq!(first(&read).1, TABLE, "{what}: {read:?}");
        assert!(read.count(TreeFault::Rowless) > 0, "{what}: {read:?}");
    }
    remove(&moments.dir);
}

#[test]
fn a_page_of_another_tree_or_with_no_cell_or_a_cell_past_its_end_is_unread() {
    let moments = moments("trees-pages");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    for name in [TABLE, "record_wait_task"] {
        let tree = tree(main, roots[name]);
        let leaf = tree.values().find(|node| node.leaf).expect("a leaf");
        let root = &tree[&roots[name]];
        for (what, page, at, bytes) in [
            (
                "a leaf's type",
                leaf.page,
                0,
                &[10 + 13 - of(main, leaf.page)[0]][..],
            ),
            ("a leaf with no cell", leaf.page, 3, &[0, 0]),
            (
                "more pointers than the page holds",
                leaf.page,
                3,
                &[0xff, 0xff],
            ),
            (
                "a cell at the page's last byte",
                leaf.page,
                8,
                &[0x0f, 0xff],
            ),
            ("the root's type", root.page, 0, &[0]),
            ("a root with a child and no cell", root.page, 3, &[0, 0]),
        ] {
            let what = format!("{name}: {what}");
            let read = Root::laid(main, &[(page, &edited(main, page, at, bytes))])
                .read()
                .expect(&what);
            let [bounds, order, _, _, twice, unread] = counts(&read);
            assert_eq!([bounds, order, twice, unread], [0, 0, 0, 1], "{what}");
            assert!(first(&read).0 <= page, "{what}: {read:?}");
            assert!(
                name != TABLE
                    || first(&read) == (page, TABLE, TreeFault::Unread)
                    || first(&read).0 < page,
                "{what}"
            );
        }
    }
    let table = tree(main, roots[TABLE]);
    let laid = led(main, &table[&roots[TABLE]], 0, roots["record_wait_task"]);
    let read = Root::laid(main, &[(roots[TABLE], &laid)])
        .read()
        .expect("a table's child in an index");
    let [bounds, order, rowless, _, twice, unread] = counts(&read);
    assert_eq!(
        [bounds, order, twice, unread],
        [0, 0, 1, 1],
        "the page counts in both trees"
    );
    assert!(rowless > 0, "{read:?}");
    remove(&moments.dir);
}

fn behind(main: &[u8], edit: &str) -> Root {
    let root = Root::new(main, None);
    let main = root.within(|dir| {
        edit_main(&dir.join(FILE_NAME), edit);
        fs::read(dir.join(FILE_NAME)).expect("the main file")
    });
    Root { main, log: None }
}

#[test]
fn a_root_that_the_reader_does_not_know_is_not_judged() {
    let dir = fresh("trees-unknown");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, RecordKind::ALL.map(|kind| made(kind, 4, 4)));
    let _ = whole(&Root::new(&main, None), "one record of each kind");
    let with = |at: usize, bytes: &[u8]| {
        let mut main = main.clone();
        main[at..at + bytes.len()].copy_from_slice(bytes);
        main
    };
    let header = |at: u8, found: u32| NotJudged::Header { at, found };
    let rows = |known: usize, other: usize| NotJudged::Schema { known, other };
    let row = two(&main, 108);
    let short = main[row] > 0x7f && main[row + 1] < 0x80 && main[row + 2] < 0x80;
    assert!(short, "a size of two bytes and a rowid of one");
    let edits: [(&str, usize, &[u8], NotJudged); 19] = [
        ("no leaf", 100, &[5], rows(0, 0)),
        ("a row past the page", row, &[0xff, 0x7f], rows(15, 1)),
        ("a row of nearly 2^64 bytes", row, &[0xff; 9], rows(15, 1)),
        ("a value of no type", row + 4, &[10], rows(15, 1)),
        ("an earlier read version", 19, &[1], header(16, 0x1000_0201)),
        ("a later read version", 19, &[3], header(16, 0x1000_0203)),
        (
            "an earlier write version",
            18,
            &[1],
            header(16, 0x1000_0102),
        ),
        ("an earlier schema format", 44, &[0, 0, 0, 3], header(44, 3)),
        ("a later schema format", 44, &[0, 0, 0, 5], header(44, 5)),
        ("a map of pointers", 52, &[0, 0, 0, 1], header(52, 1)),
        ("an earlier layout", 60, &[0, 0, 0, 3], NotJudged::Layout(3)),
        ("a later layout", 60, &[0, 0, 0, 5], NotJudged::Layout(5)),
        (
            "a page size of 8,192",
            16,
            &[32, 0],
            NotJudged::PageSize(8_192),
        ),
        (
            "a page size of 65,536",
            16,
            &[0, 1],
            NotJudged::PageSize(65_536),
        ),
        ("a page size of 0", 16, &[0, 0], NotJudged::PageSize(0)),
        (
            "another program's file",
            0,
            b"PK\x03\x04",
            header(0, 0x504b_0304),
        ),
        (
            "bytes kept at each page's end",
            20,
            &[8],
            header(20, 0x0840_2020),
        ),
        ("another encoding", 56, &[0, 0, 0, 2], header(56, 2)),
        ("another application", 68, &[0, 0, 0, 9], header(68, 9)),
    ];
    for (what, at, bytes, answer) in edits {
        let edited = with(at, bytes);
        let read = Root::new(&edited, None).read();
        assert_eq!(read, Err(answer), "{what} in the main file");
        let read = Root::laid(&main, &[(1, of(&edited, 1))]).read();
        assert_eq!(read, Err(answer), "{what} in the log's page 1");
        if matches!(
            answer,
            NotJudged::Header {
                at: 16 | 44 | 52,
                ..
            }
        ) {
            let engine = Root::new(&edited, None).engine(ALL).ok();
            let reads = (!what.starts_with("a later")).then_some((13, 0));
            assert_eq!(engine, reads, "{what}: the engine");
        }
    }
    let schema = |known: usize, other: usize| Err(rows(known, other));
    let renamed = |set: &str, name: &str| {
        format!("PRAGMA writable_schema = ON; UPDATE sqlite_schema SET {set} WHERE name = '{name}'")
    };
    for (edit, answer) in [
        ("CREATE INDEX more ON record (version)", schema(15, 1)),
        ("DROP INDEX record_wait_task", schema(14, 0)),
        (
            &renamed("rootpage = NULL", "record_wait_task"),
            schema(14, 1),
        ),
        (
            &renamed("name = 'record_wait_task'", "record_child_of"),
            schema(14, 1),
        ),
        (&renamed("type = 'index'", TABLE), schema(14, 1)),
        ("ALTER TABLE record RENAME TO records", schema(13, 1)),
        ("CREATE VIEW seen AS SELECT 1", schema(15, 1)),
        (&renamed("rootpage = 0", "record_wait_task"), schema(14, 1)),
        (&renamed("rootpage = -1", "record_wait_task"), schema(14, 1)),
        (
            &renamed("rootpage = rootpage + 4294967296", "record_wait_task"),
            schema(14, 1),
        ),
        (&renamed("type = 'view'", "record_wait_task"), schema(14, 1)),
        (
            "CREATE TRIGGER record_wait_task AFTER INSERT ON record BEGIN SELECT 1; END;
            DROP INDEX record_wait_task;
            CREATE INDEX record_wait_task ON record (wait_task, kind, key)
            WHERE wait_task IS NOT NULL",
            schema(15, 1),
        ),
        ("CREATE TABLE beside (at INTEGER)", Ok(())),
    ] {
        let read = behind(&main, edit).read();
        assert_eq!(
            read.map(|read| assert_eq!(counts(&read), [0; 6])),
            answer,
            "{edit}"
        );
    }
    let last = main.len() / PAGE;
    let led_to = |root: usize| renamed(&format!("rootpage = {root}"), "meta");
    let text = "sql = replace(sql, 'INDEX', 'INDEZ')";
    for (edit, answer, loads) in [
        (renamed("rootpage = -1", "meta"), schema(15, 1), false),
        (led_to(last), Ok(()), true),
        (led_to(last + 1), schema(15, 1), false),
        (renamed(text, "record_wait_task"), Ok(()), false),
    ] {
        let alone = behind(&main, &edit);
        let longer = [&main[..], &[0; PAGE]].concat();
        let logged = Root::laid(&longer, &[(1, of(&alone.main, 1))]);
        for root in [alone, logged] {
            let read = root.read();
            let read = read.map(|read| assert_eq!(counts(&read), [0; 6]));
            assert_eq!(read, answer, "{edit}");
            assert_eq!(root.engine(ALL).is_ok(), loads, "{edit}: the engine");
        }
    }
    let zero = behind(&main, &led_to(0));
    let page = of(&main, 1);
    let mut places = (0..two(page, 103)).map(|n| (n, two(page, 108 + 2 * n)));
    let named = |at: usize| page[at..].starts_with(b"tablemetameta");
    let meta = places.find(|(_, at)| (at + 3..at + 20).any(named));
    let (nth, at) = meta.expect("the row of another table");
    let unreadable = with(108 + 2 * nth, &(PAGE as u16).to_be_bytes());
    assert_eq!(
        [zero, Root::new(&unreadable, None)].map(|root| root.read().err()),
        [Some(rows(15, 1)); 2],
        "a zero root and an unreadable pointer each fault only the meta row"
    );
    let mut behind_size = at;
    let size = varint(page, &mut behind_size);
    let sizes = [
        (nine(size), false),
        ([&[0x80], &pair(size)[..]].concat(), true),
    ];
    for (head, reads) in sizes {
        let what = format!("a size in {} bytes", head.len());
        let cell = [&head[..], &page[behind_size..=behind_size + size]].concat();
        let long = Root::laid(&main, &[(1, &moved(page, 100, nth, &cell))]);
        assert_eq!(long.read(), Err(rows(15, 1)), "{what}");
        assert_eq!(long.engine(ALL).is_ok(), reads, "{what}: the engine");
    }
    let brief = "CREATE TABLE brief AS SELECT type, name, tbl_name, rootpage, NULL FROM sqlite_schema WHERE name IS NOT NULL";
    let brief = behind(&main, brief).main;
    let brief = &brief[brief.len() - PAGE..];
    let (held, low) = (two(brief, 3), two(brief, 5));
    for (count, answer) in [(681, Ok(())), (682, schema(0, 0))] {
        let mut full = page.to_vec();
        assert!(low >= 108 + 2 * count, "room for the pointers");
        full[100..108].copy_from_slice(&brief[..8]);
        full[103..105].copy_from_slice(&(count as u16).to_be_bytes());
        full[low..].copy_from_slice(&brief[low..]);
        for n in 0..count {
            let from = 8 + 2 * if n < held { n } else { nth };
            full[108 + 2 * n..110 + 2 * n].copy_from_slice(&brief[from..from + 2]);
        }
        let root = Root::laid(&main, &[(1, &full)]);
        let read = root.read();
        let read = read.map(|read| assert_eq!(counts(&read), [0; 6]));
        assert_eq!(read, answer, "{count} rows of page 1");
        assert!(root.engine(ALL).is_err(), "the engine loads no such rows");
    }
    let sound = log(main.len() / PAGE, &[&[(1, of(&main, 1))]]);
    let length = sound.len() as u64;
    for (what, at) in [("magic", 3), ("page size", 10)] {
        let mut log = sound.clone();
        log[at] ^= 0x10;
        let read = Root::new(&main, Some(log)).read();
        assert_eq!(
            read,
            Err(NotJudged::Log(length)),
            "a log with another {what}"
        );
    }
    let short = Root::new(&main[..PAGE - 1], None).read();
    assert_eq!(
        short,
        Err(NotJudged::Read(ErrorKind::UnexpectedEof)),
        "a part of page 1"
    );
    let none = Root::new(&[], Some(sound)).read();
    assert_eq!(
        none,
        Err(NotJudged::Read(ErrorKind::UnexpectedEof)),
        "an empty main file"
    );
    let (store, held) = (
        dir.join(FILE_NAME),
        File::open(&dir).expect("the directory"),
    );
    let store = File::open(store).expect("the main file");
    let read = read_trees(&held, None, &mut |_| {});
    assert_eq!(
        read,
        Err(NotJudged::Read(ErrorKind::IsADirectory)),
        "a main file that does not read"
    );
    let null = File::open("/dev/null").expect("a device with no byte");
    READS.take();
    let read = read_trees(&store, Some(&null), &mut |_| {});
    assert_eq!(read, Err(NotJudged::Log(0)), "a log that is no file");
    assert_eq!(READS.take(), [], "no walk of a log that is no file");
    let bound = 32 + 4_120 * ((1 << 20) + 1);
    let long = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join(format!("{FILE_NAME}-wal")));
    let long = long.expect("make a log");
    long.set_len(bound).expect("a log of holes");
    long.write_all_at(&log(1, &[]), 0).expect("a sound header");
    let read = read_trees(&store, Some(&long), &mut |_| {});
    assert_eq!(
        read,
        Err(NotJudged::Log(bound)),
        "a frame more than the bound"
    );
    remove(&dir);
}

#[test]
fn a_log_of_another_format_version_is_not_judged() {
    let dir = fresh("trees-log-version");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, RecordKind::ALL.map(|kind| made(kind, 4, 4)));
    let made_for = |version: u32| log_of(version, main.len() / PAGE, &[&[(1, of(&main, 1))]]);
    let beside = |log: &[u8]| Root::new(&main, Some(log.to_vec()));
    let sound = made_for(3_007_000);
    for (length, frames) in [(sound.len(), 1), (33, 0), (32, 0)] {
        let what = format!("the engine's version in a log of {length} bytes");
        let read = whole(&beside(&sound[..length]), &what);
        assert_eq!(read.frames, frames, "{what}");
    }
    for version in [3_007_001, 3_006_999, 0] {
        let other = made_for(version);
        for length in [other.len(), 33] {
            let what = format!("version {version} in a log of {length} bytes");
            let root = beside(&other[..length]);
            assert_eq!(root.read(), Err(NotJudged::Log(length as u64)), "{what}");
            let engine = root.engine(ALL).map_err(|error| error.sqlite_error_code());
            let refused = Err(Some(ErrorCode::CannotOpen));
            assert_eq!(engine, refused, "{what}: the engine");
        }
        let mut unsealed = sound.clone();
        unsealed[4..8].copy_from_slice(&other[4..8]);
        for (log, name) in [(&other[..32], "alone"), (&unsealed, "under a broken sum")] {
            let what = format!("version {version} in a header {name}");
            assert_eq!(whole(&beside(log), &what).frames, 0, "{what}");
        }
    }
    remove(&dir);
}

#[test]
fn a_changed_byte_of_the_name_or_the_fractions_and_the_main_file_s_own_page_size_are_not_judged() {
    let dir = fresh("trees-name");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, RecordKind::ALL.map(|kind| made(kind, 4, 4)));
    for at in (4..16).chain(21..24) {
        let mut edited = main.clone();
        edited[at] ^= 1;
        let word = at / 4 * 4;
        let answer = NotJudged::Header {
            at: u8::try_from(word).expect("a place in the header"),
            found: four(&edited, word),
        };
        let alone = Root::new(&edited, None);
        assert_eq!(alone.read(), Err(answer), "byte {at} in the main file");
        assert!(alone.engine(ALL).is_err(), "byte {at}: the engine");
        let read = Root::laid(&main, &[(1, of(&edited, 1))]).read();
        assert_eq!(read, Err(answer), "byte {at} in the log's page 1");
    }
    let mut sized = main.clone();
    sized[16..18].copy_from_slice(&[32, 0]);
    let read = Root::laid(&sized, &[(1, of(&main, 1))]).read();
    assert_eq!(
        read,
        Err(NotJudged::PageSize(8_192)),
        "the main file's own size under a log's page 1"
    );
    remove(&dir);
}

#[test]
fn a_row_of_20_values_is_unread() {
    let dir = fresh("trees-twenty");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, RecordKind::ALL.map(|kind| made(kind, 4, 4)));
    let more =
        "ALTER TABLE record ADD COLUMN more BLOB; UPDATE record SET more = x'01' WHERE rowid = 1";
    let read = behind(&main, more).read().expect("a known root");
    assert_eq!(counts(&read)[4..], [0, 1], "a row of 20 values");
    remove(&dir);
}

#[test]
fn an_edited_page_passes_only_where_the_engine_reaches_every_row() {
    let dir = fresh("trees-edited");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let all = |draw: u128| RecordKind::ALL.map(|kind| made(kind, draw, draw));
    let main = write(&dir, (1..=12).flat_map(|n| all(4 * n)));
    let pages = main.len() / PAGE;
    let top = roots(&dir)[TABLE];
    let child = four(of(&main, top), two(of(&main, top), 12));
    let mut state = 0x9e37_79b9_u64;
    let mut below = |bound: usize| {
        state = state
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        usize::try_from(state >> 33).expect("31 bits") % bound
    };
    let (mut passed, mut told) = (0, [0; 6]);
    for round in 0..600 {
        let mut page = u32::try_from(2 + below(pages - 1)).expect("a page's number");
        let mut image = of(&main, page).to_vec();
        let cells = two(&image, 3).min(500);
        for _ in 0..=below(2) {
            let at = match below(4) {
                0 => below(12 + 2 * cells),
                1 | 2 if cells > 0 => two(&image, 8 + 2 * below(cells)) % PAGE + below(12),
                _ => below(PAGE),
            };
            image[at.min(PAGE - 1)] = u8::try_from(below(256)).expect("a byte");
        }
        if round == 0 {
            (page, image) = (top, edited(&main, top, 8, &child.to_be_bytes()));
        }
        let root = Root::laid(&main, &[(page, &image)]);
        let read = root.read().expect("a known root");
        if read.first.is_none() {
            let rows = root.engine(ALL);
            assert_eq!(rows, Ok((read.rows, 0)), "round {round}, page {page}");
            let uneven = root.uneven(ALL);
            assert_eq!(uneven, Ok(vec![]), "round {round}, page {page}");
            passed += 1;
        }
        CLASSES
            .iter()
            .for_each(|class| told[*class as usize] += u64::from(read.count(*class) > 0));
    }
    assert!(
        passed > 0 && !told.contains(&0),
        "{passed} passed, {told:?}"
    );
    remove(&dir);
}

fn entries(tree: &BTreeMap<u32, Node>) -> impl Iterator<Item = (&Node, usize)> {
    let leaves = tree.values().filter(|node| node.leaf);
    leaves.flat_map(|node| (1..node.keys.len()).map(move |n| (node, n)))
}

#[test]
fn on_one_page_the_table_stands_ahead_of_an_index_and_the_classes_keep_their_order() {
    let moments = moments("trees-ties");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let (table, primary) = (tree(main, roots[TABLE]), tree(main, roots[PRIMARY]));
    let held = table.values().find(|node| node.leaf).expect("a leaf");
    let hides = |node: &&Node, n: &usize| leaf_of(&table, &node.keys[*n]) == held.page;
    let (leaf, n) = entries(&primary)
        .find(|(node, n)| hides(node, n) && node.keys[*n].last() != held.keys[0].last())
        .expect("an entry of a row behind the first");
    let hidden = copied(main, leaf, n);
    let read = Root::laid(main, &[(leaf.page, &hidden)]).judged(PRIMARY, "an index alone");
    assert_eq!(counts(&read), [0, 1, 1, 1, 0, 0]);
    assert_eq!(first(&read), (held.page, PRIMARY, TreeFault::Unreached));
    let (_, at, _) = cell(of(main, held.page), 0);
    let torn = edited(main, held.page, at, &[0x81, 0]);
    let laid = [(leaf.page, &hidden[..]), (held.page, &torn)];
    let read = Root::laid(main, &laid).read().expect("a known root");
    assert_eq!(read.count(TreeFault::Unreached), 1, "{read:?}");
    assert_eq!(first(&read), (held.page, TABLE, TreeFault::Unread));
    let behind = |node: &Node| leaf_of(&table, &node.keys[1]) > node.page;
    let mut leaves = primary.values().filter(|node| node.leaf);
    let leaf = leaves
        .find(|node| behind(node))
        .expect("a leaf ahead of its row");
    let laid = copied(main, leaf, 1);
    let read = Root::laid(main, &[(leaf.page, &laid)]).judged(PRIMARY, "a leaf");
    assert_eq!(first(&read), (leaf.page, PRIMARY, TreeFault::Order));
    remove(&moments.dir);
}

#[test]
fn on_one_page_the_indexes_stand_in_the_order_of_their_list() {
    let dir = fresh("trees-one-event");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let empty = rest(&dir);
    let main = write(&dir, [made(RecordKind::Event, 4, 4)]);
    let roots = self::roots(&dir);
    let laid = [PRIMARY, "record_delivery"].map(|name| (roots[name], of(&empty, roots[name])));
    let read = Root::laid(&main, &laid).judged(ALL, "one event out of two indexes");
    assert_eq!(counts(&read), [0, 0, 0, 2, 0, 0]);
    assert_eq!(
        first(&read),
        (roots[TABLE], PRIMARY, TreeFault::Unreached),
        "the index ahead in the list"
    );
    remove(&dir);
}

#[test]
fn a_cell_keeps_as_many_bytes_as_the_engine_leaves_on_the_page() {
    let dir = fresh("trees-sizes");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let mut draws = 1..;
    let mut records = Vec::new();
    for traces in [0, 240] {
        for length in 3_905..3_935 {
            let draw = draws.next().expect("a draw");
            let Record::Claim(mut claim) = made(RecordKind::Claim, draw, draw) else {
                unreachable!("a claim")
            };
            claim.statement = Statement::new(&"s".repeat(length)).expect("a statement");
            let trace = TraceId::mint(claim.created_at, draw).expect("a trace");
            claim.evidence = vec![EvidenceRef::Trace(trace); traces];
            records.push(Record::Claim(claim));
        }
    }
    let draw = draws.next().expect("a draw");
    let Record::Event(mut widest) = made(RecordKind::Event, draw, draw) else {
        unreachable!("an event")
    };
    let subject = SubjectId::mint(widest.created_at, draw).expect("a subject");
    widest.subjects = Vec::new();
    let bare = encode(&Record::Event(widest.clone())).expect("a body");
    widest.subjects = vec![subject; (MAX_BODY_LEN - bare.len() - 8) / 16];
    records.push(Record::Event(widest));
    let main = write(&dir, records);
    let top = roots(&dir)[TABLE];
    let sizes = sizes(&main, &tree(&main, top)).collect::<BTreeSet<_>>();
    let edges = [4_061, 4_062, 8_153, 8_154];
    assert!(sizes.last() > Some(&MAX_BODY_LEN), "{sizes:?}");
    assert!(edges.iter().all(|edge| sizes.contains(edge)), "{sizes:?}");
    let root = Root { main, log: None };
    let _ = whole(&root, "rows at each edge of what a leaf keeps");
    remove(&dir);
}

#[test]
fn a_row_with_an_integer_of_each_width_passes() {
    let dir = fresh("trees-widths");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let widths = [1 << 20, 1 << 30, 1 << 40, 1 << 50, u64::MAX - 5];
    let times = [0, 1, 100, 1_000].into_iter().chain(widths);
    let events = times.zip(1..).map(|(time, draw)| {
        let Record::Event(mut event) = made(RecordKind::Event, draw, draw) else {
            unreachable!("an event")
        };
        event.created_at = Timestamp::from_millis(time);
        Record::Event(event)
    });
    let main = write(&dir, events);
    let read = whole(&Root::new(&main, None), "an event of each width");
    assert_eq!(read.rows, 9);
    remove(&dir);
}

#[test]
fn a_row_with_a_blob_or_a_text_of_no_byte_passes() {
    let dir = fresh("trees-no-byte");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, [made(RecordKind::Claim, 1, 1)]);
    let empty = "UPDATE record SET pending_compartment = x'' WHERE rowid = 1";
    let root = behind(&main, empty);
    let table = tree(&root.main, roots(&dir)[TABLE]);
    let page = leaf_of(&table, &number(1));
    let image = of(&root.main, page);
    let (_, mut at, _) = cell(image, 0);
    let from = at;
    let end = from + varint(image, &mut at);
    let mut kinds = std::iter::from_fn(|| (at < end).then(|| (at, varint(image, &mut at))));
    let (place, _) = kinds.find(|one| one.1 == 12).expect("a value of type 12");
    let read = whole(&root, "a blob of no byte");
    assert_eq!(read.rows, 1);
    let text = edited(&root.main, page, place, &[13]);
    let read = whole(
        &Root::laid(&root.main, &[(page, &text)]),
        "a text of no byte",
    );
    assert_eq!(read.rows, 1);
    remove(&dir);
}

#[test]
fn a_row_at_the_longest_size_reads_and_one_byte_more_is_unread() {
    let dir = fresh("trees-longest");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, [made(RecordKind::Claim, 1, 1)]);
    let top = roots(&dir)[TABLE];
    let sized = |bytes: usize| {
        let edit = format!("UPDATE record SET body = zeroblob({bytes}) WHERE rowid = 1");
        let root = behind(&main, &edit);
        let page = leaf_of(&tree(&root.main, top), &number(1));
        let size = cell(of(&root.main, page), 0).2;
        (root, size)
    };
    let most = MAX_BODY_LEN + PAGE;
    let ahead = sized(most).1 - most;
    for (size, unread) in [(most, 0), (most + 1, 1)] {
        let (root, held) = sized(size - ahead);
        assert_eq!(held, size, "the row's bytes");
        let read = root.read().expect("a known root");
        assert_eq!(read.count(TreeFault::Unread), unread, "{size} bytes");
    }
    remove(&dir);
}

#[test]
fn a_number_in_more_bytes_than_the_engine_writes_is_unread() {
    let dir = fresh("trees-padded");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = write(&dir, [made(RecordKind::Event, 4, 4)]);
    let roots = roots(&dir);
    let parts = |name: &str| {
        let image = of(&main, roots[name]);
        let mut at = two(image, 8);
        let size = varint(image, &mut at);
        let end = at + usize::from(name == TABLE) + size;
        (size, image[at..end].to_vec())
    };
    let (row, entry, key) = (parts(TABLE), parts("record_delivery"), parts(PRIMARY));
    let [few, three] = [
        |size| pair(size).to_vec(),
        |size| [&[0x80], &pair(size)[..]].concat(),
    ];
    let entry_with = |head: [u8; 2]| [&[key.0 as u8 + 1][..], &head, &key.1[1..]].concat();
    let row_with = |head: [u8; 2]| [&pair(row.0 + 1)[..], &row.1[..1], &head, &row.1[2..]].concat();
    let (of_entry, of_row) = (key.1[0], row.1[1]);
    let delivery = "record_delivery";
    let sized = |head: Vec<u8>, part: &(usize, Vec<u8>)| [&head[..], &part.1].concat();
    for (name, what, cell, unread, reached) in [
        (TABLE, "a row", sized(few(row.0), &row), 0, true),
        (
            TABLE,
            "a row's size in nine",
            sized(nine(row.0), &row),
            1,
            false,
        ),
        (
            TABLE,
            "a row's size in three",
            sized(three(row.0), &row),
            1,
            true,
        ),
        (delivery, "an entry", sized(few(entry.0), &entry), 0, true),
        (
            delivery,
            "an entry's size in nine",
            sized(nine(entry.0), &entry),
            1,
            false,
        ),
        (
            delivery,
            "an entry's size in three",
            sized(three(entry.0), &entry),
            1,
            true,
        ),
        (
            PRIMARY,
            "an entry's header",
            entry_with([0x80, of_entry + 1]),
            1,
            false,
        ),
        (
            PRIMARY,
            "an entry's type",
            entry_with([of_entry + 1, 0x80]),
            1,
            false,
        ),
        (
            TABLE,
            "a row's header",
            row_with([0x80, of_row + 1]),
            1,
            true,
        ),
        (TABLE, "a row's type", row_with([of_row + 1, 0x80]), 1, true),
    ] {
        let image = moved(of(&main, roots[name]), 0, 0, &cell);
        let root = Root::laid(&main, &[(roots[name], &image)]);
        let read = root.read().expect(what);
        assert_eq!(read.count(TreeFault::Unread), unread, "{what}: {read:?}");
        let engine = root.engine(ALL) == Ok((1, 0));
        assert_eq!(engine, reached, "{what}: the engine");
    }
    remove(&dir);
}

#[test]
fn a_divider_with_a_size_in_nine_bytes_is_unread_and_a_rowid_in_nine_reads() {
    let moments = moments("trees-dividers");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let index = "record_delivery";
    let tree = tree(main, roots[index]);
    let room = |node: &&Node| {
        let image = of(main, node.page);
        !node.leaf && two(image, 5) > 12 + 2 * two(image, 3) + 700
    };
    let node = tree
        .values()
        .find(room)
        .expect("an interior page with room");
    let image = of(main, node.page);
    let from = two(image, 12);
    let mut at = from + 4;
    let size = varint(image, &mut at);
    assert!(size > 127 && image[from] != 0x80, "a size of {size} bytes");
    for (head, unread) in [(pair(size).to_vec(), 0), (nine(size), 1)] {
        let what = format!("a divider's size in {} bytes", head.len());
        let cell = [&image[from..from + 4], &head, &image[at..at + size]].concat();
        let root = Root::laid(main, &[(node.page, &moved(image, 0, 0, &cell))]);
        let read = root.read().expect(&what);
        assert_eq!(read.count(TreeFault::Unread), unread, "{what}");
        assert_eq!(read.first.is_some(), unread > 0, "{what}");
        let missed = root.engine(index).map(|answer| answer.1);
        assert_eq!(missed == Ok(0), unread == 0, "{what}: the engine");
    }
    let raise = "UPDATE record SET rowid = rowid + (1 << 56)";
    let _ = whole(&behind(main, raise), "rowids whose first byte is 0x80");
    remove(&moments.dir);
}

#[test]
fn a_page_of_681_cells_reads_and_one_of_682_is_unread() {
    let dir = fresh("trees-cells");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let (main, top) = (rest(&dir), roots(&dir)[TABLE]);
    for (count, unread) in [(681_u16, 0), (682, 1)] {
        let mut page = vec![0; PAGE];
        page[0] = 13;
        page[3..5].copy_from_slice(&count.to_be_bytes());
        let mut end = PAGE;
        for n in 0..usize::from(count) {
            let rowid = n + 1;
            let cell = match rowid {
                0..=127 => vec![1, rowid as u8, 1],
                _ => [&[1][..], &pair(rowid), &[1]].concat(),
            };
            end -= cell.len();
            page[end..end + cell.len()].copy_from_slice(&cell);
            page[8 + 2 * n..10 + 2 * n].copy_from_slice(&(end as u16).to_be_bytes());
        }
        page[5..7].copy_from_slice(&(end as u16).to_be_bytes());
        let root = Root::laid(&main, &[(top, &page)]);
        let read = root.read().expect("a known root");
        assert_eq!(read.count(TreeFault::Unread), unread, "{count} cells");
        let rows = root.engine(NONE).ok();
        assert_eq!(rows, (unread == 0).then_some((681, 0)), "{count} cells");
    }
    remove(&dir);
}

fn lone(length: usize) -> Vec<u8> {
    let source = pair(12 + 2 * length);
    let head = [7, source[0], source[1], 1, 44, 9, 1];
    let entry = [&head[..], &vec![b's'; length], &[2], &[7; 16], &[5]].concat();
    let mut page = vec![0; PAGE];
    (page[0], page[4], page[8]) = (10, 1, 4);
    page[1_024..1_026].copy_from_slice(&pair(entry.len()));
    page[1_026..1_026 + entry.len()].copy_from_slice(&entry);
    page
}

#[test]
fn an_entry_longer_than_an_index_page_keeps_is_unread() {
    let moments = moments("trees-long");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let tree = tree(main, roots["record_pending_source"]);
    let node = tree.values().find(|node| node.leaf).expect("a leaf");
    for (length, rowless, unread) in [(977, 1, 0), (978, 0, 1)] {
        let read = Root::laid(main, &[(node.page, &lone(length))]).read();
        let read = read.expect("a known root");
        let what = format!("an entry of {} bytes", length + 25);
        assert_eq!(read.count(TreeFault::Rowless), rowless, "{what}");
        assert_eq!(read.count(TreeFault::Unread), unread, "{what}");
    }
    remove(&moments.dir);
}

#[test]
fn a_record_with_a_byte_behind_its_last_value_is_unread() {
    let moments = moments("trees-behind");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    for name in [TABLE, PRIMARY] {
        let tree = tree(main, roots[name]);
        let mut nodes = tree.values().filter(|node| node.leaf);
        let found = nodes.find_map(|node| {
            let image = of(main, node.page);
            let mut cells = (0..node.keys.len()).map(|n| two(image, node.pointers + 2 * n));
            let at = cells.find(|at| {
                let mut from = *at;
                let size = varint(image, &mut from);
                let rises = image[*at] < 0x7f || (image[*at] > 0x7f && image[at + 1] < 0x7f);
                rises && size < 1_001 && from + size + 2 < PAGE
            })?;
            Some((node, at + usize::from(image[at] > 0x7f)))
        });
        let (node, low) = found.expect("a cell whose size rises in place");
        let mut image = of(main, node.page).to_vec();
        image[low] += 1;
        let read = Root::laid(main, &[(node.page, &image)]).read();
        let read = read.expect("a known root");
        assert_eq!(read.count(TreeFault::Unread), 1, "{name}: {read:?}");
    }
    remove(&moments.dir);
}

#[test]
fn a_page_past_the_count_that_page_1_states_is_unread() {
    let moments = moments("trees-count");
    let mut main = moments.later.clone();
    main[..PAGE].copy_from_slice(of(&moments.earlier, 1));
    let count = four(&main, 28) as usize;
    assert!(count < main.len() / PAGE && main[24..28] == main[92..96]);
    let logged = log(main.len() / PAGE, &[&[(1, of(&main, 1))]]);
    for root in [
        Root::new(&main, None),
        Root::new(&moments.later, Some(logged)),
    ] {
        let read = root.read().expect("a known root");
        assert!(read.count(TreeFault::Unread) > 0, "{read:?}");
        let engine = root.engine(ALL).map(|answer| answer.1);
        assert!(engine != Ok(0), "the engine ends at the count");
    }
    main[27] ^= 1;
    let _ = whole(&Root::new(&main, None), "a count of another change");
    remove(&moments.dir);
}

#[test]
fn a_page_1_that_states_more_pages_than_the_file_has_is_not_judged() {
    let moments = moments("trees-count-above");
    let (mut main, top) = (moments.later.clone(), roots(&moments.dir)[TABLE]);
    let last = main.len() / PAGE;
    main.extend_from_slice(&[0; PAGE]);
    let count = u32::try_from(last + 1).expect("a count of pages");
    main[28..32].copy_from_slice(&count.to_be_bytes());
    let above = NotJudged::Header {
        at: 28,
        found: count,
    };
    let log_of = |pages: usize| Some(log(pages, &[&[(top, of(&main, top))]]));
    let whole_file = last * PAGE;
    for (length, log, answer) in [
        (whole_file + PAGE, log_of(last + 1), Ok(None)),
        (whole_file + PAGE, log_of(last), Err(above)),
        (whole_file + PAGE, None, Ok(None)),
        (whole_file + 1, None, Ok(None)),
        (whole_file, None, Err(above)),
    ] {
        let what = format!("{length} bytes, a log: {}, page 1: {count}", log.is_some());
        let root = Root::new(&main[..length], log);
        assert_eq!(root.read().map(|read| read.first), answer, "{what}");
        assert_eq!(root.engine(ALL).is_ok(), answer.is_ok(), "{what}");
    }
    for (what, at, bytes) in [
        ("a higher count of another change", 27, &[main[27] ^ 1][..]),
        ("a count of 0", 28, &[0; 4]),
    ] {
        let mut main = main[..whole_file].to_vec();
        main[at..at + bytes.len()].copy_from_slice(bytes);
        let _ = whole(&Root::new(&main, None), what);
    }
    remove(&moments.dir);
}

#[test]
fn a_row_on_two_leaves_of_the_table_is_out_of_reach_once_for_each() {
    let moments = moments("trees-doubled");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let (table, primary) = (tree(main, roots[TABLE]), tree(main, roots[PRIMARY]));
    let short = |node: &&Node| {
        let image = of(main, node.page);
        node.leaf && (0..node.keys.len()).all(|n| cell(image, n).2 <= 4_061)
    };
    let held = table.values().find(short).expect("a leaf with no chain");
    let mut leaves = table.values().filter(|node| node.leaf);
    let other = leaves.next_back().expect("another leaf").page;
    let (leaf, n) = entries(&primary)
        .find(|(node, n)| leaf_of(&table, &node.keys[*n]) == held.page)
        .expect("an entry of the leaf's rows");
    let copied = copied(main, leaf, n);
    let laid = [(leaf.page, &copied[..]), (other, of(main, held.page))];
    let read = Root::laid(main, &laid).judged(PRIMARY, "a row on two leaves");
    assert_eq!(read.count(TreeFault::Unreached), 2, "{read:?}");
    assert_eq!(first(&read), (held.page, PRIMARY, TreeFault::Unreached));
    remove(&moments.dir);
}

#[test]
fn a_row_on_two_leaves_is_out_of_reach_at_the_lower_page_though_the_walk_meets_the_higher_first() {
    let moments = moments("trees-doubled-ahead");
    let (roots, main) = (roots(&moments.dir), &moments.earlier);
    let top = roots[TABLE];
    let (table, primary) = (tree(main, top), tree(main, roots[PRIMARY]));
    let short = |node: &&Node| {
        let image = of(main, node.page);
        node.leaf && (0..node.keys.len()).all(|n| cell(image, n).2 <= 4_061)
    };
    let held = table.values().find(short).expect("a leaf with no chain");
    let (leaf, n) = entries(&primary)
        .find(|(node, n)| node.page > held.page && leaf_of(&table, &node.keys[*n]) == held.page)
        .expect("an entry of the leaf's rows on a later page");
    let root = &table[&top];
    let rowid = |key: &Key| usize::try_from(key[0].as_ref().expect("a rowid").0).expect("small");
    let pages = main.len() / PAGE + 1;
    let ahead = u32::try_from(pages).expect("a page's number");
    let cells = root
        .children
        .iter()
        .copied()
        .zip(root.keys.iter().map(rowid));
    let cells = [(ahead, 0)].into_iter().chain(cells).collect::<Vec<_>>();
    let above = interior(&cells, *root.children.last().expect("a right child"));
    let head = edited(main, 1, 28, &ahead.to_be_bytes());
    let hidden = copied(main, leaf, n);
    let laid = [
        (1, &head[..]),
        (top, &above),
        (ahead, of(main, held.page)),
        (leaf.page, &hidden),
    ];
    let root = Root::new(main, Some(log(pages, &[&laid])));
    let read = root.judged(PRIMARY, "a leaf's rows ahead of every other");
    let rows = held.keys.len() as u64;
    assert_eq!(counts(&read), [rows, 1, 1, 2, 0, 0], "{read:?}");
    assert_eq!(first(&read), (held.page, PRIMARY, TreeFault::Unreached));
    remove(&moments.dir);
}

#[test]
fn an_entry_of_another_type_has_no_row_and_one_of_another_shape_is_unread() {
    let moments = moments("trees-types");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let tree = tree(main, roots[PRIMARY]);
    let mut leaves = tree.values().filter(|node| node.leaf);
    let found = leaves.find_map(|node| {
        let image = of(main, node.page);
        let mut cells = (0..node.keys.len()).map(|n| two(image, node.pointers + 2 * n));
        let at = cells.find(|at| (image[at + 1], image[at + 3], image[at + 4]) == (4, 44, 2))?;
        Some((node, at))
    });
    let (node, at) = found.expect("an entry with a key of 16 bytes and a rowid of two");
    let image = of(main, node.page);
    let end = at + 1 + usize::from(image[at]);
    let brief = [&[21, 3, 44, 2], &image[end - 18..end]].concat();
    for (what, place, bytes, rowless, unread) in [
        ("a text of the key's bytes", at + 3, &[45][..], 1, 0),
        ("two bytes for a rowid", at + 4, &[16], 0, 1),
        ("a key and a rowid alone", at, &brief, 0, 1),
        ("no byte", at, &[0], 0, 1),
    ] {
        let image = edited(main, node.page, place, bytes);
        let read = Root::laid(main, &[(node.page, &image)]).read();
        let read = read.expect("a known root");
        let found = (
            read.count(TreeFault::Rowless),
            read.count(TreeFault::Unread),
        );
        assert_eq!(found, (rowless, unread), "{what}");
        assert!(read.count(TreeFault::Unreached) > 0, "{what}");
    }
    remove(&moments.dir);
}

#[test]
fn each_counted_row_is_handed_over_with_its_kind_and_its_body() {
    let moments = moments("trees-handed");
    let engine = connect(&moments.dir);
    let mut rows = engine
        .prepare("SELECT kind, body FROM record ORDER BY rowid")
        .expect("the engine's rows");
    let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    let rows: Result<Vec<(i64, Vec<u8>)>, _> = rows.expect("the engine's rows").collect();
    let rows = rows.expect("each row");
    let mut handed = Vec::new();
    let main = File::open(moments.dir.join(FILE_NAME)).expect("the main file");
    let read = read_trees(&main, None, &mut |row| {
        let (Value::Integer(kind), Value::Blob(body)) = (row[KIND_COLUMN], row[BODY_COLUMN]) else {
            panic!("a kind and a body: {row:?}")
        };
        handed.push((kind, body.to_vec()));
    });
    assert_eq!(read.expect("a judged store").rows, rows.len() as u64);
    assert!(handed == rows, "the rows in the table's order");
    remove(&moments.dir);
}

#[test]
fn a_value_of_a_type_that_the_file_format_keeps_back_is_unread() {
    let moments = moments("trees-kept-back");
    let (roots, main) = (roots(&moments.dir), &moments.later);
    let (table, primary) = (tree(main, roots[TABLE]), tree(main, roots[PRIMARY]));
    let row = table.values().filter(|node| node.leaf).find_map(|node| {
        let image = of(main, node.page);
        let mut rows = (0..node.keys.len()).map(|n| cell(image, n).1);
        let at = rows.find(|at| image[*at] < 0x80 && image[at + 1] == 9)?;
        Some((node.page, at + 1))
    });
    let entry = primary.values().filter(|node| node.leaf).find_map(|node| {
        let image = of(main, node.page);
        let mut cells = (0..node.keys.len()).map(|n| two(image, node.pointers + 2 * n));
        let at = cells.find(|at| image[at + 1..at + 4] == [4, 9, 44])?;
        Some((node.page, at + 2))
    });
    let places = [
        ("a row", row.expect("a scope's row"), 1, false),
        ("an entry", entry.expect("a scope's entry"), 0, true),
    ];
    for (what, (page, at), entries, lost) in places {
        for kind in [10, 11] {
            let what = format!("{what} with a kind of type {kind}");
            let image = edited(main, page, at, &[kind]);
            let read = Root::laid(main, &[(page, &image)]).read();
            let read = read.expect("a known root");
            let [bounds, order, rowless, unreached, twice, unread] = counts(&read);
            assert_eq!([bounds, order, twice, unread], [0, 0, 0, 1], "{what}");
            assert_eq!((rowless, unreached > 0), (entries, lost), "{what}");
        }
    }
    remove(&moments.dir);
}

/// More rows than one page of the table or of its index holds.
const KEYED: u128 = 400;

/// A store at `layout` beside a writer that leaves its log, with the cursor of `intake` and its scope.
fn registered(layout: i64) -> (std::path::PathBuf, Connection, [Record; 2]) {
    let dir = super::adapter::layout_subjects("trees-keyed", layout as usize, KEYED, "");
    let writer = connect(&dir);
    let kept = writer.execute_batch("PRAGMA wal_autocheckpoint = 0");
    kept.expect("a log that stays");
    let scope = made(RecordKind::Scope, 7, 7);
    let at = Timestamp::from_millis(AT);
    let id = ScopeId::mint(at, 7).expect("the scope's id");
    let (source, own) = (SourceId::new("intake"), CompartmentId::of(id));
    let cursor = SourceCursor::new(source.expect("a source"), 60_000, id, own, at);
    let records = [Record::SourceCursor(cursor), scope];
    for record in &records {
        put(&writer, 1, &record.key(), &encode(record).expect("a body"));
    }
    (dir, writer, records)
}

fn put(writer: &Connection, version: i64, key: &tod_core::records::Key, body: &[u8]) {
    let sql = "INSERT OR REPLACE INTO record (kind, key, version, body) VALUES (?1, ?2, ?3, ?4)";
    let row = rusqlite::params![key.kind().code(), key.to_bytes(), version, body];
    assert_eq!(writer.execute(sql, row), Ok(1));
}

fn held(dir: &Path) -> Root {
    let [main, log] = ["", "-wal"].map(|end| fs::read(dir.join(format!("{FILE_NAME}{end}"))));
    Root::new(&main.expect("the main file"), log.ok())
}

impl Root {
    fn by_key(&self, key: &tod_core::records::Key) -> Result<Option<Record>, NotJudged> {
        self.within(|dir| {
            let open = |end| File::open(dir.join(format!("{FILE_NAME}{end}")));
            let (main, log) = (open("").expect("the main file"), open("-wal").ok());
            Rows::of(&main, log.as_ref())?.get(key)
        })
    }

    /// `as_the_engine` compares the answer with the body that the engine reads over a copy of the two files.
    fn as_the_engine(&self, key: &tod_core::records::Key, record: Option<&Record>, what: &str) {
        let sql = "SELECT body FROM record WHERE kind = ?1 AND key = ?2";
        let body = self.within(|dir| {
            let engine = Connection::open(dir.join(FILE_NAME)).expect("a connection to the copy");
            let bound = rusqlite::params![key.kind().code(), key.to_bytes()];
            let body = engine.query_row(sql, bound, |row| row.get::<_, Vec<u8>>(0));
            rusqlite::OptionalExtension::optional(body).expect("the engine's read")
        });
        let own = record.map(|record| encode(record).expect("a body"));
        assert_eq!(body, own, "{what}");
        assert_eq!(self.by_key(key), Ok(record.cloned()), "{what}");
    }
}

#[test]
fn a_record_by_its_key_is_the_engine_s_at_each_layout_in_the_log_and_in_the_main_file() {
    for layout in 2..=crate::LAYOUT {
        let (dir, writer, [cursor, scope]) = registered(layout);
        let key = cursor.key();
        let same = |cursor: &Record, place: &str| {
            let (root, what) = (held(&dir), format!("{place} at layout {layout}"));
            for record in [cursor, &scope, &subject(KEYED / 2), &subject(KEYED)] {
                root.as_the_engine(&record.key(), Some(record), &what);
            }
            root.as_the_engine(&subject(KEYED + 1).key(), None, &what);
            root
        };
        let root = same(&cursor, "in the log alone");
        Root::new(&root.main, None).as_the_engine(&key, None, "the main file beside it");
        let folded = writer.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0));
        assert_eq!(folded, Ok(0));
        let root = same(&cursor, "in the main file alone");
        assert_eq!(root.log.map(|log| log.len()), Some(0));
        let Record::SourceCursor(mut moved) = cursor.clone() else {
            panic!("a cursor");
        };
        moved.position = tod_core::records::Position::new(5).expect("a position");
        let moved = Record::SourceCursor(moved);
        put(&writer, 2, &key, &encode(&moved).expect("a body"));
        let root = same(&moved, "in both with the newer one in the log");
        let log = root.log.expect("the log");
        let mut flipped = log.clone();
        *flipped.last_mut().expect("a frame") ^= 1;
        for torn in [None, Some(log[..log.len() - 1].to_vec()), Some(flipped)] {
            let root = Root::new(&root.main, torn);
            root.as_the_engine(&key, Some(&cursor), "a commit that is not whole");
        }
        drop(writer);
        remove(&dir);
    }
}

#[test]
fn a_store_that_is_cut_or_broken_on_the_way_to_a_row_answers_no_record() {
    for layout in 2..=crate::LAYOUT {
        let (dir, writer, [cursor, scope]) = registered(layout);
        let key = cursor.key();
        for body in [encode(&scope).expect("a body"), vec![7; PAGE]] {
            put(&writer, 2, &key, &body);
            let answer = held(&dir).by_key(&key);
            assert!(matches!(answer, Err(NotJudged::Page(_))), "{answer:?}");
        }
        put(&writer, 3, &key, &encode(&cursor).expect("a body"));
        let main = File::open(dir.join(FILE_NAME)).expect("the main file");
        let log = dir.join(format!("{FILE_NAME}-wal"));
        let log = File::options().read(true).write(true).open(log);
        let log = log.expect("the log");
        log.set_len(32 + 4_120 * ((1 << 20) + 1))
            .expect("a longer log");
        let answer = Rows::of(&main, Some(&log)).and_then(|mut rows| rows.get(&key));
        assert_eq!(answer, Ok(Some(cursor.clone())), "a log past 2^20 frames");
        writer.close().expect("the close folds the log");
        let main = held(&dir).main;
        let ask = |main: &[u8]| Root::new(main, None).by_key(&key);
        let led = |page: u32, at: usize, bytes: &[u8]| {
            let mut led = main.clone();
            led[start(page) + at..][..bytes.len()].copy_from_slice(bytes);
            ask(&led)
        };
        READS.take();
        assert_eq!(ask(&main), Ok(Some(cursor)));
        let pages = READS.take().into_iter().filter_map(|read| match read {
            Read::Main(page) if page > 1 => Some(page),
            _ => None,
        });
        let pages: Vec<_> = pages.collect();
        assert_eq!(pages.len(), if layout == 2 { 2 } else { 4 }, "{pages:?}");
        for page in &pages {
            assert_eq!(led(*page, 0, &[0; PAGE]), Err(NotJudged::Page(*page)));
        }
        let (at, found) = (28, (main.len() / PAGE) as u32);
        let cut = ask(&main[..main.len() - PAGE]);
        assert_eq!(cut, Err(NotJudged::Header { at, found }));
        if layout > 2 {
            let mut names = of(&main, pages[1]).windows(6);
            let entry = names.position(|bytes| bytes == b"intake");
            let rowid = entry.expect("the cursor's entry") + 6;
            for other in [[0x7f, 0xff], [0, 5]] {
                let answer = led(pages[1], rowid, &other);
                assert_eq!(answer, Err(NotJudged::Page(pages[1])), "{other:?}");
            }
        }
        remove(&dir);
    }
}
