//! A step interrupted at any commit settles once (W-7, W-8), a task parks only behind a registered wake (W-7,
//! W-1), and a fresh worker finishes a killed worker's task from the stored task, its waits and its operations
//! (W-8). Each case plays one seeded script under a two-level kill sweep: a kill at every commit boundary of
//! the first worker and, for each, at every commit boundary of its successor, after which a third worker
//! finishes. Every worker runs one host loop over a hooked store whose `scan` panics, and the cases read
//! stored state through the observer handle.

mod support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    InMemoryRecordStore, PageLimit, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryKey, DestinationId, EffectKind, EventId,
    EventKind, EventStatus, FencingToken, Key, Operation, OperationId, OperationState, Receipt,
    Serves, SourceId, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState, Timestamp, Wait,
    WaitState, WorkerId,
};
use tod_core::verbs::{
    DueWait, EffectRequest, LEASE_TERM_MS, Lease, SettleOutcome, Settlement, Step, StepEnd,
    WaitRequest, WakeContext, Work,
};
use tod_kernel::{Kernel, KernelError};

use support::{
    Hooked, NoScan, Rig, Scripted, Stream, arrival, assert_refused, kernel_of, locked, snapshot,
    tod_seed, tracker, wait_on,
};

const SETTLES: &str = "acceptance::p3::interrupted_step_settles_once";
const PARKS: &str = "acceptance::p3::park_needs_registered_wake";
const TAKES: &str = "acceptance::p3::fresh_worker_finishes_from_the_record";

/// Each `next_work` call requests one page with limit `PAGE`.
const PAGE: PageLimit = PageLimit::MAX;
const WAKES: usize = 16;
const CONTEXTS: usize = 4;
const RECONCILE_MS: u64 = LEASE_TERM_MS / 2;
const RECONCILES: usize = 4;

fn board() -> DestinationId {
    DestinationId::new("board").unwrap()
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn store_now(rig: &Rig) -> u64 {
    rig.observer().now().unwrap().as_millis()
}

fn claimed_at(lease: &Lease) -> u64 {
    lease.expires_at.as_millis() - LEASE_TERM_MS
}

#[derive(Clone, Copy)]
struct Run {
    case: &'static str,
    seed: u64,
    /// `kills` gives the applied commit counts at which the first worker and its successor are killed,
    /// respectively.
    kills: [Option<u64>; 2],
}

impl fmt::Display for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at TOD_SEED={}", self.case, self.seed)?;
        match self.kills {
            [None, _] => f.write_str(", clean run"),
            [Some(first), None] => write!(f, ", the first worker killed after {first} commits"),
            [Some(first), Some(second)] => write!(
                f,
                ", the first worker killed after {first} commits and its successor after {second}"
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct Killable {
    commits: u64,
    killed: bool,
}

struct Swept {
    first: Killable,
    second: Option<Killable>,
}

/// `sweep` covers every first-worker kill point and every successor kill point reachable after that first
/// kill, and returns the number of runs.
fn sweep(case: &'static str, seed: u64, judge: Judge) -> usize {
    let script = script(case, seed);
    let body = |run| played(&script, judge, run);
    let clean = Run {
        case,
        seed,
        kills: [None, None],
    };
    let swept = body(clean);
    assert!(
        !swept.first.killed,
        "{clean}: the clean run refused a commit"
    );
    assert!(swept.second.is_none(), "{clean}: a successor ran");
    let mut runs = 1;
    for first in 0..swept.first.commits {
        let run = Run {
            kills: [Some(first), None],
            ..clean
        };
        let swept = body(run);
        runs += 1;
        assert!(swept.first.killed, "{run}: the kill refused no commit");
        let Some(second) = swept.second else {
            panic!("{run}: no successor ran");
        };
        assert!(
            !second.killed,
            "{run}: the clean successor refused a commit"
        );
        for after in 0..second.commits {
            let run = Run {
                kills: [Some(first), Some(after)],
                ..clean
            };
            let swept = body(run);
            runs += 1;
            assert!(
                swept.first.killed,
                "{run}: the first kill refused no commit"
            );
            let killed = swept.second.is_some_and(|second| second.killed);
            assert!(killed, "{run}: the successor's kill refused no commit");
        }
    }
    runs
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Wait,
    Effect,
    Both,
    TwoEffects,
}

impl Shape {
    const ALL: [Self; 4] = [Self::Wait, Self::Effect, Self::Both, Self::TwoEffects];

    fn waits(self) -> bool {
        matches!(self, Self::Wait | Self::Both)
    }

    fn continuations(self) -> usize {
        match self {
            Self::Wait | Self::Effect => 1,
            Self::Both | Self::TwoEffects => 2,
        }
    }
}

/// `Early` takes a wait's completion in right after the commit that stores the wait, inside the storing
/// call; `Late` takes it in after that call returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrives {
    Early,
    Late,
    Never,
}

#[derive(Clone, Copy, Debug)]
struct Planned {
    shape: Shape,
    ahead: bool,
    offset: u64,
    arrives: Arrives,
}

/// `script` generates two to four events, including a two-continuation event, a waiting event, and an
/// `ahead` event. A script with two or more waits holds one that completes and one that times out.
fn script(case: &str, seed: u64) -> Vec<Planned> {
    let mut stream = Stream::new(seed, case);
    let count = 2 + stream.index(3);
    let arrivals = [Arrives::Early, Arrives::Late, Arrives::Never];
    let mut events: Vec<Planned> = (0..count)
        .map(|_| Planned {
            shape: Shape::ALL[stream.index(Shape::ALL.len())],
            ahead: stream.chance(),
            offset: stream.between(1, LEASE_TERM_MS),
            arrives: arrivals[stream.index(arrivals.len())],
        })
        .collect();
    if events
        .iter()
        .all(|planned| planned.shape.continuations() == 1)
    {
        let both = stream.chance();
        events[stream.index(count)].shape = if both { Shape::Both } else { Shape::TwoEffects };
    }
    if !events.iter().any(|planned| planned.shape.waits()) {
        let planned = &mut events[stream.index(count)];
        let two = planned.shape.continuations() == 2;
        planned.shape = if two { Shape::Both } else { Shape::Wait };
    }
    if !events.iter().any(|planned| planned.ahead) {
        events[stream.index(count)].ahead = true;
    }
    let waits: Vec<usize> = (0..count).filter(|&n| events[n].shape.waits()).collect();
    if waits.iter().all(|&n| events[n].arrives == Arrives::Early) {
        events[waits[0]].arrives = arrivals[1 + stream.index(2)];
    }
    if let [first, second, ..] = waits[..] {
        if waits.iter().all(|&n| events[n].arrives == Arrives::Never) {
            events[first].arrives = arrivals[stream.index(2)];
        }
        if waits.iter().all(|&n| events[n].arrives != Arrives::Never) {
            events[second].arrives = Arrives::Never;
        }
    }
    events
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Judge {
    Settles,
    Parks,
    Takes,
}

struct Host {
    ports: InMemoryPorts,
    kernel: Kernel,
    source: SourceId,
}

impl Host {
    fn new(rig: &Rig) -> Self {
        let ports = rig.ports.worker();
        ports.clock().set(rig.at());
        let mut wired = ports.ports();
        wired.record_store = NoScan::over(rig.worker_store());
        let kernel = Kernel::new(wired, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let source = rig.source.clone();
        Self {
            ports,
            kernel,
            source,
        }
    }

    fn take_in(&self, arrival: Arrival) -> EventId {
        self.ports.intake().push(&self.source, arrival);
        let stored = self.kernel.intake(&self.source, 8).unwrap().stored;
        let [event] = stored[..] else {
            panic!("intake stored {stored:?} for one arrival");
        };
        event
    }
}

struct Named {
    event: EventId,
    keys: Vec<Key>,
    ahead: Option<Key>,
}

struct Awaited {
    n: usize,
    correlation: CorrelationId,
    arrives: Arrives,
}

#[derive(Default)]
struct Seen {
    boundaries: u64,
    handled: BTreeMap<EventId, u64>,
    settled: BTreeMap<CorrelationId, Versioned>,
    looked: BTreeMap<CorrelationId, usize>,
    completions: BTreeMap<CorrelationId, EventId>,
    last: Option<Task>,
    park_boundary: Option<u64>,
    wake_boundary: Option<u64>,
}

/// `Watch` checks the run's invariants through its observer handle whenever `boundary` is called.
struct Watch {
    run: Run,
    observer: InMemoryRecordStore,
    task: TaskId,
    named: Vec<Named>,
    awaited: Vec<Awaited>,
    host: Host,
    settling: AtomicBool,
    seen: Mutex<Seen>,
}

impl Watch {
    fn boundary(&self) {
        let mut seen = locked(&self.seen);
        seen.boundaries += 1;
        let at = format!("at commit boundary {}", seen.boundaries);
        self.checked(&mut seen, &at);
        self.arrive(&mut seen, Arrives::Early);
    }

    fn check(&self, at: &str) {
        self.checked(&mut locked(&self.seen), at);
    }

    fn arrive_late(&self) {
        self.arrive(&mut locked(&self.seen), Arrives::Late);
    }

    fn arrive(&self, seen: &mut Seen, when: Arrives) {
        for awaited in &self.awaited {
            let correlation = awaited.correlation;
            let taken = seen.completions.contains_key(&correlation);
            if awaited.arrives != when || taken || self.get(&Key::Wait(correlation)).is_none() {
                continue;
            }
            let key = format!("completion-{}", awaited.n);
            let event = self
                .host
                .take_in(arrival(&key).with_correlation_id(correlation));
            seen.completions.insert(correlation, event);
        }
    }

    fn get(&self, key: &Key) -> Option<Versioned> {
        self.observer.get(key).unwrap()
    }

    fn rows(&self, kind: RecordKind) -> Vec<Versioned> {
        self.observer.scan(kind).unwrap()
    }

    fn checked(&self, seen: &mut Seen, at: &str) {
        let run = self.run;
        let Some(Record::Task(task)) = self.get(&Key::Task(self.task)).map(Versioned::into_record)
        else {
            panic!("{run}: {at}, the task is absent");
        };
        self.continued(at);
        for (correlation, kept) in &seen.settled {
            let row = self.get(&Key::Wait(*correlation));
            let rule = "keeps its record and its store version";
            assert_eq!(
                row.as_ref(),
                Some(kept),
                "{run}: {at}, the settled {correlation:?} {rule}"
            );
        }
        let settling = self.settling.load(Ordering::SeqCst);
        let mut open = false;
        for row in self.rows(RecordKind::Wait) {
            let Record::Wait(wait) = row.record() else {
                continue;
            };
            open |= wait.task == self.task && wait.state == WaitState::Open;
            let correlation = wait.correlation_id;
            if wait.state != WaitState::Open && !seen.settled.contains_key(&correlation) {
                if !settling {
                    *seen.looked.entry(correlation).or_default() += 1;
                }
                seen.settled.insert(correlation, row);
            }
        }
        let waiting = task.state == TaskState::Waiting;
        assert!(
            !waiting || open,
            "{run}: {at}, the task is Waiting with no Open wait"
        );
        for (&id, &version) in &seen.handled {
            let row = self.get(&Key::Event(id)).map(|row| row.version());
            let rule = "keeps the store version it had when first read Handled";
            assert_eq!(row, Some(version), "{run}: {at}, the event {id:?} {rule}");
        }
        for row in self.rows(RecordKind::Event) {
            if let Record::Event(event) = row.record()
                && event.status == EventStatus::Handled
            {
                seen.handled.entry(event.id).or_insert(row.version());
            }
        }
        let now = self.observer.now().unwrap();
        let Some(last) = seen.last.replace(task.clone()) else {
            seen.park_boundary = waiting.then_some(seen.boundaries);
            return;
        };
        if waiting && last.state != TaskState::Waiting && seen.park_boundary.is_none() {
            seen.park_boundary = Some(seen.boundaries);
        }
        if last.state == TaskState::Waiting && task.state == TaskState::Pending {
            let lease = (task.lease_holder, task.lease_expires_at);
            let held = (last.lease_holder, last.lease_expires_at);
            assert_eq!(
                lease, held,
                "{run}: {at}, the wake keeps the parker's holder and expiry"
            );
            let in_term = task.lease_expires_at.is_some_and(|expiry| now <= expiry);
            if in_term && seen.wake_boundary.is_none() {
                seen.wake_boundary = Some(seen.boundaries);
            }
        }
    }

    fn continued(&self, at: &str) {
        let run = self.run;
        for (n, named) in self.named.iter().enumerate() {
            let event = self
                .get(&Key::Event(named.event))
                .map(Versioned::into_record);
            let handled =
                matches!(event, Some(Record::Event(event)) if event.status == EventStatus::Handled);
            for key in &named.keys {
                let stored = self.get(key).is_some();
                if handled {
                    assert!(
                        stored,
                        "{run}: {at}, event {n} is Handled while {key:?} is absent"
                    );
                } else if named.ahead.as_ref() != Some(key) {
                    let rule = "which its step commits, is stored while the event is Pending";
                    assert!(!stored, "{run}: {at}, {key:?} of event {n}, {rule}");
                }
            }
        }
    }
}

struct Realized {
    planned: Planned,
    wait: Option<CorrelationId>,
    effects: Vec<EffectRequest>,
    operations: Vec<OperationId>,
}

impl Realized {
    fn request(&self, claimed: u64) -> Option<WaitRequest> {
        let deadline = claimed + self.planned.offset;
        self.wait.map(|correlation| wait_on(correlation, deadline))
    }

    fn step(&self, event: EventId, claimed: u64) -> Step {
        let waits = self.request(claimed).into_iter().collect();
        Step::new(vec![event], waits, self.effects.clone(), StepEnd::Continue)
    }

    fn keys(&self) -> Vec<Key> {
        let waits = self.wait.map(Key::Wait).into_iter();
        waits
            .chain(self.operations.iter().map(|&id| Key::Operation(id)))
            .collect()
    }

    /// `ahead_key` selects the first key, so a wait takes precedence over every operation.
    fn ahead_key(&self) -> Option<Key> {
        self.planned.ahead.then(|| self.keys()[0].clone())
    }
}

#[derive(Default)]
struct Tally {
    settled: BTreeMap<CorrelationId, usize>,
    refused_offers: usize,
    offers: Vec<DueWait>,
    steps: Vec<(&'static str, EventId)>,
}

/// `Crash` models a stop before the send: when the commit count reaches `kill`, `deliver` triggers the
/// store's kill with an empty commit and returns `Unavailable`.
struct Crash {
    inner: Arc<Scripted>,
    store: Arc<Hooked>,
    kill: Option<u64>,
}

impl Destination for Crash {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let records = self.store.records();
        if self.kill == Some(records.commits()) {
            let fired = records.commit(Transaction::new());
            assert!(
                fired.is_err() && records.killed(),
                "the kill refuses the next commit"
            );
            let stopped = "the worker stopped before its send";
            return Err(PortError::new(PortErrorKind::Unavailable, stopped));
        }
        self.inner.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.inner.lookup(operation)
    }
}

struct Fx {
    rig: Rig,
    run: Run,
    judge: Judge,
    task: TaskId,
    steps: Vec<Realized>,
    table: BTreeMap<ContentHash, usize>,
    reconciles: Vec<CorrelationId>,
    tally: RefCell<Tally>,
    watch: Arc<Watch>,
}

impl Fx {
    fn new(script: &[Planned], run: Run, judge: Judge) -> Self {
        let rig = Rig::new();
        let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
        scope.authority = scope.authority.with_publish(board());
        rig.put(Record::Scope(scope));
        let home = CompartmentId::of(rig.scope);
        let subject = SubjectId::mint(rig.at(), rig.draw()).unwrap();
        let kind = SubjectKind::new("finding").unwrap();
        let finding = Subject::new(subject, kind, rig.scope, home, rig.at());
        rig.put(Record::Subject(finding));
        let build = EventKind::new("build").unwrap();
        let key = DeliveryKey::new("event-0").unwrap();
        let first = Arrival::new(key, build, vec![subject], b"event-0".to_vec());
        let first = rig.take_in(first);
        let task = rig.kernel.bind(first).unwrap().expect("bind makes a task");
        let mut events = vec![first];
        for n in 1..script.len() {
            events.push(rig.take_in(arrival(&format!("event-{n}")).with_task(task)));
        }
        let table = (0..script.len())
            .map(|n| (ContentHash::of(format!("event-{n}").as_bytes()), n))
            .collect();
        let serves = Serves::Finding(subject);
        let mut steps = Vec::new();
        for (n, &planned) in script.iter().enumerate() {
            let destinations = match planned.shape {
                Shape::Wait => vec![],
                Shape::Effect | Shape::Both => vec![tracker()],
                Shape::TwoEffects => vec![tracker(), board()],
            };
            let kind = EffectKind::new(&format!("note-{n}")).unwrap();
            let effects = (destinations.iter().enumerate())
                .map(|(d, to)| {
                    let comment = format!("comment {d} of event {n}").into_bytes();
                    EffectRequest::new(kind.clone(), to.clone(), comment)
                })
                .collect();
            let operations = (destinations.iter())
                .map(|to| OperationId::derive(home, task, serves, &kind, to))
                .collect();
            let wait = planned.shape.waits().then(|| rig.correlation());
            steps.push(Realized {
                planned,
                wait,
                effects,
                operations,
            });
        }
        let reconciles = (0..RECONCILES).map(|_| rig.correlation()).collect();
        let named = (steps.iter().zip(&events))
            .map(|(step, &event)| Named {
                event,
                keys: step.keys(),
                ahead: step.ahead_key(),
            })
            .collect();
        let awaited = (steps.iter().enumerate())
            .filter_map(|(n, step)| {
                let arrives = step.planned.arrives;
                step.wait.map(|correlation| Awaited {
                    n,
                    correlation,
                    arrives,
                })
            })
            .collect();
        let watch = Arc::new(Watch {
            run,
            observer: rig.worker_store(),
            task,
            named,
            awaited,
            host: Host::new(&rig),
            settling: AtomicBool::new(false),
            seen: Mutex::default(),
        });
        Self {
            rig,
            run,
            judge,
            task,
            steps,
            table,
            reconciles,
            tally: RefCell::default(),
            watch,
        }
    }

    fn worker(
        &self,
        label: &'static str,
        kill: Option<u64>,
        faults: Vec<PortErrorKind>,
    ) -> Worker<'_> {
        let store = Hooked::over(self.rig.worker_store());
        if let Some(commits) = kill {
            store.records().kill_after(commits);
        }
        let watch = Arc::clone(&self.watch);
        store.record_commits(move |_: &Transaction| watch.boundary());
        let destination = self.rig.destination.sharing(label, faults);
        let crash = Arc::new(Crash {
            inner: destination.clone(),
            store: store.clone(),
            kill,
        });
        let kernel = kernel_of(&self.rig, store.clone(), crash);
        Worker {
            fx: self,
            label,
            kernel,
            store,
            destination,
            replaces: Cell::new(None),
        }
    }

    fn successor(&self, label: &'static str, kill: Option<u64>) -> Worker<'_> {
        let held = self.task_row();
        if let Some(expiry) = held.lease_expires_at {
            self.rig.observer().set(at(expiry.as_millis() + 1));
        }
        let worker = self.worker(label, kill, vec![]);
        worker
            .replaces
            .set(Some((held.lease_holder, held.fencing_token)));
        worker
    }

    fn task_row(&self) -> Task {
        self.rig.task(self.task).0
    }

    fn rows<T>(&self, kind: RecordKind, pick: impl Fn(Record) -> Option<T>) -> Vec<T> {
        let rows = self.rig.observer().scan(kind).unwrap().into_iter();
        rows.filter_map(|row| pick(row.into_record())).collect()
    }

    fn waits(&self) -> Vec<Wait> {
        self.rows(RecordKind::Wait, |record| match record {
            Record::Wait(wait) if wait.task == self.task => Some(wait),
            _ => None,
        })
    }

    fn operations(&self) -> Vec<Operation> {
        self.rows(RecordKind::Operation, |record| match record {
            Record::Operation(operation) if operation.task == self.task => Some(operation),
            _ => None,
        })
    }

    fn pending(&self) -> Vec<EventId> {
        self.rows(RecordKind::Event, |record| match record {
            Record::Event(event)
                if event.task == Some(self.task) && event.status == EventStatus::Pending =>
            {
                Some(event.id)
            }
            _ => None,
        })
    }

    fn open_waits(&self) -> Vec<(CorrelationId, u64)> {
        let waits = self.waits().into_iter();
        let open = waits.filter(|wait| wait.state == WaitState::Open);
        open.map(|wait| (wait.correlation_id, wait.deadline.as_millis()))
            .collect()
    }

    fn advance(&self) {
        let task = self.task_row();
        let now = store_now(&self.rig);
        let mut next: Vec<u64> = self.open_waits().into_iter().map(|(_, due)| due).collect();
        if matches!(task.state, TaskState::Pending | TaskState::Running) {
            let expiry = task.lease_expires_at;
            next.push(expiry.map_or(now, |expiry| expiry.as_millis() + 1));
        }
        let Some(to) = next.into_iter().min().filter(|&to| to > now) else {
            let state = task.state;
            panic!(
                "{}: at {now} the {state:?} task has no later deadline or expiry",
                self.run
            );
        };
        self.rig.observer().set(at(to));
    }

    fn matches_store(&self, context: &WakeContext, what: &str) {
        let run = self.run;
        let mut waits = context.waits.clone();
        waits.sort_unstable_by_key(|wait| wait.correlation_id);
        let mut operations = context.operations.clone();
        operations.sort_unstable_by_key(|operation| operation.id);
        assert_eq!(
            context.task,
            self.task_row(),
            "{run}: {what} holds the stored task"
        );
        assert_eq!(
            waits,
            self.waits(),
            "{run}: {what} holds the task's stored waits"
        );
        let held = self.operations();
        assert_eq!(
            operations, held,
            "{run}: {what} holds the task's stored operations"
        );
        let pending = self.pending();
        assert_eq!(
            context.pending_events, pending,
            "{run}: {what} lists the pending events"
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Woke {
    Done,
    Parked,
    Unlisted,
}

struct Worker<'a> {
    fx: &'a Fx,
    label: &'static str,
    kernel: Kernel,
    store: Arc<Hooked>,
    destination: Arc<Scripted>,
    replaces: Cell<Option<(Option<WorkerId>, FencingToken)>>,
}

impl Worker<'_> {
    fn records(&self) -> &InMemoryRecordStore {
        self.store.records()
    }

    fn swept(&self) -> Killable {
        let records = self.records();
        Killable {
            commits: records.commits(),
            killed: records.killed(),
        }
    }

    /// `answered` returns `None` for any result if the worker's kill has fired; an error before the kill
    /// fails the run.
    #[track_caller]
    fn answered<T>(&self, what: &str, got: Result<T, KernelError>) -> Option<T> {
        self.fx.watch.arrive_late();
        if self.records().killed() {
            return None;
        }
        match got {
            Ok(value) => Some(value),
            Err(error) => panic!(
                "{}: {what} by the {} worker returned Err({error:?})",
                self.fx.run, self.label
            ),
        }
    }

    fn settle(&self, due: &DueWait) -> Option<()> {
        let (correlation, watch) = (due.correlation_id, &self.fx.watch);
        self.fx.tally.borrow_mut().offers.push(due.clone());
        watch.settling.store(true, Ordering::SeqCst);
        let mut got = self.kernel.settle_wait(correlation, due.offer);
        let refused = matches!(
            got,
            Err(KernelError::NotCorrelated | KernelError::WrongTask)
        );
        if refused && matches!(due.offer, Settlement::Completion(_)) {
            self.fx.tally.borrow_mut().refused_offers += 1;
            got = self.kernel.settle_wait(correlation, Settlement::Timeout);
        }
        watch.settling.store(false, Ordering::SeqCst);
        if self.answered("settle_wait", got)? == SettleOutcome::Settled {
            let mut tally = self.fx.tally.borrow_mut();
            *tally.settled.entry(correlation).or_default() += 1;
        }
        Some(())
    }

    fn context(&self, task: TaskId) -> Option<WakeContext> {
        let mut got = self.kernel.wake_context(task);
        for _ in 1..CONTEXTS {
            if got != Err(KernelError::Contended) {
                break;
            }
            got = self.kernel.wake_context(task);
        }
        let context = self.answered("wake_context", got)?;
        let what = format!("the {} worker's wake context", self.label);
        self.fx.matches_store(&context, &what);
        Some(context)
    }

    fn drive(&self, must_list: bool) -> Option<()> {
        let mut must_list = must_list;
        for _ in 0..WAKES {
            match self.wake(must_list)? {
                Woke::Done => return Some(()),
                Woke::Parked | Woke::Unlisted => self.fx.advance(),
            }
            must_list = false;
        }
        panic!(
            "{}: the {} worker took {WAKES} wakes",
            self.fx.run, self.label
        );
    }

    fn wake(&self, must_list: bool) -> Option<Woke> {
        let Some(task) = self.listed(must_list)? else {
            return Some(Woke::Unlisted);
        };
        let lease = self.claimed(task)?;
        let context = self.context(task)?;
        self.stepped(&lease, &context)?;
        let context = self.context(task)?;
        let stuck = self.dispatched(&lease, &context)?;
        self.closed(&lease, &context, stuck)
    }

    fn listed(&self, must_list: bool) -> Option<Option<TaskId>> {
        let (run, label) = (self.fx.run, self.label);
        let work = self.answered("next_work", self.kernel.next_work(PAGE))?;
        for due in &work.due {
            self.settle(due)?;
        }
        let work = self.answered("next_work after settling", self.kernel.next_work(PAGE))?;
        match work.claimable[..] {
            [] if !must_list => Some(None),
            [task] if task == self.fx.task => Some(Some(task)),
            ref other => panic!("{run}: next_work lists {other:?} for the {label} worker"),
        }
    }

    fn claimed(&self, task: TaskId) -> Option<Lease> {
        let (run, label) = (self.fx.run, self.label);
        let lease = self.answered("claim", self.kernel.claim(task))?;
        if let Some((holder, token)) = self.replaces.take() {
            let held = self.fx.task_row();
            assert_ne!(
                held.lease_holder, holder,
                "{run}: the {label} worker's claim takes the lease"
            );
            assert!(
                lease.token > token,
                "{run}: the {label} worker's claim raises the token"
            );
        }
        self.answered("reconcile_task", self.kernel.reconcile_task(task))?;
        Some(lease)
    }

    fn stepped(&self, lease: &Lease, context: &WakeContext) -> Option<()> {
        let (run, label, task) = (self.fx.run, self.label, lease.task);
        for &event in &context.pending_events {
            let read = self.kernel.read(task, &Key::Event(event));
            let Record::Event(read) = self.answered("read of a pending event", read)? else {
                panic!("{run}: the read of {event:?} returns another record");
            };
            let Some(&n) = self.fx.table.get(&read.payload_hash) else {
                panic!(
                    "{run}: the {label} worker reads the pending {event:?}, which no step names"
                );
            };
            let step = &self.fx.steps[n];
            if step.planned.ahead {
                self.ahead(lease, step)?;
            }
            let stepped = self
                .kernel
                .commit_step(lease, step.step(event, claimed_at(lease)));
            self.answered("commit_step", stepped)?;
            self.fx.tally.borrow_mut().steps.push((label, event));
        }
        Some(())
    }

    fn ahead(&self, lease: &Lease, step: &Realized) -> Option<()> {
        if let Some(request) = step.request(claimed_at(lease)) {
            let registered = self.kernel.register_wait(lease, request);
            self.answered("register_wait ahead of its step", registered)?;
        } else {
            let requested = self.kernel.request_effect(lease, step.effects[0].clone());
            let id = self.answered("request_effect ahead of its step", requested)?;
            let run = self.fx.run;
            assert_eq!(
                id, step.operations[0],
                "{run}: the operation id is the derived one"
            );
        }
        Some(())
    }

    fn dispatched(&self, lease: &Lease, context: &WakeContext) -> Option<bool> {
        let mut stuck = false;
        for operation in &context.operations {
            let state = match operation.state {
                OperationState::Intended | OperationState::Dispatched => {
                    let sent = self.kernel.dispatch(lease, operation.id);
                    self.answered("dispatch", sent)?
                }
                state => state,
            };
            stuck |= matches!(state, OperationState::Failed | OperationState::Unknown);
        }
        Some(stuck)
    }

    fn closed(&self, lease: &Lease, context: &WakeContext, stuck: bool) -> Option<Woke> {
        let open = (context.waits.iter()).any(|wait| wait.state == WaitState::Open);
        if stuck && !open {
            let held: BTreeSet<CorrelationId> = (context.waits.iter())
                .map(|wait| wait.correlation_id)
                .collect();
            let free = self.fx.reconciles.iter().find(|id| !held.contains(id));
            let Some(&correlation) = free else {
                panic!(
                    "{}: no correlation id is left for a reconcile wait",
                    self.fx.run
                );
            };
            let request = wait_on(correlation, claimed_at(lease) + RECONCILE_MS);
            let registered = self.kernel.register_wait(lease, request);
            self.answered("register_wait behind unsettled work", registered)?;
        }
        let then = if open || stuck {
            StepEnd::Park
        } else {
            StepEnd::Finish
        };
        let closing = Step::new(vec![], vec![], vec![], then);
        self.answered("the closing step", self.kernel.commit_step(lease, closing))?;
        Some(if then == StepEnd::Finish {
            Woke::Done
        } else {
            Woke::Parked
        })
    }
}

impl Fx {
    fn take_over(&self, label: &'static str, kill: Option<u64>) -> Killable {
        let run = self.run;
        let pending = self.pending();
        self.watch
            .check(&format!("at the kill point before the {label} worker"));
        let worker = self.successor(label, kill);
        let done = worker.drive(true).is_some();
        let swept = worker.swept();
        assert!(
            done != swept.killed,
            "{run}: the {label} worker finishes unless killed"
        );
        if self.judge == Judge::Takes {
            let tally = self.tally.borrow();
            let own = tally.steps.iter().filter(|&&(by, _)| by == label);
            let mut stepped: Vec<EventId> = own.map(|&(_, event)| event).collect();
            stepped.sort_unstable();
            let once = stepped.windows(2).all(|pair| pair[0] != pair[1]);
            assert!(
                once,
                "{run}: the {label} worker steps an event twice: {stepped:?}"
            );
            if swept.killed {
                let within = stepped.iter().all(|event| pending.contains(event));
                assert!(
                    within,
                    "{run}: the {label} worker steps {stepped:?} of {pending:?}"
                );
            } else {
                let rule = "steps exactly the events pending at the kill point";
                assert_eq!(stepped, pending, "{run}: the {label} worker {rule}");
            }
        }
        swept
    }

    fn ended(&self, clean: bool) {
        let run = self.run;
        self.watch.check("at the end");
        assert_eq!(
            self.task_row().state,
            TaskState::Done,
            "{run}: the task ends Done"
        );
        self.settled_as_planned();
        let refused = self.tally.borrow().refused_offers;
        assert_eq!(refused, 0, "{run}: no worker meets a refused offer");
        match self.judge {
            Judge::Settles => self.settled_once(),
            Judge::Parks if clean => {
                let seen = locked(&self.watch.seen);
                let swept = |at: Option<u64>| at.is_some_and(|at| at < seen.boundaries);
                let rule = "stands among the first worker's kill points";
                assert!(
                    swept(seen.park_boundary),
                    "{run}: a kill after a park {rule}"
                );
                assert!(
                    swept(seen.wake_boundary),
                    "{run}: a wake in the parker's term {rule}"
                );
            }
            Judge::Parks | Judge::Takes => {}
        }
    }

    fn settled_as_planned(&self) {
        let run = self.run;
        let seen = locked(&self.watch.seen);
        for awaited in &self.watch.awaited {
            let (n, correlation) = (awaited.n, awaited.correlation);
            let Some(Record::Wait(wait)) = self
                .watch
                .get(&Key::Wait(correlation))
                .map(Versioned::into_record)
            else {
                panic!("{run}: the wait of event {n} is absent");
            };
            let completion = seen.completions.get(&correlation);
            let want = if completion.is_some() {
                WaitState::Completed
            } else {
                WaitState::TimedOut
            };
            assert_eq!(
                wait.state, want,
                "{run}: the wait of event {n} settles as planned"
            );
            assert_eq!(
                completion.is_some(),
                awaited.arrives != Arrives::Never,
                "{run}: event {n}"
            );
            if let Some(&id) = completion {
                let event = self.rig.event(id);
                let got = (event.status, event.task);
                let want = (EventStatus::Handled, Some(self.task));
                assert_eq!(got, want, "{run}: the completion of event {n}'s wait");
            }
        }
    }

    fn settled_once(&self) {
        let run = self.run;
        let (tally, seen) = (self.tally.borrow(), locked(&self.watch.seen));
        for awaited in &self.watch.awaited {
            let correlation = awaited.correlation;
            let by_loop = tally.settled.get(&correlation).copied().unwrap_or(0);
            let by_look = seen.looked.get(&correlation).copied().unwrap_or(0);
            let rule = "gets one Settled answer over all workers";
            assert_eq!(
                by_loop + by_look,
                1,
                "{run}: the wait of event {} {rule}",
                awaited.n
            );
        }
        drop(seen);
        let want: BTreeSet<OperationId> = (self.steps.iter())
            .flat_map(|step| step.operations.iter().copied())
            .collect();
        let operations = self.operations();
        let held: BTreeSet<OperationId> = operations.iter().map(|operation| operation.id).collect();
        assert_eq!(
            held, want,
            "{run}: each operation the script names has one row"
        );
        let to = self.rig.ports.destination();
        for operation in &operations {
            let (id, destination) = (operation.id, &operation.destination);
            let sends = to
                .sends(destination)
                .iter()
                .filter(|&&sent| sent == id)
                .count();
            let writes = to.writes(destination);
            let writes = (writes.iter())
                .filter(|write| write.operation_id() == id)
                .count();
            let got = (operation.state, sends, writes);
            let rule = "is Confirmed with one send and one write";
            assert_eq!(
                got,
                (OperationState::Confirmed, 1, 1),
                "{run}: {id:?} {rule}"
            );
        }
        let later = kernel_of(
            &self.rig,
            NoScan::over(self.rig.worker_store()),
            self.rig.destination.clone(),
        );
        let before = snapshot(self.rig.observer());
        for due in &tally.offers {
            let again = later.settle_wait(due.correlation_id, due.offer);
            let settled = matches!(again, Ok(SettleOutcome::AlreadySettled(_)));
            assert!(
                settled,
                "{run}: a later worker's repeat of {due:?} returns {again:?}"
            );
        }
        let rule = "leave every record and its store version as they were";
        assert_eq!(
            snapshot(self.rig.observer()),
            before,
            "{run}: the repeated offers {rule}"
        );
    }
}

fn played(script: &[Planned], judge: Judge, run: Run) -> Swept {
    let fx = Fx::new(script, run, judge);
    let first = fx.worker("first", run.kills[0], vec![]);
    let done = first.drive(false).is_some();
    let first = first.swept();
    assert!(
        done != first.killed,
        "{run}: the first worker finishes unless killed"
    );
    if !first.killed {
        fx.ended(true);
        return Swept {
            first,
            second: None,
        };
    }
    let second = fx.take_over("second", run.kills[1]);
    if second.killed {
        fx.take_over("third", None);
    }
    fx.ended(false);
    Swept {
        first,
        second: Some(second),
    }
}

fn bare_park() -> Step {
    Step::new(vec![], vec![], vec![], StepEnd::Park)
}

fn completion_of(rig: &Rig, correlation: CorrelationId) -> EventId {
    rig.take_in(arrival("completion").with_correlation_id(correlation))
}

fn open_wait(rig: &Rig, lease: &Lease, deadline: u64) -> CorrelationId {
    let correlation = rig.correlation();
    let registered = rig
        .kernel
        .register_wait(lease, wait_on(correlation, deadline));
    assert_eq!(
        registered,
        Ok(WaitState::Open),
        "the registration stores an Open wait"
    );
    correlation
}

/// `cause` decides whether `setup` leaves the condition that refuses the park in place.
fn refused_then_parked(run: &str, what: &str, setup: impl Fn(&Rig, &Lease, bool) -> Step) {
    for cause in [true, false] {
        let (rig, store) = Rig::over(NoScan::over);
        let lease = rig.leased_task("parker");
        let step = setup(&rig, &lease, cause);
        let park = || rig.kernel.commit_step(&lease, step.clone());
        if cause {
            let illegal = KernelError::IllegalTransition;
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                illegal,
                park,
            );
            continue;
        }
        assert_eq!(
            park(),
            Ok(()),
            "{run}: the park {what} commits without the cause"
        );
        let state = rig.task(lease.task).0.state;
        assert_eq!(
            state,
            TaskState::Waiting,
            "{run}: the park {what} leaves the task Waiting"
        );
        let listed = rig
            .kernel
            .next_work(PAGE)
            .unwrap()
            .claimable
            .contains(&lease.task);
        assert!(
            !listed,
            "{run}: next_work lists the task the park {what} left Waiting"
        );
    }
}

fn refused_parks(run: &str, offset: u64) {
    refused_then_parked(run, "with no wait", |rig, lease, cause| {
        if !cause {
            open_wait(rig, lease, store_now(rig) + offset);
        }
        bare_park()
    });
    refused_then_parked(run, "with only settled waits", |rig, lease, cause| {
        let deadline = store_now(rig) + offset;
        let (timed, completed) = (
            open_wait(rig, lease, deadline),
            open_wait(rig, lease, deadline),
        );
        let completion = Settlement::Completion(completion_of(rig, completed));
        let settled = rig.kernel.settle_wait(completed, completion);
        assert_eq!(
            settled,
            Ok(SettleOutcome::Settled),
            "{run}: the completion settles"
        );
        rig.observer().set(at(deadline));
        let settled = rig.kernel.settle_wait(timed, Settlement::Timeout);
        assert_eq!(
            settled,
            Ok(SettleOutcome::Settled),
            "{run}: the timeout settles"
        );
        if !cause {
            open_wait(rig, lease, deadline + offset);
        }
        bare_park()
    });
    refused_then_parked(
        run,
        "beside another task's open wait",
        |rig, lease, cause| {
            let other = rig.leased_task("other");
            open_wait(rig, &other, store_now(rig) + offset);
            if !cause {
                open_wait(rig, lease, store_now(rig) + offset);
            }
            bare_park()
        },
    );
    let born = |listed: bool| {
        move |rig: &Rig, _: &Lease, cause: bool| {
            let correlation = rig.correlation();
            let completion = cause.then(|| completion_of(rig, correlation));
            let handled = completion.filter(|_| listed).into_iter().collect();
            let request = wait_on(correlation, store_now(rig) + offset);
            Step::new(handled, vec![request], vec![], StepEnd::Park)
        }
    };
    refused_then_parked(run, "behind its own wait born Completed", born(true));
    refused_then_parked(run, "that leaves its born completion unlisted", born(false));
}

fn woken_after_the_term(run: &str, offset: u64, by_completion: bool) {
    let (rig, _) = Rig::over(NoScan::over);
    let lease = rig.leased_task("parker");
    let (task, expiry) = (lease.task, lease.expires_at.as_millis());
    let deadline = claimed_at(&lease) + offset;
    let correlation = open_wait(&rig, &lease, deadline);
    let offer = if by_completion {
        Settlement::Completion(completion_of(&rig, correlation))
    } else {
        Settlement::Timeout
    };
    assert_eq!(
        rig.kernel.commit_step(&lease, bare_park()),
        Ok(()),
        "{run}: the park"
    );
    let store = NoScan::over(rig.worker_store());
    let second = kernel_of(&rig, store.clone(), rig.destination.clone());
    let listed = |millis: u64| {
        rig.observer().set(at(millis));
        second.next_work(PAGE).unwrap()
    };
    let nothing = Work::new(vec![], vec![]);
    assert_eq!(
        listed(deadline - 1),
        nothing,
        "{run}: next_work before the deadline"
    );
    let due = vec![DueWait::new(correlation, offer)];
    let work = listed(deadline);
    assert_eq!(
        work,
        Work::new(vec![], due),
        "{run}: next_work at the deadline lists the wait"
    );
    let settled = second.settle_wait(correlation, offer);
    assert_eq!(
        settled,
        Ok(SettleOutcome::Settled),
        "{run}: {offer:?} settles the wait"
    );
    let state = rig.task(task).0.state;
    assert_eq!(state, TaskState::Pending, "{run}: {offer:?} wakes the task");
    for millis in [deadline, expiry] {
        let work = listed(millis);
        assert_eq!(
            work, nothing,
            "{run}: next_work at {millis}, inside the parker's term"
        );
        let held = KernelError::LeaseHeld;
        let claim = || second.claim(task);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            held,
            claim,
        );
    }
    let work = listed(expiry + 1);
    let past = "one millisecond past the parker's expiry";
    assert_eq!(
        work,
        Work::new(vec![task], vec![]),
        "{run}: next_work {past}"
    );
    let granted = second
        .claim(task)
        .unwrap_or_else(|error| panic!("{run}: claim {past}: {error:?}"));
    assert!(
        granted.token > lease.token,
        "{run}: the second worker's claim raises the token"
    );
}

/// The successor inherits one `Failed` or `Unknown` operation with a destination write count of zero.
fn unsettled_work(seed: u64, fault: PortErrorKind, want: OperationState) {
    let run = Run {
        case: TAKES,
        seed,
        kills: [None, None],
    };
    let planned = Planned {
        shape: Shape::Effect,
        ahead: false,
        offset: 1,
        arrives: Arrives::Never,
    };
    let fx = Fx::new(&[planned], run, Judge::Takes);
    let to = fx.rig.ports.destination();
    let first = fx.worker("first", None, vec![fault]);
    assert_eq!(
        first.wake(false),
        Some(Woke::Parked),
        "{run}: the first worker parks"
    );
    let fired = first.destination.faults_ran();
    assert_eq!(
        fired, 1,
        "{run}: the scripted {fault:?} answers the first send"
    );
    let [operation] = &fx.operations()[..] else {
        panic!("{run}: the task holds one operation");
    };
    assert_eq!(
        operation.state, want,
        "{run}: the fault leaves the operation {want:?}"
    );
    assert_eq!(
        to.writes(&tracker()),
        vec![],
        "{run}: the destination holds no write"
    );
    let reconcile = |n: usize| {
        let expiry = fx
            .task_row()
            .lease_expires_at
            .expect("a parked task keeps its expiry");
        let due = expiry.as_millis() - LEASE_TERM_MS + RECONCILE_MS;
        vec![(fx.reconciles[n], due)]
    };
    let rule = "parks behind one wait due at its next reconcile";
    assert_eq!(
        fx.open_waits(),
        reconcile(0),
        "{run}: the first worker {rule}"
    );
    let stored = fx.rig.row(&Key::Operation(operation.id));
    let sends = to.sends(&tracker());
    let second = fx.successor("second", None);
    assert_eq!(
        second.wake(true),
        Some(Woke::Parked),
        "{run}: the successor parks"
    );
    let state = fx.task_row().state;
    assert_eq!(
        state,
        TaskState::Waiting,
        "{run}: the successor leaves the task Waiting"
    );
    assert_eq!(fx.open_waits(), reconcile(1), "{run}: the successor {rule}");
    let calls = second.destination.calls();
    let sent = calls.iter().any(|&(verb, _, _)| verb == "deliver");
    assert!(!sent, "{run}: the successor sends nothing: {calls:?}");
    assert_eq!(
        to.sends(&tracker()),
        sends,
        "{run}: the destination sees no send"
    );
    let row = fx.rig.row(&Key::Operation(operation.id));
    assert_eq!(
        row, stored,
        "{run}: the operation keeps its record and store version"
    );
}

mod acceptance {
    mod p3 {
        use super::super::*;

        #[test]
        fn interrupted_step_settles_once() {
            sweep(SETTLES, tod_seed(), Judge::Settles);
        }

        #[test]
        fn park_needs_registered_wake() {
            let seed = tod_seed();
            let run = format!("{PARKS} at TOD_SEED={seed}");
            let offset = Stream::new(seed, PARKS).between(1, LEASE_TERM_MS);
            refused_parks(&run, offset);
            woken_after_the_term(&run, offset, false);
            woken_after_the_term(&run, offset, true);
            sweep(PARKS, seed, Judge::Parks);
        }

        #[test]
        fn fresh_worker_finishes_from_the_record() {
            let seed = tod_seed();
            sweep(TAKES, seed, Judge::Takes);
            unsettled_work(seed, PortErrorKind::Refused, OperationState::Failed);
            unsettled_work(seed, PortErrorKind::OutcomeUnknown, OperationState::Unknown);
        }
    }
}
