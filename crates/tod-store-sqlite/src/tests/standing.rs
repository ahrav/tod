//! These tests check whether SQLite layout changes preserve every record and index listing visible through
//! `RecordStore`.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, Record, RecordKind, RecordStore, Transaction,
    index_entries,
};
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, Key, Link,
    LinkId, LinkKind, Operation, OperationId, Origin, RunId, ScopeId, Serves, SourceId, Statement,
    SubjectId, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, encode,
};

use super::{after_steps, clock, connect, fresh, live, remove, subject};
use crate::{FILE_NAME, SqliteStore};

const KEY_ORDER_STEP: &str = "\
DROP INDEX record_pending_source;
CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL;
";

const ROWID_STEP: &str = "\
CREATE TABLE record_moved (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1),
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  operation_task BLOB, owner_link_to BLOB, result_of BLOB, child_of BLOB, pending_event_task BLOB,
  wait_task BLOB, claimable_from BLOB, open_wait_deadline BLOB, body BLOB NOT NULL,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT;
INSERT INTO record_moved (kind, key, version, delivery, pending_source, pending_since, pending_correlation,
  open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task,
  claimable_from, open_wait_deadline, body)
SELECT kind, key, version, delivery, pending_source, pending_since, pending_correlation, open_wait_task,
  operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task, claimable_from,
  open_wait_deadline, body FROM record ORDER BY kind, key;
DROP TABLE record;
ALTER TABLE record_moved RENAME TO record;
CREATE INDEX record_delivery ON record (delivery, kind, key) WHERE delivery IS NOT NULL;
CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL;
CREATE INDEX record_pending_correlation ON record (pending_correlation, kind, key)
  WHERE pending_correlation IS NOT NULL;
CREATE INDEX record_open_wait_task ON record (open_wait_task, kind, key) WHERE open_wait_task IS NOT NULL;
CREATE INDEX record_operation_task ON record (operation_task, kind, key) WHERE operation_task IS NOT NULL;
CREATE INDEX record_owner_link_to ON record (owner_link_to, kind, key) WHERE owner_link_to IS NOT NULL;
CREATE INDEX record_result_of ON record (result_of, kind, key) WHERE result_of IS NOT NULL;
CREATE INDEX record_child_of ON record (child_of, kind, key) WHERE child_of IS NOT NULL;
CREATE INDEX record_pending_event_task ON record (pending_event_task, kind, key)
  WHERE pending_event_task IS NOT NULL;
CREATE INDEX record_wait_task ON record (wait_task, kind, key) WHERE wait_task IS NOT NULL;
CREATE INDEX record_claimable_from ON record (claimable_from, key, kind) WHERE claimable_from IS NOT NULL;
CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key, kind)
  WHERE open_wait_deadline IS NOT NULL;
";

const AT: u64 = 1_700_000_000_000;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

struct Mint {
    count: u64,
    scope: ScopeId,
}

impl Mint {
    fn new() -> Self {
        let scope = ScopeId::mint(at(AT), 1).expect("an id time inside the id range");
        Self { count: 1, scope }
    }

    fn next(&mut self) -> (Timestamp, u128) {
        self.count += 1;
        (at(AT + self.count), u128::from(self.count))
    }

    fn compartment(&self) -> CompartmentId {
        CompartmentId::of(self.scope)
    }

    fn subject_id(&mut self) -> SubjectId {
        let (time, draw) = self.next();
        SubjectId::mint(time, draw).expect("an id time inside the id range")
    }

    fn task(&mut self, parent: Option<TaskId>, state: TaskState) -> Task {
        let (time, draw) = self.next();
        let id = TaskId::mint(time, draw).expect("an id time inside the id range");
        let mut task = Task::new(id, Serves::Goal, self.scope, self.compartment(), time);
        task.parent_task = parent;
        task.state = state;
        task
    }

    fn wait(&mut self, task: TaskId, deadline: Timestamp, state: WaitState) -> Wait {
        let (time, draw) = self.next();
        let id = CorrelationId::mint(time, draw).expect("an id time inside the id range");
        let (scope, compartment) = (self.scope, self.compartment());
        let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(
            id,
            task,
            trigger,
            deadline,
            cancel,
            scope,
            compartment,
            at(AT),
        );
        wait.state = state;
        wait
    }

    fn event(&mut self, source: &SourceId, task: Option<TaskId>, subjects: usize) -> Event {
        let (time, draw) = self.next();
        let id = EventId::mint(time, draw).expect("an id time inside the id range");
        let key = DeliveryKey::new(&format!("delivery-{draw}")).expect("a valid key");
        let delivery = DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&draw.to_le_bytes());
        let (scope, compartment) = (self.scope, self.compartment());
        let mut event = Event::new(id, delivery, kind, hash, scope, compartment, time);
        event.task = task;
        let first = self.subject_id();
        event.subjects = vec![first; subjects];
        event
    }

    fn operation(&mut self, task: TaskId) -> Operation {
        let (_, draw) = self.next();
        let effect = EffectKind::new(&format!("effect-{draw}")).expect("a valid label");
        let destination = DestinationId::new("tracker").expect("a valid label");
        let compartment = self.compartment();
        let id = OperationId::derive(compartment, task, Serves::Goal, &effect, &destination);
        let hash = ContentHash::of(&draw.to_le_bytes());
        Operation::new(id, task, hash, destination, self.scope, compartment, at(AT))
    }

    fn link(&mut self, to: SubjectId, origin: Origin) -> Link {
        let (time, draw) = self.next();
        let id = LinkId::mint(time, draw).expect("an id time inside the id range");
        let from = self.subject_id();
        let kind = LinkKind::new("judges").expect("a valid label");
        let (scope, compartment) = (self.scope, self.compartment());
        Link::new(id, from, to, kind, origin, scope, compartment, at(AT))
    }

    fn claim(&mut self, subject: SubjectId, state: ClaimState) -> Claim {
        let (time, draw) = self.next();
        let id = ClaimId::mint(time, draw).expect("an id time inside the id range");
        let run = RunId::mint(time, draw).expect("an id time inside the id range");
        let statement = Statement::new("holds").expect("a valid statement");
        let (scope, compartment) = (self.scope, self.compartment());
        let mut claim = Claim::new(
            id,
            subject,
            statement,
            run,
            false,
            scope,
            compartment,
            at(AT),
        );
        claim.state = state;
        claim
    }
}

fn put_all(store: &SqliteStore, records: Vec<Record>) {
    for batch in records.chunks(16) {
        let commit = batch.iter().fold(Transaction::new(), |commit, record| {
            commit.put(record.clone(), Expect::Absent)
        });
        store.commit(commit).expect("commit a batch of new records");
    }
}

fn put_again(store: &SqliteStore, record: Record) {
    let held = store.get(&record.key()).expect("read the stored record");
    let version = held.expect("a stored record").version();
    let commit = Transaction::new().put(record, Expect::Version(version));
    store
        .commit(commit)
        .expect("commit the record's next version");
}

fn sources() -> [SourceId; 2] {
    ["source-a", "source-b"].map(|name| SourceId::new(name).expect("a source"))
}

fn fill_each_column(store: &SqliteStore) {
    let mut mint = Mint::new();
    let [first, second] = sources();
    let mut records = Vec::new();
    let mut tasks = Vec::new();
    for state in [
        TaskState::Pending,
        TaskState::Running,
        TaskState::Waiting,
        TaskState::Done,
        TaskState::Cancelled,
    ] {
        let mut task = mint.task(tasks.first().copied(), state);
        task.lease_expires_at = (state == TaskState::Running).then(|| at(AT + 30_000));
        tasks.push(task.id);
        records.push(Record::Task(task));
    }
    let mut waits = Vec::new();
    for (task, deadline, state) in [
        (tasks[0], AT + 5, WaitState::Open),
        (tasks[0], AT + 5, WaitState::Open),
        (tasks[1], AT + 9, WaitState::Open),
        (tasks[1], AT + 7, WaitState::Completed),
        (tasks[2], AT + 8, WaitState::TimedOut),
    ] {
        let wait = mint.wait(task, at(deadline), state);
        waits.push(wait.clone());
        records.push(Record::Wait(wait));
    }
    let mut events = Vec::new();
    for (index, subjects) in [0, 62, 4_080, 65_280, 0, 62, 4_080, 0, 62, 0]
        .into_iter()
        .enumerate()
    {
        let source = if index % 3 == 0 { &second } else { &first };
        let task = (index % 2 == 1).then(|| tasks[index % tasks.len()]);
        let mut event = mint.event(source, task, subjects);
        event.correlation_id = (index % 4 >= 2).then(|| waits[index % 2].correlation_id);
        if index >= 8 {
            event.status = EventStatus::Handled;
        }
        events.push(event.clone());
        records.push(Record::Event(event));
    }
    for task in [tasks[0], tasks[0], tasks[0], tasks[1]] {
        records.push(Record::Operation(mint.operation(task)));
    }
    let subjects = [mint.subject_id(), mint.subject_id()];
    for (to, origin) in [
        (subjects[0], Origin::Owner),
        (subjects[0], Origin::Owner),
        (subjects[1], Origin::Agent),
    ] {
        records.push(Record::Link(mint.link(to, origin)));
    }
    for (subject, state) in [
        (subjects[0], ClaimState::Verified),
        (subjects[0], ClaimState::Disputed),
        (subjects[1], ClaimState::Claimed),
    ] {
        records.push(Record::Claim(mint.claim(subject, state)));
    }
    records.extend((0..3).map(|draw| subject(1_000 + draw)));
    put_all(store, records);

    let mut handled = events[1].clone();
    handled.status = EventStatus::Handled;
    put_again(store, Record::Event(handled));
    let mut bound = events[2].clone();
    bound.task = Some(tasks[1]);
    put_again(store, Record::Event(bound));
    let mut settled = waits[2].clone();
    settled.state = WaitState::Completed;
    put_again(store, Record::Wait(settled));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Picture {
    records: u64,
    bytes: u64,
    listed: u64,
    hash: u64,
}

fn pages_with(store: &dyn RecordStore, entry: &IndexEntry, limit: PageLimit) -> Vec<Key> {
    let mut keys = Vec::new();
    loop {
        let page = store.records_with(entry, keys.last(), limit);
        let page = page.expect("read a page of an entry");
        let last = page.len() < limit.get();
        keys.extend(page.iter().map(|row| row.record().key()));
        if last {
            return keys;
        }
    }
}

fn pages_due(store: &dyn RecordStore, index: DueIndex, limit: PageLimit) -> Vec<Key> {
    let through = at(u64::MAX);
    let mut keys = Vec::new();
    let mut after = None;
    loop {
        let page = store.records_due(index, through, after.as_ref(), limit);
        let page = page.expect("read a page of a due index");
        let last = page.len() < limit.get();
        for row in &page {
            let time = index.time_of(row.record()).expect("a time under the index");
            after = Some((time, row.record().key()));
            keys.push(row.record().key());
        }
        if last {
            return keys;
        }
    }
}

fn picture(store: &dyn RecordStore) -> Picture {
    let limit = PageLimit::new(7).expect("a limit in range");
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut picture = Picture {
        records: 0,
        bytes: 0,
        listed: 0,
        hash: 0xcbf2_9ce4_8422_2325,
    };
    for kind in RecordKind::ALL {
        for row in store.scan(kind).expect("scan a kind") {
            let body = encode(row.record()).expect("encode a stored record");
            picture.records += 1;
            picture.bytes += body.len() as u64;
            fnv(&mut picture.hash, &row.record().key().to_bytes());
            fnv(&mut picture.hash, &row.version().to_le_bytes());
            fnv(&mut picture.hash, &body);
            for entry in index_entries(row.record()) {
                if seen.insert(entry.clone()) {
                    entries.push(entry);
                }
            }
        }
    }
    for entry in &entries {
        let keys = pages_with(store, entry, limit);
        picture.listed += keys.len() as u64;
        fnv(&mut picture.hash, format!("{entry:?}").as_bytes());
        for key in keys {
            fnv(&mut picture.hash, &key.to_bytes());
        }
        match entry {
            IndexEntry::PendingSource(source) => {
                let summary = store.pending_event_summary(source);
                let summary = summary.expect("read a source's summary");
                fnv(&mut picture.hash, format!("{summary:?}").as_bytes());
            }
            IndexEntry::Delivery(delivery) => {
                let found = store.event_by_delivery(delivery);
                let found = found.expect("read an event by its delivery");
                let key = found.expect("an event of the delivery").record().key();
                fnv(&mut picture.hash, &key.to_bytes());
            }
            _ => {}
        }
    }
    for index in [DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline] {
        let keys = pages_due(store, index, limit);
        picture.listed += keys.len() as u64;
        for key in keys {
            fnv(&mut picture.hash, &key.to_bytes());
        }
    }
    picture
}

const COLUMNS: &str = "SELECT kind, key, version, body, delivery, pending_source, pending_since, \
    pending_correlation, open_wait_task, operation_task, owner_link_to, result_of, child_of, \
    pending_event_task, wait_task, claimable_from, open_wait_deadline FROM record ORDER BY kind, key";

fn columns(connection: &Connection) -> (u64, u64) {
    let mut statement = connection
        .prepare(COLUMNS)
        .expect("prepare the column read");
    let width = statement.column_count();
    let mut rows = statement.query([]).expect("read the columns");
    let (mut count, mut hash) = (0, 0xcbf2_9ce4_8422_2325);
    while let Some(row) = rows.next().expect("read a row") {
        count += 1;
        for index in 0..width {
            match row.get_ref(index).expect("read a cell") {
                ValueRef::Null => fnv(&mut hash, &[0]),
                ValueRef::Integer(number) => {
                    fnv(&mut hash, &[1]);
                    fnv(&mut hash, &number.to_le_bytes());
                }
                ValueRef::Real(number) => {
                    fnv(&mut hash, &[2]);
                    fnv(&mut hash, &number.to_le_bytes());
                }
                ValueRef::Text(bytes) => {
                    fnv(&mut hash, &[3]);
                    fnv(&mut hash, bytes);
                }
                ValueRef::Blob(bytes) => {
                    fnv(&mut hash, &[4]);
                    fnv(&mut hash, bytes);
                }
            }
        }
    }
    (count, hash)
}

fn layout_of(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT layout FROM meta", [], |row| row.get(0))
        .expect("read the layout")
}

fn moves_whole(name: &str, later: &[&'static str]) {
    let dir = fresh(name);
    let store = SqliteStore::create(&dir, clock()).expect("create");
    fill_each_column(&store);
    let before = picture(&store);
    drop(store);
    let cells = columns(&connect(&dir));
    assert_eq!((before.records, cells.0), (33, 33), "the stored records");
    assert_eq!(before.listed, 52, "the keys the listings return");

    let steps = after_steps(later);
    let store = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("open again");
    assert_eq!(picture(&store), before, "every record and every listing");
    let mut mint = Mint::new();
    mint.count = 1_000_000;
    let [first, _] = sources();
    let arrival = mint.event(&first, None, 4_080);
    put_all(&store, vec![Record::Event(arrival.clone())]);
    let entry = IndexEntry::PendingSource(first);
    let listed = pages_with(&store, &entry, PageLimit::MAX);
    assert_eq!(
        listed.last(),
        Some(&Key::Event(arrival.id)),
        "a later arrival"
    );
    drop(store);
    let connection = connect(&dir);
    let layout = i64::try_from(steps.len()).expect("a step count");
    assert_eq!(layout_of(&connection), layout, "the layout");
    let removed = connection
        .execute(
            "DELETE FROM record WHERE kind = ?1 AND key = ?2",
            (RecordKind::Event.code(), Key::Event(arrival.id).to_bytes()),
        )
        .expect("remove the later arrival");
    assert_eq!(removed, 1, "the later arrival's row");
    assert_eq!(columns(&connection), cells, "every column of every row");
    drop(connection);
    remove(&dir);
}

#[test]
fn a_standing_store_reads_alike_at_its_next_open() {
    moves_whole("standing-none", &[]);
}

#[test]
fn a_step_that_puts_the_pending_source_index_in_key_order_keeps_a_standing_store_whole() {
    moves_whole("standing-key-order", &[KEY_ORDER_STEP]);
}

#[test]
fn a_step_that_writes_the_record_table_anew_as_a_rowid_table_keeps_a_standing_store_whole() {
    moves_whole("standing-rowid", &[ROWID_STEP]);
}

fn fill_sized(store: &SqliteStore, events: usize, subjects: usize, smalls: usize) {
    let mut mint = Mint::new();
    let [first, _] = sources();
    let pending_from = events.saturating_sub(64);
    for index in 0..events {
        let pending = index >= pending_from;
        let state = if pending {
            TaskState::Pending
        } else {
            TaskState::Done
        };
        let task = mint.task(None, state);
        let mut event = mint.event(&first, Some(task.id), subjects);
        if !pending {
            event.status = EventStatus::Handled;
        }
        put_all(store, vec![Record::Task(task), Record::Event(event)]);
    }
    let mut owner = mint.task(None, TaskState::Waiting).id;
    let mut batch = Vec::new();
    for index in 0..smalls {
        let record = match index % 4 {
            _ if index % 256 == 0 => {
                let task = mint.task(None, TaskState::Waiting);
                owner = task.id;
                Record::Task(task)
            }
            0 => Record::Task(mint.task(Some(owner), TaskState::Done)),
            1 => {
                let state = if index % 32 == 1 {
                    WaitState::Open
                } else {
                    WaitState::Completed
                };
                Record::Wait(mint.wait(owner, at(AT + index as u64), state))
            }
            2 => Record::Operation(mint.operation(owner)),
            _ => subject(2_000_000 + index as u128),
        };
        batch.push(record);
    }
    put_all(store, batch);
}

fn lengths(dir: &Path) -> (u64, u64) {
    let len = |name: &str| fs::metadata(dir.join(name)).map_or(0, |found| found.len());
    (len(FILE_NAME), len(&format!("{FILE_NAME}-wal")))
}

fn copy_store(from: &Path, to: &Path) {
    for name in [FILE_NAME.to_owned(), format!("{FILE_NAME}-wal")] {
        if from.join(&name).exists() {
            fs::copy(from.join(&name), to.join(&name)).expect("copy a store file");
        }
    }
}

fn read_bytes() -> u64 {
    let io = fs::read_to_string("/proc/thread-self/io").expect("read the thread's counters");
    let line = io.lines().find_map(|line| line.strip_prefix("rchar: "));
    line.and_then(|count| count.trim().parse().ok())
        .expect("a count of bytes read")
}

fn raw(dir: &Path) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open the store file")
}

fn second_writer(dir: &Path, done: &AtomicBool) -> Option<(u128, bool)> {
    std::thread::sleep(Duration::from_millis(100));
    if done.load(Ordering::SeqCst) {
        return None;
    }
    let connection = raw(dir);
    connection.busy_timeout(Duration::from_secs(5)).ok()?;
    let asked = Instant::now();
    let answer = connection.execute_batch("BEGIN IMMEDIATE; ROLLBACK");
    Some((asked.elapsed().as_millis(), answer.is_ok()))
}

#[test]
#[ignore = "prints one row for the store size in TOD_STANDING; run by name"]
fn a_table_of_what_the_next_open_costs_on_a_standing_store() {
    let sizes = std::env::var("TOD_STANDING").unwrap_or_else(|_| "64 62 1000".to_owned());
    let sizes: Vec<usize> = sizes
        .split_whitespace()
        .map(|count| count.parse().expect("a count"))
        .collect();
    let [events, subjects, smalls] = sizes[..] else {
        panic!("TOD_STANDING holds three counts");
    };
    let step = std::env::var("TOD_STANDING_STEP").unwrap_or_else(|_| "none".to_owned());
    let later: &[&'static str] = match step.as_str() {
        "none" => &[],
        "key-order" => &[KEY_ORDER_STEP],
        "rowid" => &[ROWID_STEP],
        other => panic!("TOD_STANDING_STEP names no step: {other}"),
    };
    let at = std::env::var_os("TOD_STANDING_AT").map(std::path::PathBuf::from);
    let dir = at.clone().unwrap_or_else(|| fresh("standing-rows"));
    let before = if at.is_some() {
        None
    } else if let Some(from) = std::env::var_os("TOD_STANDING_FROM") {
        let made = fs::DirBuilder::new().mode(0o700).create(&dir);
        made.expect("make the store directory");
        copy_store(Path::new(&from), &dir);
        if std::env::var_os("TOD_STANDING_WARM").is_some() {
            let read = fs::read(dir.join(FILE_NAME)).expect("read the copied store file");
            assert!(!read.is_empty(), "the copied store file holds bytes");
        }
        None
    } else {
        let store = SqliteStore::create(&dir, clock()).expect("create");
        let filling = Instant::now();
        fill_sized(&store, events, subjects, smalls);
        let fill_ms = filling.elapsed().as_millis();
        let before = picture(&store);
        drop(store);
        println!("\nfilled ms={fill_ms} {before:?}");
        Some(before)
    };
    if let Some(keep) = std::env::var_os("TOD_STANDING_KEEP") {
        copy_store(&dir, Path::new(&keep));
    }
    let (file_before, log_before) = lengths(&dir);

    let done = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(0));
    let grew_until = Arc::new(AtomicU64::new(0));
    let started = Instant::now();
    let watcher = {
        let (dir, done) = (dir.clone(), Arc::clone(&done));
        let (peak, grew_until) = (Arc::clone(&peak), Arc::clone(&grew_until));
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                let (_, log) = lengths(&dir);
                if log > peak.load(Ordering::SeqCst) {
                    peak.store(log, Ordering::SeqCst);
                    let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    grew_until.store(millis, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let probe = std::env::var_os("TOD_STANDING_PROBE").map(|_| {
        let (dir, done) = (dir.clone(), Arc::clone(&done));
        std::thread::spawn(move || second_writer(&dir, &done))
    });
    let store = if later.is_empty() {
        SqliteStore::open(&dir, clock())
    } else if at.is_some() || std::env::var_os("TOD_STANDING_FROM").is_some() {
        SqliteStore::with_steps(raw(&dir), clock(), &after_steps(later))
    } else {
        SqliteStore::with_steps(connect(&dir), clock(), &after_steps(later))
    };
    let open_ms = started.elapsed().as_millis();
    done.store(true, Ordering::SeqCst);
    watcher.join().expect("the log's watcher");
    let probe = probe.and_then(|probe| probe.join().expect("the second writer"));
    let store = store.expect("open the standing store");
    let emptying = Instant::now();
    if !later.is_empty() {
        let inner = store.inner.lock().expect("lock");
        let busy: i64 = live(&inner)
            .query_row(crate::store::TRUNCATE, [], |row| row.get(0))
            .expect("empty the log");
        assert_eq!(busy, 0, "the checkpoint ran whole");
    }
    let empty_ms = emptying.elapsed().as_millis();
    let (file_after, log_after) = lengths(&dir);
    let reading = Instant::now();
    let after = picture(&store);
    let picture_ms = reading.elapsed().as_millis();
    let committing = Instant::now();
    if at.is_none() {
        put_all(&store, vec![subject(9_000_000)]);
    }
    let commit_ms = committing.elapsed().as_millis();
    let (file_end, log_end) = lengths(&dir);
    drop(store);
    let again = if later.is_empty() {
        SqliteStore::open(&dir, clock())
    } else {
        SqliteStore::with_steps(raw(&dir), clock(), &after_steps(later))
    };
    let again = again.expect("open the store on a second handle");
    let minted = Timestamp::from_millis(AT + 2);
    let first_task = TaskId::mint(minted, 2).expect("an id time inside the id range");
    let (sample, start) = (read_bytes(), read_bytes());
    let found = again
        .get(&Key::Task(first_task))
        .expect("read one small row");
    let get_bytes = (read_bytes() - start).saturating_sub(start - sample);
    let get_found = found.is_some();
    drop(again);
    println!(
        "row step={step} events={events} subjects={subjects} smalls={smalls} records={} bytes={} \
         file_before={file_before} log_before={log_before} open_ms={open_ms} empty_ms={empty_ms} log_peak={} \
         log_grew_until_ms={} file_after={file_after} log_after={log_after} picture_ms={picture_ms} \
         commit_ms={commit_ms} file_end={file_end} log_end={log_end} get_bytes={get_bytes} \
         get_found={get_found} \
         hash={:016x} second_writer={probe:?}",
        after.records,
        after.bytes,
        peak.load(Ordering::SeqCst),
        grew_until.load(Ordering::SeqCst),
        after.hash,
    );
    if let Some(before) = before {
        assert_eq!(after, before, "every record and every listing");
    }
    if at.is_none() {
        remove(&dir);
    }
}

const FRAME: u64 = 24 + 4_096;
const RUN: usize = 32;

/// The log starts empty at `open`, and a handle copies no frame out of a log below 1,000 frames, so the log's
/// length holds every frame the handle's commits wrote.
fn frames(dir: &Path) -> u64 {
    let (_, log) = lengths(dir);
    log.saturating_sub(32) / FRAME
}

/// Each row is a run of `RUN` commits of one kind on a handle of its own: the name, the frames the run added
/// to the log and the file's length when that handle opened. Each commit follows a call of `now`.
fn put_rows(smalls: usize) -> Vec<(&'static str, u64, u64)> {
    let dir = fresh(&format!("standing-puts-{smalls}"));
    let reading = Arc::new(AtomicU64::new(AT));
    let ticking = || -> crate::HostClock {
        let reading = Arc::clone(&reading);
        Arc::new(move || at(reading.fetch_add(1, Ordering::Relaxed)))
    };
    let store = SqliteStore::create(&dir, ticking()).expect("create");
    fill_sized(&store, 0, 0, smalls);
    drop(store);
    let mut mint = Mint::new();
    mint.count = 50_000_000;
    let [source, _] = sources();
    let new = |record: Record| Transaction::new().put(record, Expect::Absent);
    let next = |record: Record, held: u64| Transaction::new().put(record, Expect::Version(held));
    let tasks: Vec<Task> = (0..RUN)
        .map(|_| mint.task(None, TaskState::Pending))
        .collect();
    let arrivals: Vec<Event> = (0..RUN).map(|_| mint.event(&source, None, 0)).collect();
    let bound = arrivals.iter().zip(&tasks).map(|(arrival, task)| {
        let mut bound = arrival.clone();
        bound.task = Some(task.id);
        bound
    });
    let bound: Vec<Event> = bound.collect();
    let subjects = (0..RUN).map(|index| new(subject(60_000_000 + index as u128)));
    let done = tasks.iter().map(|task| {
        let mut done = task.clone();
        done.state = TaskState::Done;
        next(Record::Task(done), 1)
    });
    let handled = bound.iter().map(|bound| {
        let mut handled = bound.clone();
        handled.status = EventStatus::Handled;
        next(Record::Event(handled), 2)
    });
    let large: Vec<Transaction> = (0..RUN)
        .map(|_| new(Record::Event(mint.event(&source, None, 4_080))))
        .collect();
    let pages = (0..RUN).map(|_| {
        (0..30).fold(Transaction::new(), |commit, _| {
            commit.put(Record::Event(mint.event(&source, None, 0)), Expect::Absent)
        })
    });
    let pages: Vec<Transaction> = pages.collect();
    let runs: Vec<(&'static str, Vec<Transaction>)> = vec![
        ("a new subject", subjects.collect()),
        (
            "a new pending task",
            tasks.iter().cloned().map(Record::Task).map(new).collect(),
        ),
        ("the task done", done.collect()),
        (
            "an arrival",
            arrivals.into_iter().map(Record::Event).map(new).collect(),
        ),
        (
            "the arrival bound",
            bound
                .iter()
                .cloned()
                .map(|bound| next(Record::Event(bound), 1))
                .collect(),
        ),
        ("the arrival handled", handled.collect()),
        ("an arrival of 4,080 subjects", large),
        ("thirty arrivals", pages),
    ];
    let mut rows = Vec::new();
    for (name, commits) in runs {
        let store = SqliteStore::open(&dir, ticking()).expect("open the filled store");
        let (file, log) = lengths(&dir);
        assert_eq!(log, 0, "the log is empty behind an open");
        for commit in commits {
            store.now().expect("read the store's time");
            store.commit(commit).expect("commit one transaction");
        }
        rows.push((name, frames(&dir), file));
        drop(store);
    }
    remove(&dir);
    rows
}

#[test]
fn a_run_of_puts_writes_at_most_a_tenth_more_pages_into_the_log_behind_ten_times_the_rows() {
    let counts = |smalls| -> Vec<u64> { put_rows(smalls).iter().map(|row| row.1).collect() };
    let (few, many) = (counts(1_000), counts(10_000));
    assert_eq!(
        few,
        [81, 122, 96, 191, 168, 160, 736, 530],
        "behind 1,000 rows"
    );
    assert_eq!(
        many,
        [85, 122, 96, 191, 171, 160, 745, 540],
        "behind 10,000 rows"
    );
    let within = few
        .iter()
        .zip(&many)
        .all(|(few, many)| many * 10 <= few * 11);
    assert!(
        within,
        "each run writes at most a tenth more pages behind ten times the rows"
    );
}

const ARRIVALS: usize = 30;
const SHORT_RUN: usize = 12;

fn arrival_frames(stored: usize, random: bool) -> u64 {
    let dir = fresh(&format!("standing-arrivals-{stored}-{random}"));
    let reading = Arc::new(AtomicU64::new(AT));
    let ticking = || -> crate::HostClock {
        let reading = Arc::clone(&reading);
        Arc::new(move || at(reading.fetch_add(1, Ordering::Relaxed)))
    };
    let mut mint = Mint::new();
    let [source, _] = sources();
    let mut chunk = || {
        (0..ARRIVALS).fold(Transaction::new(), |commit, _| {
            let mut event = mint.event(&source, None, 0);
            let count = mint.count;
            let mut hash = 0xcbf2_9ce4_8422_2325;
            fnv(&mut hash, &count.to_le_bytes());
            let first = if random { hash } else { count };
            let key = DeliveryKey::new(&format!("{first:016x}{count:016x}")).expect("a valid key");
            event.delivery_id = DeliveryId::new(source.clone(), key);
            commit.put(Record::Event(event), Expect::Absent)
        })
    };
    let store = SqliteStore::create(&dir, ticking()).expect("create");
    for _ in 0..stored / ARRIVALS {
        store.commit(chunk()).expect("commit thirty stored events");
    }
    drop(store);
    let store = SqliteStore::open(&dir, ticking()).expect("open the filled store");
    assert_eq!(lengths(&dir).1, 0, "the log is empty behind an open");
    for _ in 0..SHORT_RUN {
        store.now().expect("read the store's time");
        store.commit(chunk()).expect("commit thirty arrivals");
    }
    let frames = frames(&dir);
    assert!(frames < 1_000, "the handle copied no frame out of the log");
    drop(store);
    remove(&dir);
    frames
}

#[test]
fn a_run_of_thirty_arrivals_writes_more_pages_behind_ten_times_the_events_under_random_delivery_keys()
 {
    let frames = |random| [990, 9_990].map(|stored| arrival_frames(stored, random));
    let (rising, random) = (frames(false), frames(true));
    assert_eq!(rising, [219, 201], "delivery keys that rise");
    assert_eq!(random, [407, 646], "random delivery keys");
    assert!(
        rising[1] * 10 <= rising[0] * 11,
        "under keys that rise a run writes at most a tenth more pages behind ten times the events"
    );
    assert!(
        random[1] * 2 > random[0] * 3,
        "under random keys a run writes more than half as many pages again"
    );
}

#[test]
#[ignore = "prints one row for each run of commits behind the count of rows in TOD_PUTS; run by name"]
fn a_table_of_the_pages_one_put_writes() {
    let smalls = std::env::var("TOD_PUTS").unwrap_or_else(|_| "1000".to_owned());
    let smalls: usize = smalls.trim().parse().expect("a count of rows");
    println!();
    for (name, frames, file) in put_rows(smalls) {
        let bytes = frames * FRAME;
        println!(
            "put rows={smalls} file={file} commits={RUN} frames={frames} log_bytes={bytes} commit={name}"
        );
    }
}

const NARROW_STEP: &str = "\
ALTER TABLE record ADD COLUMN pending_compartment BLOB;
DROP INDEX record_pending_source;
CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL;
";

const NARROW_ROWID_STEP: &str = "\
CREATE TABLE record_moved (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1),
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  operation_task BLOB, owner_link_to BLOB, result_of BLOB, child_of BLOB, pending_event_task BLOB,
  wait_task BLOB, claimable_from BLOB, open_wait_deadline BLOB, pending_compartment BLOB, body BLOB NOT NULL,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT;
INSERT INTO record_moved (kind, key, version, delivery, pending_source, pending_since, pending_correlation,
  open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task,
  claimable_from, open_wait_deadline, body)
SELECT kind, key, version, delivery, pending_source, pending_since, pending_correlation, open_wait_task,
  operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task, claimable_from,
  open_wait_deadline, body FROM record ORDER BY kind, key;
DROP TABLE record;
ALTER TABLE record_moved RENAME TO record;
CREATE INDEX record_delivery ON record (delivery, kind, key) WHERE delivery IS NOT NULL;
CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL;
CREATE INDEX record_pending_correlation ON record (pending_correlation, kind, key)
  WHERE pending_correlation IS NOT NULL;
CREATE INDEX record_open_wait_task ON record (open_wait_task, kind, key) WHERE open_wait_task IS NOT NULL;
CREATE INDEX record_operation_task ON record (operation_task, kind, key) WHERE operation_task IS NOT NULL;
CREATE INDEX record_owner_link_to ON record (owner_link_to, kind, key) WHERE owner_link_to IS NOT NULL;
CREATE INDEX record_result_of ON record (result_of, kind, key) WHERE result_of IS NOT NULL;
CREATE INDEX record_child_of ON record (child_of, kind, key) WHERE child_of IS NOT NULL;
CREATE INDEX record_pending_event_task ON record (pending_event_task, kind, key)
  WHERE pending_event_task IS NOT NULL;
CREATE INDEX record_wait_task ON record (wait_task, kind, key) WHERE wait_task IS NOT NULL;
CREATE INDEX record_claimable_from ON record (claimable_from, key, kind) WHERE claimable_from IS NOT NULL;
CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key, kind)
  WHERE open_wait_deadline IS NOT NULL;
";

const LISTING: &str = "SELECT key, pending_event_task, pending_correlation, pending_compartment \
    FROM main.record INDEXED BY record_pending_source WHERE pending_source = ?1 AND kind = ?2 \
    ORDER BY key LIMIT ?3";

const LISTED: usize = 64;

/// Fills a store with `LISTED` pending events of one source, each bound to a task and with `subjects`
/// subjects, moves it by `later`, and runs one page of `LISTING` on a connection of its own. Returns the rows
/// that hold a task and the bytes the calling thread read from files inside the statement.
fn listing_reads(name: &str, later: &[&'static str], subjects: usize) -> (usize, u64) {
    let dir = fresh(name);
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let mut mint = Mint::new();
    let [source, _] = sources();
    for _ in 0..LISTED {
        let task = mint.task(None, TaskState::Pending);
        let event = mint.event(&source, Some(task.id), subjects);
        put_all(&store, vec![Record::Task(task), Record::Event(event)]);
    }
    drop(store);
    let steps = after_steps(later);
    let store = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("open again");
    drop(store);
    let connection = connect(&dir);
    let limit = i64::try_from(LISTED).expect("a page's length");
    let bound = (
        source.as_str().as_bytes().to_vec(),
        RecordKind::Event.code(),
        limit,
    );
    let (sample, start) = (read_bytes(), read_bytes());
    let mut statement = connection.prepare(LISTING).expect("prepare the listing");
    let mut rows = statement.query(bound).expect("run the listing");
    let mut bound_rows = 0;
    while let Some(row) = rows.next().expect("read a row of the listing") {
        let task = row.get_ref(1).expect("the task's cell");
        bound_rows += usize::from(matches!(task, ValueRef::Blob(_)));
    }
    drop(rows);
    drop(statement);
    let read = (read_bytes() - start).saturating_sub(start - sample);
    drop(connection);
    remove(&dir);
    (bound_rows, read)
}

#[test]
fn a_page_of_the_listing_through_the_row_reads_no_body_under_a_rowid_table() {
    let body = 65_280 * 16;
    let (rows, small) = listing_reads("standing-listing-rowid-0", &[NARROW_ROWID_STEP], 0);
    assert_eq!(rows, LISTED, "a page of bound events with no subject");
    let (rows, large) = listing_reads("standing-listing-rowid-65280", &[NARROW_ROWID_STEP], 65_280);
    assert_eq!(rows, LISTED, "a page of bound events of 65,280 subjects");
    println!("listing: the rowid table: {small} bytes with no subject, {large} with 65,280");
    let page_an_event = u64::try_from(LISTED).expect("a page's length") * 4_096;
    assert!(
        large <= small + page_an_event,
        "at most one page an event more than over events with no subject"
    );
    assert!(large < body, "the page reads less than one event's body");
    let (rows, whole) = listing_reads("standing-listing-key-65280", &[NARROW_STEP], 65_280);
    assert_eq!(rows, LISTED, "a page of bound events of 65,280 subjects");
    println!("listing: the key's table: {whole} bytes with 65,280 subjects");
    assert!(whole >= 64 * body, "the page reads each event whole");
}
