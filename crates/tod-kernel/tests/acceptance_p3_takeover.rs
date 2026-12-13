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
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    InMemoryRecordStore, PageLimit, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryKey, DestinationId, EffectKind, EventId,
    EventKind, EventStatus, FencingToken, Key, OperationId, OperationState, Serves, Subject,
    SubjectId, SubjectKind, TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{
    DueWait, EffectRequest, LEASE_TERM_MS, Lease, SettleOutcome, Settlement, Step, StepEnd,
    WaitRequest, WakeContext, Work,
};
use tod_kernel::{Kernel, KernelError};

use support::{
    Hooked, NoScan, Rig, Scripted, Stream, assert_refused, kernel_of, locked, tod_seed, tracker,
    wait_on,
};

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
fn sweep(case: &'static str, seed: u64, body: impl Fn(Run) -> Swept) -> usize {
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

#[derive(Clone, Copy, Debug)]
struct Planned {
    shape: Shape,
    ahead: bool,
    offset: u64,
    completes: bool,
}

struct Script {
    seed: u64,
    events: Vec<Planned>,
}

impl Script {
    /// `Script::new` generates two to four events, including a two-continuation event, a waiting event, and
    /// an `ahead` event.
    fn new(case: &'static str, seed: u64) -> Self {
        let mut stream = Stream::new(seed, case);
        let count = 2 + stream.index(3);
        let mut events: Vec<Planned> = (0..count)
            .map(|_| Planned {
                shape: Shape::ALL[stream.index(Shape::ALL.len())],
                ahead: stream.chance(),
                offset: stream.between(1, LEASE_TERM_MS),
                completes: stream.chance(),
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
        Self { seed, events }
    }

    fn single(seed: u64, shape: Shape) -> Self {
        let planned = Planned {
            shape,
            ahead: false,
            offset: 1,
            completes: false,
        };
        Self {
            seed,
            events: vec![planned],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Judge {
    Settles,
    Parks,
    Takes,
}

struct Named {
    n: usize,
    event: EventId,
    keys: Vec<Key>,
    ahead: Option<Key>,
}

#[derive(Default)]
struct Seen {
    boundaries: u64,
    handled: BTreeMap<EventId, u64>,
    settled: BTreeMap<Key, Versioned>,
    state: Option<TaskState>,
    park: Option<u64>,
    wake_in_term: Option<u64>,
}

/// `Watch` checks the run's invariants through its observer handle whenever `boundary` is called.
struct Watch {
    run: String,
    judge: Judge,
    observer: InMemoryRecordStore,
    task: TaskId,
    named: Vec<Named>,
    seen: Mutex<Seen>,
}

impl Watch {
    fn boundary(&self) {
        let mut seen = locked(&self.seen);
        seen.boundaries += 1;
        let at = format!("at commit boundary {}", seen.boundaries);
        self.judged(&mut seen, &at);
    }

    fn judge(&self, at: &str) {
        self.judged(&mut locked(&self.seen), at);
    }

    fn get(&self, key: &Key) -> Option<Versioned> {
        self.observer.get(key).unwrap()
    }

    fn judged(&self, seen: &mut Seen, at: &str) {
        let run = &self.run;
        let Some(Record::Task(task)) = self.get(&Key::Task(self.task)).map(Versioned::into_record)
        else {
            panic!("{run}: {at}, the task is absent");
        };
        match self.judge {
            Judge::Settles => {
                self.continued(at);
                for (key, kept) in &seen.settled {
                    let row = self.get(key);
                    let rule = "keeps its record and its store version";
                    assert_eq!(
                        row.as_ref(),
                        Some(kept),
                        "{run}: {at}, the settled {key:?} {rule}"
                    );
                }
                for row in self.observer.scan(RecordKind::Wait).unwrap() {
                    if let Record::Wait(wait) = row.record()
                        && wait.state != WaitState::Open
                    {
                        seen.settled.entry(row.record().key()).or_insert(row);
                    }
                }
            }
            Judge::Parks => {
                let open = self
                    .observer
                    .scan(RecordKind::Wait)
                    .unwrap()
                    .iter()
                    .any(|row| {
                        matches!(row.record(), Record::Wait(wait)
                        if wait.task == self.task && wait.state == WaitState::Open)
                    });
                let waiting = task.state == TaskState::Waiting;
                assert!(
                    !waiting || open,
                    "{run}: {at}, the task is Waiting with no Open wait"
                );
                let now = self.observer.now().unwrap();
                let was = seen.state.replace(task.state);
                let parked = waiting && was != Some(TaskState::Waiting);
                if parked && seen.park.is_none() {
                    seen.park = Some(seen.boundaries);
                }
                let in_term = task.lease_expires_at.is_some_and(|expiry| now <= expiry);
                let woke = was == Some(TaskState::Waiting) && task.state == TaskState::Pending;
                if woke && in_term && seen.wake_in_term.is_none() {
                    seen.wake_in_term = Some(seen.boundaries);
                }
            }
            Judge::Takes => {
                for (&id, &version) in &seen.handled {
                    let row = self.get(&Key::Event(id)).map(|row| row.version());
                    let rule = "keeps the store version it had when first read Handled";
                    assert_eq!(row, Some(version), "{run}: {at}, the event {id:?} {rule}");
                }
                for row in self.observer.scan(RecordKind::Event).unwrap() {
                    if let Record::Event(event) = row.record()
                        && event.status == EventStatus::Handled
                    {
                        seen.handled.entry(event.id).or_insert(row.version());
                    }
                }
            }
        }
    }

    fn continued(&self, at: &str) {
        let run = &self.run;
        for named in &self.named {
            let event = self
                .get(&Key::Event(named.event))
                .map(Versioned::into_record);
            let handled =
                matches!(event, Some(Record::Event(event)) if event.status == EventStatus::Handled);
            let n = named.n;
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
}

#[derive(Default)]
struct Tally {
    settled: BTreeMap<CorrelationId, usize>,
    refused_offers: usize,
    steps: Vec<(&'static str, EventId)>,
}

fn payload(n: usize) -> Vec<u8> {
    format!("the work that event {n} asks for").into_bytes()
}

fn event_arrival(key: &str, subjects: Vec<SubjectId>, payload: Vec<u8>) -> Arrival {
    let key = DeliveryKey::new(key).unwrap();
    Arrival::new(key, EventKind::new("build").unwrap(), subjects, payload)
}

struct Fx {
    rig: Rig,
    run: Run,
    task: TaskId,
    steps: Vec<Realized>,
    table: BTreeMap<ContentHash, usize>,
    reconciles: Vec<CorrelationId>,
    taken: RefCell<BTreeSet<CorrelationId>>,
    tally: RefCell<Tally>,
    watch: Arc<Watch>,
}

impl Fx {
    fn new(script: &Script, run: Run, judge: Judge) -> Self {
        let rig = Rig::new();
        let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
        scope.authority = scope.authority.with_publish(board());
        rig.put(Record::Scope(scope));
        let home = CompartmentId::of(rig.scope);
        let subject = SubjectId::mint(rig.at(), rig.draw()).unwrap();
        let kind = SubjectKind::new("finding").unwrap();
        let finding = Subject::new(subject, kind, rig.scope, home, rig.at());
        rig.put(Record::Subject(finding));
        let first = rig.take_in(event_arrival("event-0", vec![subject], payload(0)));
        let task = rig.kernel.bind(first).unwrap().expect("bind makes a task");
        let mut events = vec![first];
        for n in 1..script.events.len() {
            let arrival = event_arrival(&format!("event-{n}"), vec![], payload(n));
            events.push(rig.take_in(arrival.with_task(task)));
        }
        let serves = Serves::Finding(subject);
        let mut steps = Vec::new();
        for (n, &planned) in script.events.iter().enumerate() {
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
        let mut table = BTreeMap::new();
        for (n, &event) in events.iter().enumerate() {
            let hash = rig.event(event).payload_hash;
            assert_eq!(
                hash,
                ContentHash::of(&payload(n)),
                "{run}: event {n}'s payload hash"
            );
            table.insert(hash, n);
        }
        let named = (steps.iter().zip(&events).enumerate())
            .map(|(n, (step, &event))| Named {
                n,
                event,
                keys: step.keys(),
                ahead: step.planned.ahead.then(|| step.keys()[0].clone()),
            })
            .collect();
        let watch = Arc::new(Watch {
            run: run.to_string(),
            judge,
            observer: rig.worker_store(),
            task,
            named,
            seen: Mutex::default(),
        });
        Self {
            rig,
            run,
            task,
            steps,
            table,
            reconciles,
            taken: RefCell::default(),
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
        let kernel = kernel_of(&self.rig, store.clone(), destination.clone());
        Worker {
            fx: self,
            label,
            kernel,
            store,
            destination,
            replaces: Cell::new(None),
        }
    }

    fn task_row(&self) -> tod_core::records::Task {
        self.rig.task(self.task).0
    }

    fn waits(&self) -> Vec<tod_core::records::Wait> {
        let rows = self.rig.observer().scan(RecordKind::Wait).unwrap();
        (rows.into_iter())
            .filter_map(|row| match row.into_record() {
                Record::Wait(wait) if wait.task == self.task => Some(wait),
                _ => None,
            })
            .collect()
    }

    fn operations(&self) -> Vec<tod_core::records::Operation> {
        let rows = self.rig.observer().scan(RecordKind::Operation).unwrap();
        (rows.into_iter())
            .filter_map(|row| match row.into_record() {
                Record::Operation(operation) if operation.task == self.task => Some(operation),
                _ => None,
            })
            .collect()
    }

    fn pending(&self) -> Vec<EventId> {
        let rows = self.rig.observer().scan(RecordKind::Event).unwrap();
        let mut pending: Vec<EventId> = (rows.into_iter())
            .filter_map(|row| match row.into_record() {
                Record::Event(event)
                    if event.task == Some(self.task) && event.status == EventStatus::Pending =>
                {
                    Some(event.id)
                }
                _ => None,
            })
            .collect();
        pending.sort_unstable();
        pending
    }

    fn now(&self) -> u64 {
        self.rig.observer().now().unwrap().as_millis()
    }

    /// A completion arrives for each stored wait whose planned step completes, once, after the call that
    /// stored the wait.
    fn take_in_completions(&self) {
        for (n, step) in self.steps.iter().enumerate() {
            let Some(correlation) = step.wait else {
                continue;
            };
            let stored = self.rig.observer().get(&Key::Wait(correlation)).unwrap();
            if !step.planned.completes
                || stored.is_none()
                || self.taken.borrow().contains(&correlation)
            {
                continue;
            }
            self.taken.borrow_mut().insert(correlation);
            let bytes = format!("the completion of event {n}'s wait").into_bytes();
            let arrival = event_arrival(&format!("completion-{n}"), vec![], bytes);
            self.rig.take_in(arrival.with_correlation_id(correlation));
        }
    }

    fn advance(&self) {
        let task = self.task_row();
        let now = self.now();
        let waits = self.waits().into_iter();
        let open = waits.filter(|wait| wait.state == WaitState::Open);
        let mut next: Vec<u64> = open.map(|wait| wait.deadline.as_millis()).collect();
        if matches!(task.state, TaskState::Pending | TaskState::Running) {
            next.push(
                task.lease_expires_at
                    .map_or(now, |expiry| expiry.as_millis() + 1),
            );
        }
        let Some(to) = next.into_iter().min().filter(|&to| to > now) else {
            panic!(
                "{}: at {now} the {:?} task has no later deadline or expiry",
                self.run, task.state
            );
        };
        self.rig.observer().set(at(to));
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

    /// `None` once this worker's kill has fired; any error before the kill fails the run.
    #[track_caller]
    fn call<T>(&self, what: &str, got: Result<T, KernelError>) -> Option<T> {
        self.fx.take_in_completions();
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
        let correlation = due.correlation_id;
        let mut got = self.kernel.settle_wait(correlation, due.offer);
        let refused = matches!(
            got,
            Err(KernelError::NotCorrelated | KernelError::WrongTask)
        );
        if refused && matches!(due.offer, Settlement::Completion(_)) {
            self.fx.tally.borrow_mut().refused_offers += 1;
            got = self.kernel.settle_wait(correlation, Settlement::Timeout);
        }
        if self.call("settle_wait", got)? == SettleOutcome::Settled {
            *self
                .fx
                .tally
                .borrow_mut()
                .settled
                .entry(correlation)
                .or_default() += 1;
        }
        Some(())
    }

    fn context(&self, task: TaskId) -> Option<WakeContext> {
        for _ in 1..CONTEXTS {
            match self.kernel.wake_context(task) {
                Err(KernelError::Contended) => {}
                got => return self.call("wake_context", got),
            }
        }
        self.call("wake_context", self.kernel.wake_context(task))
    }

    fn ahead(&self, lease: &Lease, step: &Realized, claimed: u64) -> Option<()> {
        if let Some(request) = step.request(claimed) {
            let registered = self.kernel.register_wait(lease, request);
            self.call("register_wait ahead of its step", registered)?;
        } else {
            let requested = self.kernel.request_effect(lease, step.effects[0].clone());
            let id = self.call("request_effect ahead of its step", requested)?;
            let run = self.fx.run;
            assert_eq!(
                id, step.operations[0],
                "{run}: the operation id is the derived one"
            );
        }
        Some(())
    }

    fn drive(&self, listed: bool) -> Option<()> {
        let mut listed = listed;
        for _ in 0..WAKES {
            match self.wake(listed)? {
                Woke::Done => return Some(()),
                Woke::Parked | Woke::Unlisted => self.fx.advance(),
            }
            listed = false;
        }
        panic!(
            "{}: the {} worker took {WAKES} wakes",
            self.fx.run, self.label
        );
    }

    fn wake(&self, listed: bool) -> Option<Woke> {
        let (run, label) = (self.fx.run, self.label);
        let work = self.call("next_work", self.kernel.next_work(PAGE))?;
        for due in &work.due {
            self.settle(due)?;
        }
        let work = self.call("next_work after settling", self.kernel.next_work(PAGE))?;
        let task = match work.claimable[..] {
            [] if !listed => return Some(Woke::Unlisted),
            [task] => task,
            ref other => {
                panic!("{run}: next_work lists {other:?} for the {label} worker, not the task")
            }
        };
        assert_eq!(
            task, self.fx.task,
            "{run}: next_work lists the script's task"
        );
        let lease = self.call("claim", self.kernel.claim(task))?;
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
        let claimed = lease.expires_at.as_millis() - LEASE_TERM_MS;
        self.call("reconcile_task", self.kernel.reconcile_task(task))?;
        let context = self.context(task)?;
        for &event in &context.pending_events {
            let read = self.kernel.read(task, &Key::Event(event));
            let Record::Event(read) = self.call("read of a pending event", read)? else {
                panic!("{run}: the read of {event:?} returns another record");
            };
            let Some(&n) = self.fx.table.get(&read.payload_hash) else {
                panic!(
                    "{run}: the {label} worker reads the pending {event:?}, which no step names"
                );
            };
            let step = &self.fx.steps[n];
            if step.planned.ahead {
                self.ahead(&lease, step, claimed)?;
            }
            let stepped = self.kernel.commit_step(&lease, step.step(event, claimed));
            self.call("commit_step", stepped)?;
            self.fx.tally.borrow_mut().steps.push((label, event));
        }
        let context = self.context(task)?;
        let mut stuck = false;
        for operation in &context.operations {
            let state = match operation.state {
                OperationState::Intended | OperationState::Dispatched => {
                    let sent = self.kernel.dispatch(&lease, operation.id);
                    self.call("dispatch", sent)?
                }
                state => state,
            };
            stuck |= matches!(state, OperationState::Failed | OperationState::Unknown);
        }
        let open = (context.waits.iter()).any(|wait| wait.state == WaitState::Open);
        if stuck && !open {
            let held: BTreeSet<CorrelationId> = (context.waits.iter())
                .map(|wait| wait.correlation_id)
                .collect();
            let free = self.fx.reconciles.iter().find(|id| !held.contains(id));
            let Some(&correlation) = free else {
                panic!("{run}: the {label} worker has no correlation id left for a reconcile wait");
            };
            let request = wait_on(correlation, claimed + RECONCILE_MS);
            let registered = self.kernel.register_wait(&lease, request);
            self.call("register_wait behind unsettled work", registered)?;
        }
        let then = if open || stuck {
            StepEnd::Park
        } else {
            StepEnd::Finish
        };
        let closing = Step::new(vec![], vec![], vec![], then);
        self.call("the closing step", self.kernel.commit_step(&lease, closing))?;
        Some(if then == StepEnd::Finish {
            Woke::Done
        } else {
            Woke::Parked
        })
    }
}

impl Fx {
    /// When the stored lease has an expiry, `take_over` sets the observer clock one millisecond past it before
    /// starting the successor.
    fn take_over(&self, label: &'static str, kill: Option<u64>) -> Worker<'_> {
        let run = self.run;
        let pending = self.pending();
        self.watch
            .judge(&format!("at the kill point before the {label} worker"));
        let held = self.task_row();
        if let Some(expiry) = held.lease_expires_at {
            self.rig.observer().set(at(expiry.as_millis() + 1));
        }
        let worker = self.worker(label, kill, vec![]);
        worker
            .replaces
            .set(Some((held.lease_holder, held.fencing_token)));
        let done = worker.drive(true).is_some();
        let killed = worker.records().killed();
        assert!(
            done != killed,
            "{run}: the {label} worker finishes unless killed"
        );
        if self.watch.judge == Judge::Takes {
            let tally = self.tally.borrow();
            let own = tally.steps.iter().filter(|&&(by, _)| by == label);
            let mut stepped: Vec<EventId> = own.map(|&(_, event)| event).collect();
            stepped.sort_unstable();
            let once = stepped.windows(2).all(|pair| pair[0] != pair[1]);
            assert!(
                once,
                "{run}: the {label} worker steps an event twice: {stepped:?}"
            );
            let rule = "steps exactly the events pending at the kill point";
            if killed {
                let within = stepped.iter().all(|event| pending.contains(event));
                assert!(
                    within,
                    "{run}: the {label} worker steps {stepped:?} of {pending:?}"
                );
            } else {
                assert_eq!(stepped, pending, "{run}: the {label} worker {rule}");
            }
        }
        worker
    }

    fn ended(&self, clean: bool) {
        let run = self.run;
        self.watch.judge("at the end");
        assert_eq!(
            self.task_row().state,
            TaskState::Done,
            "{run}: the task ends Done"
        );
        match self.watch.judge {
            Judge::Settles => self.settled_once(),
            Judge::Parks if clean => {
                let seen = locked(&self.watch.seen);
                let before_last = |at: Option<u64>| at.is_some_and(|at| at < seen.boundaries);
                let rule = "stands among the first worker's kill points";
                assert!(before_last(seen.park), "{run}: a kill after a park {rule}");
                assert!(
                    before_last(seen.wake_in_term),
                    "{run}: a wake in the parker's term {rule}"
                );
            }
            Judge::Takes => {
                let refused = self.tally.borrow().refused_offers;
                assert_eq!(refused, 0, "{run}: no worker meets a refused offer");
            }
            Judge::Parks => {}
        }
    }

    fn settled_once(&self) {
        let run = self.run;
        let tally = self.tally.borrow();
        for (n, step) in self.steps.iter().enumerate() {
            if let Some(correlation) = step.wait {
                let answers = tally.settled.get(&correlation).copied();
                let rule = "gets one Settled answer over all workers";
                assert_eq!(answers, Some(1), "{run}: the wait of event {n} {rule}");
            }
        }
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
    }
}

fn played(script: &Script, judge: Judge, run: Run) -> Swept {
    let fx = Fx::new(script, run, judge);
    let [first_kill, second_kill] = run.kills;
    let first = fx.worker("first", first_kill, vec![]);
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
    let second = fx.take_over("second", second_kill).swept();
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

fn store_now(rig: &Rig) -> u64 {
    rig.observer().now().unwrap().as_millis()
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
        let work = rig.kernel.next_work(PAGE).unwrap();
        let listed = work.claimable.contains(&lease.task);
        assert!(
            !listed,
            "{run}: next_work lists the task the park {what} left Waiting"
        );
    }
}

fn completion_of(rig: &Rig, correlation: CorrelationId) -> EventId {
    let arrival = event_arrival("completion", vec![], b"an early completion".to_vec());
    rig.take_in(arrival.with_correlation_id(correlation))
}

fn open_wait(rig: &Rig, lease: &Lease, deadline: u64) {
    let registered = rig
        .kernel
        .register_wait(lease, wait_on(rig.correlation(), deadline));
    assert_eq!(
        registered,
        Ok(WaitState::Open),
        "the registration stores an Open wait"
    );
}

fn refused_parks(run: &str, offset: u64) {
    refused_then_parked(run, "with no wait", |rig, lease, cause| {
        if !cause {
            open_wait(rig, lease, store_now(rig) + offset);
        }
        bare_park()
    });
    refused_then_parked(run, "with only settled waits", |rig, lease, cause| {
        let (correlation, deadline) = (rig.correlation(), store_now(rig) + offset);
        let registered = rig
            .kernel
            .register_wait(lease, wait_on(correlation, deadline));
        assert_eq!(
            registered,
            Ok(WaitState::Open),
            "{run}: the wait that times out"
        );
        rig.observer().set(at(deadline));
        let settled = rig.kernel.settle_wait(correlation, Settlement::Timeout);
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

fn woken_after_the_term(run: &str, offset: u64) {
    let (rig, _) = Rig::over(NoScan::over);
    let lease = rig.leased_task("parker");
    let (task, expiry) = (lease.task, lease.expires_at.as_millis());
    let deadline = expiry - LEASE_TERM_MS + offset;
    let correlation = rig.correlation();
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, deadline));
    assert_eq!(registered, Ok(WaitState::Open), "{run}: the parker's wait");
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
    let due = vec![DueWait::new(correlation, Settlement::Timeout)];
    let work = listed(deadline);
    assert_eq!(
        work,
        Work::new(vec![], due),
        "{run}: next_work at the deadline lists the wait"
    );
    let settled = second.settle_wait(correlation, Settlement::Timeout);
    assert_eq!(
        settled,
        Ok(SettleOutcome::Settled),
        "{run}: the timeout settles"
    );
    let state = rig.task(task).0.state;
    assert_eq!(
        state,
        TaskState::Pending,
        "{run}: the timeout wakes the task"
    );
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
        case: "acceptance::p3::fresh_worker_finishes_from_the_record",
        seed,
        kills: [None, None],
    };
    let fx = Fx::new(&Script::single(seed, Shape::Effect), run, Judge::Takes);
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
    let stored = fx.rig.row(&Key::Operation(operation.id));
    let sends = to.sends(&tracker());
    let held = fx.task_row();
    let expiry = held
        .lease_expires_at
        .expect("the parked task keeps its lease expiry");
    fx.rig.observer().set(at(expiry.as_millis() + 1));
    let second = fx.worker("second", None, vec![]);
    second
        .replaces
        .set(Some((held.lease_holder, held.fencing_token)));
    let parked = second.wake(true);
    assert_eq!(
        parked,
        Some(Woke::Parked),
        "{run}: the successor parks behind unsettled work"
    );
    let task = fx.task_row();
    assert_eq!(
        task.state,
        TaskState::Waiting,
        "{run}: the successor leaves the task Waiting"
    );
    let expiry = task
        .lease_expires_at
        .expect("the successor's lease")
        .as_millis();
    let open: Vec<_> = (fx.waits().into_iter())
        .filter(|wait| wait.state == WaitState::Open)
        .map(|wait| (wait.correlation_id, wait.deadline.as_millis()))
        .collect();
    let due = expiry - LEASE_TERM_MS + RECONCILE_MS;
    let rule = "registers one wait due at its next reconcile";
    assert_eq!(
        open,
        vec![(fx.reconciles[1], due)],
        "{run}: the successor {rule}"
    );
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

        const SETTLES: &str = "acceptance::p3::interrupted_step_settles_once";
        const PARKS: &str = "acceptance::p3::park_needs_registered_wake";
        const TAKES: &str = "acceptance::p3::fresh_worker_finishes_from_the_record";

        #[test]
        fn interrupted_step_settles_once() {
            let script = Script::new(SETTLES, tod_seed());
            sweep(SETTLES, script.seed, |run| {
                played(&script, Judge::Settles, run)
            });
        }

        #[test]
        fn park_needs_registered_wake() {
            let seed = tod_seed();
            let run = format!("{PARKS} at TOD_SEED={seed}");
            let mut stream = Stream::new(seed, PARKS);
            let offset = stream.between(1, LEASE_TERM_MS);
            refused_parks(&run, offset);
            woken_after_the_term(&run, offset);
            let script = Script::new(PARKS, seed);
            sweep(PARKS, seed, |run| played(&script, Judge::Parks, run));
        }

        #[test]
        fn fresh_worker_finishes_from_the_record() {
            let seed = tod_seed();
            let script = Script::new(TAKES, seed);
            sweep(TAKES, seed, |run| played(&script, Judge::Takes, run));
            unsettled_work(seed, PortErrorKind::Refused, OperationState::Failed);
            unsettled_work(seed, PortErrorKind::OutcomeUnknown, OperationState::Unknown);
        }
    }
}
