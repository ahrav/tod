#![cfg(feature = "store-sqlite")]

#[path = "../../tod-store-sqlite/tests/scratch/mod.rs"]
mod scratch;
#[path = "../../tod-store-sqlite/tests/support/task_cells.rs"]
mod task_cells;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::types::Value;
use task_cells::{FORMS, engine, lay, lay_row, row};
use tod::cli::Command;
use tod::operator::Exit;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingEvent, PendingSummary, Record,
    RecordKind, RecordStore, TaskRow, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Alert, Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus,
    Hold, Key, Operation, OperationId, PayloadRef, RunId, Scope, ScopeId, Serves, SourceCursor,
    SourceId, Spend, Task, TaskId, TaskState, Timestamp, TraceEntry, Trigger, Wait, WaitState,
    WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_kernel::{
    CALL_BOUND_MS, CancelOutcome, EndCause, Kernel, KernelError, PassKind, RunLimits, Worker,
};
use tod_store_sqlite::SqliteStore;

const BEGAN: u64 = 1_700_000_000_000;
const NOW: u64 = BEGAN + 100_000;
const FULL: PageLimit = PageLimit::MAX;
const NONE: [TaskId; 0] = [];

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn id(n: u64) -> TaskId {
    TaskId::mint(at(BEGAN + n), u128::from(n)).expect("a task id")
}

fn home_scope() -> Scope {
    let id = ScopeId::mint(at(BEGAN), 1).expect("a scope id");
    let own = CompartmentId::of(id);
    let (authority, cap) = (
        Authority::empty().with_read(own),
        Cost::from_billionths(1_000),
    );
    Scope::new(id, authority, Budget::capped_at(cap), own, at(BEGAN))
}

fn source() -> SourceId {
    SourceId::new("intake").expect("a source")
}

fn held<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call of the store that a case fails or acts ahead of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Row,
    Due,
    Waits,
    Bound,
    Commit,
}

type Cursor = Option<(Timestamp, Key)>;
type Page = Vec<(Timestamp, TaskRow)>;
type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Watch {
    cursors: Vec<Cursor>,
    rows: Vec<TaskId>,
    calls: Vec<Site>,
    failing: Option<(Site, PortErrorKind)>,
    /// Runs ahead of the call of its site behind as many earlier ones as the count.
    hook: Option<(Site, usize, Hook)>,
    /// Answers each `due_tasks` in the store's place.
    page: Option<Page>,
    /// Answers the next `task_row` calls from the last entry on, where `None` leaves the call to the store.
    answers: Vec<Option<Result<Option<TaskRow>, PortError>>>,
}

struct Watched {
    inner: Arc<SqliteStore>,
    watch: Arc<Mutex<Watch>>,
}

impl Watched {
    fn at(&self, site: Site) -> Result<(), PortError> {
        let mut watch = held(&self.watch);
        watch.calls.push(site);
        match watch.hook.take() {
            Some((of, 0, hook)) if of == site => hook(),
            Some((of, left, hook)) => {
                watch.hook = Some((of, left - usize::from(of == site), hook));
            }
            None => {}
        }
        match watch.failing {
            Some((of, kind)) if of == site => Err(PortError::new(kind, "the case's fault")),
            _ => Ok(()),
        }
    }
}

macro_rules! forward {
    ($(fn $method:ident($($name:ident: $arg:ty),*) -> $out:ty $(, $site:ident)?;)*) => {
        $(fn $method(&self, $($name: $arg),*) -> $out {
            $(self.at(Site::$site)?;)?
            RecordStore::$method(&*self.inner, $($name),*)
        })*
    };
}

impl RecordStore for Watched {
    forward! {
        fn max_version() -> u64;
        fn now() -> Result<Timestamp, PortError>;
        fn get(key: &Key) -> Result<Option<Versioned>, PortError>;
        fn scan(kind: RecordKind) -> Result<Vec<Versioned>, PortError>;
        fn event_by_delivery(delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;
        fn pending_event_summary(source: &SourceId) -> Result<PendingSummary, PortError>;
        fn pending_events_by_correlation(id: CorrelationId, after: Option<EventId>, limit: PageLimit)
            -> Result<Vec<Versioned>, PortError>;
        fn open_waits_of_task(task: TaskId, after: Option<CorrelationId>, limit: PageLimit)
            -> Result<Vec<Versioned>, PortError>, Waits;
        fn records_with(entry: &IndexEntry, after: Option<&Key>, limit: PageLimit)
            -> Result<Vec<Versioned>, PortError>, Bound;
        fn pending_of(source: &SourceId, after: Option<EventId>, limit: PageLimit)
            -> Result<Vec<PendingEvent>, PortError>;
        fn records_due(index: DueIndex, through: Timestamp, after: Option<&(Timestamp, Key)>, limit: PageLimit)
            -> Result<Vec<Versioned>, PortError>;
    }

    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        held(&self.watch).rows.push(task);
        self.at(Site::Row)?;
        let answer = held(&self.watch).answers.pop().flatten();
        answer.unwrap_or_else(|| self.inner.task_row(task))
    }

    fn due_tasks(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Page, PortError> {
        held(&self.watch).cursors.push(after.cloned());
        assert!(held(&self.watch).cursors.len() < 1_000, "the walk ends");
        self.at(Site::Due)?;
        let page = held(&self.watch).page.clone();
        page.map_or_else(|| self.inner.due_tasks(index, through, after, limit), Ok)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let ahead = self.at(Site::Commit);
        ahead.map_err(|_| CommitError::Unavailable)?;
        self.inner.commit(transaction)
    }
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

struct Root {
    scratch: scratch::Scratch,
    dir: PathBuf,
    store: Arc<SqliteStore>,
    watch: Arc<Mutex<Watch>>,
    runner: Arc<InMemoryRunner>,
    submitted: Arc<Mutex<Vec<TaskId>>>,
    parks: Arc<Mutex<BTreeMap<TaskId, WaitRequest>>>,
}

impl Root {
    fn new(name: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let mut scratch = scratch::Scratch::new(parent, name);
        let dir = scratch.store("records");
        let store = SqliteStore::create(&dir, Arc::new(|| at(NOW))).expect("a store");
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
            store: Arc::new(store),
            watch: Arc::default(),
            runner: Arc::new(runner),
            submitted,
            parks,
        };
        root.put(Record::Scope(home_scope()));
        root
    }

    fn put(&self, record: Record) {
        let put = Transaction::new().put(record, Expect::Absent);
        self.store.commit(put).expect("a new row");
    }

    fn made(n: u64, created: u64) -> Task {
        let (own, home) = (home_scope().id, home_scope().compartment);
        Task::new(id(n), Serves::Goal, own, home, at(BEGAN + created))
    }

    fn task(&self, n: u64) -> TaskId {
        self.put(Record::Task(Self::made(n, n)));
        id(n)
    }

    fn bound(n: u64, expires: u64) -> Task {
        Task {
            state: TaskState::Running,
            grants_since_step: RESTART_BOUND,
            lease_holder: WorkerId::mint(at(BEGAN), 77),
            lease_expires_at: Some(at(BEGAN + expires)),
            ..Self::made(n, n)
        }
    }

    fn event(&self, n: u64, task: Option<TaskId>, wait: Option<CorrelationId>) -> EventId {
        let (own, home, made) = (home_scope().id, home_scope().compartment, at(BEGAN + n));
        let id = EventId::mint(made, u128::from(n)).expect("an event id");
        let key = DeliveryKey::new(&format!("d-{n}")).expect("a key");
        let (key, kind) = (DeliveryId::new(source(), key), EventKind::new("feed.mail"));
        let (kind, payload) = (kind.expect("a kind"), ContentHash::of(b""));
        let mut event = Event::new(id, key, kind, payload, own, home, made);
        (event.task, event.correlation_id) = (task, wait);
        self.put(Record::Event(event));
        id
    }

    fn wait(&self, n: u64, task: TaskId) -> CorrelationId {
        let (own, home, made) = (home_scope().id, home_scope().compartment, at(BEGAN + n));
        let id = CorrelationId::mint(made, u128::from(n)).expect("a wait's id");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(id, task, trigger, at(NOW + 900_000), rule, own, home, made);
        self.put(Record::Wait(wait));
        id
    }

    /// The first run of `task` parks it on the wait that this returns.
    fn parks(&self, task: TaskId) -> CorrelationId {
        let wait = CorrelationId::mint(at(BEGAN), 5).expect("a wait's id");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let asked = WaitRequest::new(wait, trigger, at(NOW + 900_000), rule);
        held(&self.parks).insert(task, asked);
        wait
    }

    fn breaks(&self, task: TaskId) {
        lay(&self.dir, task, FORMS[1]);
    }

    /// Breaks the body of `task` ahead of the call of `site` behind `earlier` calls of it.
    fn breaks_at(&self, site: Site, earlier: usize, task: TaskId) {
        let dir = self.dir.clone();
        let hook = move || lay(&dir, task, FORMS[1]);
        held(&self.watch).hook = Some((site, earlier, Box::new(hook)));
    }

    fn ports(&self) -> Ports {
        let ports = InMemoryPorts::new(0).ports();
        let empty = ports.blob_store.put(home_scope().compartment, b"");
        empty.expect("the payload of each event");
        let (inner, watch) = (Arc::clone(&self.store), Arc::clone(&self.watch));
        Ports {
            record_store: Arc::new(Watched { inner, watch }),
            ..ports
        }
    }

    fn kernel(&self) -> Kernel {
        Kernel::new(self.ports(), WorkerId::mint(at(BEGAN), 9).expect("an id"))
    }

    fn reader(&self, worker: &Worker) -> Kernel {
        worker.reader(WorkerId::mint(at(BEGAN), 9).expect("an id"))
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

    fn fail(&self, failing: Option<(Site, PortErrorKind)>) {
        held(&self.watch).failing = failing;
    }

    fn read(&self, key: Key) -> (Record, u64) {
        let row = self.store.get(&key).expect("a read").expect("a row");
        (row.record().clone(), row.version())
    }

    fn pending(&self, task: TaskId) -> Vec<Key> {
        let entry = IndexEntry::PendingEventTask(task);
        let rows = self.store.records_with(&entry, None, FULL);
        let rows = rows.expect("a read").into_iter();
        rows.map(|row| row.record().key()).collect()
    }

    /// Each cell of each row.
    fn rows(&self) -> Vec<Vec<Value>> {
        let engine = engine(&self.dir);
        let sql = "SELECT * FROM record ORDER BY kind, key";
        let mut read = engine.prepare(sql).expect("a statement");
        let cells = read.column_count();
        let row = |row: &rusqlite::Row<'_>| (0..cells).map(|at| row.get(at)).collect();
        let rows = read.query_map([], row).expect("the rows");
        rows.collect::<Result<_, _>>().expect("each row")
    }

    /// The store's handle holds no fault and takes a further commit.
    fn finish(self) {
        let fault = self.store.fault();
        assert!(fault.is_none(), "{fault:?}");
        self.task(NOW - BEGAN);
        drop((self.store, self.runner));
        self.scratch.remove();
    }
}

fn named(root: &Root, worker: &Worker) -> Vec<TaskId> {
    Vec::from_iter(root.reader(worker).undecoded(|| false))
}

/// The tasks of the restart alerts, in their order.
fn restarts(kernel: &Kernel) -> Vec<TaskId> {
    let alerts = kernel.status().expect("the status").alerts;
    let bound = alerts.iter().filter_map(|standing| match standing.alert {
        Alert::RestartBound { task, .. } => Some(task),
        _ => None,
    });
    bound.collect()
}

/// Findings 560 and 573.
#[test]
fn each_sound_task_is_served_in_its_order_beside_one_that_does_not_decode() {
    for (form, place) in FORMS.into_iter().zip([1, 21, 51]) {
        let root = Root::new(&format!("undecoded-sound-{place}"));
        // The times fall as the ids rise, and two tasks share each time.
        let mut listed: Vec<_> = (1..=51).map(|n| ((52 - n) / 2, n)).collect();
        for (created, n) in &listed {
            root.put(Record::Task(Root::made(*n, *created)));
        }
        listed.sort_unstable();
        let mut sound: Vec<_> = listed.into_iter().map(|(_, n)| id(n)).collect();
        lay(&root.dir, sound.remove(place - 1), form);
        let mut worker = root.worker(FULL);
        assert_eq!(root.served(&mut worker), sound, "{form:?} at {place}");
        let taken = root.reader(&worker).claim(sound[0]);
        assert_eq!(taken, Err(KernelError::LeaseHeld), "no lease of the worker");
        root.finish();
    }
}

/// Finding 573.
#[test]
fn a_full_page_with_a_task_that_does_not_decode_leads_to_the_page_behind_its_last_row() {
    // The page lists the ids from 64 down to 1.
    for (row, broken) in [&[64][..], &[32], &[1], &Vec::from_iter(1..=64)]
        .into_iter()
        .enumerate()
    {
        let root = Root::new(&format!("undecoded-page-{row}"));
        for n in 1..=64 {
            root.put(Record::Task(Root::bound(n, 65 - n)));
        }
        root.put(Record::Task(Root::made(70, 65)));
        root.put(Record::Task(Root::bound(71, 66)));
        for n in broken {
            root.breaks(id(*n));
        }
        let mut worker = root.worker(FULL);
        assert_eq!(root.served(&mut worker), [id(70)], "row {row}");
        let last = (at(BEGAN + 65), Key::Task(id(1)));
        let cursors = held(&root.watch).cursors[..2].to_vec();
        assert_eq!(cursors, [None, Some(last)], "row {row}: at one time");
        assert_eq!(named(&root, &worker), NONE, "no work names a task");
        let sound = (1..=64).rev().filter(|n| !broken.contains(n));
        let sound = Vec::from_iter(sound.chain([71]).map(id));
        assert_eq!(restarts(&root.kernel()), sound, "row {row}");
        root.finish();
    }
}

#[test]
fn a_page_with_a_row_outside_its_index_is_refused_ahead_of_the_first_note() {
    let root = Root::new("undecoded-stray");
    let broken = root.task(1);
    root.breaks(broken);
    let (kernel, mut worker) = (root.kernel(), root.worker(FULL));
    let undecoded = |n| {
        let (id, version) = (id(n), 1);
        (at(BEGAN + n), TaskRow::Undecoded { id, version })
    };
    let sound = |n, record| (at(BEGAN + n), TaskRow::Sound(Versioned::new(record, 1)));
    let mut done = Root::bound(2, 2);
    done.state = TaskState::Done;
    for (row, strays) in [
        vec![sound(2, Record::Task(done))],
        vec![sound(2, Record::Scope(home_scope()))],
        vec![sound(5, Record::Task(Root::bound(3, 3)))],
        vec![undecoded(NOW)],
        vec![undecoded(1)],
        (2..=65).map(undecoded).collect(),
    ]
    .into_iter()
    .enumerate()
    {
        held(&root.watch).page = Some([vec![undecoded(1)], strays].concat());
        assert_eq!(kernel.status(), Err(KernelError::Unavailable), "{row}");
        assert_eq!(worker.pass().did, PassKind::Idle, "{row}");
    }
    root.event(1, Some(broken), None);
    assert_eq!(named(&root, &worker), NONE, "no refused page names a task");
    assert!(kernel.undecoded(|| false).is_empty());
    root.finish();
}

#[test]
fn a_kept_task_that_stops_decoding_leaves_the_other_tasks_served() {
    for behind_its_look in [false, true] {
        let root = Root::new(&format!("undecoded-kept-{behind_its_look}"));
        let parked = root.task(1);
        let wait = root.parks(parked);
        let mut worker = root.worker(FULL);
        assert_eq!(root.served(&mut worker), [parked]);
        if behind_its_look {
            root.event(1, None, Some(wait));
            assert_eq!(worker.take_in().settled, 1);
            root.breaks_at(Site::Row, 1, parked);
        } else {
            root.breaks(parked);
        }
        let later = root.task(2);
        assert_eq!(root.served(&mut worker), [later]);
        held(&root.watch).rows.clear();
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert!(!held(&root.watch).rows.contains(&parked), "kept no more");
        let waits = named(&root, &worker) == [parked];
        assert_eq!(waits, !behind_its_look, "its open wait names it");
        root.finish();
    }
}

/// Finding 572.
#[test]
fn a_cancelled_task_that_does_not_decode_leaves_the_event_behind_its_own_retired() {
    let root = Root::new("undecoded-cancelled");
    let [broken, sound] = [1, 2].map(|n| root.task(n));
    for (n, task) in [(1, broken), (2, sound)] {
        root.event(n, Some(task), None);
        assert_eq!(root.kernel().cancel_task(task), Ok(()));
    }
    root.breaks(broken);
    let mut worker = root.worker(PageLimit::new(1).expect("a page of one"));
    assert_eq!(worker.take_in().retired, 1);
    let left = [broken, sound].map(|task| root.pending(task).len());
    assert_eq!(left, [1, 0]);
    assert_eq!(named(&root, &worker), [broken]);
    root.finish();
}

/// Finding 580.
#[test]
fn the_task_at_the_bound_behind_one_that_does_not_decode_is_listed_and_the_sound_one_served() {
    let root = Root::new("undecoded-status");
    let (own, home) = (home_scope().id, home_scope().compartment);
    let cursor = SourceCursor::new(source(), 60_000, own, home, at(BEGAN));
    root.put(Record::SourceCursor(cursor));
    for n in [1, 2] {
        root.put(Record::Task(Root::bound(n, n)));
        root.event(n, Some(id(n)), None);
    }
    let (kind, to) = (EffectKind::new("publish"), DestinationId::new("private"));
    let (kind, to) = (kind.expect("a kind"), to.expect("a destination"));
    let sent = OperationId::derive(home, id(2), Serves::Goal, &kind, &to);
    let (task, onset, operation) = (id(2), at(BEGAN), sent);
    let unheld = Alert::OperationUnheld {
        task,
        onset,
        operation,
    };
    let sent = Operation::new(sent, task, ContentHash::of(b""), to, own, home, onset);
    root.put(Record::Operation(sent));
    root.put(Record::Note(unheld.note(own, home, onset).expect("a note")));
    root.breaks(id(1));
    let kernel = root.kernel();
    assert_eq!(restarts(&kernel), [id(2)]);
    let standing = kernel.unheld_alerts().expect("the alerts");
    let standing = standing.iter().map(|one| &one.alert);
    assert!(standing.eq([&unheld]), "behind the broken task's event");
    let sound = root.task(3);
    assert_eq!(root.served(&mut root.worker(FULL)), [sound]);
    root.finish();
}

/// The walk at the restart bound reads on behind the last row of a full page, whether that row decodes or not.
#[test]
fn the_walk_at_the_restart_bound_reads_on_behind_a_last_row_that_does_not_decode() {
    let root = Root::new("undecoded-bound-page");
    for n in 1..=65 {
        root.put(Record::Task(Root::bound(n, n)));
    }
    root.breaks(id(64));
    let alerts = root.kernel().status().expect("the status").alerts;
    assert_eq!(alerts.len(), 64, "one for each task that decodes");
    let last = (at(BEGAN + 65), Key::Task(id(64)));
    assert_eq!(held(&root.watch).cursors, [None, Some(last)]);
    root.finish();
}

#[test]
fn the_hold_behind_one_whose_task_does_not_decode_is_settled() {
    let root = Root::new("undecoded-holds");
    let (own, home, began) = (home_scope().id, home_scope().compartment, at(BEGAN));
    let [broken, ended] = [1, 2].map(|n| root.task(n));
    let (cost, kind) = (Cost::from_billionths, TraceLabel::Checkpoint);
    let mut spend = Spend::new(own, home, began);
    for (draw, task) in [(21, broken), (22, ended)] {
        assert_eq!(root.kernel().cancel_task(task), Ok(()));
        let hold = CorrelationId::mint(began, draw).expect("a hold's id");
        let run = RunId::mint(began, draw).expect("a run's id");
        let mut hold = Hold::new(hold, cost(5), at(NOW - CALL_BOUND_MS));
        hold.call = Some((run, 0));
        spend.holds.push(hold);
        let (id, payload) = (run_entry_id(run, kind, 0), ContentHash::of(b""));
        let (kind, payload) = (kind.kind(), PayloadRef::Stored(payload));
        let entry = TraceEntry::new(id, task, run, kind, payload, cost(0), own, home, began);
        root.put(Record::TraceEntry(entry));
    }
    let kept = spend.holds[0].clone();
    root.put(Record::Spend(spend));
    root.breaks(broken);
    let starting = root.task(3);
    assert_eq!(root.served(&mut root.worker(FULL)), [starting]);
    let (Record::Spend(row), _) = root.read(Key::Spend(own)) else {
        panic!("the spend row stands");
    };
    assert_eq!(row.holds, [kept]);
    root.finish();
}

#[test]
fn a_body_that_breaks_behind_the_page_or_the_grant_leaves_the_next_task_served() {
    // The take-in reads the task of the event, then the claim reads it, and then the wake.
    let granted = PassKind::Ended(EndCause::NotStarted);
    for (earlier, second) in [(1, PassKind::Started), (2, granted)] {
        let root = Root::new(&format!("undecoded-behind-{earlier}"));
        let [broken, next] = [1, 2].map(|n| root.task(n));
        root.event(1, Some(broken), None);
        root.breaks_at(Site::Row, earlier, broken);
        let mut worker = root.worker(FULL);
        let did = [worker.pass().did, worker.pass().did];
        assert_eq!(did, [PassKind::Claimed, second]);
        assert_eq!(root.served(&mut worker), [next]);
        assert_eq!(named(&root, &worker), [broken]);
        root.finish();
    }
}

/// Finding 560.
#[test]
fn a_cancel_sets_the_task_aside_in_groups_and_a_second_one_changes_no_row() {
    let root = Root::new("undecoded-aside");
    let (parent, task, mut child) = (root.task(1), id(2), Root::bound(2, 2));
    child.parent_task = Some(parent);
    root.put(Record::Task(child));
    let waits: Vec<_> = (1..=70).map(|n| root.wait(n, task)).collect();
    let events = (1..=130).map(|n| root.event(n, Some(task), None));
    let events: Vec<_> = events.collect();
    let kept = root.wait(200, parent);
    root.event(200, Some(parent), None);
    // The strict read of a parent's children refuses a body of a newer level, and quarantines at a damaged one.
    lay(&root.dir, task, FORMS[0]);
    let (broken, kernel, store) = (row(&root.dir, task), root.kernel(), Arc::clone(&root.store));
    let behind_the_waits = move || {
        let open = store.open_waits_of_task(task, None, FULL);
        let pending = store.pending_event_summary(&source());
        let left = (
            open.expect("a read").len(),
            pending.expect("a read").count(),
        );
        assert_eq!(left, (0, 131), "each wait goes ahead of the first event");
    };
    // Two groups of waits are committed ahead of the first event's.
    held(&root.watch).hook = Some((Site::Commit, 2, Box::new(behind_the_waits)));
    assert_eq!(kernel.cancel(task), Ok(CancelOutcome::SetAside));
    assert!(held(&root.watch).hook.is_none(), "the store was read");
    let wait = |id: CorrelationId| match root.read(Key::Wait(id)).0 {
        Record::Wait(wait) => wait.state,
        other => panic!("{other:?}"),
    };
    assert!(waits.iter().all(|id| wait(*id) == WaitState::Cancelled));
    for event in events {
        let (Record::Event(event), _) = root.read(Key::Event(event)) else {
            panic!("an event under its key");
        };
        let read = (event.status, event.task);
        assert_eq!(read, (EventStatus::Handled, Some(task)));
    }
    let other = (wait(kept), root.pending(parent).len());
    assert_eq!(other, (WaitState::Open, 1));
    assert_eq!(row(&root.dir, task), broken, "its bytes and its times stay");
    let rows = root.rows();
    assert_eq!(kernel.cancel(task), Ok(CancelOutcome::SetAside));
    assert_eq!(kernel.cancel_task(task), Ok(()), "one act");
    assert_eq!(root.rows(), rows);
    let cut = kernel.cancel(parent);
    assert_eq!(cut, Err(KernelError::Unavailable), "its child is broken");
    assert_eq!(wait(kept), WaitState::Cancelled);
    root.finish();
}

#[test]
fn a_row_mended_between_the_read_and_the_commit_keeps_its_wait_and_its_event() {
    use TaskState::{Done, Pending};
    let (done, part) = (KernelError::IllegalTransition, KernelError::Contended);
    let [first, second, empty] = [(Site::Commit, 0), (Site::Commit, 1), (Site::Bound, 0)];
    // The mended state, whether its version stays, the place, the answer, and the two versions behind it, 0 for no row.
    for (nth, (state, keeps, (site, earlier), answer, versions)) in [
        (Done, false, first, Err(done.clone()), [1, 1]),
        (Done, false, first, Err(done.clone()), [0, 1]),
        (Done, true, first, Err(done.clone()), [1, 1]),
        (Done, true, first, Err(done), [0, 1]),
        (Done, false, second, Err(part), [2, 1]),
        (Pending, false, first, Ok(CancelOutcome::Cancelled), [2, 1]),
        (Pending, false, first, Ok(CancelOutcome::Cancelled), [0, 1]),
        (Pending, false, empty, Ok(CancelOutcome::Cancelled), [0, 0]),
        (Pending, true, empty, Ok(CancelOutcome::Cancelled), [1, 1]),
    ]
    .into_iter()
    .enumerate()
    {
        let root = Root::new(&format!("undecoded-mended-{nth}"));
        let (task, mut made) = (id(1), Root::made(1, 1));
        made.state = state;
        root.put(Record::Task(made.clone()));
        let wait = (versions[0] > 0).then(|| Key::Wait(root.wait(1, task)));
        let event = (versions[1] > 0).then(|| Key::Event(root.event(1, Some(task), None)));
        if let (Site::Bound, Some(wait)) = (site, &wait) {
            lay_row(&root.dir, wait, "open_wait_task = NULL");
        }
        lay(&root.dir, task, FORMS[2]);
        let (store, dir) = (Arc::clone(&root.store), root.dir.clone());
        let mends = move || match keeps {
            true => lay(&dir, task, FORMS[1]),
            false => {
                let put = Transaction::new().put(Record::Task(made), Expect::Version(1));
                store.commit(put).expect("the row is mended");
            }
        };
        held(&root.watch).hook = Some((site, earlier, Box::new(mends)));
        assert_eq!(root.kernel().cancel(task), answer, "row {nth}");
        let read = [wait, event].map(|key| key.map_or(0, |key| root.read(key).1));
        assert_eq!(read, versions, "row {nth}");
        root.finish();
    }
}

#[test]
fn a_completion_whose_wait_is_not_settled_stays_pending_behind_a_cancel() {
    let root = Root::new("undecoded-early");
    let [task, other] = [1, 2].map(|n| root.task(n));
    let (own, open) = (root.wait(1, task), root.wait(2, other));
    let early = CorrelationId::mint(at(BEGAN), 9).expect("an id with no wait");
    // A whole page of them stands ahead of the two that the cancel takes.
    let kept = (1..=63).map(|n| root.event(n, Some(task), Some([early, open][n as usize % 2])));
    let kept = Vec::from_iter(kept.map(Key::Event));
    root.event(64, Some(task), Some(own));
    root.event(65, Some(task), None);
    root.breaks(task);
    let worker = root.worker(FULL);
    for _ in 0..2 {
        let cut = root.reader(&worker).cancel(task);
        assert_eq!(cut, Err(KernelError::WaitUnsettled));
        assert_eq!(root.pending(task), kept);
        assert_eq!(named(&root, &worker), [task], "they still wait");
    }
    let (mut out, mut err, dir) = (Vec::new(), Vec::new(), root.dir.clone());
    let word = Command::Cancel { root: dir, task };
    let exit = tod::operator::run(&word, &root.ports(), &mut out, &mut err);
    let line = format!("tod cancel: {task}: an event's wait is not settled\n");
    assert_eq!((exit, out, err), (Exit::Failed, vec![], line.into_bytes()));
    assert_eq!([own, open].map(|id| root.read(Key::Wait(id)).1), [2, 1]);
    root.finish();
}

#[test]
fn a_cancel_moves_no_event_while_an_open_wait_outside_its_index_names_the_task() {
    let stands = "an open wait of the task stands";
    let failed = "the cancel stopped and may stand in part";
    // The count of waits, the one that stays open, the cells laid over the first, and the word's reason.
    for (nth, (count, open, first, reason)) in [
        (2, 1, None, stands),
        (65, 65, None, stands),
        (65, 65, Some(FORMS[0]), failed),
    ]
    .into_iter()
    .enumerate()
    {
        let root = Root::new(&format!("undecoded-unlisted-{nth}"));
        let task = root.task(1);
        let waits = Vec::from_iter((1..=count).map(|n| Key::Wait(root.wait(n, task))));
        lay_row(&root.dir, &waits[open - 1], "open_wait_task = NULL");
        assert_eq!(root.kernel().cancel_task(task), Ok(()), "the others settle");
        if let Some(cells) = first {
            lay_row(&root.dir, &waits[0], cells);
        }
        root.event(1, Some(task), None);
        root.event(2, Some(task), CorrelationId::mint(at(BEGAN), 9));
        root.breaks(task);
        let mut worker = root.worker(FULL);
        assert_eq!(root.served(&mut worker), NONE);
        let (rows, dir) = (root.rows(), root.dir.clone());
        let word = Command::Cancel { root: dir, task };
        for call in [1, 2] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = tod::operator::run(&word, &root.ports(), &mut out, &mut err);
            let line = format!("tod cancel: {task}: {reason}\n");
            let read = [out, err].map(|text| String::from_utf8(text).expect("a text"));
            assert_eq!((exit, read), (Exit::Failed, [String::new(), line]));
            assert_eq!(root.rows(), rows, "row {nth}, call {call}");
            assert_eq!(named(&root, &worker), [task], "row {nth}, call {call}");
        }
        root.finish();
    }
}

#[test]
fn an_open_wait_that_its_index_lists_behind_the_cancel_s_first_read_is_cancelled() {
    let root = Root::new("undecoded-listed-since");
    let task = root.task(1);
    let wait = Key::Wait(root.wait(1, task));
    lay_row(&root.dir, &wait, "open_wait_task = NULL");
    root.breaks(task);
    let (dir, key) = (root.dir.clone(), wait.clone());
    let lists = move || lay_row(&dir, &key, "open_wait_task = wait_task");
    held(&root.watch).hook = Some((Site::Bound, 0, Box::new(lists)));
    assert_eq!(root.kernel().cancel(task), Ok(CancelOutcome::SetAside));
    assert_eq!(root.read(wait).1, 2);
    root.finish();
}

#[test]
fn a_task_with_settled_waits_alone_is_set_aside_by_one_read_for_each_page_of_them() {
    use Site::{Bound, Row, Waits};
    let root = Root::new("undecoded-settled");
    let task = root.task(1);
    let waits = Vec::from_iter((1..=65).map(|n| root.wait(n, task)));
    assert_eq!(root.kernel().cancel_task(task), Ok(()));
    root.breaks(task);
    let (kernel, rows) = (root.kernel(), root.rows());
    held(&root.watch).calls.clear();
    assert_eq!(kernel.cancel(task), Ok(CancelOutcome::SetAside));
    let calls = std::mem::take(&mut held(&root.watch).calls);
    // The first two `Bound` are the two pages of the waits.
    assert_eq!(calls, [Row, Waits, Bound, Bound, Bound, Row]);
    assert_eq!(root.rows(), rows);
    // A read of this wait closes the handle.
    lay_row(&root.dir, &Key::Wait(waits[0]), FORMS[1]);
    assert!(kernel.undecoded(|| false).is_empty());
    root.finish();
}

#[test]
fn a_look_past_its_moment_goes_on_at_the_next_call_and_each_mark_stays() {
    let root = Root::new("undecoded-round");
    let tasks = [1, 2, 3].map(|n| root.task(n));
    for (n, task) in (1..).zip(tasks) {
        root.event(n, Some(task), None);
        root.breaks(task);
    }
    let mut worker = root.worker(FULL);
    assert_eq!(root.served(&mut worker), NONE);
    let reader = root.reader(&worker);
    let look = |past: bool| {
        held(&root.watch).rows.clear();
        let marked = Vec::from_iter(reader.undecoded(|| past));
        (std::mem::take(&mut held(&root.watch).rows), marked)
    };
    let [first, second, third] = tasks;
    assert_eq!(look(false), (tasks.to_vec(), tasks.to_vec()));
    for task in [first, second, third, first] {
        let fails = (Site::Row, PortErrorKind::Unavailable);
        root.fail((task == second).then_some(fails));
        assert_eq!(look(true), (vec![task], tasks.to_vec()), "one look");
    }
    assert_eq!(reader.cancel(second), Ok(CancelOutcome::SetAside));
    let left = vec![first, third];
    for task in [second, third, first, third] {
        assert_eq!(look(true), (vec![task], left.clone()), "behind the last id");
    }
    root.finish();
}

#[test]
fn a_failed_claim_idles_the_pass_where_the_row_reads_absent_behind_it() {
    for kept in [false, true] {
        let root = Root::new(&format!("undecoded-claim-{kept}"));
        let first = root.task(1);
        let mut worker = root.worker(FULL);
        let failed = PortError::new(PortErrorKind::Unavailable, "the claim's own read");
        let mut answers = vec![Some(Ok(None)), Some(Err(failed))];
        if kept {
            let wait = root.parks(first);
            assert_eq!(root.served(&mut worker), [first]);
            root.event(1, None, Some(wait));
            assert_eq!(worker.take_in().settled, 1);
            answers.push(None);
        }
        let later = root.task(2);
        held(&root.watch).answers = answers;
        assert_eq!(worker.pass().did, PassKind::Idle, "kept {kept}");
        assert_eq!(root.served(&mut worker), [first, later], "kept {kept}");
        root.finish();
    }
}

#[test]
fn a_failed_read_idles_the_pass_and_names_and_lets_go_of_no_task() {
    use PortErrorKind::{OutcomeUnknown, Refused, Unavailable};
    let root = Root::new("undecoded-failed");
    let [broken, sound] = [1, 2].map(|n| root.task(n));
    for (n, task) in [(1, broken), (2, sound)] {
        root.event(n, Some(task), None);
    }
    root.breaks(broken);
    let mut worker = root.worker(FULL);
    for (site, kind) in [(Site::Due, Unavailable), (Site::Row, Refused)] {
        root.fail(Some((site, kind)));
        assert_eq!(worker.pass().did, PassKind::Idle, "{site:?}");
    }
    assert_eq!(*held(&root.submitted), NONE);
    // The passes met the broken row, so each look below fails at one read alone.
    let looks = [Site::Row, Site::Waits, Site::Bound];
    let kinds = [Unavailable, Refused, OutcomeUnknown];
    for seen in [&NONE[..], &[broken]] {
        for (site, kind) in looks.into_iter().zip(kinds) {
            root.fail(Some((site, kind)));
            assert_eq!(named(&root, &worker), seen, "a failed {site:?}");
        }
        root.fail(None);
        assert_eq!(named(&root, &worker), [broken]);
    }
    let mended = Record::Task(Root::made(1, 1));
    let mended = Transaction::new().put(mended, Expect::Version(1));
    root.store.commit(mended).expect("the row is mended");
    assert_eq!(named(&root, &worker), NONE, "a row that decodes");
    assert_eq!(root.served(&mut worker), [broken, sound]);
    root.finish();
}

#[test]
fn a_parked_task_that_does_not_decode_is_named_at_its_completion_until_it_is_set_aside() {
    let root = Root::new("undecoded-parked");
    let (parked, mut waiting) = (id(1), Root::made(1, 1));
    waiting.state = TaskState::Waiting;
    root.put(Record::Task(waiting));
    let wait = root.wait(1, parked);
    root.event(1, None, Some(wait));
    root.breaks(parked);
    let mut worker = root.worker(FULL);
    assert_eq!(worker.take_in().settled, 0);
    assert_eq!(named(&root, &worker), [parked]);
    let aside = root.kernel().cancel(parked);
    assert_eq!(aside, Ok(CancelOutcome::SetAside));
    let later = root.event(2, None, Some(wait));
    worker.take_in();
    let (Record::Event(later), _) = root.read(Key::Event(later)) else {
        panic!("an event under its key");
    };
    let read = (later.status, later.task);
    assert_eq!(read, (EventStatus::Handled, Some(parked)));
    assert_eq!(named(&root, &worker), NONE);
    root.finish();
}
