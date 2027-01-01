#![cfg(feature = "store-sqlite")]

#[path = "../../tod-store-sqlite/tests/scratch/mod.rs"]
mod scratch;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, TaskRow, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Alert, Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus, Hold, Key, PayloadRef, RunId,
    Scope, ScopeId, Serves, SourceCursor, SourceId, Spend, Task, TaskId, TaskState, Timestamp,
    TraceEntry, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_kernel::{
    CALL_BOUND_MS, CancelOutcome, EndCause, Kernel, KernelError, PassKind, RunLimits, Worker,
};
use tod_store_sqlite::{FILE_NAME, SqliteStore};

const BEGAN: u64 = 1_700_000_000_000;
const NOW: u64 = BEGAN + 100_000;
const FULL: PageLimit = PageLimit::MAX;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn id(n: u64) -> TaskId {
    TaskId::mint(at(BEGAN + n), u128::from(n)).expect("a task id")
}

fn event_id(n: u64) -> EventId {
    EventId::mint(at(BEGAN + n), u128::from(n)).expect("an event id")
}

fn home_scope() -> Scope {
    let id = ScopeId::mint(at(BEGAN), 1).expect("a scope id");
    let own = CompartmentId::of(id);
    let budget = Budget::capped_at(Cost::from_billionths(1_000));
    Scope::new(
        id,
        Authority::empty().with_read(own),
        budget,
        own,
        at(BEGAN),
    )
}

fn source() -> SourceId {
    SourceId::new("intake").expect("a source")
}

fn held<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broken {
    Newer,
    Short,
    Longer,
}

const FORMS: [Broken; 3] = [Broken::Newer, Broken::Short, Broken::Longer];

impl Broken {
    fn of(self, mut body: Vec<u8>) -> Vec<u8> {
        match self {
            Self::Newer => body[0] = u8::try_from(RecordKind::Task.level().get()).unwrap() + 1,
            Self::Short => drop(body.pop()),
            Self::Longer => body.push(0),
        }
        body
    }
}

type Cursor = Option<(Timestamp, Key)>;
type Hook = Box<dyn FnOnce() + Send>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failing {
    Tasks,
    Work,
}

#[derive(Default)]
struct Watch {
    cursors: Vec<Cursor>,
    failing: Option<(Failing, PortErrorKind)>,
    before_commit: Option<Hook>,
}

struct Watched {
    inner: Arc<SqliteStore>,
    watch: Arc<Mutex<Watch>>,
}

impl Watched {
    fn fails(&self, read: Failing) -> Result<(), PortError> {
        match held(&self.watch).failing {
            Some((failing, kind)) if failing == read => {
                Err(PortError::new(kind, "the case's fault"))
            }
            _ => Ok(()),
        }
    }
}

impl RecordStore for Watched {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        RecordStore::now(&*self.inner)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.fails(Failing::Work)?;
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.fails(Failing::Work)?;
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        self.fails(Failing::Tasks)?;
        self.inner.task_row(task)
    }

    fn due_tasks(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<(Timestamp, TaskRow)>, PortError> {
        held(&self.watch).cursors.push(after.cloned());
        self.fails(Failing::Tasks)?;
        self.inner.due_tasks(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let hook = held(&self.watch).before_commit.take();
        if let Some(hook) = hook {
            hook();
        }
        self.inner.commit(transaction)
    }
}

struct Root {
    scratch: scratch::Scratch,
    dir: PathBuf,
    store: Arc<SqliteStore>,
    watch: Arc<Mutex<Watch>>,
    runner: Arc<InMemoryRunner>,
    submitted: Arc<Mutex<Vec<TaskId>>>,
    parks: Arc<Mutex<BTreeMap<TaskId, WaitRequest>>>,
}

struct Peer(Option<WaitRequest>);

impl ScriptedPeer for Peer {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.0.take().map_or(PeerMove::Exit, |wait| {
            let step = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
            PeerMove::Ask(RunRequest::CommitStep(step))
        })
    }
}

impl Root {
    fn new(name: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let mut scratch = scratch::Scratch::new(parent, name);
        let dir = scratch.store("records");
        let now = Arc::new(|| at(NOW));
        let store = Arc::new(SqliteStore::create(&dir, now).expect("a store"));
        let (runner, submitted) = (InMemoryRunner::default(), Arc::default());
        let parks: Arc<Mutex<BTreeMap<_, _>>> = Arc::default();
        let (log, waits) = (Arc::clone(&submitted), Arc::clone(&parks));
        runner.on_submit(Box::new(move |task| {
            held::<Vec<TaskId>>(&log).push(task);
            Box::new(Peer(held(&waits).remove(&task)))
        }));
        let root = Self {
            scratch,
            dir,
            store,
            watch: Arc::default(),
            runner: Arc::new(runner),
            submitted,
            parks,
        };
        root.put(Record::Scope(home_scope()));
        root
    }
}

impl Root {
    fn put(&self, record: Record) {
        let put = Transaction::new().put(record, Expect::Absent);
        self.store.commit(put).expect("a new row");
    }

    fn made(n: u64) -> Task {
        let scope = home_scope();
        Task::new(
            id(n),
            Serves::Goal,
            scope.id,
            scope.compartment,
            at(BEGAN + n),
        )
    }

    fn task(&self, n: u64) -> TaskId {
        self.put(Record::Task(Self::made(n)));
        id(n)
    }

    fn bound(n: u64) -> Task {
        Task {
            state: TaskState::Running,
            grants_since_step: RESTART_BOUND,
            lease_holder: WorkerId::mint(at(BEGAN), 77),
            lease_expires_at: Some(at(BEGAN + n)),
            ..Self::made(n)
        }
    }

    fn event(&self, n: u64, task: TaskId) -> EventId {
        self.arrives(n, Some(task), None)
    }

    fn arrives(&self, n: u64, task: Option<TaskId>, wait: Option<CorrelationId>) -> EventId {
        let scope = home_scope();
        let (key, kind) = (format!("d-{n}"), EventKind::new("feed.mail"));
        let key = DeliveryKey::new(&key).expect("a key");
        let (payload, home) = (ContentHash::of(b""), scope.compartment);
        let mut event = Event::new(
            event_id(n),
            DeliveryId::new(source(), key),
            kind.expect("a kind"),
            payload,
            scope.id,
            home,
            at(BEGAN + n),
        );
        (event.task, event.correlation_id) = (task, wait);
        self.put(Record::Event(event));
        event_id(n)
    }

    fn wait(&self, n: u64, task: TaskId) -> CorrelationId {
        let scope = home_scope();
        let id = CorrelationId::mint(at(BEGAN + n), u128::from(n)).expect("a wait's id");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (due, home) = (at(NOW + 900_000), scope.compartment);
        let wait = Wait::new(id, task, trigger, due, rule, scope.id, home, at(BEGAN + n));
        self.put(Record::Wait(wait));
        id
    }

    fn engine(&self) -> Connection {
        Connection::open(self.dir.join(FILE_NAME)).expect("a connection of the case")
    }

    fn row(&self, task: TaskId) -> (i64, Vec<u8>) {
        let sql = "SELECT version, body FROM record WHERE kind = ?1 AND key = ?2";
        let bound = params![RecordKind::Task.code(), task.to_bytes()];
        let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
        self.engine()
            .query_row(sql, bound, read)
            .expect("the task's row")
    }

    fn breaks(&self, task: TaskId, form: Broken) -> (i64, Vec<u8>) {
        let (version, body) = self.row(task);
        let sql = "UPDATE record SET body = ?1 WHERE kind = ?2 AND key = ?3";
        let bound = params![form.of(body), RecordKind::Task.code(), task.to_bytes()];
        assert_eq!(self.engine().execute(sql, bound), Ok(1));
        assert!(matches!(
            self.store.task_row(task),
            Ok(Some(TaskRow::Undecoded { id, version: 1.. })) if id == task
        ));
        let broken = self.row(task);
        assert_eq!(broken.0, version);
        broken
    }

    fn ports(&self) -> Ports {
        let held = InMemoryPorts::new(0).ports();
        let empty = held.blob_store.put(home_scope().compartment, b"");
        empty.expect("the payload of each event");
        Ports {
            record_store: Arc::new(Watched {
                inner: Arc::clone(&self.store),
                watch: Arc::clone(&self.watch),
            }),
            ..held
        }
    }

    fn kernel(&self) -> Kernel {
        Kernel::new(self.ports(), WorkerId::mint(at(BEGAN), 9).expect("an id"))
    }

    fn worker(&self, page: PageLimit) -> Worker {
        let limits = RunLimits::new(200, 600_000, page);
        let worker = Worker::new(self.ports(), self.runner.clone(), vec![source()], limits);
        worker.expect("a worker")
    }

    fn served(&self, worker: &mut Worker) -> Vec<TaskId> {
        for _ in 0..1_000 {
            if worker.pass().did == PassKind::Idle {
                return std::mem::take(&mut *held(&self.submitted));
            }
        }
        panic!("the worker reads no idle pass")
    }

    fn cursors(&self) -> Vec<Cursor> {
        std::mem::take(&mut held(&self.watch).cursors)
    }

    fn fail(&self, failing: Option<(Failing, PortErrorKind)>) {
        held(&self.watch).failing = failing;
    }

    fn sound(&self) {
        let fault = self.store.fault();
        assert!(fault.is_none(), "{fault:?}");
        let n = NOW - BEGAN;
        self.put(Record::Task(Self::made(n)));
    }

    fn pending(&self, task: TaskId) -> usize {
        let entry = IndexEntry::PendingEventTask(task);
        let rows = self.store.records_with(&entry, None, FULL);
        rows.expect("a read").len()
    }

    fn state(&self, task: TaskId) -> TaskState {
        let row = self.store.get(&Key::Task(task)).expect("a read");
        match row.map(Versioned::into_record) {
            Some(Record::Task(task)) => task.state,
            other => panic!("{other:?}"),
        }
    }

    fn rows(&self) -> Vec<(i64, Vec<u8>, i64, Vec<u8>)> {
        let engine = self.engine();
        let sql = "SELECT kind, key, version, body FROM record ORDER BY kind, key";
        let mut read = engine.prepare(sql).expect("a statement");
        let row =
            |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?));
        let rows = read.query_map([], row).expect("the rows");
        rows.collect::<Result<_, _>>().expect("each row")
    }

    fn finish(self) {
        let Self {
            scratch,
            store,
            runner,
            ..
        } = self;
        drop((store, runner));
        scratch.remove();
    }
}

/// Findings 560 and 573.
#[test]
fn each_sound_task_is_served_in_its_order_beside_one_that_does_not_decode() {
    let places = [(51, 1), (51, 21), (51, 51), (110, 64), (110, 100)];
    for (row, (count, place)) in places.into_iter().enumerate() {
        let (root, form) = (Root::new(&format!("undecoded-sound-{row}")), FORMS[row % 3]);
        let mut sound: Vec<_> = (1..=count).map(|n| root.task(n)).collect();
        root.breaks(sound.remove(place - 1), form);
        let mut worker = root.worker(FULL);
        assert_eq!(
            root.served(&mut worker),
            sound,
            "{form:?} at {place} of {count}"
        );
        root.sound();
        root.finish();
    }
}

#[test]
fn a_full_page_with_a_task_that_does_not_decode_leads_to_the_page_behind_its_last_row() {
    for (row, broken) in [&[1][..], &[32], &[64], &Vec::from_iter(1..=64)]
        .into_iter()
        .enumerate()
    {
        let root = Root::new(&format!("undecoded-page-{row}"));
        for n in 1..=64 {
            root.put(Record::Task(Root::bound(n)));
        }
        let behind = root.task(70);
        for n in broken {
            root.breaks(id(*n), FORMS[row % 3]);
        }
        let mut worker = root.worker(FULL);
        assert_eq!(root.served(&mut worker), [behind], "row {row}");
        let last = (at(BEGAN + 65), Key::Task(id(64)));
        assert_eq!(root.cursors()[..2], [None, Some(last)], "row {row}");
        let held = worker.undecoded();
        assert_eq!(held, [], "no event and no wait names a task");
        root.sound();
        root.finish();
    }
}

#[test]
fn a_kept_task_that_stops_decoding_leaves_the_other_tasks_served() {
    let root = Root::new("undecoded-kept");
    let parked = root.task(1);
    let wait = CorrelationId::mint(at(BEGAN), 5).expect("a wait's id");
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let wait = WaitRequest::new(wait, trigger, at(NOW + 900_000), rule);
    held(&root.parks).insert(parked, wait);
    let mut worker = root.worker(FULL);
    assert_eq!(root.served(&mut worker), [parked]);
    root.breaks(parked, Broken::Short);
    let later = root.task(2);
    assert_eq!(root.served(&mut worker), [later]);
    assert_eq!(worker.undecoded(), [parked], "its open wait names it");
    root.sound();
    root.finish();
}

/// Finding 572.
#[test]
fn a_cancelled_task_that_does_not_decode_leaves_the_event_behind_its_own_retired() {
    let root = Root::new("undecoded-cancelled");
    let [broken, sound] = [1, 2].map(|n| root.task(n));
    for (n, task) in [(1, broken), (2, sound)] {
        root.event(n, task);
        assert_eq!(root.kernel().cancel_task(task), Ok(()));
    }
    root.breaks(broken, Broken::Newer);
    let mut worker = root.worker(PageLimit::new(1).expect("a page of one"));
    assert_eq!(worker.take_in().retired, 1);
    assert_eq!([broken, sound].map(|task| root.pending(task)), [1, 0]);
    assert_eq!(worker.undecoded(), [broken]);
    root.sound();
    root.finish();
}

/// Finding 580.
#[test]
fn the_task_at_the_bound_behind_one_that_does_not_decode_is_listed_and_the_sound_one_served() {
    let root = Root::new("undecoded-status");
    let scope = home_scope();
    let (own, home) = (scope.id, scope.compartment);
    let cursor = SourceCursor::new(source(), 60_000, own, home, at(BEGAN));
    root.put(Record::SourceCursor(cursor));
    for n in [1, 2] {
        root.put(Record::Task(Root::bound(n)));
        root.event(n, id(n));
    }
    root.breaks(id(1), Broken::Longer);
    let kernel = root.kernel();
    let alerts = kernel.status().expect("the status").alerts;
    let bound = alerts.iter().filter_map(|standing| match standing.alert {
        Alert::RestartBound { task, .. } => Some(task),
        _ => None,
    });
    assert_eq!(Vec::from_iter(bound), [id(2)]);
    assert_eq!(kernel.unheld_alerts(), Ok(Vec::new()));
    let sound = root.task(3);
    assert_eq!(root.served(&mut root.worker(FULL)), [sound]);
    root.sound();
    root.finish();
}

#[test]
fn the_hold_behind_one_whose_task_does_not_decode_is_settled() {
    let root = Root::new("undecoded-holds");
    let (scope, runs) = (home_scope(), [21, 22]);
    let [broken, ended] = [1, 2].map(|n| root.task(n));
    for task in [broken, ended] {
        assert_eq!(root.kernel().cancel_task(task), Ok(()));
    }
    let (cost, kind) = (Cost::from_billionths(5), TraceLabel::Checkpoint);
    let mut spend = Spend::new(scope.id, scope.compartment, at(BEGAN));
    for (run, task) in runs.into_iter().zip([broken, ended]) {
        let hold = CorrelationId::mint(at(BEGAN), run).expect("a hold's id");
        let run = RunId::mint(at(BEGAN), run).expect("a run's id");
        let mut hold = Hold::new(hold, cost, at(NOW - CALL_BOUND_MS));
        hold.call = Some((run, 0));
        spend.holds.push(hold);
        root.put(Record::TraceEntry(TraceEntry::new(
            run_entry_id(run, kind, 0),
            task,
            run,
            kind.kind(),
            PayloadRef::Stored(ContentHash::of(b"")),
            Cost::from_billionths(0),
            scope.id,
            scope.compartment,
            at(BEGAN),
        )));
    }
    let kept = spend.holds[0].clone();
    root.put(Record::Spend(spend));
    root.breaks(broken, Broken::Short);
    let starting = root.task(3);
    assert_eq!(root.served(&mut root.worker(FULL)), [starting]);
    let row = root.store.get(&Key::Spend(scope.id)).expect("a read");
    let Some(Record::Spend(row)) = row.map(Versioned::into_record) else {
        panic!("the spend row stands");
    };
    assert_eq!(row.holds, [kept]);
    root.sound();
    root.finish();
}

#[test]
fn a_body_that_breaks_behind_the_grant_ends_its_wake_and_the_next_task_is_served() {
    let root = Root::new("undecoded-granted");
    let [granted, next] = [1, 2].map(|n| root.task(n));
    root.event(1, granted);
    let mut worker = root.worker(FULL);
    assert_eq!(worker.pass().did, PassKind::Claimed);
    root.breaks(granted, Broken::Short);
    let ended = PassKind::Ended(EndCause::NotStarted);
    assert_eq!(worker.pass().did, ended);
    assert_eq!(root.served(&mut worker), [next]);
    assert_eq!(worker.undecoded(), [granted]);
    root.sound();
    root.finish();
}

/// Finding 560.
#[test]
fn a_cancel_sets_the_task_aside_in_groups_and_a_second_one_changes_no_row() {
    for (row, form) in FORMS.into_iter().enumerate() {
        let root = Root::new(&format!("undecoded-aside-{row}"));
        let [task, other] = [1, 2].map(|n| root.task(n));
        let waits: Vec<_> = (1..=70).map(|n| root.wait(n, task)).collect();
        let events: Vec<_> = (1..=130).map(|n| root.event(n, task)).collect();
        let kept = root.wait(200, other);
        root.event(200, other);
        let broken = root.breaks(task, form);
        let kernel = root.kernel();
        let aside = Ok(CancelOutcome::SetAside);
        assert_eq!(kernel.cancel(task), aside, "{form:?}");
        let record = |key| root.store.get(&key).expect("a read").expect("a row");
        let wait = |id: &CorrelationId| match record(Key::Wait(*id)).into_record() {
            Record::Wait(wait) => wait.state,
            other => panic!("{other:?}"),
        };
        assert!(waits.iter().all(|id| wait(id) == WaitState::Cancelled));
        for event in events {
            let Record::Event(event) = record(Key::Event(event)).into_record() else {
                panic!("an event under its key");
            };
            let read = (event.status, event.task);
            assert_eq!(read, (EventStatus::Handled, Some(task)));
        }
        assert_eq!((wait(&kept), root.pending(other)), (WaitState::Open, 1));
        assert_eq!(root.row(task), broken, "the row keeps its bytes");
        let rows = root.rows();
        assert_eq!(kernel.cancel(task), aside, "a second cancel");
        assert_eq!(root.rows(), rows);
        root.sound();
        root.finish();
    }
}

#[test]
fn a_row_mended_between_the_read_and_the_commit_is_cancelled_as_a_sound_one() {
    for waits in [true, false] {
        let root = Root::new(&format!("undecoded-mended-{waits}"));
        let task = root.task(1);
        root.event(1, task);
        if waits {
            root.wait(1, task);
        }
        root.breaks(task, Broken::Short);
        let store = Arc::clone(&root.store);
        held(&root.watch).before_commit = Some(Box::new(move || {
            let mended = Record::Task(Root::made(1));
            let put = Transaction::new().put(mended, Expect::Version(1));
            store.commit(put).expect("the row is mended");
        }));
        let outcome = root.kernel().cancel(task);
        assert_eq!(outcome, Ok(CancelOutcome::Cancelled));
        assert_eq!(root.state(task), TaskState::Cancelled);
        assert_eq!(root.pending(task), 1, "the event is left to the worker");
        root.sound();
        root.finish();
    }
}

#[test]
fn a_cancel_ends_at_a_child_that_does_not_decode() {
    let root = Root::new("undecoded-child");
    let parent = root.task(1);
    let child = Task {
        parent_task: Some(parent),
        ..Root::made(2)
    };
    root.put(Record::Task(child));
    root.event(2, id(2));
    root.breaks(id(2), Broken::Newer);
    let outcome = root.kernel().cancel(parent);
    assert_eq!(outcome, Err(KernelError::Unavailable));
    assert_eq!(root.state(parent), TaskState::Cancelled);
    assert_eq!(root.pending(id(2)), 1);
    root.finish();
}

#[test]
fn a_failed_read_idles_the_pass_and_names_and_lets_go_of_no_task() {
    use PortErrorKind::{OutcomeUnknown, Refused, Unavailable};
    for (row, kind) in [Unavailable, Refused, OutcomeUnknown]
        .into_iter()
        .enumerate()
    {
        let root = Root::new(&format!("undecoded-failed-{row}"));
        let [broken, sound] = [1, 2].map(|n| root.task(n));
        root.event(1, broken);
        root.breaks(broken, Broken::Short);
        let mut worker = root.worker(FULL);
        let fails = |read| root.fail(Some((read, kind)));
        let none: [TaskId; 0] = [];

        fails(Failing::Tasks);
        assert_eq!(worker.pass().did, PassKind::Idle, "{kind:?}");
        assert_eq!(*held(&root.submitted), none);
        root.fail(None);
        assert_eq!(worker.undecoded(), none, "a failed read names no task");

        assert_eq!(root.served(&mut worker), [sound]);
        for read in [Failing::Tasks, Failing::Work] {
            fails(read);
            assert_eq!(worker.undecoded(), none, "a failed first look");
        }
        root.fail(None);
        assert_eq!(worker.undecoded(), [broken]);
        for read in [Failing::Tasks, Failing::Work] {
            fails(read);
            assert_eq!(worker.undecoded(), [broken], "a failed later look");
        }
        root.fail(None);
        let mended = Transaction::new().put(Record::Task(Root::made(1)), Expect::Version(1));
        root.store.commit(mended).expect("the row is mended");
        assert_eq!(worker.undecoded(), none, "a row that decodes");
        root.sound();
        root.finish();
    }
}

#[test]
fn a_parked_task_that_does_not_decode_is_named_at_its_completion_until_it_is_set_aside() {
    let root = Root::new("undecoded-parked");
    let parked = id(1);
    root.put(Record::Task(Task {
        state: TaskState::Waiting,
        ..Root::made(1)
    }));
    let wait = root.wait(1, parked);
    root.arrives(1, None, Some(wait));
    root.breaks(parked, Broken::Short);
    let mut worker = root.worker(FULL);
    assert_eq!(
        (worker.take_in().settled, worker.undecoded()),
        (0, vec![parked])
    );
    let aside = root.kernel().cancel(parked);
    assert_eq!(aside, Ok(CancelOutcome::SetAside));
    root.arrives(2, None, Some(wait));
    worker.take_in();
    assert_eq!((root.pending(parked), worker.undecoded()), (0, vec![]));
    root.sound();
    root.finish();
}
