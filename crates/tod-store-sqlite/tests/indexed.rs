//! Tests of the SQLite store's `records_with` and `records_due`: a comparison with the in-memory store over
//! seeded fixtures, the index columns each put writes, each read's engine work after N and 10 N commits of
//! history under other tasks and findings, and a page's engine work with N and 10 N records under its own entry.
//! The comparison with the in-memory store also covers `pending_of`.

mod scratch;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use rusqlite::types::Value;
use tod_core::ports::record_store::{
    DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, Record, RecordKind, RecordStore,
    Transaction, Versioned, index_entries,
};
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, Key, Link,
    LinkId, LinkKind, NoteId, Operation, OperationId, OperationState, Origin, RunId, ScopeId,
    Serves, SourceCursor, SourceId, Statement, SubjectId, Task, TaskId, TaskState, Timestamp,
    Trigger, Wait, WaitState,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;

fn fixed(millis: u64) -> HostClock {
    Arc::new(move || Timestamp::from_millis(millis))
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

/// SplitMix64.
struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, high: usize) -> usize {
        usize::try_from(self.next() % high as u64).expect("a draw below a usize")
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }
}

/// Mints ids one millisecond apart from `AT` under one scope.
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

    fn task_id(&mut self) -> TaskId {
        let (time, draw) = self.next();
        TaskId::mint(time, draw).expect("an id time inside the id range")
    }

    fn subject_id(&mut self) -> SubjectId {
        let (time, draw) = self.next();
        SubjectId::mint(time, draw).expect("an id time inside the id range")
    }

    fn correlation_id(&mut self) -> CorrelationId {
        let (time, draw) = self.next();
        CorrelationId::mint(time, draw).expect("an id time inside the id range")
    }

    fn task(&mut self, parent: Option<TaskId>, state: TaskState, created: Timestamp) -> Task {
        let id = self.task_id();
        let mut task = Task::new(id, Serves::Goal, self.scope, self.compartment(), created);
        task.parent_task = parent;
        task.state = state;
        task
    }

    fn wait(&mut self, task: TaskId, deadline: Timestamp, state: WaitState) -> Wait {
        let id = self.correlation_id();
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

    fn event(&mut self, source: &SourceId, task: Option<TaskId>, status: EventStatus) -> Event {
        let (time, draw) = self.next();
        let id = EventId::mint(time, draw).expect("an id time inside the id range");
        let key = DeliveryKey::new(&format!("delivery-{draw}")).expect("a valid key");
        let delivery = DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&draw.to_le_bytes());
        let (scope, compartment) = (self.scope, self.compartment());
        let mut event = Event::new(id, delivery, kind, hash, scope, compartment, at(AT));
        event.status = status;
        event.task = task;
        event
    }

    fn operation(&mut self, task: TaskId, state: OperationState) -> Operation {
        let (_, draw) = self.next();
        let effect = EffectKind::new(&format!("effect-{draw}")).expect("a valid label");
        let destination = DestinationId::new("tracker").expect("a valid label");
        let compartment = self.compartment();
        let id = OperationId::derive(compartment, task, Serves::Goal, &effect, &destination);
        let hash = ContentHash::of(&draw.to_le_bytes());
        let mut operation =
            Operation::new(id, task, hash, destination, self.scope, compartment, at(AT));
        operation.state = state;
        operation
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

    /// One key of each of several kinds, as cursors that name no stored record.
    fn cursors(&mut self) -> Vec<Key> {
        let (time, draw) = self.next();
        let minted = |kind: RecordKind| -> Key {
            match kind {
                RecordKind::Scope => Key::Scope(ScopeId::mint(time, draw).expect("an id")),
                RecordKind::Event => Key::Event(EventId::mint(time, draw).expect("an id")),
                RecordKind::Task => Key::Task(TaskId::mint(time, draw).expect("an id")),
                RecordKind::Wait => Key::Wait(CorrelationId::mint(time, draw).expect("an id")),
                RecordKind::Link => Key::Link(LinkId::mint(time, draw).expect("an id")),
                RecordKind::Claim => Key::Claim(ClaimId::mint(time, draw).expect("an id")),
                _ => Key::Note(NoteId::mint(time, draw).expect("an id")),
            }
        };
        [
            RecordKind::Scope,
            RecordKind::Event,
            RecordKind::Task,
            RecordKind::Wait,
            RecordKind::Link,
            RecordKind::Claim,
            RecordKind::Note,
        ]
        .map(minted)
        .to_vec()
    }
}

/// The times the fixtures draw from: 0, two neighbours, `AT`, and the two largest times.
fn times() -> Vec<Timestamp> {
    [0, 5, 6, AT, u64::MAX - 1, u64::MAX].map(at).to_vec()
}

/// The records of one seeded fixture over small pools of tasks, subjects, sources, correlation ids and times,
/// so that entries repeat across records.
fn fixture(draws: &mut Draws, mint: &mut Mint) -> Vec<Record> {
    let times = times();
    let tasks: Vec<TaskId> = (0..3).map(|_| mint.task_id()).collect();
    let subjects: Vec<SubjectId> = (0..3).map(|_| mint.subject_id()).collect();
    let correlations: Vec<CorrelationId> = (0..2).map(|_| mint.correlation_id()).collect();
    let sources = ["source-a", "source-b"].map(|name| SourceId::new(name).expect("a source"));
    let second = ScopeId::mint(at(AT), 2).expect("an id time inside the id range");
    let mut events = 0;
    (0..48)
        .map(|_| match draws.below(6) {
            0 => {
                let parent = (draws.below(3) > 0).then(|| draws.pick(&tasks));
                let state = draws.pick(&TASK_STATES);
                let created = draws.pick(&times);
                let mut task = mint.task(parent, state, created);
                task.lease_expires_at = (draws.below(2) == 0).then(|| draws.pick(&times));
                Record::Task(task)
            }
            1 => {
                let (task, deadline) = (draws.pick(&tasks), draws.pick(&times));
                Record::Wait(mint.wait(task, deadline, draws.pick(&WAIT_STATES)))
            }
            2 => {
                let (source, status) = (draws.pick(&sources), draws.pick(&EVENT_STATES));
                let task = (draws.below(3) > 0).then(|| draws.pick(&tasks));
                let mut event = mint.event(&source, task, status);
                event.correlation_id = (draws.below(3) > 0).then(|| draws.pick(&correlations));
                if events % 2 == 1 {
                    event.compartment = CompartmentId::of(second);
                }
                events += 1;
                Record::Event(event)
            }
            3 => Record::Operation(mint.operation(draws.pick(&tasks), OperationState::Intended)),
            4 => Record::Link(mint.link(draws.pick(&subjects), draws.pick(&ORIGINS))),
            _ => Record::Claim(mint.claim(draws.pick(&subjects), draws.pick(&CLAIM_STATES))),
        })
        .collect()
}

const TASK_STATES: [TaskState; 5] = [
    TaskState::Pending,
    TaskState::Running,
    TaskState::Waiting,
    TaskState::Done,
    TaskState::Cancelled,
];
const WAIT_STATES: [WaitState; 4] = [
    WaitState::Open,
    WaitState::Completed,
    WaitState::TimedOut,
    WaitState::Cancelled,
];
const EVENT_STATES: [EventStatus; 2] = [EventStatus::Pending, EventStatus::Handled];
const ORIGINS: [Origin; 3] = [Origin::Owner, Origin::Agent, Origin::Extractor];
const CLAIM_STATES: [ClaimState; 3] = [
    ClaimState::Claimed,
    ClaimState::Verified,
    ClaimState::Disputed,
];

/// `record` with its state, its time or its target drawn again, as a later commit stores it.
fn moved(record: &Record, draws: &mut Draws) -> Record {
    let mut record = record.clone();
    match &mut record {
        Record::Task(task) => {
            task.state = draws.pick(&TASK_STATES);
            task.lease_expires_at = (draws.below(2) == 0).then(|| draws.pick(&times()));
        }
        Record::Wait(wait) => {
            wait.state = draws.pick(&WAIT_STATES);
            wait.deadline = draws.pick(&times());
        }
        Record::Event(event) => event.status = draws.pick(&EVENT_STATES),
        Record::Link(link) => link.origin = draws.pick(&ORIGINS),
        Record::Claim(claim) => claim.state = draws.pick(&CLAIM_STATES),
        _ => {}
    }
    record
}

fn limits() -> [PageLimit; 3] {
    [1, 3, PageLimit::MAX.get()].map(|limit| PageLimit::new(limit).expect("a limit in range"))
}

/// Compares every answer of `records_with` and `records_due` on the two stores over the entries `records` hold
/// and `misses`, with every cursor of `cursors` and of the stored keys, at limits 1, 3 and the bound.
/// The stores must also agree on `pending_of` for each source of the events of `records` and for `source-none`.
/// `same_answers` returns `true` if and only if any tested `pending_of` answer contains events from at least two
/// compartments.
fn same_answers(
    sqlite: &dyn RecordStore,
    memory: &dyn RecordStore,
    records: &[Record],
    misses: &[IndexEntry],
    cursors: &[Key],
) -> bool {
    let mut entries: Vec<IndexEntry> = misses.to_vec();
    let mut sources = vec![SourceId::new("source-none").expect("a source")];
    for record in records {
        if let Record::Event(event) = record
            && !sources.contains(event.delivery_id.source())
        {
            sources.push(event.delivery_id.source().clone());
        }
    }
    for entry in records.iter().flat_map(index_entries) {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    let afters = |kind: RecordKind| -> Vec<Key> {
        let stored = records
            .iter()
            .map(Record::key)
            .filter(|key| key.kind() == kind);
        cursors.iter().cloned().chain(stored).collect()
    };
    for entry in &entries {
        let keys = afters(entry.kind());
        for after in std::iter::once(None).chain(keys.iter().map(Some)) {
            for limit in limits() {
                assert_eq!(
                    sqlite.records_with(entry, after, limit),
                    memory.records_with(entry, after, limit),
                    "{entry:?} after {after:?} at limit {}",
                    limit.get()
                );
            }
        }
    }
    let event_afters: Vec<Option<EventId>> = std::iter::once(None)
        .chain(
            afters(RecordKind::Event)
                .into_iter()
                .filter_map(|key| match key {
                    Key::Event(id) => Some(Some(id)),
                    _ => None,
                }),
        )
        .collect();
    let mut mixed = false;
    for source in &sources {
        for after in &event_afters {
            for limit in limits() {
                let answer = memory
                    .pending_of(source, *after, limit)
                    .expect("in-memory pending page");
                assert_eq!(
                    sqlite
                        .pending_of(source, *after, limit)
                        .expect("SQLite pending page"),
                    answer,
                    "pending events of {source:?} after {after:?} at limit {}",
                    limit.get()
                );
                mixed |= answer
                    .windows(2)
                    .any(|pair| pair[0].compartment != pair[1].compartment);
            }
        }
    }
    let mut throughs = times();
    throughs.extend([at(1), at(AT + 1)]);
    for index in [DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline] {
        let keys = afters(index.kind());
        let pairs = throughs
            .iter()
            .flat_map(|time| keys.iter().map(|key| (*time, key.clone())));
        let pairs: Vec<(Timestamp, Key)> = pairs.collect();
        for through in &throughs {
            for after in std::iter::once(None).chain(pairs.iter().map(Some)) {
                for limit in limits() {
                    assert_eq!(
                        sqlite.records_due(index, *through, after, limit),
                        memory.records_due(index, *through, after, limit),
                        "{index:?} through {through:?} after {after:?} at limit {}",
                        limit.get()
                    );
                }
            }
        }
    }
    mixed
}

/// Commits `records` to both stores, the puts that store each key for the first time under `Absent` and the
/// others under the version both stores hold.
fn commit_both(stores: [&dyn RecordStore; 2], records: &[Record]) {
    for store in stores {
        let mut transaction = Transaction::new();
        for record in records {
            let held = store.get(&record.key()).expect("get answers");
            let expect = held.map_or(Expect::Absent, |row| Expect::Version(row.version()));
            transaction = transaction.put(record.clone(), expect);
        }
        store.commit(transaction).expect("the fixture lands");
    }
}

/// Over seeded fixtures, before and after a commit that moves or removes the entries of half the records, the
/// SQLite store answers `records_with`, `records_due` and `pending_of` as the in-memory store does, on a live handle
/// and on a reopened one.
#[test]
fn both_reads_answer_as_the_in_memory_store() {
    for seed in 0..4 {
        let mut case = Scratch::new(
            Path::new(env!("CARGO_TARGET_TMPDIR")),
            &format!("indexed-{seed}"),
        );
        let dir = case.store("store");
        let sqlite = SqliteStore::create(&dir, fixed(AT)).expect("create");
        let memory = InMemoryRecordStore::new();
        let (mut draws, mut mint) = (Draws(seed), Mint::new());
        let mut records = fixture(&mut draws, &mut mint);
        let compartments: BTreeSet<CompartmentId> = records
            .iter()
            .filter_map(|record| match record {
                Record::Event(event) => Some(event.compartment),
                _ => None,
            })
            .collect();
        let rule = "the fixture's events stand in two compartments";
        assert_eq!(compartments.len(), 2, "{rule}");
        let cursors = mint.cursors();
        let misses = [
            IndexEntry::ClaimableFrom(at(7)),
            IndexEntry::OpenWaitDeadline(at(7)),
            IndexEntry::OperationTask(mint.task_id()),
            IndexEntry::ResultOf(mint.subject_id()),
        ];
        commit_both([&sqlite, &memory], &records);
        let mut mixed = same_answers(&sqlite, &memory, &records, &misses, &cursors);
        let changed: Vec<Record> = records
            .iter()
            .step_by(2)
            .map(|record| moved(record, &mut draws))
            .collect();
        commit_both([&sqlite, &memory], &changed);
        for (record, change) in records.iter_mut().step_by(2).zip(changed) {
            *record = change;
        }
        mixed |= same_answers(&sqlite, &memory, &records, &misses, &cursors);
        drop(sqlite);
        let reopened = SqliteStore::open(&dir, fixed(AT)).expect("reopen");
        mixed |= same_answers(&reopened, &memory, &records, &misses, &cursors);
        let rule = "an answer of pending_of holds events of two compartments";
        assert!(mixed, "{rule}");
        drop(reopened);
        case.remove();
    }
}

/// The thirteen index columns, in the record table's order.
const INDEX_COLUMNS: [&str; 13] = [
    "delivery",
    "pending_source",
    "pending_since",
    "pending_correlation",
    "open_wait_task",
    "operation_task",
    "owner_link_to",
    "result_of",
    "child_of",
    "pending_event_task",
    "wait_task",
    "claimable_from",
    "open_wait_deadline",
];

/// The index cells of `key`'s row that hold a value, by column name.
fn index_cells(connection: &Connection, key: &Key) -> Vec<(&'static str, Value)> {
    let sql = format!(
        "SELECT {} FROM record WHERE kind = ?1 AND key = ?2",
        INDEX_COLUMNS.join(", ")
    );
    let cells: Vec<Value> = connection
        .query_row(
            &sql,
            rusqlite::params![key.kind().code(), key.to_bytes()],
            |row| (0..INDEX_COLUMNS.len()).map(|at| row.get(at)).collect(),
        )
        .expect("read the row's index cells");
    INDEX_COLUMNS
        .into_iter()
        .zip(cells)
        .filter(|(_, cell)| *cell != Value::Null)
        .collect()
}

fn id(bytes: [u8; 16]) -> Value {
    Value::Blob(bytes.to_vec())
}

fn time_cell(millis: u64) -> Value {
    Value::Blob(millis.to_be_bytes().to_vec())
}

/// One case for each entry of the second step: the states one record takes in successive puts, each with the
/// index cells a hand-written model gives it.
type Case = (&'static str, Vec<(Record, Vec<(&'static str, Value)>)>);

fn cases(mint: &mut Mint) -> Vec<Case> {
    let (task, subject) = (mint.task_id(), mint.subject_id());
    let parent = mint.task_id();
    let (t, p, s) = (
        id(task.to_bytes()),
        id(parent.to_bytes()),
        id(subject.to_bytes()),
    );
    let operation = mint.operation(task, OperationState::Intended);
    let mut retargeted = operation.clone();
    retargeted.task = parent;
    let link = mint.link(subject, Origin::Owner);
    let mut agent = link.clone();
    agent.origin = Origin::Agent;
    let claim = mint.claim(subject, ClaimState::Verified);
    let mut open_claim = claim.clone();
    open_claim.state = ClaimState::Claimed;
    let child = mint.task(Some(parent), TaskState::Waiting, at(AT));
    let mut adopted = child.clone();
    adopted.parent_task = Some(task);
    let source = SourceId::new("source-a").expect("a source");
    let event = mint.event(&source, Some(task), EventStatus::Pending);
    let delivery = Value::Blob(event.delivery_id.to_bytes());
    let mut handled = event.clone();
    handled.status = EventStatus::Handled;
    let settled = mint.wait(task, at(AT + 500), WaitState::Completed);
    let mut moved_wait = settled.clone();
    moved_wait.task = parent;
    let mut leased = mint.task(None, TaskState::Running, at(AT));
    leased.lease_expires_at = Some(at(AT + 500));
    let (mut unleased, mut endless) = (leased.clone(), leased.clone());
    unleased.lease_expires_at = None;
    endless.lease_expires_at = Some(at(u64::MAX));
    let open = mint.wait(task, at(AT + 500), WaitState::Open);
    let (mut later, mut lapsed) = (open.clone(), open.clone());
    later.deadline = at(AT + 900);
    lapsed.deadline = at(AT + 900);
    lapsed.state = WaitState::TimedOut;
    let since = Value::Integer(i64::try_from(AT).expect("a small time"));
    vec![
        (
            "OperationTask",
            vec![
                (
                    Record::Operation(operation),
                    vec![("operation_task", t.clone())],
                ),
                (
                    Record::Operation(retargeted),
                    vec![("operation_task", p.clone())],
                ),
            ],
        ),
        (
            "OwnerLinkTo",
            vec![
                (Record::Link(link), vec![("owner_link_to", s.clone())]),
                (Record::Link(agent), vec![]),
            ],
        ),
        (
            "ResultOf",
            vec![
                (Record::Claim(claim), vec![("result_of", s.clone())]),
                (Record::Claim(open_claim), vec![]),
            ],
        ),
        (
            "ChildOf",
            vec![
                (Record::Task(child), vec![("child_of", p.clone())]),
                (Record::Task(adopted), vec![("child_of", t.clone())]),
            ],
        ),
        (
            "PendingEventTask",
            vec![
                (
                    Record::Event(event),
                    vec![
                        ("delivery", delivery.clone()),
                        ("pending_source", Value::Blob(b"source-a".to_vec())),
                        ("pending_since", since),
                        ("pending_event_task", t.clone()),
                    ],
                ),
                (Record::Event(handled), vec![("delivery", delivery)]),
            ],
        ),
        (
            "WaitTask",
            vec![
                (Record::Wait(settled), vec![("wait_task", t.clone())]),
                (Record::Wait(moved_wait), vec![("wait_task", p)]),
            ],
        ),
        (
            "ClaimableFrom",
            vec![
                (
                    Record::Task(leased),
                    vec![("claimable_from", time_cell(AT + 501))],
                ),
                (
                    Record::Task(unleased),
                    vec![("claimable_from", time_cell(AT))],
                ),
                (Record::Task(endless), vec![]),
            ],
        ),
        (
            "OpenWaitDeadline",
            vec![
                (
                    Record::Wait(open),
                    vec![
                        ("open_wait_task", t.clone()),
                        ("wait_task", t.clone()),
                        ("open_wait_deadline", time_cell(AT + 500)),
                    ],
                ),
                (
                    Record::Wait(later),
                    vec![
                        ("open_wait_task", t.clone()),
                        ("wait_task", t.clone()),
                        ("open_wait_deadline", time_cell(AT + 900)),
                    ],
                ),
                (Record::Wait(lapsed), vec![("wait_task", t)]),
            ],
        ),
    ]
}

/// An insert and each later update of a record leave its row's index cells equal to the hand-written model, for
/// each entry of the second step.
#[test]
fn every_put_writes_every_index_column() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-columns");
    let dir = case.store("store");
    let store = SqliteStore::create(&dir, fixed(AT)).expect("create");
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let mut mint = Mint::new();
    for (entry, steps) in cases(&mut mint) {
        for (version, (record, model)) in (0..).zip(steps) {
            let expect = if version == 0 {
                Expect::Absent
            } else {
                Expect::Version(version)
            };
            let key = record.key();
            let transaction = Transaction::new().put(record, expect);
            store.commit(transaction).expect("the put lands");
            assert_eq!(
                index_cells(&reader, &key),
                model,
                "{entry}: put {}",
                version + 1
            );
        }
    }
    drop(reader);
    drop(store);
    case.remove();
}

/// N: the history commits of store A; store B takes 10 N.
const HISTORY: usize = 20;
const SLACK: u64 = 64;
/// The measured reads take times at or before this one; every history time stands past it.
const THROUGH: u64 = AT + 100;
const LATER: u64 = AT + 10_000;

/// Installs a progress handler of period 1 on `connection`; the counter counts its callbacks, about one for each
/// virtual-machine step the connection runs.
fn count_operations(connection: &mut Connection) -> Arc<AtomicU64> {
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let count = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    operations
}

/// The ids the measured reads name.
struct Named {
    task: TaskId,
    parent: TaskId,
    subject: SubjectId,
}

/// The current state: a task with its parent, operations, owner links, results, pending events and waits.
fn current(mint: &mut Mint, source: &SourceId) -> (Named, Vec<Record>) {
    let parent = mint.task(None, TaskState::Pending, at(AT));
    let task = mint.task(Some(parent.id), TaskState::Pending, at(AT));
    let subject = mint.subject_id();
    let mut records = vec![Record::Task(parent.clone()), Record::Task(task.clone())];
    for _ in 0..3 {
        records.push(Record::Operation(
            mint.operation(task.id, OperationState::Intended),
        ));
    }
    for (origin, state) in [
        (Origin::Owner, ClaimState::Verified),
        (Origin::Owner, ClaimState::Disputed),
    ] {
        records.push(Record::Link(mint.link(subject, origin)));
        records.push(Record::Claim(mint.claim(subject, state)));
    }
    for _ in 0..2 {
        records.push(Record::Event(mint.event(
            source,
            Some(task.id),
            EventStatus::Pending,
        )));
        records.push(Record::Wait(mint.wait(
            task.id,
            at(AT + 10),
            WaitState::Open,
        )));
    }
    records.push(Record::Wait(mint.wait(
        task.id,
        at(AT + 10),
        WaitState::Completed,
    )));
    records.push(Record::SourceCursor(source_cursor(mint, source.clone())));
    let named = Named {
        task: task.id,
        parent: parent.id,
        subject,
    };
    (named, records)
}

/// A cursor of `source` in the mint's compartment, created at `AT`.
fn source_cursor(mint: &Mint, source: SourceId) -> SourceCursor {
    SourceCursor::new(source, 60_000, mint.scope, mint.compartment(), at(AT))
}

/// One history commit, under a task and a subject of its own, whose times stand past `THROUGH`.
fn history(mint: &mut Mint, source: &SourceId) -> Transaction {
    let parent = mint.task_id();
    let task = mint.task(Some(parent), TaskState::Pending, at(LATER));
    let subject = mint.subject_id();
    let records = [
        Record::Operation(mint.operation(task.id, OperationState::Intended)),
        Record::Operation(mint.operation(task.id, OperationState::Confirmed)),
        Record::Link(mint.link(subject, Origin::Owner)),
        Record::Claim(mint.claim(subject, ClaimState::Verified)),
        Record::Event(mint.event(source, Some(task.id), EventStatus::Pending)),
        Record::Wait(mint.wait(task.id, at(LATER), WaitState::Open)),
        Record::Wait(mint.wait(task.id, at(LATER), WaitState::Completed)),
        Record::Task(task),
    ];
    records
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record, Expect::Absent)
        })
}

/// The measured reads, in order: `records_with` over each entry of the second step that the named ids and the
/// current state's times give, a page of `OperationTask` past its first row, and `records_due` over each index,
/// a first page and a page past its first row. `after_each` runs after each read.
fn reads(
    store: &dyn RecordStore,
    named: &Named,
    mut after_each: impl FnMut(),
) -> Vec<Vec<Versioned>> {
    let limit = PageLimit::MAX;
    let entries = [
        IndexEntry::OperationTask(named.task),
        IndexEntry::OwnerLinkTo(named.subject),
        IndexEntry::ResultOf(named.subject),
        IndexEntry::ChildOf(named.parent),
        IndexEntry::PendingEventTask(named.task),
        IndexEntry::WaitTask(named.task),
        IndexEntry::ClaimableFrom(at(AT)),
        IndexEntry::OpenWaitDeadline(at(AT + 10)),
        IndexEntry::Source,
    ];
    let mut answers = Vec::new();
    for entry in &entries {
        answers.push(
            store
                .records_with(entry, None, limit)
                .expect("records_with answers"),
        );
        after_each();
    }
    let first = answers[0][0].record().key();
    let rest = store.records_with(&entries[0], Some(&first), limit);
    answers.push(rest.expect("a later page answers"));
    after_each();
    for index in [DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline] {
        let page = store
            .records_due(index, at(THROUGH), None, limit)
            .expect("records_due answers");
        after_each();
        let first = page[0].record();
        let after = (
            index.time_of(first).expect("a due record holds a time"),
            first.key(),
        );
        answers.push(page);
        let rest = store.records_due(index, at(THROUGH), Some(&after), limit);
        answers.push(rest.expect("a later page answers"));
        after_each();
    }
    answers
}

/// The answers and the engine operations of each read on the store at `dir`, and of a control scan of tasks.
fn measure(dir: &Path, named: &Named) -> (Vec<Vec<Versioned>>, Vec<u64>, u64) {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    let operations = count_operations(&mut connection);
    let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
    operations.store(0, Ordering::Relaxed);
    let mut costs = Vec::new();
    let answers = reads(&store, named, || {
        costs.push(operations.swap(0, Ordering::Relaxed))
    });
    let tasks = store
        .scan(RecordKind::Task)
        .expect("the control scan answers");
    assert!(
        tasks.len() > 2,
        "the control scan reads the history's tasks"
    );
    (answers, costs, operations.swap(0, Ordering::Relaxed))
}

/// Store A after N history commits and store B after 10 N answer every measured read as the in-memory store
/// holding the current state alone does, with engine operations that differ by at most `SLACK`; a scan of the
/// tasks grows with the history.
#[test]
fn both_reads_cost_alike_after_ten_times_the_history() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-history");
    let (a, b) = (case.store("a"), case.store("b"));
    let mut mint = Mint::new();
    let source = SourceId::new("source-a").expect("a source");
    let (named, records) = current(&mut mint, &source);
    let state = || {
        records
            .iter()
            .fold(Transaction::new(), |transaction, record| {
                transaction.put(record.clone(), Expect::Absent)
            })
    };
    let memory = InMemoryRecordStore::new();
    memory.commit(state()).expect("the current state lands");
    for (dir, commits) in [(&a, HISTORY), (&b, 10 * HISTORY)] {
        let store = SqliteStore::create(dir, fixed(AT)).expect("create");
        store.commit(state()).expect("the current state lands");
        for _ in 0..commits {
            let transaction = history(&mut mint, &source);
            store.commit(transaction).expect("a history commit lands");
        }
    }
    let (short, long) = (measure(&a, &named), measure(&b, &named));
    let expected = reads(&memory, &named, || {});
    assert!(
        expected.iter().all(|answer| !answer.is_empty()),
        "each read finds a record"
    );
    assert_eq!(short.0, expected, "store A answers the current state");
    assert_eq!(long.0, expected, "store B answers the current state");
    assert_eq!(expected.len(), 14, "ten indexed pages and four due pages");
    assert_eq!(short.1.len(), expected.len(), "store A costs each read");
    assert_eq!(long.1.len(), expected.len(), "store B costs each read");
    for (read, (a, b)) in short.1.iter().zip(&long.1).enumerate() {
        assert!(
            *a > 0 && *b > 0,
            "read {read} costs engine operations: {a}, {b}"
        );
        assert!(
            a.abs_diff(*b) <= SLACK,
            "read {read} costs alike after ten times the history: {a}, {b}"
        );
    }
    let grown = u64::try_from(9 * HISTORY).expect("a small count");
    assert!(
        long.2 >= short.2 + grown,
        "a scan grows with history: {} against {}",
        long.2,
        short.2
    );
    case.remove();
}

/// The records store A holds under each crowded entry; store B holds ten times as many.
const MATCHES: usize = 70;
/// The rows of each measured page of a crowded entry.
const TAIL: usize = 5;

/// `matches` operations of `owner`, `matches` open waits of `owner` with the deadline `AT + 10`, `matches`
/// tasks claimable at `AT` and `matches` source cursors.
fn crowd(mint: &mut Mint, owner: TaskId, matches: usize) -> Vec<Record> {
    let mut records = Vec::new();
    for _ in 0..matches {
        records.push(Record::Operation(
            mint.operation(owner, OperationState::Intended),
        ));
        records.push(Record::Wait(mint.wait(owner, at(AT + 10), WaitState::Open)));
        records.push(Record::Task(mint.task(None, TaskState::Pending, at(AT))));
    }
    for n in 0..matches {
        let source = SourceId::new(&format!("crowd-{n:04}")).expect("a source");
        records.push(Record::SourceCursor(source_cursor(mint, source)));
    }
    let other = mint.task_id();
    records.push(Record::Wait(mint.wait(
        other,
        at(AT + 10),
        WaitState::Completed,
    )));
    records
}

fn keys_under(store: &dyn RecordStore, entry: &IndexEntry) -> Vec<Key> {
    let mut keys: Vec<Key> = Vec::new();
    loop {
        let page = store
            .records_with(entry, keys.last(), PageLimit::MAX)
            .expect("a page answers");
        if page.is_empty() {
            return keys;
        }
        keys.extend(page.iter().map(|row| row.record().key()));
    }
}

fn deep_cursors(
    store: &dyn RecordStore,
    records: &[Record],
    owner: TaskId,
    matches: usize,
) -> Vec<(IndexEntry, Key)> {
    let entries = [
        IndexEntry::OperationTask(owner),
        IndexEntry::WaitTask(owner),
        IndexEntry::ClaimableFrom(at(AT)),
        IndexEntry::OpenWaitDeadline(at(AT + 10)),
        IndexEntry::Source,
    ];
    let cursor = |entry: IndexEntry| {
        let mut keys: Vec<_> = records
            .iter()
            .filter(|record| index_entries(record).contains(&entry))
            .map(Record::key)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys.len(), matches, "matching records for {entry:?}");
        let walked = keys_under(store, &entry);
        assert_eq!(
            walked.len(),
            matches,
            "{entry:?} holds every crowded record"
        );
        assert_eq!(walked, keys, "the walk of {entry:?} holds each match once");
        let cursor = keys[keys.len() - TAIL - 1].clone();
        (entry, cursor)
    };
    entries.map(cursor).to_vec()
}

/// The measured reads of the crowded entries, in order: for each entry, `records_with` for a first page of
/// `TAIL` rows and for the page behind the entry's deep cursor; then, for each time entry, `records_due` for
/// the same two pages. `after_each` runs after each read.
fn crowded_reads(
    store: &dyn RecordStore,
    entries: &[(IndexEntry, Key)],
    mut after_each: impl FnMut(),
) -> Vec<Vec<Versioned>> {
    let short = PageLimit::new(TAIL).expect("a limit in range");
    let mut answers = Vec::new();
    for (entry, cursor) in entries {
        let first = store.records_with(entry, None, short);
        answers.push(first.expect("a first page answers"));
        after_each();
        let deep = store.records_with(entry, Some(cursor), PageLimit::MAX);
        answers.push(deep.expect("a deep page answers"));
        after_each();
    }
    for (entry, cursor) in entries {
        let (index, time) = match entry {
            IndexEntry::ClaimableFrom(time) => (DueIndex::ClaimableFrom, *time),
            IndexEntry::OpenWaitDeadline(time) => (DueIndex::OpenWaitDeadline, *time),
            _ => continue,
        };
        let first = store.records_due(index, at(THROUGH), None, short);
        answers.push(first.expect("a first due page answers"));
        after_each();
        let after = (time, cursor.clone());
        let deep = store.records_due(index, at(THROUGH), Some(&after), PageLimit::MAX);
        answers.push(deep.expect("a deep due page answers"));
        after_each();
    }
    answers
}

/// A store with `MATCHES` records under each crowded entry and a store with ten times as many answer a first
/// page of `TAIL` rows and the last `TAIL` rows behind a deep cursor as the in-memory store holding the same
/// records does, with engine operations that differ by at most `SLACK`, for `records_with` over a task's
/// operations, a task's waits, both time entries and every source cursor, and for `records_due` over both
/// indexes.
#[test]
fn a_page_costs_alike_after_ten_times_the_matching_rows() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-crowd");
    let mut mint = Mint::new();
    let mut measured = Vec::new();
    for (name, matches) in [("a", MATCHES), ("b", 10 * MATCHES)] {
        let dir = case.store(name);
        let owner = mint.task_id();
        let records = crowd(&mut mint, owner, matches);
        let memory = InMemoryRecordStore::new();
        let store = SqliteStore::create(&dir, fixed(AT)).expect("create");
        for chunk in records.chunks(PageLimit::MAX.get()) {
            for target in [&memory as &dyn RecordStore, &store] {
                let transaction = chunk
                    .iter()
                    .fold(Transaction::new(), |transaction, record| {
                        transaction.put(record.clone(), Expect::Absent)
                    });
                target.commit(transaction).expect("the records land");
            }
        }
        drop(store);
        let entries = deep_cursors(&memory, &records, owner, matches);
        let expected = crowded_reads(&memory, &entries, || {});
        assert_eq!(expected.len(), 14, "two pages of seven reads");
        assert!(
            expected.iter().all(|answer| answer.len() == TAIL),
            "each page of store {name} holds {TAIL} records"
        );
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let operations = count_operations(&mut connection);
        let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
        operations.store(0, Ordering::Relaxed);
        let mut costs = Vec::new();
        let answers = crowded_reads(&store, &entries, || {
            costs.push(operations.swap(0, Ordering::Relaxed));
        });
        assert_eq!(
            answers, expected,
            "store {name} answers as the in-memory store"
        );
        assert_eq!(costs.len(), expected.len(), "store {name} costs each read");
        measured.push(costs);
    }
    for (read, (a, b)) in measured[0].iter().zip(&measured[1]).enumerate() {
        assert!(
            *a > 0 && *b > 0,
            "read {read} costs engine operations: {a}, {b}"
        );
        assert!(
            a.abs_diff(*b) <= SLACK,
            "read {read} costs alike after ten times the matching rows: {a}, {b}"
        );
    }
    case.remove();
}

/// `REST` labels the entries returned by `Rest::entries` in the same order.
const REST: [&str; 8] = [
    "delivery",
    "pending source",
    "pending correlation",
    "pending event task",
    "open wait task",
    "child of",
    "owner link to",
    "result of",
];

struct Rest {
    owner: TaskId,
    subject: SubjectId,
    correlation: CorrelationId,
    source: SourceId,
    delivery: DeliveryId,
}

impl Rest {
    fn new(mint: &mut Mint) -> Self {
        let source = SourceId::new("crowded").expect("a source");
        let key = DeliveryKey::new("shared").expect("a valid key");
        Self {
            owner: mint.task_id(),
            subject: mint.subject_id(),
            correlation: mint.correlation_id(),
            delivery: DeliveryId::new(source.clone(), key),
            source,
        }
    }

    fn entries(&self) -> [IndexEntry; 8] {
        [
            IndexEntry::Delivery(self.delivery.clone()),
            IndexEntry::PendingSource(self.source.clone()),
            IndexEntry::PendingCorrelation(self.correlation),
            IndexEntry::PendingEventTask(self.owner),
            IndexEntry::OpenWaitTask(self.owner),
            IndexEntry::ChildOf(self.owner),
            IndexEntry::OwnerLinkTo(self.subject),
            IndexEntry::ResultOf(self.subject),
        ]
    }

    fn crowd(&self, mint: &mut Mint, matches: usize) -> Vec<Record> {
        let mut records = Vec::new();
        for _ in 0..matches {
            let mut event = mint.event(&self.source, Some(self.owner), EventStatus::Pending);
            event.delivery_id = self.delivery.clone();
            event.correlation_id = Some(self.correlation);
            records.push(Record::Event(event));
            let wait = mint.wait(self.owner, at(AT + 10), WaitState::Open);
            records.push(Record::Wait(wait));
            let child = mint.task(Some(self.owner), TaskState::Done, at(AT));
            records.push(Record::Task(child));
            records.push(Record::Link(mint.link(self.subject, Origin::Owner)));
            let claim = mint.claim(self.subject, ClaimState::Verified);
            records.push(Record::Claim(claim));
        }
        records
    }
}

const WALKS: [&str; 3] = [
    "pending source, first page",
    "pending source, deep page",
    "pending_event_summary",
];

#[test]
fn the_pending_source_reads_alone_grow_with_ten_times_the_matching_rows() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut case = Scratch::new(root, "indexed-crowd-rest");
    let mut mint = Mint::new();
    let short = PageLimit::new(TAIL).expect("a limit in range");
    let mut measured = Vec::new();
    for (name, matches) in [("a", MATCHES), ("b", 10 * MATCHES)] {
        let dir = case.store(name);
        let rest = Rest::new(&mut mint);
        let records = rest.crowd(&mut mint, matches);
        let store = SqliteStore::create(&dir, fixed(AT)).expect("create");
        for chunk in records.chunks(PageLimit::MAX.get()) {
            let puts = chunk.iter().cloned();
            let transaction = puts.fold(Transaction::new(), |transaction, record| {
                transaction.put(record, Expect::Absent)
            });
            store.commit(transaction).expect("the records land");
        }
        drop(store);
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let operations = count_operations(&mut connection);
        let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
        let entries = rest.entries();
        let cursors = entries.each_ref().map(|entry| {
            let keys = keys_under(&store, entry);
            assert_eq!(keys.len(), matches, "{entry:?} holds every crowded record");
            keys[keys.len() - TAIL - 1].clone()
        });
        let (Key::Event(event), Key::Wait(wait)) = (cursors[2].clone(), cursors[4].clone()) else {
            panic!("the cursors are an event and a wait: {cursors:?}");
        };
        operations.store(0, Ordering::Relaxed);
        let mut costs = Vec::new();
        let mut cost = |read: String, rows: usize, want: usize| {
            assert_eq!(rows, want, "{read} on store {name}");
            costs.push((read, operations.swap(0, Ordering::Relaxed)));
        };
        for ((label, entry), cursor) in REST.iter().zip(&entries).zip(&cursors) {
            let first = store.records_with(entry, None, short);
            let rows = first.expect("a first page answers").len();
            cost(format!("{label}, first page"), rows, TAIL);
            let deep = store.records_with(entry, Some(cursor), PageLimit::MAX);
            let rows = deep.expect("a deep page answers").len();
            cost(format!("{label}, deep page"), rows, TAIL);
        }
        let found = store.event_by_delivery(&rest.delivery);
        let rows = usize::from(found.expect("the delivery read answers").is_some());
        cost("event_by_delivery".to_owned(), rows, 1);
        let id = rest.correlation;
        let first = store.pending_events_by_correlation(id, None, short);
        let rows = first.expect("a first page answers").len();
        cost(
            "pending_events_by_correlation, first page".to_owned(),
            rows,
            TAIL,
        );
        let deep = store.pending_events_by_correlation(id, Some(event), PageLimit::MAX);
        let rows = deep.expect("a deep page answers").len();
        cost(
            "pending_events_by_correlation, deep page".to_owned(),
            rows,
            TAIL,
        );
        let first = store.open_waits_of_task(rest.owner, None, short);
        let rows = first.expect("a first page answers").len();
        cost("open_waits_of_task, first page".to_owned(), rows, TAIL);
        let deep = store.open_waits_of_task(rest.owner, Some(wait), PageLimit::MAX);
        let rows = deep.expect("a deep page answers").len();
        cost("open_waits_of_task, deep page".to_owned(), rows, TAIL);
        let summary = store.pending_event_summary(&rest.source);
        let rows = summary.expect("the summary answers").count();
        cost("pending_event_summary".to_owned(), rows, matches);
        measured.push(costs);
    }
    let mut grown = Vec::new();
    for ((read, a), (_, b)) in measured[0].iter().zip(&measured[1]) {
        println!("indexed: {read}: {a} engine operations, {b} with ten times the matches");
        assert!(*a > 0 && *b > 0, "{read} costs engine operations: {a}, {b}");
        if a.abs_diff(*b) > SLACK {
            grown.push(read.as_str());
        }
    }
    assert_eq!(grown, WALKS, "the reads that grow with the matching rows");
    case.remove();
}
