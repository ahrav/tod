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
use tod_core::ports::destination::{Destination, Write};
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
    Hooked, NoScan, Rig, Scripted, Stream, arrival, assert_refused, kernel_of, kernel_with, locked,
    snapshot, tod_seed, tracker, wait_on,
};

const SETTLES: &str = "acceptance::p3::interrupted_step_settles_once";
const PARKS: &str = "acceptance::p3::park_needs_registered_wake";
const TAKES: &str = "acceptance::p3::fresh_worker_finishes_from_the_record";

/// Each `next_work` call requests one page with limit `PAGE`.
const PAGE: PageLimit = PageLimit::MAX;
const WAKES: usize = 16;
const CONTEXTS: usize = 4;
const RECONCILE_MS: u64 = LEASE_TERM_MS / 2;

fn board() -> DestinationId {
    DestinationId::new("board").unwrap()
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn store_now(rig: &Rig) -> u64 {
    rig.observer().now().unwrap().as_millis()
}

fn set_clock(rig: &Rig, millis: u64) {
    let now = store_now(rig);
    assert!(now <= millis, "the clock reads {now}, past {millis}");
    rig.observer().set(at(millis));
    assert_eq!(store_now(rig), millis, "the clock reads {millis}");
}

/// With `sends` the store alone refuses the commit after `after`, so a send made first lands; without it
/// the worker also stops before its next destination call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cut {
    after: u64,
    sends: bool,
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "after {} commits", self.after)?;
        let stop = if self.sends {
            "with destination calls allowed"
        } else {
            "before its next destination call"
        };
        write!(f, " {stop}")
    }
}

#[derive(Clone, Copy)]
struct Run {
    judge: Judge,
    seed: u64,
    kills: [Option<Cut>; 2],
    fault: Option<PortErrorKind>,
}

impl fmt::Display for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at TOD_SEED={}", self.judge.case(), self.seed)?;
        if let Some(fault) = self.fault {
            write!(f, ", the row of a scripted {fault:?}")?;
        }
        match self.kills {
            [None, _] if self.fault.is_some() => Ok(()),
            [None, _] => f.write_str(", clean run"),
            [Some(first), None] => write!(f, ", the first worker killed {first}"),
            [Some(first), Some(second)] => write!(
                f,
                ", the first worker killed {first} and its successor {second}"
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct Killable {
    commits: u64,
    killed: bool,
    stopped: bool,
}

/// `held` records whether a successor inherited a `Dispatched` operation whose write the destination held;
/// `absent` records whether a successor inherited one whose write the destination lacked.
#[derive(Clone, Copy, Default)]
struct Inherited {
    held: bool,
    absent: bool,
}

struct Swept {
    first: Killable,
    second: Option<Killable>,
    inherited: Inherited,
    /// The state of each marked operation that a replaced holder asked for again after a takeover claim.
    stale: Vec<OperationState>,
    beside: bool,
}

fn cuts(after: u64, mut body: impl FnMut(Cut) -> bool) {
    if body(Cut {
        after,
        sends: false,
    }) {
        body(Cut { after, sends: true });
    }
}

/// `sweep` covers every first-worker kill point and every successor kill point reachable after that first
/// kill. A kill that stops a destination call runs again as a store kill that lets the call through.
fn sweep(judge: Judge, seed: u64) {
    let script = script(judge.case(), seed);
    let body = |kills| {
        let run = Run {
            judge,
            seed,
            kills,
            fault: None,
        };
        (run, played(&script, run))
    };
    let (clean, swept) = body([None, None]);
    assert!(
        !swept.first.killed,
        "{clean}: the clean run refused a commit"
    );
    assert!(swept.second.is_none(), "{clean}: a successor ran");
    let (mut inherited, mut stale) = (Inherited::default(), Vec::new());
    let mut beside = false;
    for after in 0..swept.first.commits {
        cuts(after, |first| {
            let (run, swept) = body([Some(first), None]);
            inherited.held |= swept.inherited.held;
            inherited.absent |= swept.inherited.absent;
            stale.extend(swept.stale);
            beside |= swept.beside;
            assert!(swept.first.killed, "{run}: the kill refused no commit");
            let Some(second) = swept.second else {
                panic!("{run}: no successor ran");
            };
            assert!(
                !second.killed,
                "{run}: the clean successor refused a commit"
            );
            for after in 0..second.commits {
                cuts(after, |cut| {
                    let (run, swept) = body([Some(first), Some(cut)]);
                    stale.extend(swept.stale);
                    beside |= swept.beside;
                    assert!(
                        swept.first.killed,
                        "{run}: the first kill refused no commit"
                    );
                    let Some(second) = swept.second.filter(|second| second.killed) else {
                        panic!("{run}: the successor's kill refused no commit");
                    };
                    second.stopped
                });
            }
            swept.first.stopped
        });
    }
    let effects = script.iter().any(|planned| planned.shape != Shape::Wait);
    assert!(
        inherited.held || !effects,
        "{clean}: no successor starts from a Dispatched operation whose write is held"
    );
    assert!(
        inherited.absent || !effects,
        "{clean}: no successor starts from a Dispatched operation whose write is absent"
    );
    assert!(
        beside,
        "{clean}: no successor's first next_work lists the expired Running task beside a due wait"
    );
    for marked in [OperationState::Dispatched, OperationState::Confirmed] {
        assert!(
            stale.contains(&marked) || !effects,
            "{clean}: no replaced holder asks again for a {marked:?} operation"
        );
    }
}

/// Names the run on standard error where an assertion of a shared helper fails inside it.
struct During<'a>(&'a Run);

impl Drop for During<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.0);
        }
    }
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

impl Judge {
    fn case(self) -> &'static str {
        match self {
            Self::Settles => SETTLES,
            Self::Parks => PARKS,
            Self::Takes => TAKES,
        }
    }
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
        wired.destination = rig.destination.sharing("intake", vec![]);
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
    offset: u64,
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
    claim: Option<u64>,
    asked: BTreeMap<CorrelationId, u64>,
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

    /// A scripted wait's deadline equals `seen.claim + awaited.offset` as of the first check that finds the
    /// wait stored.
    fn deadline_asked(&self, seen: &mut Seen, wait: &Wait, at: &str) {
        let correlation = wait.correlation_id;
        let mut awaited = self.awaited.iter();
        let Some(awaited) = awaited.find(|awaited| awaited.correlation == correlation) else {
            return;
        };
        let (run, n) = (self.run, awaited.n);
        let Some(claim) = seen.claim else {
            panic!("{run}: {at}, the wait of event {n} is stored before any claim");
        };
        let asked = *seen
            .asked
            .entry(correlation)
            .or_insert(claim + awaited.offset);
        assert_eq!(
            wait.deadline.as_millis(),
            asked,
            "{run}: {at}, the wait of event {n} stands at the deadline its step asked for"
        );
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
            self.deadline_asked(seen, wait, at);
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
    contended: usize,
    offers: Vec<DueWait>,
    steps: Vec<(&'static str, EventId)>,
    claims: Vec<u64>,
    leases: Vec<Lease>,
    stale: Vec<OperationState>,
    reconciles: Vec<CorrelationId>,
    dispatched_at: Option<u64>,
    carried: Vec<OperationId>,
    beside: bool,
}

/// `Crash` stops the worker before a destination call when `cut.sends` is `false`: when the commit count
/// reaches the cut, the call triggers the store's kill with an empty commit and returns `Unavailable`.
struct Crash {
    inner: Arc<Scripted>,
    store: Arc<Hooked>,
    observer: InMemoryRecordStore,
    kill: Option<Cut>,
    stopped: AtomicBool,
}

impl Crash {
    fn stops(&self) -> Result<(), PortError> {
        let records = self.store.records();
        let cut = self.kill.filter(|cut| !cut.sends);
        if cut.is_none_or(|cut| cut.after != records.commits()) {
            return Ok(());
        }
        let fired = records.commit(Transaction::new());
        assert!(
            fired.is_err() && records.killed(),
            "the kill refuses the next commit"
        );
        self.stopped.store(true, Ordering::SeqCst);
        let stopped = "the worker stopped before its destination call";
        Err(PortError::new(PortErrorKind::Unavailable, stopped))
    }
}

impl Destination for Crash {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.stops()?;
        let row = self.observer.get(&Key::Operation(operation.id)).unwrap();
        let marked = matches!(
            row.map(Versioned::into_record),
            Some(Record::Operation(stored)) if stored.state == OperationState::Dispatched
        );
        assert!(
            marked,
            "{:?} is stored Dispatched ahead of its send",
            operation.id
        );
        self.inner.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.stops()?;
        self.inner.lookup(operation)
    }
}

struct Fx {
    rig: Rig,
    run: Run,
    task: TaskId,
    events: Vec<EventId>,
    steps: Vec<Realized>,
    table: BTreeMap<ContentHash, usize>,
    tally: RefCell<Tally>,
    watch: Arc<Watch>,
}

impl Fx {
    fn new(script: &[Planned], run: Run) -> Self {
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
        let key = DeliveryKey::new("delivery-0").unwrap();
        let first = Arrival::new(key, build.clone(), vec![subject], b"event-0".to_vec());
        let first = rig.take_in(first);
        let task = rig.kernel.bind(first).unwrap().expect("bind makes a task");
        let mut events = vec![first];
        for n in 1..script.len() {
            let key = DeliveryKey::new(&format!("delivery-{n}")).unwrap();
            let payload = format!("event-{n}").into_bytes();
            let next = Arrival::new(key, build.clone(), vec![], payload).with_task(task);
            events.push(rig.take_in(next));
        }
        let table = (0..script.len())
            .map(|n| (ContentHash::of(format!("event-{n}").as_bytes()), n))
            .collect();
        for (n, &event) in events.iter().enumerate() {
            let hash = rig.event(event).payload_hash;
            assert_eq!(
                hash,
                ContentHash::of(format!("event-{n}").as_bytes()),
                "{run}: event {n}'s payload hash"
            );
        }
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
        let named = (steps.iter().zip(&events))
            .map(|(step, &event)| Named {
                event,
                keys: step.keys(),
                ahead: step.ahead_key(),
            })
            .collect();
        let awaited = (steps.iter().enumerate())
            .filter_map(|(n, step)| {
                let (arrives, offset) = (step.planned.arrives, step.planned.offset);
                step.wait.map(|correlation| Awaited {
                    n,
                    correlation,
                    arrives,
                    offset,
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
            task,
            events,
            steps,
            table,
            tally: RefCell::default(),
            watch,
        }
    }

    fn worker(
        &self,
        label: &'static str,
        kill: Option<Cut>,
        faults: Vec<PortErrorKind>,
    ) -> Worker<'_> {
        let store = Hooked::over(self.rig.worker_store());
        if let Some(cut) = kill {
            store.records().kill_after(cut.after);
        }
        let watch = Arc::clone(&self.watch);
        store.record_commits(move |_: &Transaction| watch.boundary());
        let destination = self.rig.destination.sharing(label, faults);
        let crash = Arc::new(Crash {
            inner: destination.clone(),
            store: store.clone(),
            observer: self.rig.worker_store(),
            kill,
            stopped: AtomicBool::new(false),
        });
        let kernel = kernel_of(&self.rig, store.clone(), crash.clone());
        Worker {
            fx: self,
            label,
            kernel,
            store,
            crash,
            destination,
            claimed: Cell::new(0),
            replaces: Cell::new(None),
        }
    }

    fn successor(&self, label: &'static str, kill: Option<Cut>) -> Worker<'_> {
        let held = self.task_row();
        if let Some(expiry) = held.lease_expires_at {
            let expiry = expiry.as_millis();
            let last = self.tally.borrow().claims.last().copied();
            let Some(last) = last else {
                panic!(
                    "{}: the task holds an expiry and no worker claimed it",
                    self.run
                );
            };
            assert!(
                expiry <= last + LEASE_TERM_MS,
                "{}: the stored expiry {expiry} stands within one term of the last claim at {last}",
                self.run
            );
            set_clock(&self.rig, expiry + 1);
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

    /// The stored row and the store's clock determine the expected claimable list of `next_work`: a `Pending`
    /// or `Running` task qualifies from `created_at` when `lease_expires_at` is `None`, otherwise from one
    /// millisecond past `lease_expires_at`.
    fn claimable(&self) -> Vec<TaskId> {
        let task = self.task_row();
        let from = match (task.state, task.lease_expires_at) {
            (TaskState::Pending | TaskState::Running, None) => Some(task.created_at.as_millis()),
            (TaskState::Pending | TaskState::Running, Some(expiry)) => {
                expiry.as_millis().checked_add(1)
            }
            _ => None,
        };
        let now = store_now(&self.rig);
        let listed = from.filter(|&from| from <= now).map(|_| task.id);
        listed.into_iter().collect()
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
        set_clock(&self.rig, to);
    }

    /// The holder whose lease a takeover claim replaced asks again, under that lease, for each effect whose
    /// operation is past `Intended`: each request is refused `LeaseLost` and writes nothing. The same request
    /// under the claim's lease answers the derived id and writes nothing.
    fn stale_refused(&self, stale: &Lease, live: &Lease) {
        let (run, _during) = (self.run, During(&self.run));
        let store = NoScan::over(self.rig.worker_store());
        let holder = kernel_of(&self.rig, store.clone(), self.rig.destination.clone());
        let named = self.steps.iter().flat_map(|step| {
            let ids = step.operations.iter().copied();
            step.effects.iter().zip(ids)
        });
        for (request, id) in named {
            let state = match self
                .watch
                .get(&Key::Operation(id))
                .map(Versioned::into_record)
            {
                Some(Record::Operation(operation)) => operation.state,
                _ => continue,
            };
            if state == OperationState::Intended {
                continue;
            }
            assert_refused(
                self.rig.observer(),
                store.records(),
                &self.rig.destination,
                KernelError::LeaseLost,
                || holder.request_effect(stale, request.clone()),
            );
            let before = snapshot(self.rig.observer());
            assert_eq!(
                holder.request_effect(live, request.clone()),
                Ok(id),
                "{run}: the request for the {state:?} {id:?} under the claim's lease"
            );
            assert_eq!(
                snapshot(self.rig.observer()),
                before,
                "{run}: a request for the {state:?} {id:?} writes nothing"
            );
            self.tally.borrow_mut().stale.push(state);
        }
    }

    /// After a reconcile that returned, each operation still `Dispatched` or `Unknown` has no write held.
    fn reconciled(&self, label: &str) {
        let run = self.run;
        let to = self.rig.ports.destination();
        for operation in self.operations() {
            let open = matches!(
                operation.state,
                OperationState::Dispatched | OperationState::Unknown
            );
            let written = to.writes(&operation.destination);
            let held = (written.iter()).any(|write| write.operation_id() == operation.id);
            assert!(
                !(open && held),
                "{run}: the {label} worker's reconcile leaves {:?} {:?} beside its held write",
                operation.id,
                operation.state
            );
        }
    }

    /// The context equals the stored rows in the order the wake context gives them: the goal version of the
    /// task's scope, which is the root; the operations `Unknown`, `Dispatched`, `Intended`, `Failed`,
    /// `Confirmed` and by id inside a state; the waits `Open` first and by correlation id inside each group;
    /// the pending events ascending.
    fn matches_store(&self, context: &WakeContext, what: &str) {
        let run = self.run;
        assert_eq!(
            context.task,
            self.task_row(),
            "{run}: {what} holds the stored task"
        );
        let goal = match self.rig.row(&Key::Scope(self.rig.scope)).into_record() {
            Record::Scope(scope) => scope.goal_version,
            other => panic!("{run}: {other:?} under a scope key"),
        };
        assert_eq!(
            context.goal_versions,
            vec![goal],
            "{run}: {what} holds the goal version of the task's scope"
        );
        let mut waits = self.waits();
        waits.sort_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        assert_eq!(
            context.waits, waits,
            "{run}: {what} holds the task's stored waits, the Open ones first"
        );
        let rank = |state: OperationState| match state {
            OperationState::Unknown => 0,
            OperationState::Dispatched => 1,
            OperationState::Intended => 2,
            OperationState::Failed => 3,
            OperationState::Confirmed => 4,
        };
        let mut held = self.operations();
        held.sort_by_key(|operation| (rank(operation.state), operation.id));
        assert_eq!(
            context.operations, held,
            "{run}: {what} holds the task's stored operations, ordered by state"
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
    crash: Arc<Crash>,
    destination: Arc<Scripted>,
    claimed: Cell<u64>,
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
            stopped: self.crash.stopped.load(Ordering::SeqCst),
        }
    }

    fn calls_since(&self, from: usize) -> Vec<(&'static str, OperationId)> {
        let calls = self.destination.calls().into_iter().skip(from);
        calls
            .map(|(verb, operation, _)| (verb, operation))
            .collect()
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
        let outcome = self.answered("settle_wait", got)?;
        assert_eq!(
            outcome,
            SettleOutcome::Settled,
            "{}: next_work lists {due:?}, whose wait is Open",
            self.fx.run
        );
        *self
            .fx
            .tally
            .borrow_mut()
            .settled
            .entry(correlation)
            .or_default() += 1;
        Some(())
    }

    fn context(&self, task: TaskId) -> Option<WakeContext> {
        let mut got = self.kernel.wake_context(task);
        for _ in 1..CONTEXTS {
            if got != Err(KernelError::Contended) {
                break;
            }
            self.fx.tally.borrow_mut().contended += 1;
            got = self.kernel.wake_context(task);
        }
        let context = self.answered("wake_context", got)?;
        let what = format!("the {} worker's wake context", self.label);
        self.fx.matches_store(&context, &what);
        Some(context)
    }

    fn drive(&self) -> Option<()> {
        for _ in 0..WAKES {
            match self.wake()? {
                Woke::Done => return Some(()),
                Woke::Parked | Woke::Unlisted => self.fx.advance(),
            }
        }
        panic!(
            "{}: the {} worker took {WAKES} wakes",
            self.fx.run, self.label
        );
    }

    fn wake(&self) -> Option<Woke> {
        let Some(task) = self.listed()? else {
            return Some(Woke::Unlisted);
        };
        let lease = self.claimed(task)?;
        let context = self.context(task)?;
        self.stepped(&lease, &context)?;
        let context = self.context(task)?;
        let stuck = self.dispatched(&lease, &context)?;
        self.closed(&lease, &context, stuck)
    }

    /// `next_work`, which commits nothing through the worker's handle.
    fn polled(&self, what: &str) -> Option<Work> {
        let commits = self.records().commits();
        let work = self.kernel.next_work(PAGE);
        assert_eq!(
            self.records().commits(),
            commits,
            "{}: {what} by the {} worker commits nothing",
            self.fx.run,
            self.label
        );
        self.answered(what, work)
    }

    fn listed(&self) -> Option<Option<TaskId>> {
        let (run, label) = (self.fx.run, self.label);
        let must_list = self.replaces.get().is_some();
        let (claimable, state) = (self.fx.claimable(), self.fx.task_row().state);
        let work = self.polled("next_work")?;
        assert_eq!(
            work.claimable, claimable,
            "{run}: the {label} worker's first next_work lists the claimable {state:?} task beside {:?}",
            work.due
        );
        if state == TaskState::Running && !claimable.is_empty() && !work.due.is_empty() {
            self.fx.tally.borrow_mut().beside = true;
        }
        for due in &work.due {
            self.settle(due)?;
        }
        let claimable = self.fx.claimable();
        let work = self.polled("next_work after settling")?;
        assert_eq!(
            work.claimable, claimable,
            "{run}: the {label} worker's next_work after settling lists the task the stored row makes claimable"
        );
        assert!(
            work.due.is_empty(),
            "{run}: the {label} worker's next_work after settling lists no due wait: {:?}",
            work.due
        );
        match work.claimable[..] {
            [] if !must_list => Some(None),
            [task] if task == self.fx.task => Some(Some(task)),
            ref other => panic!("{run}: next_work lists {other:?} for the {label} worker"),
        }
    }

    fn claimed(&self, task: TaskId) -> Option<Lease> {
        let (run, label) = (self.fx.run, self.label);
        let now = store_now(&self.fx.rig);
        let replaced = self.fx.tally.borrow().leases.last().cloned();
        let lease = self.answered("claim", self.kernel.claim(task))?;
        let held = self.fx.task_row();
        let term = Some(at(now + LEASE_TERM_MS));
        let got = (Some(lease.expires_at), held.lease_expires_at);
        assert_eq!(
            got,
            (term, term),
            "{run}: the {label} worker's claim at {now} holds the lease one term"
        );
        self.claimed.set(now);
        locked(&self.fx.watch.seen).claim = Some(now);
        self.fx.tally.borrow_mut().claims.push(now);
        self.fx.tally.borrow_mut().leases.push(lease.clone());
        if let Some((holder, token)) = self.replaces.take() {
            assert_ne!(
                held.lease_holder, holder,
                "{run}: the {label} worker's claim takes the lease"
            );
            assert!(
                lease.token > token,
                "{run}: the {label} worker's claim raises the token"
            );
            if let Some(stale) = replaced {
                self.fx.stale_refused(&stale, &lease);
            }
        }
        let open = self.fx.operations().into_iter().filter(|operation| {
            matches!(
                operation.state,
                OperationState::Dispatched | OperationState::Unknown
            )
        });
        let looked: Vec<(&str, OperationId)> =
            open.map(|operation| ("lookup", operation.id)).collect();
        let from = self.destination.calls().len();
        self.answered("reconcile_task", self.kernel.reconcile_task(task))?;
        assert_eq!(
            self.calls_since(from),
            looked,
            "{run}: the {label} worker's reconcile looks up each Dispatched or Unknown operation and sends nothing"
        );
        self.fx.reconciled(label);
        Some(lease)
    }

    fn early(&self, step: &Realized) -> Option<CorrelationId> {
        let wait = step.wait.filter(|_| step.planned.arrives == Arrives::Early);
        wait.filter(|&correlation| self.fx.watch.get(&Key::Wait(correlation)).is_none())
    }

    fn settled_inside(&self, correlation: CorrelationId, what: &str) {
        let run = self.fx.run;
        let state = self.fx.rig.wait(correlation).state;
        let completion = locked(&self.fx.watch.seen)
            .completions
            .get(&correlation)
            .copied();
        let Some(completion) = completion else {
            panic!("{run}: the early completion of {correlation:?} never arrived in {what}");
        };
        let event = self.fx.rig.event(completion);
        let got = (state, event.status, event.task);
        let want = (
            WaitState::Completed,
            EventStatus::Handled,
            Some(self.fx.task),
        );
        assert_eq!(
            got, want,
            "{run}: {what} settles {correlation:?} by its further look"
        );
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
            let early = self.early(step);
            let stepped = self
                .kernel
                .commit_step(lease, step.step(event, self.claimed.get()));
            self.answered("commit_step", stepped)?;
            let marked = self.fx.rig.event(event);
            assert_eq!(
                (marked.status, marked.task),
                (EventStatus::Handled, Some(task)),
                "{run}: the {label} worker's step marks {event:?}"
            );
            if let Some(correlation) = early {
                self.settled_inside(correlation, "commit_step");
            }
            self.fx.tally.borrow_mut().steps.push((label, event));
        }
        Some(())
    }

    fn ahead(&self, lease: &Lease, step: &Realized) -> Option<()> {
        let run = self.fx.run;
        if let Some(request) = step.request(self.claimed.get()) {
            let found = self.fx.watch.get(&Key::Wait(request.correlation_id));
            let early = found.is_none() && step.planned.arrives == Arrives::Early;
            let expected = match found.map(Versioned::into_record) {
                Some(Record::Wait(wait)) => wait.state,
                Some(other) => panic!("{run}: {other:?} under a wait key"),
                None if early => WaitState::Completed,
                None => WaitState::Open,
            };
            let correlation = request.correlation_id;
            let registered = self.kernel.register_wait(lease, request);
            let state = self.answered("register_wait ahead of its step", registered)?;
            assert_eq!(
                state, expected,
                "{run}: register_wait reply for {correlation:?}"
            );
            if early {
                self.settled_inside(correlation, "register_wait");
            }
        } else {
            let requested = self.kernel.request_effect(lease, step.effects[0].clone());
            let id = self.answered("request_effect ahead of its step", requested)?;
            assert_eq!(
                id, step.operations[0],
                "{run}: the operation id is the derived one"
            );
        }
        let key = step.ahead_key().expect("an ahead step names its first key");
        let owner = match self.fx.watch.get(&key).map(Versioned::into_record) {
            Some(Record::Wait(wait)) => Some(wait.task),
            Some(Record::Operation(operation)) => Some(operation.task),
            _ => None,
        };
        assert_eq!(
            owner,
            Some(lease.task),
            "{run}: the ahead verb stores {key:?} for the lease's task"
        );
        Some(())
    }

    fn dispatched(&self, lease: &Lease, context: &WakeContext) -> Option<bool> {
        let (run, label) = (self.fx.run, self.label);
        let to = self.fx.rig.ports.destination();
        let mut stuck = false;
        for operation in &context.operations {
            let (id, found) = (operation.id, operation.state);
            let state = match found {
                OperationState::Intended | OperationState::Dispatched => {
                    let written = to.writes(&operation.destination);
                    let held = written.iter().any(|write| write.operation_id() == id);
                    let from = self.destination.calls().len();
                    let sent = self.kernel.dispatch(lease, id);
                    let calls = self.calls_since(from);
                    let sends = calls.iter().filter(|&&(verb, _)| verb == "deliver");
                    let carried = sends.map(|&(_, operation)| operation);
                    self.fx.tally.borrow_mut().carried.extend(carried);
                    let state = self.answered("dispatch", sent)?;
                    let want = match (found, held) {
                        (OperationState::Intended, _) => vec![("deliver", id)],
                        (_, true) => vec![("lookup", id)],
                        (_, false) => vec![("lookup", id), ("deliver", id)],
                    };
                    assert_eq!(
                        calls, want,
                        "{run}: the destination calls of the {label} worker's dispatch of the {found:?} {id:?}"
                    );
                    state
                }
                state => state,
            };
            stuck |= matches!(state, OperationState::Failed | OperationState::Unknown);
        }
        self.fx.tally.borrow_mut().dispatched_at = Some(self.records().commits());
        Some(stuck)
    }

    fn closed(&self, lease: &Lease, context: &WakeContext, stuck: bool) -> Option<Woke> {
        let open = (context.waits.iter()).any(|wait| wait.state == WaitState::Open);
        if stuck && !open {
            let correlation = self.fx.rig.correlation();
            let request = wait_on(correlation, self.claimed.get() + RECONCILE_MS);
            let registered = self.kernel.register_wait(lease, request);
            let state = self.answered("register_wait behind unsettled work", registered)?;
            assert_eq!(
                state,
                WaitState::Open,
                "{}: the {} worker's register_wait reply for the fresh {correlation:?} behind unsettled work",
                self.fx.run,
                self.label
            );
            self.fx.tally.borrow_mut().reconciles.push(correlation);
        }
        let then = if open || stuck {
            StepEnd::Park
        } else {
            StepEnd::Finish
        };
        let woken = then == StepEnd::Park && self.fx.task_row().woken;
        let closing = Step::new(vec![], vec![], vec![], then);
        self.answered("the closing step", self.kernel.commit_step(lease, closing))?;
        if then == StepEnd::Finish {
            return Some(Woke::Done);
        }
        let (run, label, state) = (self.fx.run, self.label, self.fx.task_row().state);
        if woken {
            assert_eq!(
                state,
                TaskState::Pending,
                "{run}: the {label} worker's closing park answers the task's bit"
            );
            self.parked_again(lease.task)?;
        } else {
            assert_eq!(
                state,
                TaskState::Waiting,
                "{run}: the {label} worker's closing park meets a clear bit"
            );
        }
        Some(Woke::Parked)
    }

    /// A park that stored the task `Pending` answered a settlement that landed while the task ran. The holder
    /// claims the task again at once through the loop's claim step, reads its waits and parks beside the open
    /// wait; that park meets a clear bit and stores `Waiting`, so the open wait's settlement is the wake.
    fn parked_again(&self, task: TaskId) -> Option<()> {
        let (run, label) = (self.fx.run, self.label);
        let lease = self.claimed(task)?;
        let context = self.context(task)?;
        let open = (context.waits.iter()).any(|wait| wait.state == WaitState::Open);
        assert!(
            open,
            "{run}: the {label} worker's second park stands beside an Open wait"
        );
        let park = self.kernel.commit_step(&lease, bare_park());
        self.answered("the second park", park)?;
        assert_eq!(
            self.fx.task_row().state,
            TaskState::Waiting,
            "{run}: the {label} worker's second park meets a clear bit"
        );
        Some(())
    }
}

impl Fx {
    fn take_over(&self, label: &'static str, kill: Option<Cut>) -> (Killable, Inherited) {
        let run = self.run;
        let pending = self.pending();
        self.watch
            .check(&format!("at the kill point before the {label} worker"));
        let to = self.rig.ports.destination();
        let mut inherited = Inherited::default();
        for operation in self.operations() {
            if operation.state != OperationState::Dispatched {
                continue;
            }
            let written = to.writes(&operation.destination);
            if written
                .iter()
                .any(|write| write.operation_id() == operation.id)
            {
                inherited.held = true;
            } else {
                inherited.absent = true;
            }
        }
        let worker = self.successor(label, kill);
        let done = worker.drive().is_some();
        let swept = worker.swept();
        assert!(
            done != swept.killed,
            "{run}: the {label} worker finishes unless killed"
        );
        if self.run.judge == Judge::Takes {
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
        (swept, inherited)
    }

    fn ended(&self) {
        let run = self.run;
        self.watch.check("at the end");
        assert_eq!(
            self.task_row().state,
            TaskState::Done,
            "{run}: the task ends Done"
        );
        for (n, &id) in self.events.iter().enumerate() {
            let event = self.rig.event(id);
            let got = (event.status, event.task);
            let want = (EventStatus::Handled, Some(self.task));
            assert_eq!(got, want, "{run}: event {n} ends Handled on the task");
        }
        self.settled_as_planned();
        self.retried_none();
        let past = self
            .task_row()
            .lease_expires_at
            .map_or(0, |expiry| expiry.as_millis() + 1);
        set_clock(&self.rig, past.max(store_now(&self.rig)));
        let idle = kernel_with(&self.rig, self.rig.destination.clone());
        assert_eq!(
            idle.next_work(PAGE),
            Ok(Work::new(vec![], vec![])),
            "{run}: next_work lists nothing for the finished task past its last expiry"
        );
        match self.run.judge {
            Judge::Settles => self.settled_once(),
            Judge::Parks if self.run.kills[0].is_none() => {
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
        self.sends_follow_dispatch();
    }

    fn retried_none(&self) {
        let run = self.run;
        let tally = self.tally.borrow();
        let (refused, contended) = (tally.refused_offers, tally.contended);
        drop(tally);
        assert_eq!(refused, 0, "{run}: no worker meets a refused offer");
        assert_eq!(contended, 0, "{run}: no wake context answers Contended");
    }

    fn sends_follow_dispatch(&self) {
        let log = self.rig.destination.log().into_iter();
        let sends = log.filter(|call| call.verb == "deliver");
        let sends: Vec<OperationId> = sends.map(|call| call.operation).collect();
        assert_eq!(
            sends,
            self.tally.borrow().carried,
            "{}: each send of the call log is made inside a dispatch of its operation",
            self.run
        );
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
        let want: BTreeMap<OperationId, &EffectRequest> = (self.steps.iter())
            .flat_map(|step| step.operations.iter().copied().zip(&step.effects))
            .collect();
        let operations = self.operations();
        let held: BTreeSet<OperationId> = operations.iter().map(|operation| operation.id).collect();
        let named: BTreeSet<OperationId> = want.keys().copied().collect();
        assert_eq!(
            held, named,
            "{run}: each operation the script names has one row"
        );
        let to = self.rig.ports.destination();
        let deliveries = [tracker(), board()].map(|destination| {
            let sends = to.sends(&destination);
            let writes = to.writes(&destination);
            (destination, sends, writes)
        });
        let sends: usize = deliveries.iter().map(|(_, sends, _)| sends.len()).sum();
        let writes: usize = deliveries.iter().map(|(_, _, writes)| writes.len()).sum();
        assert_eq!(
            (sends, writes),
            (want.len(), want.len()),
            "{run}: total sends and writes across both destinations"
        );
        for operation in &operations {
            let (id, request) = (operation.id, want[&operation.id]);
            let destination = &request.destination;
            assert_eq!(
                &operation.destination, destination,
                "{run}: {id:?} names its requested destination"
            );
            let (_, sends, writes) = deliveries
                .iter()
                .find(|(to, _, _)| to == destination)
                .expect("a scripted destination");
            let sends = sends.iter().filter(|&&sent| sent == id).count();
            let writes: Vec<&Write> = (writes.iter())
                .filter(|write| write.operation_id() == id)
                .collect();
            let got = (operation.state, sends, writes.len());
            let rule = "is Confirmed with one send and one write";
            assert_eq!(
                got,
                (OperationState::Confirmed, 1, 1),
                "{run}: {id:?} {rule}"
            );
            assert_eq!(
                writes[0].payload(),
                &request.payload[..],
                "{run}: the write of {id:?} holds the requested payload"
            );
            assert_eq!(
                operation.receipt.as_ref(),
                Some(writes[0].receipt()),
                "{run}: {id:?} holds the receipt of its write"
            );
        }
        let later = kernel_with(&self.rig, self.rig.destination.clone());
        let before = snapshot(self.rig.observer());
        for due in &tally.offers {
            let state = self.rig.wait(due.correlation_id).state;
            let again = later.settle_wait(due.correlation_id, due.offer);
            assert_eq!(
                again,
                Ok(SettleOutcome::AlreadySettled(state)),
                "{run}: a later worker's repeat of {due:?}"
            );
        }
        let rule = "leave every record and its store version as they were";
        assert_eq!(
            snapshot(self.rig.observer()),
            before,
            "{run}: the repeated offers {rule}"
        );
        let mut logged: BTreeMap<OperationId, usize> = BTreeMap::new();
        for call in self.rig.destination.log() {
            if call.verb == "deliver" {
                *logged.entry(call.operation).or_default() += 1;
            }
        }
        let once: BTreeMap<OperationId, usize> = want.keys().map(|&id| (id, 1)).collect();
        assert_eq!(
            logged, once,
            "{run}: the call log of every handle holds one send of each operation, at any destination"
        );
    }
}

fn played(script: &[Planned], run: Run) -> Swept {
    let fx = Fx::new(script, run);
    let first = fx.worker("first", run.kills[0], vec![]);
    let done = first.drive().is_some();
    let first = first.swept();
    assert!(
        done != first.killed,
        "{run}: the first worker finishes unless killed"
    );
    if !first.killed {
        fx.ended();
        return Swept {
            first,
            second: None,
            inherited: Inherited::default(),
            stale: vec![],
            beside: fx.tally.borrow().beside,
        };
    }
    let (second, inherited) = fx.take_over("second", run.kills[1]);
    if second.killed {
        fx.take_over("third", None);
    }
    fx.ended();
    let (stale, beside) = {
        let tally = fx.tally.borrow();
        (tally.stale.clone(), tally.beside)
    };
    Swept {
        first,
        second: Some(second),
        inherited,
        stale,
        beside,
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

/// `cause` decides whether `setup` leaves the condition that refuses the park in place, and `parked` is the
/// state the park stores without it: `Pending` where a wait of the task settled while it ran, else `Waiting`.
/// One millisecond past the parker's expiry, `next_work` lists a `Pending` task and leaves a `Waiting` one out.
fn refused_then_parked(
    run: &str,
    what: &str,
    parked: TaskState,
    setup: impl Fn(&Rig, &Lease, bool) -> Step,
) {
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
            state, parked,
            "{run}: the park {what} leaves the task {parked:?}"
        );
        set_clock(&rig, lease.expires_at.as_millis() + 1);
        let listed = rig
            .kernel
            .next_work(PAGE)
            .unwrap()
            .claimable
            .contains(&lease.task);
        assert_eq!(
            listed,
            parked == TaskState::Pending,
            "{run}: next_work one millisecond past the expiry, beside the task the park {what} left {parked:?}"
        );
    }
}

fn refused_parks(run: &str, offset: u64) {
    refused_then_parked(
        run,
        "with no wait",
        TaskState::Waiting,
        |rig, lease, cause| {
            if !cause {
                open_wait(rig, lease, store_now(rig) + offset);
            }
            bare_park()
        },
    );
    refused_then_parked(
        run,
        "with only settled waits",
        TaskState::Pending,
        |rig, lease, cause| {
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
            set_clock(rig, deadline);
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
        },
    );
    refused_then_parked(
        run,
        "beside another task's open wait",
        TaskState::Waiting,
        |rig, lease, cause| {
            let other = rig.leased_task("other");
            open_wait(rig, &other, store_now(rig) + offset);
            if !cause {
                open_wait(rig, lease, store_now(rig) + offset);
            }
            bare_park()
        },
    );
    refused_then_parked(
        run,
        "that names another task's open wait",
        TaskState::Waiting,
        |rig, lease, cause| {
            let other = rig.leased_task("other");
            let deadline = store_now(rig) + offset;
            let foreign = open_wait(rig, &other, deadline);
            if !cause {
                open_wait(rig, lease, deadline);
            }
            let waits = vec![wait_on(foreign, deadline)];
            Step::new(vec![], waits, vec![], StepEnd::Park)
        },
    );
    refused_then_parked(
        run,
        "behind its own wait born Completed",
        TaskState::Waiting,
        |rig, _, cause| {
            let correlation = rig.correlation();
            let handled = cause.then(|| completion_of(rig, correlation));
            let request = wait_on(correlation, store_now(rig) + offset);
            Step::new(
                handled.into_iter().collect(),
                vec![request],
                vec![],
                StepEnd::Park,
            )
        },
    );
    refused_then_parked(
        run,
        "beside an open wait that leaves its born completion unlisted",
        TaskState::Waiting,
        |rig, lease, cause| {
            open_wait(rig, lease, store_now(rig) + offset);
            let correlation = rig.correlation();
            let completion = completion_of(rig, correlation);
            let handled = if cause { vec![] } else { vec![completion] };
            let request = wait_on(correlation, store_now(rig) + offset);
            Step::new(handled, vec![request], vec![], StepEnd::Park)
        },
    );
}

#[derive(Clone, Copy, Debug)]
enum Wakes {
    ByTimeout,
    ByCompletion,
}

fn woken_after_the_term(run: &str, offset: u64, wakes: Wakes) {
    let (rig, _) = Rig::over(NoScan::over);
    let claimed = store_now(&rig);
    let lease = rig.leased_task("parker");
    let (task, expiry) = (lease.task, lease.expires_at.as_millis());
    assert_eq!(expiry, claimed + LEASE_TERM_MS, "{run}: the parker's term");
    let deadline = claimed + offset;
    let correlation = open_wait(&rig, &lease, deadline);
    let offer = match wakes {
        Wakes::ByCompletion => Settlement::Completion(completion_of(&rig, correlation)),
        Wakes::ByTimeout => Settlement::Timeout,
    };
    assert_eq!(
        rig.kernel.commit_step(&lease, bare_park()),
        Ok(()),
        "{run}: the park"
    );
    let store = NoScan::over(rig.worker_store());
    let second = kernel_of(&rig, store.clone(), rig.destination.clone());
    let listed = |millis: u64| {
        set_clock(&rig, millis);
        let before = snapshot(rig.observer());
        let work = second.next_work(PAGE).unwrap();
        assert_eq!(
            snapshot(rig.observer()),
            before,
            "{run}: next_work at {millis} writes nothing"
        );
        work
    };
    let nothing = Work::new(vec![], vec![]);
    assert_eq!(
        listed(deadline - 1),
        nothing,
        "{run}: next_work before the deadline"
    );
    let early = || second.settle_wait(correlation, Settlement::Timeout);
    assert_refused(
        rig.observer(),
        store.records(),
        &rig.destination,
        KernelError::NotDue,
        early,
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

/// The successor inherits one `Failed` or `Unknown` operation with a destination write count of zero. With
/// `cut` the first worker is killed after the commit that stores the outcome, ahead of its reconcile wait.
/// Returns the first worker's commit count after its dispatch.
fn unsettled_work(seed: u64, fault: PortErrorKind, want: OperationState, cut: Option<u64>) -> u64 {
    let run = Run {
        judge: Judge::Takes,
        seed,
        kills: [cut.map(|after| Cut { after, sends: true }), None],
        fault: Some(fault),
    };
    let planned = Planned {
        shape: Shape::Effect,
        ahead: false,
        offset: 1,
        arrives: Arrives::Never,
    };
    let fx = Fx::new(&[planned], run);
    let to = fx.rig.ports.destination();
    let id = fx.steps[0].operations[0];
    let first = fx.worker("first", run.kills[0], vec![fault]);
    let woke = first.wake();
    let fired = first.destination.faults_ran();
    assert_eq!(
        fired, 1,
        "{run}: the scripted {fault:?} answers the first send"
    );
    let operations = fx.operations();
    let ids: Vec<OperationId> = operations.iter().map(|operation| operation.id).collect();
    assert_eq!(ids, vec![id], "{run}: the task holds the derived operation");
    assert_eq!(
        operations[0].state, want,
        "{run}: the fault leaves the operation {want:?}"
    );
    assert_eq!(
        to.writes(&tracker()),
        vec![],
        "{run}: the destination holds no write"
    );
    let reconcile = |n: usize| {
        let tally = fx.tally.borrow();
        vec![(
            tally.reconciles[n],
            tally.claims[tally.claims.len() - 1] + RECONCILE_MS,
        )]
    };
    let rule = "parks behind one wait due at its next reconcile";
    if cut.is_some() {
        let killed = first.swept().killed;
        assert!(
            woke.is_none() && killed,
            "{run}: the first worker is killed"
        );
        let state = fx.task_row().state;
        assert_eq!(state, TaskState::Running, "{run}: the task stays Running");
        assert_eq!(fx.waits(), vec![], "{run}: the task holds no wait");
    } else {
        assert_eq!(woke, Some(Woke::Parked), "{run}: the first worker parks");
        assert_eq!(
            fx.open_waits(),
            reconcile(0),
            "{run}: the first worker {rule}"
        );
    }
    let dispatched_at = fx.tally.borrow().dispatched_at;
    let Some(dispatched_at) = dispatched_at else {
        panic!("{run}: the first worker dispatched nothing");
    };
    let stored = fx.rig.row(&Key::Operation(id));
    let sends = to.sends(&tracker());
    let second = fx.successor("second", None);
    assert_eq!(
        second.wake(),
        Some(Woke::Parked),
        "{run}: the successor parks"
    );
    let state = fx.task_row().state;
    assert_eq!(
        state,
        TaskState::Waiting,
        "{run}: the successor leaves the task Waiting"
    );
    let last = fx.tally.borrow().reconciles.len() - 1;
    assert_eq!(
        last,
        usize::from(cut.is_none()),
        "{run}: each park mints a wait"
    );
    assert_eq!(
        fx.open_waits(),
        reconcile(last),
        "{run}: the successor {rule}"
    );
    let calls: Vec<(&str, OperationId)> = (second.destination.calls().into_iter())
        .map(|(verb, operation, _)| (verb, operation))
        .collect();
    let looked = if want == OperationState::Unknown {
        vec![("lookup", id)]
    } else {
        vec![]
    };
    assert_eq!(
        calls, looked,
        "{run}: the successor's destination calls, and no send"
    );
    assert_eq!(
        to.sends(&tracker()),
        sends,
        "{run}: the destination sees no send"
    );
    let row = fx.rig.row(&Key::Operation(id));
    assert_eq!(
        row, stored,
        "{run}: the operation keeps its record and store version"
    );
    assert_eq!(
        fx.tally.borrow().stale,
        vec![want],
        "{run}: the replaced holder asks again for the {want:?} operation"
    );
    fx.sends_follow_dispatch();
    fx.retried_none();
    dispatched_at
}

fn unsettled_rows(seed: u64, fault: PortErrorKind, want: OperationState) {
    let dispatched_at = unsettled_work(seed, fault, want, None);
    unsettled_work(seed, fault, want, Some(dispatched_at));
}

mod acceptance {
    mod p3 {
        use super::super::*;

        #[test]
        fn interrupted_step_settles_once() {
            sweep(Judge::Settles, tod_seed());
        }

        #[test]
        fn park_needs_registered_wake() {
            let seed = tod_seed();
            let run = format!("{PARKS} at TOD_SEED={seed}");
            let offset = Stream::new(seed, PARKS).between(1, LEASE_TERM_MS);
            refused_parks(&run, offset);
            woken_after_the_term(&run, offset, Wakes::ByTimeout);
            woken_after_the_term(&run, offset, Wakes::ByCompletion);
            sweep(Judge::Parks, seed);
        }

        #[test]
        fn fresh_worker_finishes_from_the_record() {
            let seed = tod_seed();
            sweep(Judge::Takes, seed);
            unsettled_rows(seed, PortErrorKind::Refused, OperationState::Failed);
            unsettled_rows(seed, PortErrorKind::OutcomeUnknown, OperationState::Unknown);
        }
    }
}
