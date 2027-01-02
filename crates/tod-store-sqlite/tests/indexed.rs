//! Tests of the SQLite store's `records_with` and `records_due`: a comparison with the in-memory store over
//! seeded fixtures, the index columns each put writes, each read's engine work after N and 10 N commits of
//! history under other tasks and findings, and a page's engine work with N and 10 N records under its own entry.
//! The comparison with the in-memory store also covers `pending_of`.

mod scratch;

use std::collections::BTreeSet;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingEvent, Record, RecordKind,
    RecordStore, Transaction, Versioned, index_entries,
};
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, FORM_LEVEL,
    Key, Link, LinkId, LinkKind, NoteId, Operation, OperationId, OperationState, Origin, RunId,
    ScopeId, Serves, SourceCursor, SourceId, Statement, SubjectId, Task, TaskId, TaskState,
    Timestamp, Trigger, Wait, WaitState, WorkerId, encode,
};
use tod_core::verbs::RESTART_BOUND;
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, OpenError, Phase, SqliteStore};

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

/// Index columns follow the record table's column order.
const INDEX_COLUMNS: [&str; 15] = [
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
    "pending_compartment",
    "at_restart_bound",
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
    let compartment = id(event.compartment.scope().to_bytes());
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
                        ("pending_compartment", compartment),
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

#[test]
fn a_page_of_the_tasks_at_the_bound_costs_alike_after_ten_times_the_tasks_below_it() {
    let mut case = Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "indexed-bound-crowd",
    );
    let mut mint = Mint::new();
    let (index, short) = (
        DueIndex::AtRestartBound,
        PageLimit::new(TAIL).expect("a limit in range"),
    );
    let at_bound: Vec<Record> = (0..2 * TAIL)
        .map(|_| Record::Task(counted(&mut mint, TaskState::Pending, AT, RESTART_BOUND)))
        .collect();
    let mut measured = Vec::new();
    for (name, below) in [("a", MATCHES), ("b", 10 * MATCHES)] {
        let dir = case.store(name);
        let mut records = at_bound.clone();
        records.extend((0..below).map(|_| {
            Record::Task(counted(
                &mut mint,
                TaskState::Pending,
                AT - 1,
                RESTART_BOUND - 1,
            ))
        }));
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
        let first = memory.records_due(index, at(THROUGH), None, short);
        let first = first.expect("a first page answers");
        let last = first.last().expect("the first page holds a task").record();
        let after = (
            index.time_of(last).expect("a task at the bound"),
            last.key(),
        );
        let rest = memory.records_due(index, at(THROUGH), Some(&after), PageLimit::MAX);
        let expected = vec![first, rest.expect("a later page answers")];
        let lengths: Vec<usize> = expected.iter().map(Vec::len).collect();
        assert_eq!(
            lengths,
            [TAIL, TAIL],
            "store {name}'s two pages each hold {TAIL} tasks"
        );
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let operations = count_operations(&mut connection);
        let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
        let (mut answers, mut costs) = (Vec::new(), Vec::new());
        for (cursor, limit) in [(None, short), (Some(&after), PageLimit::MAX)] {
            operations.store(0, Ordering::Relaxed);
            let page = store.records_due(index, at(THROUGH), cursor, limit);
            answers.push(page.expect("records_due answers"));
            costs.push(operations.swap(0, Ordering::Relaxed));
        }
        assert_eq!(
            answers, expected,
            "store {name} answers as the in-memory store"
        );
        measured.push(costs);
    }
    for (read, (a, b)) in measured[0].iter().zip(&measured[1]).enumerate() {
        assert!(
            *a > 0 && *b > 0,
            "read {read} costs engine operations: {a}, {b}"
        );
        assert!(
            a.abs_diff(*b) <= SLACK,
            "read {read} costs alike after ten times the tasks below the bound: {a}, {b}"
        );
    }
    case.remove();
}

/// `STEP_1` and `STEP_2` reproduce the SQL from `src/layout.rs` verbatim so `open` sees the expected layout 2
/// schema rows.
const STEP_1: &str = "\
CREATE TABLE record (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1), body BLOB NOT NULL,
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX record_delivery ON record (delivery) WHERE delivery IS NOT NULL;
CREATE INDEX record_pending_source ON record (pending_source, pending_since) WHERE pending_source IS NOT NULL;
CREATE INDEX record_pending_correlation ON record (pending_correlation) WHERE pending_correlation IS NOT NULL;
CREATE INDEX record_open_wait_task ON record (open_wait_task) WHERE open_wait_task IS NOT NULL;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), layout INTEGER NOT NULL CHECK (layout >= 1),
  form_level INTEGER NOT NULL CHECK (form_level >= 1), clock_mark INTEGER NOT NULL CHECK (clock_mark >= 0)) STRICT;
";
const STEP_2: &str = "\
ALTER TABLE record ADD COLUMN operation_task BLOB;
ALTER TABLE record ADD COLUMN owner_link_to BLOB;
ALTER TABLE record ADD COLUMN result_of BLOB;
ALTER TABLE record ADD COLUMN child_of BLOB;
ALTER TABLE record ADD COLUMN pending_event_task BLOB;
ALTER TABLE record ADD COLUMN wait_task BLOB;
ALTER TABLE record ADD COLUMN claimable_from BLOB;
ALTER TABLE record ADD COLUMN open_wait_deadline BLOB;
CREATE INDEX record_operation_task ON record (operation_task) WHERE operation_task IS NOT NULL;
CREATE INDEX record_owner_link_to ON record (owner_link_to) WHERE owner_link_to IS NOT NULL;
CREATE INDEX record_result_of ON record (result_of) WHERE result_of IS NOT NULL;
CREATE INDEX record_child_of ON record (child_of) WHERE child_of IS NOT NULL;
CREATE INDEX record_pending_event_task ON record (pending_event_task) WHERE pending_event_task IS NOT NULL;
CREATE INDEX record_wait_task ON record (wait_task) WHERE wait_task IS NOT NULL;
CREATE INDEX record_claimable_from ON record (claimable_from, key) WHERE claimable_from IS NOT NULL;
CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key) WHERE open_wait_deadline IS NOT NULL;
";
/// `STEP_3` reproduces the third step's SQL from `src/layout.rs` verbatim so `open` sees the expected layout 3
/// schema rows.
const STEP_3: &str = "\
CREATE TABLE record_rows (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1),
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  operation_task BLOB, owner_link_to BLOB, result_of BLOB, child_of BLOB, pending_event_task BLOB, wait_task BLOB,
  claimable_from BLOB, open_wait_deadline BLOB, pending_compartment BLOB, body BLOB NOT NULL,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT;
INSERT INTO record_rows (kind, key, version, delivery, pending_source, pending_since, pending_correlation,
  open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task, claimable_from,
  open_wait_deadline, body)
SELECT CASE WHEN typeof(kind) = 'integer' THEN kind ELSE CAST(kind AS BLOB) END, key,
  CASE WHEN typeof(version) = 'integer' THEN version ELSE CAST(version AS BLOB) END, delivery, pending_source,
  CASE WHEN typeof(pending_since) IN ('integer', 'null') THEN pending_since ELSE CAST(pending_since AS BLOB) END,
  pending_correlation, open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task,
  wait_task, claimable_from, open_wait_deadline, body FROM record ORDER BY kind, key;
DROP TABLE record;
ALTER TABLE record_rows RENAME TO record;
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

/// `layout_2_cells` returns the non-null index cells that a layout 2 put writes for `record`.
fn layout_2_cells(record: &Record) -> Vec<(&'static str, Value)> {
    let mut cells = Vec::new();
    for entry in index_entries(record) {
        let cell = match entry {
            IndexEntry::Delivery(delivery) => ("delivery", Value::Blob(delivery.to_bytes())),
            IndexEntry::PendingSource(source) => {
                if let Record::Event(event) = record {
                    let since = event.created_at.as_millis().cast_signed();
                    cells.push(("pending_since", Value::Integer(since)));
                }
                (
                    "pending_source",
                    Value::Blob(source.as_str().as_bytes().to_vec()),
                )
            }
            IndexEntry::PendingCorrelation(found) => ("pending_correlation", id(found.to_bytes())),
            IndexEntry::OpenWaitTask(task) => ("open_wait_task", id(task.to_bytes())),
            IndexEntry::OperationTask(task) => ("operation_task", id(task.to_bytes())),
            IndexEntry::OwnerLinkTo(subject) => ("owner_link_to", id(subject.to_bytes())),
            IndexEntry::ResultOf(subject) => ("result_of", id(subject.to_bytes())),
            IndexEntry::ChildOf(task) => ("child_of", id(task.to_bytes())),
            IndexEntry::PendingEventTask(task) => ("pending_event_task", id(task.to_bytes())),
            IndexEntry::WaitTask(task) => ("wait_task", id(task.to_bytes())),
            IndexEntry::ClaimableFrom(time) => ("claimable_from", time_cell(time.as_millis())),
            IndexEntry::OpenWaitDeadline(time) => {
                ("open_wait_deadline", time_cell(time.as_millis()))
            }
            IndexEntry::AtRestartBound(_) | IndexEntry::Source => continue,
        };
        cells.push(cell);
    }
    cells.sort_by_key(|(name, _)| INDEX_COLUMNS.iter().position(|column| column == name));
    cells
}

/// `layout_2` creates a layout 2 store at `dir` using SQL and preserves the supplied record versions.
fn layout_2(dir: &Path, rows: &[(Record, u64)]) {
    older_layout(dir, 2, rows);
}

/// `older_layout` creates a store of `layout` 2 or 3 at `dir` using SQL and preserves the supplied record versions.
fn older_layout(dir: &Path, layout: u8, rows: &[(Record, u64)]) {
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .expect("make the store directory");
    let file = dir.join(FILE_NAME);
    let connection = Connection::open(&file).expect("create the store file");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("set 0600");
    let level = FORM_LEVEL.get();
    let third = if layout == 3 { STEP_3 } else { "" };
    connection
        .execute_batch(&format!(
            "PRAGMA journal_mode = WAL; BEGIN; PRAGMA application_id = 1416586322; {STEP_1}{STEP_2}{third}
             INSERT INTO meta (id, layout, form_level, clock_mark) VALUES (1, {layout}, {level}, 0);
             PRAGMA user_version = {layout};"
        ))
        .expect("write the older layout");
    for (record, version) in rows {
        let key = record.key();
        let mut cells = layout_2_cells(record);
        if let Record::Event(event) = record
            && event.status == EventStatus::Pending
            && layout == 3
        {
            let compartment = id(event.compartment.scope().to_bytes());
            cells.push(("pending_compartment", compartment));
        }
        let mut columns = vec!["kind", "key", "version", "body"];
        columns.extend(cells.iter().map(|(name, _)| *name));
        let marks = vec!["?"; columns.len()].join(", ");
        let sql = format!(
            "INSERT INTO record ({}) VALUES ({marks})",
            columns.join(", ")
        );
        let mut values = vec![
            Value::Integer(key.kind().code().into()),
            Value::Blob(key.to_bytes()),
            Value::Integer(i64::try_from(*version).expect("a small version")),
            Value::Blob(encode(record).expect("the record encodes")),
        ];
        values.extend(cells.into_iter().map(|(_, cell)| cell));
        connection
            .execute(&sql, params_from_iter(values))
            .expect("insert a row of layout 2");
    }
    connection.execute_batch("COMMIT").expect("commit layout 2");
}

fn layout_number(dir: &Path) -> (i64, i64) {
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let version = connection.query_row("PRAGMA user_version", [], |row| row.get(0));
    let layout = connection.query_row("SELECT layout FROM meta", [], |row| row.get(0));
    (
        version.expect("read user_version"),
        layout.expect("read the meta row"),
    )
}

fn fault_of(store: &SqliteStore) -> Option<(Phase, ErrorClass, i32)> {
    store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()))
}

fn layout_2_records(mint: &mut Mint) -> (Vec<Record>, [SourceId; 2]) {
    let sources = ["source-a", "source-b"].map(|name| SourceId::new(name).expect("a source"));
    let parent = mint.task(None, TaskState::Pending, at(AT));
    let child = mint.task(Some(parent.id), TaskState::Waiting, at(AT));
    let mut leased = mint.task(None, TaskState::Running, at(AT));
    leased.lease_expires_at = Some(at(AT + 500));
    let subject = mint.subject_id();
    let mut first = mint.event(&sources[0], Some(parent.id), EventStatus::Pending);
    first.correlation_id = Some(mint.correlation_id());
    let mut second = mint.event(&sources[0], None, EventStatus::Pending);
    let scope = ScopeId::mint(at(AT), 2).expect("an id time inside the id range");
    second.compartment = CompartmentId::of(scope);
    let third = mint.event(&sources[1], Some(child.id), EventStatus::Pending);
    let handled = mint.event(&sources[1], None, EventStatus::Handled);
    let records = vec![
        Record::Operation(mint.operation(parent.id, OperationState::Intended)),
        Record::Link(mint.link(subject, Origin::Owner)),
        Record::Claim(mint.claim(subject, ClaimState::Verified)),
        Record::Wait(mint.wait(parent.id, at(AT + 10), WaitState::Open)),
        Record::Wait(mint.wait(parent.id, at(AT + 10), WaitState::Completed)),
        Record::SourceCursor(source_cursor(mint, sources[0].clone())),
        Record::Task(parent),
        Record::Task(child),
        Record::Task(leased),
        Record::Event(first),
        Record::Event(second),
        Record::Event(third),
        Record::Event(handled),
    ];
    (records, sources)
}

/// `memory_at` builds the reference store for comparing reads at the supplied record versions.
fn memory_at(rows: &[(Record, u64)]) -> InMemoryRecordStore {
    let memory = InMemoryRecordStore::new();
    for (record, version) in rows {
        for held in 0..*version {
            let expect = if held == 0 {
                Expect::Absent
            } else {
                Expect::Version(held)
            };
            let transaction = Transaction::new().put(record.clone(), expect);
            memory.commit(transaction).expect("the record lands");
        }
    }
    memory
}

#[test]
fn l2_an_as_found_open_refuses_a_store_one_layout_step_short_and_keeps_its_bytes() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-as-found");
    let task = Mint::new().task(None, TaskState::Pending, at(AT));
    let own = FORM_LEVEL.get().cast_signed();
    let level = |dir: &Path| -> i64 {
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
        let read = connection.query_row("SELECT form_level FROM meta", [], |row| row.get(0));
        read.expect("read the meta row")
    };
    for (name, logged, found, locked) in [
        ("closed", false, own, false),
        ("beside-a-log", true, own, false),
        ("below-the-level", false, 1, false),
        ("under-a-held-write-lock", false, own, true),
    ] {
        let dir = case.store(name);
        older_layout(&dir, 3, &[(Record::Task(task.clone()), 1)]);
        let (main, log) = (dir.join(FILE_NAME), dir.join("store.db-wal"));
        if logged {
            let writer = Connection::open(&main).expect("open a writer");
            let held = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
            writer.set_db_config(held, true).expect("hold the close");
            let raised = writer.execute("UPDATE meta SET clock_mark = 1", []);
            assert_eq!(raised.expect("a commit in the log"), 1);
        }
        if found != own {
            let writer = Connection::open(&main).expect("open a writer");
            let lowered = writer.execute("UPDATE meta SET form_level = ?1", [found]);
            assert_eq!(lowered.expect("lower the level"), 1);
        }
        let peer = locked.then(|| {
            let peer = Connection::open(&main).expect("open a peer");
            let begun = peer.execute_batch("BEGIN IMMEDIATE");
            begun.expect("hold the write lock");
            peer
        });
        let files = || [&main, &log].map(|path| std::fs::read(path).ok());
        let before = files();
        let frames = before[1].as_ref().is_some_and(|log| log.len() > 32);
        assert_eq!(frames, logged, "{name}: a log with frames");
        let refused = SqliteStore::open_as_found(&dir, fixed(AT)).expect_err("a pending step");
        let short = OpenError::Failed {
            step: "run the pending layout steps",
            class: ErrorClass::Other,
            code: 0,
        };
        assert_eq!(refused, short, "{name}");
        assert_eq!(files(), before, "{name}: the main file and its log");
        drop(peer);
        assert_eq!(
            (layout_number(&dir), level(&dir)),
            ((3, 3), found),
            "{name}"
        );

        let store = SqliteStore::open(&dir, fixed(AT)).expect("open runs the fourth step");
        assert_eq!((layout_number(&dir), level(&dir)), ((4, 4), own), "{name}");
        assert_eq!(store.form_level(), FORM_LEVEL.get(), "{name}");
        let read = store.get(&Key::Task(task.id)).expect("a get");
        assert_eq!(read, Some(Versioned::new(Record::Task(task.clone()), 1)));
    }
    case.remove();
}

#[test]
fn a_store_of_layout_2_reads_equal_behind_the_third_step() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-layout-2");
    let dir = case.store("store");
    let mut mint = Mint::new();
    let (records, sources) = layout_2_records(&mut mint);
    let rows: Vec<(Record, u64)> = records
        .iter()
        .cloned()
        .zip([1, 2, 3].into_iter().cycle())
        .collect();
    let held: BTreeSet<&str> = records
        .iter()
        .flat_map(layout_2_cells)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        held,
        INDEX_COLUMNS[..13].iter().copied().collect(),
        "a value in each column of layout 2"
    );
    assert_eq!(
        rows.iter().filter(|(_, version)| *version > 1).count(),
        8,
        "eight versions above 1"
    );
    layout_2(&dir, &rows);
    assert_eq!(layout_number(&dir), (2, 2), "the store stands at layout 2");
    let store = SqliteStore::open(&dir, fixed(AT)).expect("open takes the third step");
    assert_eq!(layout_number(&dir), (4, 4), "the store stands at layout 4");
    let memory = memory_at(&rows);
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    for (record, version) in &rows {
        let key = record.key();
        let read = store.get(&key).expect("get answers");
        assert_eq!(
            read,
            Some(Versioned::new(record.clone(), *version)),
            "{key:?}"
        );
        let mut cells = layout_2_cells(record);
        if let Record::Event(event) = record
            && event.status == EventStatus::Pending
        {
            cells.push((
                "pending_compartment",
                id(event.compartment.scope().to_bytes()),
            ));
        }
        assert_eq!(
            index_cells(&reader, &key),
            cells,
            "the index cells of {key:?}"
        );
    }
    for kind in RecordKind::ALL {
        assert_eq!(store.scan(kind), memory.scan(kind), "scan of {kind:?}");
    }
    assert!(
        same_answers(&store, &memory, &records, &[], &mint.cursors()),
        "two compartments"
    );
    let mut correlations = Vec::new();
    for record in &records {
        match record {
            Record::Event(event) => {
                let delivery = &event.delivery_id;
                assert_eq!(
                    store.event_by_delivery(delivery),
                    memory.event_by_delivery(delivery)
                );
                correlations.extend(event.correlation_id);
            }
            Record::Wait(wait) => {
                let (task, limit) = (wait.task, PageLimit::MAX);
                let open = store.open_waits_of_task(task, None, limit);
                assert_eq!(
                    open,
                    memory.open_waits_of_task(task, None, limit),
                    "open waits"
                );
            }
            _ => {}
        }
    }
    for correlation in correlations {
        let limit = PageLimit::MAX;
        let found = store.pending_events_by_correlation(correlation, None, limit);
        let expected = memory.pending_events_by_correlation(correlation, None, limit);
        assert_eq!(found, expected, "pending events of {correlation:?}");
    }
    for source in &sources {
        let summary = store.pending_event_summary(source);
        assert_eq!(summary, memory.pending_event_summary(source), "{source:?}");
    }
    let late = mint.event(&sources[1], None, EventStatus::Pending);
    for target in [&store as &dyn RecordStore, &memory] {
        let put = Transaction::new().put(Record::Event(late.clone()), Expect::Absent);
        target.commit(put).expect("a later pending event lands");
    }
    let listed = store.pending_of(&sources[1], None, PageLimit::MAX);
    assert_eq!(listed, memory.pending_of(&sources[1], None, PageLimit::MAX));
    let listed = listed.expect("the listing answers");
    assert_eq!(
        listed.last(),
        Some(&PendingEvent::of(&late)),
        "the later event is listed"
    );
    drop(reader);
    drop(store);
    case.remove();
}

fn compartment_cell(connection: &Connection, event: EventId) -> Value {
    let key = Key::Event(event);
    let sql = "SELECT pending_compartment FROM record WHERE kind = ?1 AND key = ?2";
    let bound = params![key.kind().code(), key.to_bytes()];
    let cell = connection.query_row(sql, bound, |row| row.get(0));
    cell.expect("read the compartment's cell")
}

#[test]
fn a_body_that_does_not_decode_at_the_third_step_reads_as_damage_by_both_reads() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-cut-body");
    let dir = case.store("store");
    let mut mint = Mint::new();
    let source = SourceId::new("source-a").expect("a source");
    let events: Vec<Event> = (0..3)
        .map(|_| mint.event(&source, None, EventStatus::Pending))
        .collect();
    assert!(
        events.is_sorted_by_key(|event| event.id),
        "the events stand in key order"
    );
    let rows: Vec<(Record, u64)> = events
        .iter()
        .map(|event| (Record::Event(event.clone()), 1))
        .collect();
    layout_2(&dir, &rows);
    let middle = Key::Event(events[1].id);
    let cut =
        "UPDATE record SET body = substr(body, 1, length(body) / 2) WHERE kind = ?1 AND key = ?2";
    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    let changed = writer.execute(cut, params![middle.kind().code(), middle.to_bytes()]);
    assert_eq!(
        changed.expect("cut the middle body"),
        1,
        "the middle body is cut"
    );
    drop(writer);
    drop(SqliteStore::open(&dir, fixed(AT)).expect("open takes the third step"));
    assert_eq!(layout_number(&dir), (4, 4), "the store stands at layout 4");
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let cells: Vec<Value> = events
        .iter()
        .map(|event| compartment_cell(&reader, event.id))
        .collect();
    drop(reader);
    let held = id(mint.compartment().scope().to_bytes());
    assert_eq!(
        cells,
        [held.clone(), Value::Null, held],
        "the compartment cells"
    );
    let damaged = Err(PortError::new(
        PortErrorKind::Unavailable,
        "a stored record is damaged",
    ));
    let fault = Some((Phase::Read, ErrorClass::Corrupt, 0));
    let legs = [
        (None, 1, Ok(vec![PendingEvent::of(&events[0])]), None),
        (None, 3, damaged.clone(), fault),
        (Some(events[0].id), 3, damaged, fault),
        (
            Some(events[1].id),
            3,
            Ok(vec![PendingEvent::of(&events[2])]),
            None,
        ),
    ];
    let entry = IndexEntry::PendingSource(source.clone());
    for (after, limit, expected, faulted) in legs {
        let limit = PageLimit::new(limit).expect("a limit in range");
        let leg = format!("after {after:?} at limit {}", limit.get());
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let cursor = after.map(Key::Event);
        let rows = store.records_with(&entry, cursor.as_ref(), limit);
        let by_entry = rows.map(|rows| {
            let events = rows.iter().map(|row| match row.record() {
                Record::Event(event) => PendingEvent::of(event),
                other => panic!("an event read answers an event: {other:?}"),
            });
            events.collect::<Vec<_>>()
        });
        let answer = (by_entry, fault_of(&store));
        assert_eq!(answer, (expected.clone(), faulted), "records_with {leg}");
        drop(store);
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let answer = (store.pending_of(&source, after, limit), fault_of(&store));
        assert_eq!(answer, (expected, faulted), "pending_of {leg}");
        drop(store);
    }
    case.remove();
}

#[test]
fn the_third_step_fills_a_compartment_only_where_the_body_is_the_row_s_pending_event() {
    const CUT: usize = 70;
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-fill");
    let dir = case.store("store");
    let mut mint = Mint::new();
    let [source, other] =
        ["source-a", "source-b"].map(|name| SourceId::new(name).expect("a source"));
    let (by_key, by_status, by_source) = (CUT + 10, CUT + 20, CUT + 30);
    let events: Vec<Event> = (0..2 * CUT)
        .map(|at| {
            let held = if at == by_source + 1 { &other } else { &source };
            mint.event(held, None, EventStatus::Pending)
        })
        .collect();
    assert!(
        events.is_sorted_by_key(|event| event.id),
        "the events stand in key order"
    );
    let mut rows: Vec<(Record, u64)> = events
        .iter()
        .map(|event| (Record::Event(event.clone()), 1))
        .collect();
    let mut twin = mint.task(None, TaskState::Pending, at(AT));
    let Ok(Key::Task(id_of_an_event)) =
        Key::from_bytes(RecordKind::Task, &events[CUT + 1].id.to_bytes())
    else {
        panic!("an event's 16 bytes are a task's id");
    };
    twin.id = id_of_an_event;
    let twin = Record::Task(twin);
    rows.push((twin.clone(), 1));
    layout_2(&dir, &rows);
    let mut handled = events[by_status].clone();
    handled.status = EventStatus::Handled;
    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    let first = Key::Event(events[CUT].id);
    let cut =
        "UPDATE record SET body = substr(body, 1, length(body) / 2) WHERE kind = ?1 AND key < ?2";
    let changed = writer.execute(cut, params![first.kind().code(), first.to_bytes()]);
    assert_eq!(
        changed.expect("cut the bodies"),
        CUT,
        "the first {CUT} bodies are cut"
    );
    let edits = [
        (
            by_key,
            "body",
            encode(&Record::Event(events[0].clone())).expect("the event encodes"),
        ),
        (
            by_status,
            "body",
            encode(&Record::Event(handled)).expect("the event encodes"),
        ),
        (
            by_source,
            "pending_source",
            other.as_str().as_bytes().to_vec(),
        ),
    ];
    for (at, column, cell) in edits {
        let key = Key::Event(events[at].id);
        let sql = format!("UPDATE record SET {column} = ?1 WHERE kind = ?2 AND key = ?3");
        let changed = writer.execute(&sql, params![cell, key.kind().code(), key.to_bytes()]);
        assert_eq!(changed.expect("edit a row"), 1, "{column} of row {at}");
    }
    drop(writer);
    drop(SqliteStore::open(&dir, fixed(AT)).expect("open takes the third step"));
    assert_eq!(layout_number(&dir), (4, 4), "the store stands at layout 4");
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let cells: Vec<Value> = events
        .iter()
        .map(|event| compartment_cell(&reader, event.id))
        .collect();
    assert_eq!(
        index_cells(&reader, &twin.key()),
        layout_2_cells(&twin),
        "a task whose key holds a filled event's bytes keeps its cells"
    );
    drop(reader);
    let expected: Vec<Value> = events
        .iter()
        .enumerate()
        .map(|(at, event)| {
            if at < CUT || [by_key, by_status, by_source].contains(&at) {
                Value::Null
            } else {
                id(event.compartment.scope().to_bytes())
            }
        })
        .collect();
    assert_eq!(cells, expected, "the compartment cells");
    let damaged = PortError::new(PortErrorKind::Unavailable, "a stored record is damaged");
    let fault = Some((Phase::Read, ErrorClass::Corrupt, 0));
    let one = PageLimit::new(1).expect("a limit in range");
    let legs = [
        (&source, Some(events[by_key - 1].id)),
        (&source, Some(events[by_status - 1].id)),
        (&other, None),
    ];
    for (listed, after) in legs {
        let leg = format!("{listed:?} after {after:?}");
        let entry = IndexEntry::PendingSource(listed.clone());
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let cursor = after.map(Key::Event);
        let rows = store
            .records_with(&entry, cursor.as_ref(), one)
            .map(|rows| rows.len());
        let answer = (rows, fault_of(&store));
        assert_eq!(answer, (Err(damaged.clone()), fault), "records_with {leg}");
        drop(store);
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let answer = (store.pending_of(listed, after, one), fault_of(&store));
        assert_eq!(answer, (Err(damaged.clone()), fault), "pending_of {leg}");
        drop(store);
    }
    case.remove();
}

fn bound_cell(connection: &Connection, task: TaskId) -> Value {
    let key = Key::Task(task);
    let sql = "SELECT at_restart_bound FROM record WHERE kind = ?1 AND key = ?2";
    let bound = params![key.kind().code(), key.to_bytes()];
    let cell = connection.query_row(sql, bound, |row| row.get(0));
    cell.expect("read the bound's cell")
}

fn counted(mint: &mut Mint, state: TaskState, created: u64, count: u32) -> Task {
    let mut task = mint.task(None, state, at(created));
    task.grants_since_step = count;
    task
}

#[test]
fn a_store_of_layout_3_lists_its_tasks_at_the_bound_behind_the_fourth_step() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-layout-3");
    let (index, through, limit) = (DueIndex::AtRestartBound, at(u64::MAX), PageLimit::MAX);
    let mut mint = Mint::new();
    let (pending, bound) = (TaskState::Pending, RESTART_BOUND);
    let mut nine = counted(&mut mint, TaskState::Running, AT, bound + 1);
    nine.lease_holder = Some(WorkerId::mint(at(AT), 1).expect("a worker id"));
    nine.lease_expires_at = Some(at(AT + 10));
    let tasks = [
        counted(&mut mint, pending, AT + 30, bound),
        nine,
        counted(&mut mint, pending, AT + 20, u32::MAX),
        counted(&mut mint, pending, AT + 40, bound - 1),
        counted(&mut mint, TaskState::Waiting, AT + 50, bound),
    ];
    let rows: Vec<(Record, u64)> = tasks
        .iter()
        .map(|task| (Record::Task(task.clone()), 1))
        .collect();
    let memory = memory_at(&rows);
    let dir = case.store("whole");
    older_layout(&dir, 3, &rows);
    assert_eq!(layout_number(&dir), (3, 3), "the store stands at layout 3");
    let store = SqliteStore::open(&dir, fixed(AT)).expect("open takes the fourth step");
    assert_eq!(layout_number(&dir), (4, 4), "the store stands at layout 4");
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let cells: Vec<Value> = tasks
        .iter()
        .map(|task| bound_cell(&reader, task.id))
        .collect();
    drop(reader);
    let [eight, nine, most] = [AT + 30, AT + 11, AT + 20].map(time_cell);
    let null = Value::Null;
    let filled = [eight, nine, most, null.clone(), null.clone()];
    assert_eq!(cells, filled, "the bound's cells");
    let due = store.records_due(index, through, None, limit);
    assert_eq!(
        due,
        memory.records_due(index, through, None, limit),
        "the tasks at the bound"
    );
    let keys: Vec<Key> = due
        .expect("the due read answers")
        .iter()
        .map(|row| row.record().key())
        .collect();
    let order = [1, 2, 0].map(|place| Key::Task(tasks[place].id));
    assert_eq!(keys, order, "the three tasks at the bound in time order");
    let mut claimed = tasks[3].clone();
    claimed.state = TaskState::Running;
    claimed.grants_since_step = bound;
    claimed.lease_holder = Some(WorkerId::mint(at(AT), 2).expect("a worker id"));
    claimed.lease_expires_at = Some(at(AT + 60));
    for target in [&store as &dyn RecordStore, &memory] {
        let put = Transaction::new().put(Record::Task(claimed.clone()), Expect::Version(1));
        target.commit(put).expect("the claim's put lands");
    }
    let due = store.records_due(index, through, None, limit);
    assert_eq!(
        due,
        memory.records_due(index, through, None, limit),
        "after the claim"
    );
    assert_eq!(
        due.map(|rows| rows.len()),
        Ok(4),
        "four tasks at the bound after the claim"
    );
    drop(store);
    let dir = case.store("cut");
    let cut = counted(&mut mint, pending, AT + 25, bound);
    let mut with_cut = rows.clone();
    with_cut.push((Record::Task(cut.clone()), 1));
    older_layout(&dir, 3, &with_cut);
    let edit =
        "UPDATE record SET body = substr(body, 1, length(body) / 2) WHERE kind = ?1 AND key = ?2";
    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    let key = Key::Task(cut.id);
    let changed = writer.execute(edit, params![key.kind().code(), key.to_bytes()]);
    assert_eq!(changed.expect("cut the body"), 1, "the body is cut");
    drop(writer);
    let store = SqliteStore::open(&dir, fixed(AT)).expect("open takes the fourth step");
    assert_eq!(layout_number(&dir), (4, 4), "the store stands at layout 4");
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    assert_eq!(bound_cell(&reader, cut.id), null, "the cut task's cell");
    drop(reader);
    let memory = memory_at(&rows);
    let due = store.records_due(index, through, None, limit);
    assert_eq!(
        due,
        memory.records_due(index, through, None, limit),
        "the three tasks beside the cut"
    );
    assert_eq!(
        due.map(|rows| rows.len()),
        Ok(3),
        "three tasks at the bound beside the cut"
    );
    let damaged = Err(PortError::new(
        PortErrorKind::Unavailable,
        "a stored record is damaged",
    ));
    let claimable = store.records_due(DueIndex::ClaimableFrom, through, None, limit);
    assert_eq!(claimable, damaged, "the claimable read meets the cut body");
    drop(store);
    case.remove();
}

#[test]
fn the_fourth_step_fills_a_cell_only_where_the_body_is_the_row_s_task_at_the_row_s_claimable_time()
{
    const CUT: usize = 70;
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-fill-bound");
    let (index, through, limit) = (DueIndex::AtRestartBound, at(u64::MAX), PageLimit::MAX);
    let mut mint = Mint::new();
    let (by_key, by_count, by_time) = (CUT + 10, CUT + 20, CUT + 30);
    let tasks: Vec<Task> = (0..2 * CUT)
        .map(|_| counted(&mut mint, TaskState::Pending, AT, RESTART_BOUND))
        .collect();
    assert!(
        tasks.is_sorted_by_key(|task| task.id),
        "the tasks stand in key order"
    );
    let mut rows: Vec<(Record, u64)> = tasks
        .iter()
        .map(|task| (Record::Task(task.clone()), 1))
        .collect();
    let source = SourceId::new("source-a").expect("a source");
    let mut twin = mint.event(&source, None, EventStatus::Handled);
    let Ok(Key::Event(id_of_a_task)) =
        Key::from_bytes(RecordKind::Event, &tasks[CUT + 1].id.to_bytes())
    else {
        panic!("a task's 16 bytes are an event's id");
    };
    twin.id = id_of_a_task;
    let twin = Record::Event(twin);
    rows.push((twin.clone(), 1));
    let mut below = tasks[by_count].clone();
    below.grants_since_step = RESTART_BOUND - 1;
    let filled = |place: usize| place >= CUT && ![by_key, by_count, by_time].contains(&place);
    let expected: Vec<Value> = (0..tasks.len())
        .map(|place| {
            if filled(place) {
                time_cell(AT)
            } else {
                Value::Null
            }
        })
        .collect();
    let listed: Vec<Key> = (0..tasks.len())
        .filter(|place| filled(*place))
        .map(|place| Key::Task(tasks[place].id))
        .collect();
    let first = Key::Task(tasks[CUT].id);
    let cut =
        "UPDATE record SET body = substr(body, 1, length(body) / 2) WHERE kind = ?1 AND key < ?2";
    for (name, layout) in [("three", 3), ("two", 2)] {
        let dir = case.store(name);
        older_layout(&dir, layout, &rows);
        let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
        let changed = writer.execute(cut, params![first.kind().code(), first.to_bytes()]);
        assert_eq!(
            changed.expect("cut the bodies"),
            CUT,
            "the first {CUT} bodies are cut"
        );
        let edits = [
            (
                by_key,
                "body",
                encode(&Record::Task(tasks[0].clone())).expect("the task encodes"),
            ),
            (
                by_count,
                "body",
                encode(&Record::Task(below.clone())).expect("the task encodes"),
            ),
            (by_time, "claimable_from", (AT + 1).to_be_bytes().to_vec()),
        ];
        for (place, column, cell) in edits {
            let key = Key::Task(tasks[place].id);
            let sql = format!("UPDATE record SET {column} = ?1 WHERE kind = ?2 AND key = ?3");
            let changed = writer.execute(&sql, params![cell, key.kind().code(), key.to_bytes()]);
            assert_eq!(changed.expect("edit a row"), 1, "{column} of row {place}");
        }
        drop(writer);
        let from = i64::from(layout);
        assert_eq!(layout_number(&dir), (from, from), "the store's layout");
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open takes the fourth step");
        assert_eq!(
            layout_number(&dir),
            (4, 4),
            "a store of layout {layout} stands at layout 4"
        );
        let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
        let cells: Vec<Value> = tasks
            .iter()
            .map(|task| bound_cell(&reader, task.id))
            .collect();
        assert_eq!(
            index_cells(&reader, &twin.key()),
            layout_2_cells(&twin),
            "an event whose key holds a filled task's bytes keeps its cells in a store of layout {layout}"
        );
        drop(reader);
        assert_eq!(
            cells, expected,
            "the bound's cells of a store of layout {layout}"
        );
        let page = store
            .records_due(index, through, None, limit)
            .expect("the first page answers");
        let last = page.last().expect("the first page holds a row");
        let cursor = (at(AT), last.record().key());
        let rest = store
            .records_due(index, through, Some(&cursor), limit)
            .expect("the second page answers");
        let keys: Vec<Key> = page
            .iter()
            .chain(&rest)
            .map(|row| row.record().key())
            .collect();
        assert_eq!(
            (page.len(), &keys),
            (limit.get(), &listed),
            "the tasks whose cells the fill wrote in a store of layout {layout}, over two pages"
        );
        drop(store);
    }
    case.remove();
}

const PENDING: usize = 70;

#[test]
fn a_page_of_pending_events_costs_alike_after_ten_times_the_pending_events() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-pending");
    let mut mint = Mint::new();
    let source = SourceId::new("source-a").expect("a source");
    let entry = IndexEntry::PendingSource(source.clone());
    let short = PageLimit::new(TAIL).expect("a limit in range");
    let mut measured = Vec::new();
    for (name, count) in [("a", PENDING), ("b", 10 * PENDING)] {
        let dir = case.store(name);
        let events: Vec<Record> = (0..count)
            .map(|_| {
                let task = mint.task_id();
                Record::Event(mint.event(&source, Some(task), EventStatus::Pending))
            })
            .collect();
        let memory = InMemoryRecordStore::new();
        let store = SqliteStore::create(&dir, fixed(AT)).expect("create");
        for chunk in events.chunks(PageLimit::MAX.get()) {
            for target in [&memory as &dyn RecordStore, &store] {
                let transaction = chunk
                    .iter()
                    .fold(Transaction::new(), |transaction, record| {
                        transaction.put(record.clone(), Expect::Absent)
                    });
                target.commit(transaction).expect("the events land");
            }
        }
        drop(store);
        let keys = keys_under(&memory, &entry);
        assert_eq!(keys.len(), count, "store {name} holds its pending events");
        let Key::Event(deep) = keys[count - TAIL - 1] else {
            panic!("a pending event's key is an event's");
        };
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let operations = count_operations(&mut connection);
        let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
        let mut costs = Vec::new();
        for (after, limit) in [(None, short), (Some(deep), PageLimit::MAX)] {
            let cursor = after.map(Key::Event);
            operations.store(0, Ordering::Relaxed);
            let rows = store.records_with(&entry, cursor.as_ref(), limit);
            costs.push(operations.swap(0, Ordering::Relaxed));
            let listed = store.pending_of(&source, after, limit);
            costs.push(operations.swap(0, Ordering::Relaxed));
            let expected = memory.records_with(&entry, cursor.as_ref(), limit);
            assert_eq!(rows, expected, "store {name}: records_with after {after:?}");
            let expected = memory.pending_of(&source, after, limit);
            assert_eq!(listed, expected, "store {name}: pending_of after {after:?}");
            let rows = listed.expect("the listing answers").len();
            assert_eq!(rows, TAIL, "store {name}: the page holds {TAIL} events");
        }
        measured.push(costs);
    }
    eprintln!(
        "engine operations at {PENDING} and {} pending events: {measured:?}",
        10 * PENDING
    );
    for (read, (a, b)) in measured[0].iter().zip(&measured[1]).enumerate() {
        assert!(
            *a > 0 && *b > 0,
            "read {read} costs engine operations: {a}, {b}"
        );
        assert!(
            a.abs_diff(*b) <= SLACK,
            "read {read} costs alike after ten times the pending events: {a}, {b}"
        );
    }
    case.remove();
}

/// `rchar` counts the bytes the calling thread reads.
#[cfg(target_os = "linux")]
fn read_bytes() -> u64 {
    let path = "/proc/thread-self/io";
    let io = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("the host counts a thread's read bytes in {path}: {error}"));
    let count = io.lines().find_map(|line| line.strip_prefix("rchar: "));
    let count = count.and_then(|count| count.parse().ok());
    count.unwrap_or_else(|| panic!("{path} holds an rchar line"))
}

#[cfg(target_os = "linux")]
#[test]
fn a_page_of_pending_events_reads_no_body() {
    const SUBJECTS: usize = 65_280;
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "indexed-large");
    let mut mint = Mint::new();
    let source = SourceId::new("source-a").expect("a source");
    let entry = IndexEntry::PendingSource(source.clone());
    let page = PageLimit::new(TAIL).expect("a limit in range");
    let mut counts = Vec::new();
    for (name, subjects) in [("small", 0), ("large", SUBJECTS)] {
        let dir = case.store(name);
        let events: Vec<Event> = (0..TAIL)
            .map(|_| {
                let mut event = mint.event(&source, None, EventStatus::Pending);
                event.subjects = (0..subjects).map(|_| mint.subject_id()).collect();
                event
            })
            .collect();
        let body = encode(&Record::Event(events[0].clone())).expect("the event encodes");
        let store = SqliteStore::create(&dir, fixed(AT)).expect("create");
        let transaction = events
            .iter()
            .fold(Transaction::new(), |transaction, event| {
                transaction.put(Record::Event(event.clone()), Expect::Absent)
            });
        store.commit(transaction).expect("the events land");
        drop(store);
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let before = read_bytes();
        let listed = store.pending_of(&source, None, page);
        let listing = read_bytes() - before;
        let expected: Vec<PendingEvent> = events.iter().map(PendingEvent::of).collect();
        assert_eq!(
            listed,
            Ok(expected.clone()),
            "the {name} store lists its events"
        );
        drop(store);
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let before = read_bytes();
        let listed = store.pending_of(&source, Some(events[0].id), page);
        let continued = read_bytes() - before;
        let suffix = Ok(expected[1..].to_vec());
        assert_eq!(
            listed, suffix,
            "the {name} store lists the events behind the first"
        );
        drop(store);
        let store = SqliteStore::open(&dir, fixed(AT)).expect("open");
        let before = read_bytes();
        let rows = store.records_with(&entry, None, page);
        let by_entry = read_bytes() - before;
        assert_eq!(
            rows.map(|rows| rows.len()),
            Ok(TAIL),
            "the {name} store answers its page"
        );
        drop(store);
        counts.push((body.len(), listing, continued, by_entry));
    }
    eprintln!("bodies, bytes read by the two pending_of pages and by records_with: {counts:?}");
    let [
        (_, small, small_continued, small_rows),
        (large_body, large, large_continued, large_rows),
    ] = counts[..]
    else {
        panic!("two stores");
    };
    let five = u64::try_from(TAIL * large_body).expect("a small count");
    assert!(
        large_rows >= small_rows + five,
        "records_with reads five large bodies more: {large_rows} against {small_rows}"
    );
    assert!(
        large <= small + 64 * 1024,
        "pending_of reads no large body: {large} against {small}"
    );
    assert!(
        large_continued <= small_continued + 64 * 1024,
        "pending_of behind a cursor reads no large body: {large_continued} against {small_continued}"
    );
    case.remove();
}
