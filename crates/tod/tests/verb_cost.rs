//! The test measures record-store port calls per kernel verb.
#![cfg(feature = "store-sqlite")]

#[path = "../../tod-store-sqlite/tests/scratch/mod.rs"]
mod scratch;

#[path = "verb_cost/model_path.rs"]
mod model_path;

#[path = "verb_cost/waking_reads.rs"]
mod waking_reads;

#[path = "verb_cost/sweep_reads.rs"]
mod sweep_reads;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rusqlite::Connection;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, Key, Operation,
    OperationId, OperationState, Position, Receipt, RunId, Scope, ScopeId, Serves, SourceCursor,
    SourceId, Statement, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, Question, SettleOutcome, Settlement, Step, StepEnd, ToolRequest, WaitRequest,
};
use tod_kernel::{Kernel, RunLimits, Worker};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;
const LATE: u64 = AT + 1_000_000_000;
const N: usize = 128;
const SLACK: u64 = 64;
const PAGE: PageLimit = PageLimit::MAX;
const TIMED: usize = 21;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

/// `Counted` counts the calls routed through `call()`; `max_version()` queries `inner` directly.
struct Counted {
    inner: SqliteStore,
    calls: Arc<AtomicU64>,
    rows: Arc<AtomicU64>,
}

type Row = Result<Option<Versioned>, PortError>;
type Page = Result<Vec<Versioned>, PortError>;

impl Counted {
    fn call(&self) -> &SqliteStore {
        self.calls.fetch_add(1, Ordering::Relaxed);
        &self.inner
    }

    fn one(&self, row: Row) -> Row {
        let found = row.as_ref().is_ok_and(Option::is_some);
        self.rows.fetch_add(u64::from(found), Ordering::Relaxed);
        row
    }

    fn page(&self, rows: Page) -> Page {
        let len = rows.as_ref().map_or(0, Vec::len);
        self.rows.fetch_add(len as u64, Ordering::Relaxed);
        rows
    }
}

impl RecordStore for Counted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }
    fn now(&self) -> Result<Timestamp, PortError> {
        self.call().now()
    }
    fn get(&self, key: &Key) -> Row {
        self.one(self.call().get(key))
    }
    fn scan(&self, kind: RecordKind) -> Page {
        self.page(self.call().scan(kind))
    }
    fn event_by_delivery(&self, delivery: &DeliveryId) -> Row {
        self.one(self.call().event_by_delivery(delivery))
    }
    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.call().pending_event_summary(source)
    }
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Page {
        let rows = self.call();
        self.page(rows.pending_events_by_correlation(correlation, after, limit))
    }
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.call().open_waits_of_task(task, after, limit))
    }
    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
        self.page(self.call().records_with(entry, after, limit))
    }
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.call().records_due(index, through, after, limit))
    }
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.call().commit(transaction)
    }
}

/// `bytes` counts attempted writes, including payloads that `inner.put` fails to store.
struct Weighed {
    inner: Arc<dyn BlobStore>,
    bytes: Arc<AtomicU64>,
    others: Arc<AtomicU64>,
}

impl BlobStore for Weighed {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.others.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        self.inner.put(compartment, bytes)
    }
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.others.fetch_add(1, Ordering::Relaxed);
        self.inner.get(compartment, hash)
    }
}

struct Polled {
    inner: Arc<dyn Intake>,
    others: Arc<AtomicU64>,
}

impl Intake for Polled {
    fn read(&self, source: &SourceId, from: Position, max: usize) -> Result<Batch, PortError> {
        self.others.fetch_add(1, Ordering::Relaxed);
        self.inner.read(source, from, max)
    }
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.others.fetch_add(1, Ordering::Relaxed);
        self.inner.ack(source, through)
    }
}

/// `calls` counts `RecordStore` calls routed through `Counted::call()`. `rows` counts returned `Versioned`
/// records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cost3 {
    calls: u64,
    rows: u64,
    steps: u64,
    bytes: u64,
    others: u64,
}

#[derive(Clone, Default)]
struct Meter {
    calls: Arc<AtomicU64>,
    rows: Arc<AtomicU64>,
    steps: Arc<AtomicU64>,
    bytes: Arc<AtomicU64>,
    others: Arc<AtomicU64>,
}

impl Meter {
    fn take(&self) -> Cost3 {
        let read = |count: &AtomicU64| count.swap(0, Ordering::Relaxed);
        Cost3 {
            calls: read(&self.calls),
            rows: read(&self.rows),
            steps: read(&self.steps),
            bytes: read(&self.bytes),
            others: read(&self.others),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Elsewhere,
    OwnSource,
    TaskWaits,
    TaskOperations,
    TaskEvents,
    TaskChildren,
    Backlog,
}

const KINDS: [Kind; 7] = [
    Kind::Elsewhere,
    Kind::OwnSource,
    Kind::TaskWaits,
    Kind::TaskOperations,
    Kind::TaskEvents,
    Kind::TaskChildren,
    Kind::Backlog,
];

struct Mint {
    count: u64,
    scope: ScopeId,
    compartment: CompartmentId,
    own: SourceId,
    other: SourceId,
    rows: Vec<Record>,
}

impl Mint {
    fn draw(&mut self) -> (Timestamp, u128) {
        self.count += 1;
        (at(AT + self.count), u128::from(self.count))
    }

    fn task(&mut self, state: TaskState, parent: Option<TaskId>) -> TaskId {
        let (time, draw) = self.draw();
        let id = TaskId::mint(time, draw).expect("an id time inside the id range");
        let mut task = Task::new(id, Serves::Goal, self.scope, self.compartment, at(AT));
        task.state = state;
        task.parent_task = parent;
        self.rows.push(Record::Task(task));
        id
    }

    fn event(&mut self, own: bool, status: EventStatus, task: TaskId) {
        let (time, draw) = self.draw();
        let id = EventId::mint(time, draw).expect("an id time inside the id range");
        let source = if own { &self.own } else { &self.other };
        let key = DeliveryKey::new(&format!("history-{draw}")).expect("a valid key");
        let delivery = DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&draw.to_le_bytes());
        let (scope, compartment) = (self.scope, self.compartment);
        let mut event = Event::new(id, delivery, kind, hash, scope, compartment, at(AT));
        event.status = status;
        event.task = Some(task);
        self.rows.push(Record::Event(event));
    }

    fn wait(&mut self, task: TaskId) {
        let (time, draw) = self.draw();
        let id = CorrelationId::mint(time, draw).expect("an id time inside the id range");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (scope, compartment) = (self.scope, self.compartment);
        let mut wait = Wait::new(id, task, trigger, at(AT), rule, scope, compartment, at(AT));
        wait.state = WaitState::Completed;
        self.rows.push(Record::Wait(wait));
    }

    fn operation(&mut self, task: TaskId) {
        let (_, draw) = self.draw();
        let destination = DestinationId::new(&format!("history-{draw}")).expect("a valid name");
        let kind = EffectKind::new("send").expect("a valid label");
        let (scope, home) = (self.scope, self.compartment);
        let id = OperationId::derive(home, task, Serves::Goal, &kind, &destination);
        let hash = ContentHash::of(&draw.to_le_bytes());
        let mut operation = Operation::new(id, task, hash, destination, scope, home, at(AT));
        operation.state = OperationState::Confirmed;
        operation.receipt = Some(Receipt::new("receipt").expect("a valid receipt"));
        self.rows.push(Record::Operation(operation));
    }

    fn item(&mut self, kind: Kind, tasks: [TaskId; 2]) {
        match kind {
            Kind::Elsewhere => {
                let task = self.task(TaskState::Done, None);
                self.event(false, EventStatus::Handled, task);
                self.wait(task);
                self.operation(task);
            }
            Kind::OwnSource => {
                let task = self.task(TaskState::Done, None);
                self.event(true, EventStatus::Handled, task);
            }
            Kind::TaskWaits => tasks.into_iter().for_each(|task| self.wait(task)),
            Kind::TaskOperations => tasks.into_iter().for_each(|task| self.operation(task)),
            Kind::TaskEvents => {
                for task in tasks {
                    self.event(false, EventStatus::Handled, task);
                }
            }
            Kind::TaskChildren => {
                for task in tasks {
                    self.task(TaskState::Done, Some(task));
                }
            }
            Kind::Backlog => {
                let task = self.task(TaskState::Pending, None);
                self.event(true, EventStatus::Pending, task);
            }
        }
    }

    fn land(&mut self, store: &dyn RecordStore) {
        for chunk in self.rows.chunks(60) {
            let puts = chunk.iter().cloned();
            let transaction = puts.fold(Transaction::new(), |transaction, record| {
                transaction.put(record, Expect::Absent)
            });
            store.commit(transaction).expect("a history commit lands");
        }
        self.rows.clear();
    }
}

struct Measured {
    rows: Vec<(&'static str, Cost3)>,
    scans: Vec<u64>,
    timed: Vec<(&'static str, u128)>,
    listed: (usize, usize),
}

fn median_micros(mut call: impl FnMut()) -> u128 {
    let mut samples = Vec::with_capacity(TIMED);
    for _ in 0..TIMED {
        let started = Instant::now();
        call();
        samples.push(started.elapsed().as_micros());
    }
    samples.sort_unstable();
    samples[TIMED / 2]
}

fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a valid source")
}

fn arrival(key: &str) -> Arrival {
    let kind = EventKind::new("report").expect("a valid label");
    let key = DeliveryKey::new(key).expect("a valid key");
    Arrival::new(key, kind, Vec::new(), b"payload".to_vec())
}

fn fill(
    dir: &Path,
    clock: &HostClock,
    family: &InMemoryPorts,
    grown: Option<Kind>,
    base: usize,
) -> [TaskId; 2] {
    fill_capped(dir, clock, family, grown, base, 1)
}

fn fill_capped(
    dir: &Path,
    clock: &HostClock,
    family: &InMemoryPorts,
    grown: Option<Kind>,
    base: usize,
    cap_billionths: u64,
) -> [TaskId; 2] {
    let (own, other) = (source("own"), source("other"));
    let scope = scope_id();
    let compartment = CompartmentId::of(scope);
    let made = Arc::new(SqliteStore::create(dir, Arc::clone(clock)).expect("create the store"));
    let authority = Authority::empty()
        .with_read(compartment)
        .with_publish(tracker());
    let budget = Budget::capped_at(Cost::from_billionths(cap_billionths));
    let cursor = |source: &SourceId| {
        let cursor = SourceCursor::new(source.clone(), 60_000, scope, compartment, at(AT));
        Record::SourceCursor(cursor)
    };
    let scope_row = Scope::new(scope, authority, budget, compartment, at(AT));
    let first = Transaction::new()
        .put(Record::Scope(scope_row), Expect::Absent)
        .put(cursor(&own), Expect::Absent)
        .put(cursor(&other), Expect::Absent);
    made.commit(first).expect("the scope and the cursors land");
    for key in ["seed-0", "seed-1"] {
        family.intake().push(&own, arrival(key));
    }
    let ports = Ports {
        record_store: made.clone(),
        ..family.ports()
    };
    let worker = WorkerId::mint(at(LATE), 1).expect("an id time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let seeded = kernel.intake(&own, 2).expect("the seed intake");
    assert_eq!(seeded.stored.len(), 2, "both seed events are stored");
    let tasks = [0, 1].map(|n| {
        let bound = kernel.bind(seeded.stored[n]).expect("bind a seed event");
        bound.expect("a task for the seed event")
    });
    let mut mint = Mint {
        count: 1,
        scope,
        compartment,
        own,
        other,
        rows: Vec::new(),
    };
    for kind in KINDS {
        let items = if grown == Some(kind) { 10 * base } else { base };
        for _ in 0..items {
            mint.item(kind, tasks);
        }
    }
    mint.land(&*made);
    tasks
}

fn scope_id() -> ScopeId {
    ScopeId::mint(at(AT), 1).expect("an id time inside the id range")
}

fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a valid name")
}

fn wait_at(draw: u128, deadline: u64) -> WaitRequest {
    let id = CorrelationId::mint(at(LATE), draw).expect("an id time inside the id range");
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    WaitRequest::new(id, trigger, at(deadline), rule)
}

fn counted(dir: &Path, clock: &HostClock, family: &InMemoryPorts) -> (Meter, Arc<Counted>, Ports) {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    let meter = Meter::default();
    let steps = Arc::clone(&meter.steps);
    let count = move || {
        steps.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    let inner =
        SqliteStore::from_connection(connection, Arc::clone(clock)).expect("open the store");
    let store = Arc::new(Counted {
        inner,
        calls: Arc::clone(&meter.calls),
        rows: Arc::clone(&meter.rows),
    });
    let held = family.ports();
    let blob_store = Arc::new(Weighed {
        inner: Arc::clone(&held.blob_store),
        bytes: Arc::clone(&meter.bytes),
        others: Arc::clone(&meter.others),
    });
    let intake = Arc::new(Polled {
        inner: Arc::clone(&held.intake),
        others: Arc::clone(&meter.others),
    });
    let ports = Ports {
        record_store: store.clone(),
        blob_store,
        intake,
        ..held
    };
    (meter, store, ports)
}

/// Read timings use a separate connection to keep SQLite step-counting overhead out of the medians.
fn time_reads(
    dir: &Path,
    clock: &HostClock,
    family: &InMemoryPorts,
    task: TaskId,
) -> Vec<(&'static str, u128)> {
    let plain = Arc::new(SqliteStore::open(dir, Arc::clone(clock)).expect("open the store"));
    let ports = Ports {
        record_store: plain.clone(),
        ..family.ports()
    };
    let worker = WorkerId::mint(at(LATE), 3).expect("an id time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let own = source("own");
    let entry = IndexEntry::PendingSource(own.clone());
    let reconcile = median_micros(|| kernel.reconcile_task(task).expect("reconcile_task"));
    let wake = median_micros(|| drop(kernel.wake_context(task).expect("wake_context")));
    let page = median_micros(|| {
        let rows = plain.records_with(&entry, None, PAGE);
        assert_eq!(rows.map(|rows| rows.len()), Ok(PAGE.get()), "a full page");
    });
    let listing = median_micros(|| drop(kernel.pending_events(&own).expect("pending_events")));
    vec![
        ("reconcile_task", reconcile),
        ("wake_context", wake),
        ("a page of the source's pending events", page),
        ("pending_events", listing),
    ]
}

fn run(case: &mut Scratch, name: &str, grown: Option<Kind>) -> Measured {
    let dir = case.store(name);
    let now = Arc::new(AtomicU64::new(LATE));
    let reading = Arc::clone(&now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, other_task] = fill(&dir, &clock, &family, grown, N);
    let own = source("own");
    for n in 0..8 {
        family.intake().push(&own, arrival(&format!("new-{n}")));
    }
    let mut timed = time_reads(&dir, &clock, &family, task);

    let (meter, store, ports) = counted(&dir, &clock, &family);
    let worker = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
    let kernel = Kernel::new(ports.clone(), worker);
    meter.take();

    let mut rows = Vec::new();
    let mut note = |name: &'static str| rows.push((name, meter.take()));

    let taken = kernel.intake(&own, 8).expect("intake");
    assert_eq!(taken.stored.len(), 8, "the chunk's eight events are stored");
    note("intake of 8");
    let bound = kernel.bind(taken.stored[0]).expect("bind");
    assert!(bound.is_some(), "bind makes a task");
    note("bind");
    let work = kernel.next_work(PAGE).expect("next_work");
    assert_eq!(work.claimable.len(), PAGE.get(), "a full page of tasks");
    note("next_work");
    let lease = kernel.claim(task).expect("claim");
    note("claim");
    kernel.reconcile_task(task).expect("reconcile_task");
    note("reconcile_task");
    let context = kernel.wake_context(task).expect("wake_context");
    note("wake_context");
    let listed = (context.waits.len(), context.operations.len());
    let [event] = context.pending_events[..] else {
        panic!("the task wakes with {:?}", context.pending_events);
    };
    let run_id = RunId::mint(at(LATE), 1).expect("an id time inside the id range");
    kernel.begin_run(&lease, run_id, &[]).expect("begin_run");
    note("begin_run");

    let lease = kernel.renew(&lease).expect("renew");
    note("renew");
    let kind = EffectKind::new("send").expect("a valid label");
    let effect = EffectRequest::new(kind, tracker(), b"payload".to_vec());
    let operation = kernel
        .request_effect(&lease, effect)
        .expect("request_effect");
    note("request_effect");
    let sent = kernel.dispatch(&lease, operation);
    assert_eq!(sent, Ok(OperationState::Confirmed), "dispatch");
    note("dispatch");
    kernel.read(task, &Key::Event(event)).expect("read");
    note("read");
    let kind = EffectKind::new("note").expect("a valid label");
    let home = CompartmentId::of(scope_id());
    let second = OperationId::derive(home, task, Serves::Goal, &kind, &tracker());
    let effect = EffectRequest::new(kind, tracker(), b"second".to_vec());
    let onward = Step::new(Vec::new(), Vec::new(), vec![effect], StepEnd::Continue);
    kernel
        .commit_step(&lease, onward)
        .expect("the continuing step");
    note("commit_step, continue with an effect");
    let sent = kernel.dispatch(&lease, second);
    assert_eq!(sent, Ok(OperationState::Confirmed), "the step's effect");
    note("dispatch of the step's effect");
    let hold = CorrelationId::mint(at(LATE), 21).expect("an id time inside the id range");
    let amount = Cost::from_billionths(1);
    kernel
        .reserve_spend(&lease, hold, amount)
        .expect("reserve_spend");
    note("reserve_spend");
    kernel
        .settle_spend(scope_id(), hold, amount)
        .expect("settle_spend");
    note("settle_spend");
    let (first, second) = (wait_at(11, LATE + 1_000), wait_at(12, LATE + 1_000));
    let (first_id, second_id) = (first.correlation_id, second.correlation_id);
    let registered = kernel.register_wait(&lease, first);
    assert_eq!(registered, Ok(WaitState::Open), "register_wait");
    note("register_wait");
    let park = Step::new(vec![event], vec![second], Vec::new(), StepEnd::Park);
    kernel.commit_step(&lease, park).expect("the parking step");
    note("commit_step, park");
    now.fetch_add(2_000, Ordering::Relaxed);
    for (name, id) in [
        ("settle_wait, task waiting", first_id),
        ("settle_wait, task pending", second_id),
    ] {
        let settled = kernel.settle_wait(id, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled), "{name}");
        note(name);
    }
    let lease = kernel.claim(task).expect("the second claim");
    note("claim after the park");
    let job = kernel
        .run_tool(&lease, ToolRequest::new(vec![COMMAND_V1]))
        .expect("run_tool");
    note("run_tool");
    let jobs = kernel.jobs(task).expect("jobs");
    assert_eq!(jobs.len(), 1, "the open job is listed");
    note("jobs");
    let done = arrival("done").with_correlation_id(job);
    family.intake().push(&own, done);
    let ended = kernel.intake(&own, 1).expect("the job's completion");
    assert_eq!(ended.stored.len(), 1, "the job's completion is stored");
    let completion = Settlement::Completion(ended.stored[0]);
    let settled = kernel.settle_wait(job, completion);
    assert_eq!(settled, Ok(SettleOutcome::Settled), "the job's completion");
    meter.take();
    let question = Question::new(Statement::new("proceed").expect("a valid statement"));
    let asked = kernel.ask_person(&lease, question).expect("ask_person");
    note("ask_person");
    let answer = arrival("answer").with_correlation_id(asked);
    family.intake().push(&own, answer);
    let answered = kernel.intake(&own, 1).expect("the answer's intake");
    assert_eq!(answered.stored.len(), 1, "the answer is stored");
    note("intake of a completion");
    let completion = Settlement::Completion(answered.stored[0]);
    let settled = kernel.settle_wait(asked, completion);
    assert_eq!(settled, Ok(SettleOutcome::Settled), "the completion");
    note("settle_wait, completion");
    let finish = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
    kernel
        .commit_step(&lease, finish)
        .expect("the finishing step");
    note("commit_step, finish");
    kernel.cancel_task(other_task).expect("cancel_task");
    note("cancel_task");
    kernel.intake_health(&own).expect("intake_health");
    note("intake_health");
    let pending = kernel.pending_events(&own).expect("pending_events");
    assert!(pending.len() >= N, "the backlog is pending");
    note("pending_events");
    kernel.status().expect("status");
    note("status");
    kernel.raise_alerts(&own).expect("raise_alerts");
    note("raise_alerts");
    let runner = Arc::new(InMemoryRunner::default());
    let limits = RunLimits::new(8, 60_000, PAGE);
    let mut seat = Worker::new(ports, runner, vec![own.clone()], limits).expect("a worker");
    meter.take();
    seat.take_in();
    note("take_in, first pass");
    seat.take_in();
    note("take_in, second pass");
    let plain = SqliteStore::open(&dir, clock).expect("open the store");
    let ports = Ports {
        record_store: Arc::new(plain),
        ..family.ports()
    };
    let runner = Arc::new(InMemoryRunner::default());
    let mut idle = Worker::new(ports, runner, vec![own], limits).expect("a worker");
    idle.take_in();
    let pass = median_micros(|| {
        idle.take_in();
    });
    timed.push(("take_in", pass));
    meter.take();

    let kinds = [
        RecordKind::Event,
        RecordKind::Task,
        RecordKind::Wait,
        RecordKind::Operation,
    ];
    let scans = kinds.map(|kind| {
        store.scan(kind).expect("the control scan answers");
        meter.take().steps
    });
    Measured {
        rows,
        scans: scans.to_vec(),
        timed,
        listed,
    }
}

/// Each listed verb call has a cost that grows with the number of rows of the corresponding `Kind`.
const GROWS: &[(&str, Kind)] = &[
    ("wake_context", Kind::TaskWaits),
    ("begin_run", Kind::TaskWaits),
    ("reconcile_task", Kind::TaskOperations),
    ("wake_context", Kind::TaskOperations),
    ("begin_run", Kind::TaskOperations),
    ("commit_step, finish", Kind::TaskOperations),
    ("cancel_task", Kind::TaskChildren),
    ("intake_health", Kind::Backlog),
    ("pending_events", Kind::Backlog),
    ("status", Kind::Backlog),
    ("raise_alerts", Kind::Backlog),
    ("take_in, first pass", Kind::Backlog),
    ("take_in, second pass", Kind::Backlog),
];

#[test]
fn a_verb_costs_alike_after_ten_times_the_rows_outside_its_answer() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost");
    let base = run(&mut case, "base", None);
    println!("verb_cost: base: context lists {:?}", base.listed);
    for (verb, micros) in &base.timed {
        println!("verb_cost: base: {verb}: median {micros} us of {TIMED}");
    }
    let mut grows = Vec::new();
    for (n, kind) in KINDS.into_iter().enumerate() {
        let grown = run(&mut case, &format!("grown-{n}"), Some(kind));
        assert_eq!(
            grown.rows.len(),
            base.rows.len(),
            "{kind:?}: the same calls"
        );
        for ((verb, a), (_, b)) in base.rows.iter().zip(&grown.rows) {
            println!(
                "verb_cost: {kind:?}: {verb}: calls {} -> {}, rows {} -> {}, steps {} -> {}, blob bytes {} -> {}, other port calls {} -> {}",
                a.calls,
                b.calls,
                a.rows,
                b.rows,
                a.steps,
                b.steps,
                a.bytes,
                b.bytes,
                a.others,
                b.others
            );
            let ports = a.calls == b.calls && a.rows == b.rows && a.others == b.others;
            let alike = ports && a.steps.abs_diff(b.steps) <= SLACK && a.bytes == b.bytes;
            if !alike {
                grows.push((*verb, kind));
            }
        }
        println!(
            "verb_cost: {kind:?}: scans of events, tasks, waits, operations: {:?} -> {:?}",
            base.scans, grown.scans
        );
        let control = base.scans.iter().zip(&grown.scans);
        assert!(
            control.clone().any(|(a, b)| *b > a + SLACK),
            "{kind:?}: a scan grows past the slack with the rows"
        );
        println!("verb_cost: {kind:?}: context lists {:?}", grown.listed);
        for ((verb, a), (_, b)) in base.timed.iter().zip(&grown.timed) {
            println!("verb_cost: {kind:?}: {verb}: median {a} us -> {b} us of {TIMED}");
        }
    }
    assert_eq!(grows, GROWS, "the cells that grow with the rows");
    case.remove();
}

const WAKES: usize = 257;
/// `PASS[i]` labels the kernel operation measured by `wakes[wake][i]`.
const PASS: [&str; 5] = [
    "claim",
    "reconcile_task",
    "wake_context",
    "jobs",
    "begin_run",
];
/// A checkpoint line of a wait that timed out holds 47 bytes: the kind word, the id's 32 digits, the state's
/// name, two spaces and a line feed.
const LINE: u64 = 4 + 32 + 8 + 3;

#[test]
fn each_wake_lists_every_wait_its_task_settled() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost-life");
    let dir = case.store("life");
    let now = Arc::new(AtomicU64::new(LATE));
    let reading = Arc::clone(&now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, _] = fill(&dir, &clock, &family, None, 0);
    let (meter, _store, ports) = counted(&dir, &clock, &family);
    let worker = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
    let kernel = Kernel::new(ports, worker);
    meter.take();

    let mut wakes = Vec::with_capacity(WAKES);
    for wake in 0..WAKES {
        let lease = kernel.claim(task).expect("claim");
        let claimed = meter.take();
        kernel.reconcile_task(task).expect("reconcile_task");
        let reconciled = meter.take();
        let context = kernel.wake_context(task).expect("wake_context");
        let read = meter.take();
        assert_eq!(
            context.waits.len(),
            wake,
            "wake {wake} lists each settled wait"
        );
        let jobs = kernel.jobs(task).expect("jobs");
        assert!(jobs.is_empty(), "wake {wake} finds each job settled");
        let listed = meter.take();
        let draw = 1_000 + wake as u128;
        let run = RunId::mint(at(LATE), draw).expect("an id time inside the id range");
        kernel.begin_run(&lease, run, &[]).expect("begin_run");
        wakes.push([claimed, reconciled, read, listed, meter.take()]);
        let deadline = now.load(Ordering::Relaxed) + 1_000;
        let wait = wait_at(draw, deadline);
        let id = wait.correlation_id;
        let park = Step::new(
            context.pending_events,
            vec![wait],
            Vec::new(),
            StepEnd::Park,
        );
        kernel.commit_step(&lease, park).expect("the parking step");
        now.fetch_add(2_000, Ordering::Relaxed);
        let settled = kernel.settle_wait(id, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled), "wake {wake}");
        meter.take();
    }

    let sum = |costs: &[Cost3]| Cost3 {
        calls: costs.iter().map(|cost| cost.calls).sum(),
        rows: costs.iter().map(|cost| cost.rows).sum(),
        steps: costs.iter().map(|cost| cost.steps).sum(),
        bytes: costs.iter().map(|cost| cost.bytes).sum(),
        others: costs.iter().map(|cost| cost.others).sum(),
    };
    let passes: Vec<Cost3> = wakes.iter().map(|wake| sum(wake)).collect();
    for (wake, (pass, verbs)) in passes.iter().zip(&wakes).enumerate() {
        if wake % 64 == 0 {
            println!(
                "verb_cost: wake {wake}: calls {}, rows {}, steps {}, checkpoint bytes {}",
                pass.calls, pass.rows, pass.steps, pass.bytes
            );
            for (verb, cost) in PASS.iter().zip(verbs) {
                println!(
                    "verb_cost: wake {wake}: {verb}: calls {}, rows {}, steps {}",
                    cost.calls, cost.rows, cost.steps
                );
            }
        }
        let lines = wake.max(1) as u64;
        assert_eq!(pass.bytes, LINE * lines, "the checkpoint of wake {wake}");
    }
    let (first, last) = (passes[0], passes[WAKES - 1]);
    assert!(last.steps > first.steps + SLACK, "the last wake reads more");
    let whole = sum(&passes);
    println!(
        "verb_cost: {WAKES} wakes: calls {}, rows {}, steps {}, checkpoint bytes {}",
        whole.calls, whole.rows, whole.steps, whole.bytes
    );
    for (nth, verb) in PASS.iter().enumerate() {
        let of_verb: Vec<Cost3> = wakes.iter().map(|wake| wake[nth]).collect();
        let cost = sum(&of_verb);
        println!(
            "verb_cost: {WAKES} wakes: {verb}: calls {}, rows {}, steps {}",
            cost.calls, cost.rows, cost.steps
        );
    }
    println!(
        "verb_cost: {WAKES} wakes at the first wake's cost: calls {}, rows {}, steps {}, checkpoint bytes {}",
        first.calls * WAKES as u64,
        first.rows * WAKES as u64,
        first.steps * WAKES as u64,
        first.bytes * WAKES as u64
    );
    case.remove();
}
