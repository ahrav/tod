//! The kernel verbs over the in-memory ports: early completions and settlements (invariant 3), the read gate
//! and the publish check through scope chains and notes (invariant 4), intake health (invariant 5), steps,
//! cancels and claims, the outcomes of a send, and a dead store.

use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CancelRule, Claim, ClaimId, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, FencingToken,
    Key, Note, NoteId, Operation, OperationId, OperationState, Position, Receipt, RunId, Scope,
    ScopeId, Serves, SourceCursor, SourceId, Statement, SubjectId, Task, TaskId, TaskState,
    Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, HealthState, LEASE_TERM_MS, Lease, NOTE_CHAIN_DEPTH, SettleOutcome, Settlement,
    Step, StepEnd, WaitRequest,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

const START: u64 = 1_000_000;
const STALE_AFTER_MS: u64 = 10_000;
const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// One scope that reads its own compartment and publishes to `tracker`, with one registered source, and a
/// kernel over the first worker's ports.
struct Rig {
    ports: InMemoryPorts,
    kernel: Kernel,
    scope: ScopeId,
    source: SourceId,
    draws: Cell<u128>,
}

fn arrival(key: &str) -> Arrival {
    let kind = EventKind::new("build").unwrap();
    Arrival::new(DeliveryKey::new(key).unwrap(), kind, vec![], key.into())
}

fn wait_on(correlation: CorrelationId, deadline: u64) -> WaitRequest {
    let deadline = Timestamp::from_millis(deadline);
    WaitRequest::new(
        correlation,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    )
}

fn tracker() -> DestinationId {
    DestinationId::new("tracker").unwrap()
}

impl Rig {
    fn new() -> Self {
        let ports = InMemoryPorts::new(7);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        ports.clock().set(at);
        let scope = ScopeId::mint(at, 1).unwrap();
        let kernel = Kernel::new(ports.ports(), WorkerId::mint(at, 2).unwrap());
        let source = SourceId::new("ci").unwrap();
        let rig = Self {
            ports,
            kernel,
            scope,
            source,
            draws: Cell::new(3),
        };
        rig.put(Record::Scope(rig.scope_record(scope, None, &[scope])));
        let compartment = CompartmentId::of(scope);
        let cursor = SourceCursor::new(rig.source.clone(), STALE_AFTER_MS, scope, compartment, at);
        rig.put(Record::SourceCursor(cursor));
        rig
    }

    fn at(&self) -> Timestamp {
        Timestamp::from_millis(START)
    }

    fn draw(&self) -> u128 {
        let n = self.draws.get();
        self.draws.set(n + 1);
        n
    }

    fn scope_record(&self, id: ScopeId, parent: Option<ScopeId>, reads: &[ScopeId]) -> Scope {
        let authority = reads.iter().fold(Authority::empty(), |authority, &scope| {
            authority.with_read(CompartmentId::of(scope))
        });
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let authority = authority.with_publish(tracker());
        let mut scope = Scope::new(id, authority, budget, CompartmentId::of(id), self.at());
        scope.parent = parent;
        scope
    }

    /// Commits `record` under its next version through the first worker's store handle.
    fn put(&self, record: Record) {
        let store = self.ports.record_store();
        let expect = match store.get(&record.key()).unwrap() {
            Some(row) => Expect::Version(row.version()),
            None => Expect::Absent,
        };
        assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
    }

    fn row(&self, key: &Key) -> Versioned {
        self.ports
            .record_store()
            .get(key)
            .unwrap()
            .expect("a stored record")
    }

    fn take_in(&self, arrival: Arrival) -> EventId {
        self.ports.intake().push(&self.source, arrival);
        let outcome = self.kernel.intake(&self.source, 8).unwrap();
        let [event] = outcome.stored[..] else {
            panic!("intake stored {:?} for one arrival", outcome.stored);
        };
        event
    }

    /// A task that `bind` makes for a new goal event, leased by the rig's kernel.
    fn leased_task(&self, key: &str) -> Lease {
        let event = self.take_in(arrival(key));
        let task = self.kernel.bind(event).unwrap().expect("a new task");
        self.kernel.claim(task).unwrap()
    }

    fn correlation(&self) -> CorrelationId {
        CorrelationId::mint(self.at(), self.draw()).unwrap()
    }

    fn task(&self, id: TaskId) -> (Task, u64) {
        let row = self.row(&Key::Task(id));
        let version = row.version();
        match row.into_record() {
            Record::Task(task) => (task, version),
            other => panic!("{other:?} under a task key"),
        }
    }

    fn operation(&self, id: OperationId) -> Operation {
        match self.row(&Key::Operation(id)).into_record() {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} under an operation key"),
        }
    }

    fn event(&self, id: EventId) -> Event {
        match self.row(&Key::Event(id)).into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        }
    }

    fn event_status(&self, id: EventId) -> EventStatus {
        self.event(id).status
    }

    fn wait(&self, id: CorrelationId) -> Wait {
        match self.row(&Key::Wait(id)).into_record() {
            Record::Wait(wait) => wait,
            other => panic!("{other:?} under a wait key"),
        }
    }

    /// A further worker over the same records, with its own kernel handle.
    fn other_worker(&self) -> Kernel {
        let worker = self.ports.worker();
        Kernel::new(
            worker.ports(),
            WorkerId::mint(self.at(), self.draw()).unwrap(),
        )
    }

    fn note(&self, sources: Vec<Key>) -> Key {
        let id = NoteId::mint(self.at(), self.draw()).unwrap();
        let body = ContentHash::of(b"a derived note");
        let compartment = CompartmentId::of(self.scope);
        let mut note = Note::new(id, body, self.scope, compartment, self.at());
        note.sources = sources;
        self.put(Record::Note(note));
        Key::Note(id)
    }
}

#[test]
fn an_early_completion_stays_pending_until_its_wait_registers() {
    let rig = Rig::new();
    let correlation = rig.correlation();
    let early = rig.take_in(arrival("done").with_correlation_id(correlation));
    assert_eq!(rig.kernel.bind(early), Ok(None), "no wait yet, so no task");
    let completion = Settlement::Completion(early);
    let settled = rig.kernel.settle_wait(correlation, completion);
    assert_eq!(settled, Ok(SettleOutcome::NotRegistered));
    assert_eq!(rig.event_status(early), EventStatus::Pending);
    let lease = rig.leased_task("start");
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 50));
    assert_eq!(registered, Ok(WaitState::Completed));
    let handled = rig.event(early);
    assert_eq!(
        (handled.status, handled.task),
        (EventStatus::Handled, Some(lease.task))
    );
    let wait = rig.row(&Key::Wait(correlation));
    let again = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 90));
    assert_eq!(again, Ok(WaitState::Completed));
    assert_eq!(
        rig.row(&Key::Wait(correlation)),
        wait,
        "a repeated registration changes nothing"
    );
}

#[test]
fn the_first_settlement_stands_and_the_store_clock_judges_the_deadline() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let (correlation, deadline) = (rig.correlation(), START + 50);
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, deadline));
    assert_eq!(registered, Ok(WaitState::Open));
    let timeout = |rig: &Rig| rig.kernel.settle_wait(correlation, Settlement::Timeout);
    assert_eq!(timeout(&rig), Err(KernelError::NotDue));
    rig.ports.clock().set(Timestamp::from_millis(deadline + 10));
    assert_eq!(
        timeout(&rig),
        Err(KernelError::NotDue),
        "a worker's clock judges no deadline"
    );
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(deadline));
    assert_eq!(timeout(&rig), Ok(SettleOutcome::Settled));
    let settled = rig.row(&Key::Wait(correlation));
    let late = rig.take_in(arrival("late").with_correlation_id(correlation));
    let completion = rig
        .kernel
        .settle_wait(correlation, Settlement::Completion(late));
    assert_eq!(
        completion,
        Ok(SettleOutcome::AlreadySettled(WaitState::TimedOut))
    );
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(
        rig.row(&Key::Wait(correlation)),
        settled,
        "the record and its version stand"
    );
}

#[test]
fn a_read_checks_every_scope_to_the_root_and_every_cited_source() {
    let rig = Rig::new();
    let (root, at) = (rig.scope, rig.at());
    let (facts, child) = (
        ScopeId::mint(at, rig.draw()).unwrap(),
        ScopeId::mint(at, rig.draw()).unwrap(),
    );
    rig.put(Record::Scope(rig.scope_record(facts, None, &[facts])));
    rig.put(Record::Scope(rig.scope_record(root, None, &[root, facts])));
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(root),
        &[root, facts],
    )));
    let actor = TaskId::mint(at, rig.draw()).unwrap();
    let delegated = Task::new(actor, Serves::Goal, child, CompartmentId::of(child), at);
    rig.put(Record::Task(delegated));
    let (subject, run) = (
        SubjectId::mint(at, rig.draw()).unwrap(),
        RunId::mint(at, 1).unwrap(),
    );
    let fact = ClaimId::mint(at, rig.draw()).unwrap();
    let statement = Statement::new("the build is red").unwrap();
    let claim = Claim::new(
        fact,
        subject,
        statement,
        run,
        false,
        facts,
        CompartmentId::of(facts),
        at,
    );
    rig.put(Record::Claim(claim));
    let inner = rig.note(vec![Key::Claim(fact)]);
    let outer = rig.note(vec![Key::Scope(root), inner.clone()]);
    let other = rig.note(vec![Key::Scope(root)]);
    for key in [&inner, &outer, &other] {
        assert!(
            matches!(rig.kernel.read(actor, key), Ok(Record::Note(_))),
            "{key:?} reads"
        );
    }
    // The root's narrowed grant reaches the delegated task, whose own scope record still lists it.
    let mut narrowed = rig.scope_record(root, None, &[root]);
    narrowed.goal_version = narrowed.goal_version.successor().unwrap();
    rig.put(Record::Scope(narrowed));
    assert_eq!(rig.kernel.read(actor, &inner), Err(DENIED));
    assert_eq!(
        rig.kernel.read(actor, &outer),
        Err(DENIED),
        "the fact is two citations away"
    );
    assert!(
        matches!(rig.kernel.read(actor, &other), Ok(Record::Note(_))),
        "cites what it keeps"
    );
    // A note reads while its farthest source stands `NOTE_CHAIN_DEPTH` citations away.
    let chain = |citations: usize| {
        (1..citations).fold(rig.note(vec![Key::Scope(root)]), |cited, _| {
            rig.note(vec![cited])
        })
    };
    let deepest = chain(NOTE_CHAIN_DEPTH);
    assert!(matches!(
        rig.kernel.read(actor, &deepest),
        Ok(Record::Note(_))
    ));
    assert_eq!(
        rig.kernel.read(actor, &chain(NOTE_CHAIN_DEPTH + 1)),
        Err(DENIED)
    );
    let direct = Key::Claim(fact);
    assert_eq!(
        rig.kernel.read(actor, &direct),
        Err(DENIED),
        "the fact itself"
    );
    rig.put(Record::Scope(rig.scope_record(root, None, &[root, facts])));
    assert!(
        matches!(rig.kernel.read(actor, &direct), Ok(Record::Claim(_))),
        "a restored grant"
    );
    let stranger = TaskId::mint(at, rig.draw()).unwrap();
    assert_eq!(
        rig.kernel.read(stranger, &other),
        Err(DENIED),
        "an absent actor task"
    );
    let missing = rig.note(vec![Key::Note(NoteId::mint(at, rig.draw()).unwrap())]);
    assert_eq!(
        rig.kernel.read(actor, &missing),
        Err(DENIED),
        "an unresolved source"
    );
}

#[test]
fn health_tells_a_checked_quiet_source_from_a_stale_or_unreadable_one() {
    let rig = Rig::new();
    let (source, store) = (&rig.source, rig.ports.record_store());
    let state = |rig: &Rig| rig.kernel.intake_health(source).unwrap().state;
    assert_eq!(
        state(&rig),
        HealthState::Quiet,
        "judged from the cursor's creation"
    );
    store.advance(STALE_AFTER_MS + 1);
    assert_eq!(state(&rig), HealthState::Stale);
    let checked = rig.kernel.intake(source, 4).unwrap();
    assert_eq!((checked.stored.len(), checked.duplicates), (0, 0));
    let now = store.now().unwrap();
    let health = rig.kernel.intake_health(source).unwrap();
    assert_eq!(
        (health.state, health.checked_at),
        (HealthState::Quiet, Some(now))
    );
    store.advance(STALE_AFTER_MS);
    assert_eq!(state(&rig), HealthState::Quiet, "at the bound");
    for key in ["a", "a", "b"] {
        rig.ports.intake().push(source, arrival(key));
    }
    rig.ports.intake().fail_next_reads(source, 1);
    assert_eq!(
        rig.kernel.intake(source, 4),
        Err(KernelError::SourceUnreadable)
    );
    let failed = rig.kernel.intake_health(source).unwrap();
    let failed_at = failed.last_failure.as_ref().map(|failure| failure.at());
    assert_eq!(
        (failed.state, failed_at),
        (HealthState::Unreadable, Some(store.now().unwrap()))
    );
    assert_eq!(
        (failed.position, rig.ports.intake().acked(source)),
        (Position::START, Position::START)
    );
    // The failed read is the newest sign of life: past `checked_at` by more than the bound, the source still
    // reads `Unreadable`.
    store.advance(1);
    assert_eq!(state(&rig), HealthState::Unreadable);
    let taken = rig.kernel.intake(source, 4).unwrap();
    assert_eq!(
        (taken.stored.len(), taken.duplicates),
        (2, 1),
        "a repeat inside one read"
    );
    let busy = rig.kernel.intake_health(source).unwrap();
    assert_eq!(
        (busy.state, busy.pending, busy.oldest_pending_at),
        (HealthState::Busy, 2, Some(store.now().unwrap()))
    );
    assert_eq!(rig.ports.intake().acked(source), taken.position);
}

#[test]
fn a_dead_store_ends_each_verb_with_an_error_and_sends_and_acknowledges_nothing() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"body".to_vec(),
    );
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    let worker = rig.ports.worker();
    worker.record_store().kill_after(0);
    let dead = Kernel::new(
        worker.ports(),
        WorkerId::mint(rig.at(), rig.draw()).unwrap(),
    );
    let acked = rig.ports.intake().acked(&rig.source);
    rig.ports.intake().push(&rig.source, arrival("unread"));
    assert_eq!(dead.intake(&rig.source, 4), Err(KernelError::Unavailable));
    assert_eq!(rig.ports.intake().acked(&rig.source), acked);
    assert_eq!(
        dead.dispatch(&lease, operation),
        Err(KernelError::Unavailable)
    );
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
    assert_eq!(dead.cancel_task(lease.task), Err(KernelError::Unavailable));
    assert!(worker.record_store().killed());
}

#[test]
fn a_step_marks_only_its_own_events_and_parks_only_on_an_open_wait() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let foreign = rig.take_in(arrival("other"));
    assert!(
        rig.kernel
            .bind(foreign)
            .unwrap()
            .is_some_and(|task| task != lease.task)
    );
    let (_, version) = rig.task(lease.task);
    let handled = Step::new(vec![foreign], vec![], vec![], StepEnd::Continue);
    assert_eq!(
        rig.kernel.commit_step(&lease, handled),
        Err(KernelError::WrongTask)
    );
    assert_eq!(rig.event_status(foreign), EventStatus::Pending);
    let parked = Step::new(vec![], vec![], vec![], StepEnd::Park);
    assert_eq!(
        rig.kernel.commit_step(&lease, parked),
        Err(KernelError::IllegalTransition)
    );
    // The step's one wait completes from an early event, so it leaves no open wait to park on.
    let correlation = rig.correlation();
    let early = rig.take_in(arrival("early").with_correlation_id(correlation));
    let waits = vec![wait_on(correlation, START + 50)];
    let parked = Step::new(vec![], waits, vec![], StepEnd::Park);
    assert_eq!(
        rig.kernel.commit_step(&lease, parked),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.event_status(early), EventStatus::Pending);
    assert_eq!(
        rig.task(lease.task).1,
        version,
        "no refused step changes the task"
    );
}

#[test]
fn a_settlement_wakes_a_parked_task_and_a_cancel_settles_every_open_wait() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let (first, second) = (rig.correlation(), rig.correlation());
    let waits = vec![wait_on(first, START + 50), wait_on(second, START + 50)];
    let parked = Step::new(vec![], waits, vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, parked), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
    let done = rig.take_in(arrival("first").with_correlation_id(first));
    assert_eq!(
        rig.kernel.bind(done),
        Ok(Some(lease.task)),
        "bound through the wait"
    );
    let settled = rig.kernel.settle_wait(first, Settlement::Completion(done));
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Pending);
    let handled = rig.event(done);
    assert_eq!(
        (handled.status, handled.task),
        (EventStatus::Handled, Some(lease.task))
    );
    assert_eq!(rig.wait(first).state, WaitState::Completed);
    let step = Step::new(vec![], vec![], vec![], StepEnd::Continue);
    let unclaimed = rig.kernel.commit_step(&lease, step);
    assert_eq!(
        unclaimed,
        Err(KernelError::IllegalTransition),
        "a woken task runs by a claim"
    );
    // The lease is live through its expiry by the store's clock and ends one millisecond later.
    let other = rig.other_worker();
    rig.ports.record_store().set(lease.expires_at);
    assert_eq!(other.claim(lease.task), Err(KernelError::LeaseHeld));
    rig.ports.record_store().advance(1);
    let taken = other.claim(lease.task).unwrap();
    assert!(taken.token > lease.token);
    assert_eq!(rig.task(lease.task).0.state, TaskState::Running);
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    let (cancelled, version) = rig.task(lease.task);
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(
        cancelled.fencing_token > taken.token,
        "every lease on the task is stale"
    );
    let timeout = rig.kernel.settle_wait(second, Settlement::Timeout);
    assert_eq!(
        timeout,
        Ok(SettleOutcome::AlreadySettled(WaitState::Cancelled))
    );
    let wait = rig.row(&Key::Wait(second));
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(
        (rig.task(lease.task).1, rig.row(&Key::Wait(second))),
        (version, wait)
    );
    assert_eq!(other.claim(lease.task), Err(KernelError::IllegalTransition));
}

#[test]
fn publish_is_judged_by_the_current_scopes_before_any_send() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let kind = EffectKind::new("comment").unwrap();
    let effect = EffectRequest::new(kind, tracker(), b"body".to_vec());
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    let mut narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
    narrowed.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    rig.put(Record::Scope(narrowed));
    let denied = KernelError::Denied(DenialKind::Publish);
    assert_eq!(rig.kernel.dispatch(&lease, operation), Err(denied));
    assert_eq!(rig.operation(operation).state, OperationState::Intended);
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
    let other = rig.leased_task("other");
    assert_eq!(
        rig.kernel.dispatch(&other, operation),
        Err(KernelError::WrongTask)
    );
    rig.put(Record::Scope(rig.scope_record(
        rig.scope,
        None,
        &[rig.scope],
    )));
    let dispatched = rig.kernel.dispatch(&lease, operation);
    assert_eq!(
        dispatched,
        Ok(OperationState::Confirmed),
        "a restored grant publishes"
    );
    assert_eq!(rig.ports.destination().writes(&tracker()).len(), 1);
}

/// A step that runs inside another port call, so a test places a peer's write between a verb's reads and its
/// commit or its destination call.
type Hook = Box<dyn FnOnce() + Send>;

/// A destination over the rig's shared one. Each `deliver` records its call, runs the next queued hook, and
/// fails with the next queued kind, last first, before it reaches the shared destination.
struct Scripted {
    inner: Arc<dyn Destination>,
    failures: Mutex<Vec<PortErrorKind>>,
    hooks: Mutex<Vec<Hook>>,
    calls: Mutex<Vec<(&'static str, OperationId, Vec<u8>)>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Scripted {
    fn over(rig: &Rig, failures: Vec<PortErrorKind>) -> Arc<Self> {
        Arc::new(Self {
            inner: rig.ports.ports().destination,
            failures: Mutex::new(failures),
            hooks: Mutex::new(vec![]),
            calls: Mutex::new(vec![]),
        })
    }

    fn calls(&self) -> Vec<(&'static str, OperationId, Vec<u8>)> {
        locked(&self.calls).clone()
    }
}

impl Destination for Scripted {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        locked(&self.calls).push(("deliver", operation.id, payload.to_vec()));
        let hook = locked(&self.hooks).pop();
        if let Some(hook) = hook {
            hook();
        }
        let failure = locked(&self.failures).pop();
        match failure {
            Some(kind) => Err(PortError::new(kind, "a queued failure")),
            None => self.inner.deliver(operation, payload),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        locked(&self.calls).push(("lookup", operation.id, vec![]));
        self.inner.lookup(operation)
    }
}

/// A kernel of a further worker whose destination is `destination`.
fn kernel_with(rig: &Rig, destination: Arc<dyn Destination>) -> Kernel {
    let mut ports: Ports = rig.ports.worker().ports();
    ports.destination = destination;
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

#[test]
fn an_unreached_destination_keeps_the_mark_and_a_refusal_stores_failed() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let failing = Scripted::over(
        &rig,
        vec![PortErrorKind::Refused, PortErrorKind::Unavailable],
    );
    let kernel = kernel_with(&rig, failing.clone());
    let request = |kind: &str| {
        let effect = EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), kind.into());
        kernel.request_effect(&lease, effect).unwrap()
    };
    let (comment, label) = (request("comment"), request("label"));
    assert_eq!(
        kernel.dispatch(&lease, comment),
        Err(KernelError::Unavailable)
    );
    assert_eq!(rig.operation(comment).state, OperationState::Dispatched);
    let refused = kernel.dispatch(&lease, label);
    assert_eq!(refused, Ok(OperationState::Failed));
    assert_eq!(rig.operation(label).receipt, None);
    assert_eq!(
        kernel.dispatch(&lease, comment),
        Ok(OperationState::Confirmed),
        "sent again"
    );
    assert_eq!(kernel.dispatch(&lease, label), Ok(OperationState::Failed));
    let deliveries: Vec<_> = failing
        .calls()
        .into_iter()
        .filter(|(call, _, _)| *call == "deliver")
        .map(|(_, id, bytes)| (id, bytes))
        .collect();
    let (body, tag) = (b"comment".to_vec(), b"label".to_vec());
    assert_eq!(
        deliveries,
        vec![
            (comment, body.clone()),
            (label, tag),
            (comment, body.clone())
        ],
        "one call for each admitted send, and none for a settled operation"
    );
    let writes = rig.ports.destination().writes(&tracker());
    assert_eq!(writes.len(), 1, "one write, for the confirmed operation");
    assert_eq!(
        (writes[0].operation_id(), writes[0].payload()),
        (comment, &body[..])
    );
    assert_eq!(
        rig.operation(comment).receipt.as_ref(),
        Some(writes[0].receipt())
    );
}

/// A store handle over the rig's records that runs a queued hook before each commit, last first, and after
/// the first `get` of a named key, so a peer's write lands between a verb's reads and its commit.
struct Hooked {
    inner: tod_core::ports::record_store::InMemoryRecordStore,
    before_commit: Mutex<Vec<Hook>>,
    after_get: Mutex<Vec<(Key, Hook)>>,
}

impl Hooked {
    fn over(rig: &Rig) -> Arc<Self> {
        Arc::new(Self {
            inner: rig.ports.record_store().worker(),
            before_commit: Mutex::new(vec![]),
            after_get: Mutex::new(vec![]),
        })
    }

    fn before_commit(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.before_commit).push(Box::new(hook));
    }

    fn after_get(&self, key: Key, hook: impl FnOnce() + Send + 'static) {
        locked(&self.after_get).push((key, Box::new(hook)));
    }
}

impl RecordStore for Hooked {
    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let row = self.inner.get(key);
        let hook = {
            let mut hooks = locked(&self.after_get);
            let at = hooks.iter().position(|(named, _)| named == key);
            at.map(|at| hooks.remove(at).1)
        };
        if let Some(hook) = hook {
            hook();
        }
        row
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let hook = locked(&self.before_commit).pop();
        if let Some(hook) = hook {
            hook();
        }
        self.inner.commit(transaction)
    }
}

/// A kernel of a further worker whose record store is `store`.
fn kernel_on(rig: &Rig, store: Arc<Hooked>) -> Kernel {
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store;
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

/// A peer's write of `record` under its stored version, through a handle of its own.
fn peer_put(rig: &Rig, record: Record) -> impl FnOnce() + Send + 'static {
    let store = rig.ports.record_store().worker();
    move || {
        let expect = match store.get(&record.key()).unwrap() {
            Some(row) => Expect::Version(row.version()),
            None => Expect::Absent,
        };
        assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
    }
}

#[test]
fn a_read_that_overlaps_a_scope_change_admits_only_what_one_state_grants() {
    let rig = Rig::new();
    let (root, at) = (rig.scope, rig.at());
    let (facts, child) = (
        ScopeId::mint(at, rig.draw()).unwrap(),
        ScopeId::mint(at, rig.draw()).unwrap(),
    );
    rig.put(Record::Scope(rig.scope_record(facts, None, &[facts])));
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(root),
        &[root, facts],
    )));
    let actor = TaskId::mint(at, rig.draw()).unwrap();
    rig.put(Record::Task(Task::new(
        actor,
        Serves::Goal,
        child,
        CompartmentId::of(child),
        at,
    )));
    let fact = ClaimId::mint(at, rig.draw()).unwrap();
    let (subject, run) = (
        SubjectId::mint(at, rig.draw()).unwrap(),
        RunId::mint(at, 1).unwrap(),
    );
    let statement = Statement::new("the build is red").unwrap();
    let facts_in = CompartmentId::of(facts);
    let claim = Claim::new(fact, subject, statement, run, false, facts, facts_in, at);
    rig.put(Record::Claim(claim));
    let key = Key::Claim(fact);
    assert_eq!(
        rig.kernel.read(actor, &key),
        Err(DENIED),
        "the root lacks the grant"
    );
    // One commit lands between the child's load and the root's: the child loses the grant, the root gains it.
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let narrowed = rig.scope_record(child, Some(root), &[root]);
    let widened = rig.scope_record(root, None, &[root, facts]);
    let peer = rig.ports.record_store().worker();
    store.after_get(Key::Scope(child), move || {
        let version = |key: &Key| Expect::Version(peer.get(key).unwrap().unwrap().version());
        let swap = Transaction::new()
            .put(Record::Scope(narrowed), version(&Key::Scope(child)))
            .put(Record::Scope(widened), version(&Key::Scope(root)));
        assert_eq!(peer.commit(swap), Ok(()));
    });
    assert_eq!(
        kernel.read(actor, &key),
        Err(DENIED),
        "neither state grants the fact"
    );
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(root),
        &[root, facts],
    )));
    assert!(
        matches!(kernel.read(actor, &key), Ok(Record::Claim(_))),
        "both grant it"
    );
}

#[test]
fn a_mark_reads_again_a_task_that_changed_before_its_commit() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = |body: &[u8]| {
        EffectRequest::new(
            EffectKind::new("comment").unwrap(),
            tracker(),
            body.to_vec(),
        )
    };
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let first = kernel.request_effect(&lease, effect(b"one")).unwrap();
    // The task moves under a scope that publishes nowhere between the mark's reads and its commit.
    let mute = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let mut silent = rig.scope_record(mute, None, &[rig.scope]);
    silent.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    rig.put(Record::Scope(silent));
    let mut moved = rig.task(lease.task).0;
    moved.scope = mute;
    store.before_commit(peer_put(&rig, Record::Task(moved)));
    let denied = KernelError::Denied(DenialKind::Publish);
    assert_eq!(kernel.dispatch(&lease, first), Err(denied));
    assert_eq!(rig.operation(first).state, OperationState::Intended);
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
    // A cancel between the mark's reads and its commit is refused as a cancel.
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let second = kernel.request_effect(&lease, effect(b"two")).unwrap();
    let canceller = rig.other_worker();
    store.before_commit(move || assert_eq!(canceller.cancel_task(lease.task), Ok(())));
    assert_eq!(
        kernel.dispatch(&lease, second),
        Err(KernelError::TaskCancelled)
    );
    assert_eq!(rig.operation(second).state, OperationState::Intended);
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
}

#[test]
fn a_send_again_is_judged_by_the_current_grant_before_any_lookup() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let destination = Scripted::over(&rig, vec![PortErrorKind::Unavailable]);
    let kernel = kernel_with(&rig, destination.clone());
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = kernel.request_effect(&lease, effect).unwrap();
    assert_eq!(
        kernel.dispatch(&lease, operation),
        Err(KernelError::Unavailable)
    );
    let marked = rig.row(&Key::Operation(operation));
    let mut narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
    narrowed.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    rig.put(Record::Scope(narrowed));
    let calls = destination.calls().len();
    let denied = KernelError::Denied(DenialKind::Publish);
    assert_eq!(kernel.dispatch(&lease, operation), Err(denied));
    assert_eq!(rig.row(&Key::Operation(operation)), marked);
    assert_eq!(destination.calls().len(), calls, "no lookup and no send");
}

#[test]
fn a_refusal_stores_failed_only_where_no_other_admitted_send_can_land() {
    for refused_first in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let failures = if refused_first {
            vec![PortErrorKind::Refused]
        } else {
            vec![]
        };
        let paused = Scripted::over(&rig, failures);
        let holder = kernel_with(&rig, paused.clone());
        let effect = EffectRequest::new(
            EffectKind::new("comment").unwrap(),
            tracker(),
            b"x".to_vec(),
        );
        let operation = holder.request_effect(&lease, effect).unwrap();
        // The holder pauses after its mark; a successor takes the task over and sends the id again.
        let successor_failures = if refused_first {
            vec![]
        } else {
            vec![PortErrorKind::Refused]
        };
        let successor = kernel_with(&rig, Scripted::over(&rig, successor_failures));
        let clock = rig.ports.record_store().worker();
        let expiry = lease.expires_at;
        paused.hooks.lock().unwrap().push(Box::new(move || {
            clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
            let taken = successor.claim(lease.task).unwrap();
            let want = if refused_first {
                OperationState::Confirmed
            } else {
                OperationState::Unknown
            };
            assert_eq!(successor.dispatch(&taken, operation), Ok(want));
        }));
        assert_eq!(
            holder.dispatch(&lease, operation),
            Ok(OperationState::Confirmed)
        );
        let writes = rig.ports.destination().writes(&tracker());
        assert_eq!(writes.len(), 1, "the write is held");
        let stored = rig.operation(operation);
        assert_eq!(
            (stored.state, stored.receipt.as_ref()),
            (OperationState::Confirmed, Some(writes[0].receipt())),
            "refused first: {refused_first}"
        );
    }
}

#[test]
fn a_source_reached_again_deeper_is_checked_against_the_bound() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let chain = |citations: usize| {
        (1..citations).fold(rig.note(vec![Key::Scope(rig.scope)]), |cited, _| {
            rig.note(vec![cited])
        })
    };
    let shared = chain(NOTE_CHAIN_DEPTH - 1);
    let direct = rig.note(vec![shared.clone()]);
    assert!(
        matches!(rig.kernel.read(lease.task, &direct), Ok(Record::Note(_))),
        "at the bound"
    );
    let wrapper = rig.note(vec![shared.clone()]);
    for sources in [vec![shared.clone(), wrapper.clone()], vec![wrapper, shared]] {
        let note = rig.note(sources.clone());
        assert_eq!(
            rig.kernel.read(lease.task, &note),
            Err(DENIED),
            "{sources:?}"
        );
    }
}

#[test]
fn a_claim_refuses_an_expiry_past_the_store_clock_range() {
    let rig = Rig::new();
    let event = rig.take_in(arrival("start"));
    let task = rig.kernel.bind(event).unwrap().unwrap();
    let before = rig.row(&Key::Task(task));
    for at in [u64::MAX - LEASE_TERM_MS, u64::MAX - 1] {
        rig.ports.record_store().set(Timestamp::from_millis(at));
        assert_eq!(rig.kernel.claim(task), Err(KernelError::OutOfRange));
        assert_eq!(rig.row(&Key::Task(task)), before);
    }
}

#[test]
fn a_token_that_no_claim_granted_is_refused() {
    let rig = Rig::new();
    let event = rig.take_in(arrival("start"));
    let task = rig.kernel.bind(event).unwrap().unwrap();
    let forged = Lease::new(task, FencingToken::INITIAL, rig.at());
    let correlation = rig.correlation();
    let waited = rig
        .kernel
        .register_wait(&forged, wait_on(correlation, START + 50));
    assert_eq!(waited, Err(KernelError::NotLeased));
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    assert_eq!(
        rig.kernel.request_effect(&forged, effect),
        Err(KernelError::NotLeased)
    );
    let id = OperationId::derive(
        CompartmentId::of(rig.scope),
        Serves::Goal,
        &EffectKind::new("label").unwrap(),
        &tracker(),
    );
    assert_eq!(
        rig.kernel.dispatch(&forged, id),
        Err(KernelError::NotLeased)
    );
    assert_eq!(
        rig.ports.record_store().get(&Key::Wait(correlation)),
        Ok(None)
    );
    let stored = rig
        .ports
        .record_store()
        .scan(RecordKind::Operation)
        .unwrap();
    assert_eq!(stored, vec![], "no intent");
}

#[test]
fn a_park_and_a_settlement_that_race_leave_no_task_waiting_without_an_open_wait() {
    for settle_first in [true, false] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let (correlation, deadline) = (rig.correlation(), START + 50);
        let registered = rig
            .kernel
            .register_wait(&lease, wait_on(correlation, deadline));
        assert_eq!(registered, Ok(WaitState::Open));
        rig.ports
            .record_store()
            .set(Timestamp::from_millis(deadline));
        let park = || Step::new(vec![], vec![], vec![], StepEnd::Park);
        let store = Hooked::over(&rig);
        let kernel = kernel_on(&rig, store.clone());
        let peer = rig.other_worker();
        let state = if settle_first {
            // The settlement commits between the park's reads and its commit.
            store.before_commit(move || {
                let settled = peer.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            });
            assert_eq!(
                kernel.commit_step(&lease, park()),
                Err(KernelError::IllegalTransition)
            );
            TaskState::Running
        } else {
            // The park commits between the settlement's reads and its commit.
            let held = lease.clone();
            store.before_commit(move || assert_eq!(peer.commit_step(&held, park()), Ok(())));
            let settled = kernel.settle_wait(correlation, Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            TaskState::Pending
        };
        assert_eq!(
            rig.task(lease.task).0.state,
            state,
            "settled first: {settle_first}"
        );
        assert_eq!(rig.wait(correlation).state, WaitState::TimedOut);
    }
}

#[test]
fn a_task_that_is_not_running_takes_no_step_wait_or_intent_and_stores_no_payload() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let foreign = rig.take_in(arrival("other"));
    rig.kernel.bind(foreign).unwrap();
    let correlation = rig.correlation();
    let parked = Step::new(
        vec![],
        vec![wait_on(correlation, START + 50)],
        vec![],
        StepEnd::Park,
    );
    assert_eq!(rig.kernel.commit_step(&lease, parked), Ok(()));
    let payload = b"a payload no call stored".to_vec();
    let effect = || {
        EffectRequest::new(
            EffectKind::new("comment").unwrap(),
            tracker(),
            payload.clone(),
        )
    };
    let step = Step::new(vec![foreign], vec![], vec![effect()], StepEnd::Continue);
    assert_eq!(
        rig.kernel.commit_step(&lease, step),
        Err(KernelError::IllegalTransition)
    );
    let blobs = rig.ports.ports().blob_store;
    let hash = ContentHash::of(&payload);
    assert_eq!(
        blobs.get(CompartmentId::of(rig.scope), &hash),
        Ok(None),
        "no blob put"
    );
    assert_eq!(rig.event_status(foreign), EventStatus::Pending);
    // A finished task's lease adds no wait and no intent.
    let lease = rig.kernel.claim(lease.task).unwrap();
    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
    assert_eq!(rig.kernel.commit_step(&lease, finish), Ok(()));
    let late = rig.correlation();
    let waited = rig.kernel.register_wait(&lease, wait_on(late, START + 90));
    assert_eq!(waited, Err(KernelError::IllegalTransition));
    assert_eq!(rig.ports.record_store().get(&Key::Wait(late)), Ok(None));
    assert_eq!(
        rig.kernel.request_effect(&lease, effect()),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(
        rig.ports
            .record_store()
            .scan(RecordKind::Operation)
            .unwrap(),
        vec![]
    );
    assert_eq!(blobs.get(CompartmentId::of(rig.scope), &hash), Ok(None));
}

/// A peer's put of the stored task at `id`, unchanged, which raises its store version.
fn bump_task(rig: &Rig, id: TaskId) -> impl FnOnce() + Send + 'static {
    peer_put(rig, Record::Task(rig.task(id).0))
}

#[test]
fn a_conflict_reads_again_and_eight_conflicts_end_the_call() {
    for (peers, want_granted) in [(7, true), (8, false)] {
        let rig = Rig::new();
        let event = rig.take_in(arrival("start"));
        let task = rig.kernel.bind(event).unwrap().unwrap();
        let store = Hooked::over(&rig);
        let kernel = kernel_on(&rig, store.clone());
        for _ in 0..peers {
            store.before_commit(bump_task(&rig, task));
        }
        let claimed = kernel.claim(task);
        assert_eq!(
            claimed.is_ok(),
            want_granted,
            "{peers} peer writes: {claimed:?}"
        );
        if !want_granted {
            assert_eq!(claimed, Err(KernelError::Contended));
            let (stored, version) = rig.task(task);
            assert_eq!(
                (stored.lease_holder, version),
                (None, 1 + peers),
                "the claimant wrote nothing"
            );
        }
    }
    // A failed read whose own commit conflicts is stored by a second plan, with no second read.
    let rig = Rig::new();
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let cursor = match rig
        .row(&Key::SourceCursor(rig.source.clone()))
        .into_record()
    {
        Record::SourceCursor(cursor) => cursor,
        other => panic!("{other:?} under a cursor key"),
    };
    store.before_commit(peer_put(&rig, Record::SourceCursor(cursor)));
    rig.ports.intake().push(&rig.source, arrival("pending"));
    rig.ports.intake().fail_next_reads(&rig.source, 1);
    assert_eq!(
        kernel.intake(&rig.source, 4),
        Err(KernelError::SourceUnreadable)
    );
    let health = rig.kernel.intake_health(&rig.source).unwrap();
    assert_eq!((health.state, health.pending), (HealthState::Unreadable, 0));
    assert_eq!(
        rig.ports.record_store().scan(RecordKind::Event).unwrap(),
        vec![]
    );
    assert_eq!(rig.ports.intake().acked(&rig.source), Position::START);
    // A grant revoked between the publish check and the mark's commit leaves the operation unsent.
    let rig = Rig::new();
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = kernel.request_effect(&lease, effect).unwrap();
    let mut narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
    narrowed.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    store.before_commit(peer_put(&rig, Record::Scope(narrowed)));
    let denied = KernelError::Denied(DenialKind::Publish);
    assert_eq!(kernel.dispatch(&lease, operation), Err(denied));
    assert_eq!(rig.operation(operation).state, OperationState::Intended);
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
}

#[test]
fn receipts_and_lookups_settle_an_unknown_outcome_once() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let request = |kind: &str| {
        let effect = EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), kind.into());
        rig.kernel.request_effect(&lease, effect).unwrap()
    };
    let lost = request("comment");
    rig.ports.destination().lose_next_response();
    assert_eq!(
        rig.kernel.dispatch(&lease, lost),
        Ok(OperationState::Unknown)
    );
    assert_eq!(rig.operation(lost).receipt, None);
    assert_eq!(
        rig.kernel.dispatch(&lease, lost),
        Err(KernelError::OutcomeUnknown)
    );
    assert_eq!(
        rig.ports.destination().sends(&tracker()),
        vec![lost],
        "never sent again"
    );
    assert_eq!(rig.kernel.reconcile(lost), Ok(OperationState::Confirmed));
    let writes = rig.ports.destination().writes(&tracker());
    assert_eq!(
        rig.operation(lost).receipt.as_ref(),
        Some(writes[0].receipt())
    );
    let confirmed = rig.row(&Key::Operation(lost));
    let receipt = writes[0].receipt().clone();
    assert_eq!(
        rig.kernel.record_receipt(lost, receipt.clone()),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(
        rig.row(&Key::Operation(lost)),
        confirmed,
        "a repeated receipt changes nothing"
    );
    // A receipt for an operation that was never sent, or that failed, is refused.
    let intended = request("label");
    let before = rig.row(&Key::Operation(intended));
    let refused = rig.kernel.record_receipt(intended, receipt.clone());
    assert_eq!(refused, Err(KernelError::IllegalTransition));
    assert_eq!(rig.row(&Key::Operation(intended)), before);
    let failing = Scripted::over(&rig, vec![PortErrorKind::Refused]);
    let kernel = kernel_with(&rig, failing);
    assert_eq!(
        kernel.dispatch(&lease, intended),
        Ok(OperationState::Failed)
    );
    let failed = rig.row(&Key::Operation(intended));
    assert_eq!(
        rig.kernel.record_receipt(intended, receipt),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.row(&Key::Operation(intended)), failed);
    // A receipt recorded while the send is in flight stands over the send's unknown outcome.
    let racing = request("assign");
    let scripted = Scripted::over(&rig, vec![PortErrorKind::OutcomeUnknown]);
    let recorder = rig.other_worker();
    let held = Receipt::new("receipt-elsewhere").unwrap();
    locked(&scripted.hooks).push(Box::new(move || {
        assert_eq!(
            recorder.record_receipt(racing, held),
            Ok(OperationState::Confirmed)
        );
    }));
    let kernel = kernel_with(&rig, scripted);
    assert_eq!(
        kernel.dispatch(&lease, racing),
        Ok(OperationState::Confirmed)
    );
    // A finished task refuses a cancel.
    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
    assert_eq!(rig.kernel.commit_step(&lease, finish), Ok(()));
    let done = rig.row(&Key::Task(lease.task));
    assert_eq!(
        rig.kernel.cancel_task(lease.task),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.row(&Key::Task(lease.task)), done);
}

#[test]
fn a_settlement_refuses_another_correlation_another_task_and_an_absent_event() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 50));
    assert_eq!(registered, Ok(WaitState::Open));
    let wait = rig.row(&Key::Wait(correlation));
    let task = rig.row(&Key::Task(lease.task));
    let elsewhere = rig.take_in(arrival("elsewhere").with_correlation_id(rig.correlation()));
    let other = rig.leased_task("other");
    let theirs = rig.take_in(
        arrival("theirs")
            .with_correlation_id(correlation)
            .with_task(other.task),
    );
    let missing = EventId::mint(rig.at(), rig.draw()).unwrap();
    let cases = [
        (elsewhere, Err(KernelError::NotCorrelated)),
        (theirs, Err(KernelError::WrongTask)),
        (missing, Err(KernelError::NotFound(Key::Event(missing)))),
    ];
    for (event, want) in cases {
        let settled = rig
            .kernel
            .settle_wait(correlation, Settlement::Completion(event));
        assert_eq!(settled, want, "{event:?}");
        assert_eq!(
            (
                rig.row(&Key::Wait(correlation)),
                rig.row(&Key::Task(lease.task))
            ),
            (wait.clone(), task.clone())
        );
    }
    assert_eq!(rig.event_status(elsewhere), EventStatus::Pending);
    assert_eq!(rig.event_status(theirs), EventStatus::Pending);
    assert_eq!(rig.ports.record_store().get(&Key::Event(missing)), Ok(None));
}

#[test]
fn intake_reports_the_source_position_and_the_oldest_pending_time() {
    let rig = Rig::new();
    let source = &rig.source;
    let first_at = rig.ports.record_store().now().unwrap();
    let first = rig.ports.intake().push(source, arrival("first"));
    let taken = rig.kernel.intake(source, 4).unwrap();
    assert_eq!(
        (taken.position, rig.ports.intake().acked(source)),
        (first, first)
    );
    rig.ports.record_store().advance(5);
    let last = rig.ports.intake().push(source, arrival("second"));
    let taken = rig.kernel.intake(source, 4).unwrap();
    let checked_at = rig.ports.record_store().now().unwrap();
    assert_eq!(
        (taken.position, rig.ports.intake().acked(source)),
        (last, last)
    );
    rig.ports.record_store().advance(5);
    let health = rig.kernel.intake_health(source).unwrap();
    assert_eq!(
        (
            health.state,
            health.pending,
            health.oldest_pending_at,
            health.checked_at,
            health.position
        ),
        (HealthState::Busy, 2, Some(first_at), Some(checked_at), last)
    );
    // A lease runs `LEASE_TERM_MS` past the store's time of the grant.
    let event = rig.take_in(arrival("start"));
    let task = rig.kernel.bind(event).unwrap().unwrap();
    let granted_at = rig.ports.record_store().now().unwrap();
    let lease = rig.kernel.claim(task).unwrap();
    let expiry = Timestamp::from_millis(granted_at.as_millis() + LEASE_TERM_MS);
    assert_eq!(
        (lease.expires_at, rig.task(task).0.lease_expires_at),
        (expiry, Some(expiry))
    );
    // The event a step marks handled leaves the pending count, and another source's event never enters it.
    let pending = |rig: &Rig| rig.kernel.intake_health(source).unwrap().pending;
    assert_eq!(pending(&rig), 3);
    let step = Step::new(vec![event], vec![], vec![], StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(pending(&rig), 2);
    let other = SourceId::new("cd").unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let cursor = SourceCursor::new(
        other.clone(),
        STALE_AFTER_MS,
        rig.scope,
        compartment,
        rig.at(),
    );
    rig.put(Record::SourceCursor(cursor));
    rig.ports.intake().push(&other, arrival("elsewhere"));
    assert_eq!(rig.kernel.intake(&other, 4).unwrap().stored.len(), 1);
    assert_eq!(pending(&rig), 2);
}

#[test]
fn a_cancel_again_finishes_the_waits_a_crash_left_open() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let (first, second) = (rig.correlation(), rig.correlation());
    let waits = vec![wait_on(first, START + 50), wait_on(second, START + 50)];
    let parked = Step::new(vec![], waits, vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, parked), Ok(()));
    let crashing = rig.ports.worker();
    crashing.record_store().kill_after(1);
    let dead = Kernel::new(
        crashing.ports(),
        WorkerId::mint(rig.at(), rig.draw()).unwrap(),
    );
    assert_eq!(dead.cancel_task(lease.task), Err(KernelError::Unavailable));
    let (cancelled, version) = rig.task(lease.task);
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.fencing_token > lease.token);
    let state = |rig: &Rig, id| rig.wait(id).state;
    assert_eq!(
        (state(&rig, first), state(&rig, second)),
        (WaitState::Open, WaitState::Open)
    );
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(
        (state(&rig, first), state(&rig, second)),
        (WaitState::Cancelled, WaitState::Cancelled)
    );
    assert_eq!(
        rig.task(lease.task).1,
        version,
        "the second cancel writes only waits"
    );
}

#[test]
fn the_gate_denies_a_broken_chain_and_every_scope_of_the_chain_narrows() {
    let rig = Rig::new();
    let (root, at) = (rig.scope, rig.at());
    let mint = || ScopeId::mint(at, rig.draw()).unwrap();
    let actor_under = |scope: ScopeId| {
        let actor = TaskId::mint(at, rig.draw()).unwrap();
        rig.put(Record::Task(Task::new(
            actor,
            Serves::Goal,
            scope,
            CompartmentId::of(scope),
            at,
        )));
        actor
    };
    let target = rig.note(vec![]);
    let (absent, orphan, ring_a, ring_b) = (mint(), mint(), mint(), mint());
    rig.put(Record::Scope(rig.scope_record(
        orphan,
        Some(absent),
        &[root],
    )));
    rig.put(Record::Scope(rig.scope_record(
        ring_a,
        Some(ring_b),
        &[root],
    )));
    rig.put(Record::Scope(rig.scope_record(
        ring_b,
        Some(ring_a),
        &[root],
    )));
    for scope in [absent, orphan, ring_a] {
        assert_eq!(
            rig.kernel.read(actor_under(scope), &target),
            Err(DENIED),
            "{scope:?}"
        );
    }
    let actor = actor_under(root);
    let stored = rig.row(&target).into_record();
    assert_eq!(
        rig.kernel.read(actor, &target),
        Ok(stored),
        "the stored note"
    );
    let nothing = Key::Note(NoteId::mint(at, rig.draw()).unwrap());
    assert_eq!(
        rig.kernel.read(actor, &nothing),
        Err(DENIED),
        "a key with no record"
    );
    // A three-scope chain, narrowed at the actor's own scope and then at the middle.
    let (middle, leaf) = (mint(), mint());
    rig.put(Record::Scope(rig.scope_record(middle, Some(root), &[root])));
    rig.put(Record::Scope(rig.scope_record(leaf, Some(middle), &[root])));
    let actor = actor_under(leaf);
    assert!(rig.kernel.read(actor, &target).is_ok());
    for (narrow, parent) in [(leaf, Some(middle)), (middle, Some(root))] {
        rig.put(Record::Scope(rig.scope_record(narrow, parent, &[])));
        assert_eq!(
            rig.kernel.read(actor, &target),
            Err(DENIED),
            "{narrow:?} narrowed"
        );
        rig.put(Record::Scope(rig.scope_record(narrow, parent, &[root])));
        assert!(
            rig.kernel.read(actor, &target).is_ok(),
            "{narrow:?} restored"
        );
    }
}

#[test]
fn a_parent_scope_without_the_destination_denies_a_child_task_its_send() {
    let rig = Rig::new();
    let child = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(rig.scope),
        &[rig.scope],
    )));
    let mut root = rig.scope_record(rig.scope, None, &[rig.scope]);
    root.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    rig.put(Record::Scope(root));
    let task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(rig.scope);
    rig.put(Record::Task(Task::new(
        task,
        Serves::Goal,
        child,
        compartment,
        rig.at(),
    )));
    let lease = rig.kernel.claim(task).unwrap();
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    let denied = KernelError::Denied(DenialKind::Publish);
    assert_eq!(rig.kernel.dispatch(&lease, operation), Err(denied));
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
}

#[test]
fn a_step_marks_its_own_event_and_parks_on_a_wait_registered_before() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let own = rig.take_in(arrival("own").with_task(lease.task));
    let step = Step::new(vec![own], vec![], vec![], StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(rig.event_status(own), EventStatus::Handled);
    // Another task's open wait gives this task nothing to park on.
    let other = rig.leased_task("other");
    let theirs = rig.correlation();
    assert_eq!(
        rig.kernel
            .register_wait(&other, wait_on(theirs, START + 50)),
        Ok(WaitState::Open)
    );
    let park = || Step::new(vec![], vec![], vec![], StepEnd::Park);
    assert_eq!(
        rig.kernel.commit_step(&lease, park()),
        Err(KernelError::IllegalTransition)
    );
    let correlation = rig.correlation();
    assert_eq!(
        rig.kernel
            .register_wait(&lease, wait_on(correlation, START + 50)),
        Ok(WaitState::Open)
    );
    assert_eq!(rig.kernel.commit_step(&lease, park()), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
    let step = Step::new(vec![], vec![], vec![], StepEnd::Continue);
    assert_eq!(
        rig.kernel.commit_step(&lease, step),
        Err(KernelError::IllegalTransition)
    );
    // The holder's own claim of its parked task raises the token and retires the first lease.
    let again = rig.kernel.claim(lease.task).unwrap();
    assert!(again.token > lease.token);
    let step = || Step::new(vec![], vec![], vec![], StepEnd::Continue);
    assert_eq!(
        rig.kernel.commit_step(&lease, step()),
        Err(KernelError::LeaseLost)
    );
    assert_eq!(rig.kernel.commit_step(&again, step()), Ok(()));
}

#[test]
fn a_cancel_settles_every_open_wait_of_its_task_in_batches_and_no_other() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let bystander = rig.leased_task("other");
    let theirs = rig.correlation();
    assert_eq!(
        rig.kernel
            .register_wait(&bystander, wait_on(theirs, START + 50)),
        Ok(WaitState::Open)
    );
    let kept = rig.row(&Key::Wait(theirs));
    let ours: Vec<_> = (0..=TRANSACTION_BOUND).map(|_| rig.correlation()).collect();
    for &correlation in &ours {
        let registered = rig
            .kernel
            .register_wait(&lease, wait_on(correlation, START + 50));
        assert_eq!(registered, Ok(WaitState::Open));
    }
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    for &correlation in &ours {
        assert_eq!(rig.wait(correlation).state, WaitState::Cancelled);
    }
    assert_eq!(
        rig.row(&Key::Wait(theirs)),
        kept,
        "another task's wait stands"
    );
}

/// An intake over the rig's shared one that returns at most `page` deliveries a read, runs a queued hook when
/// a read returns, and advances the store clock by `skew` inside each read.
struct Paged {
    inner: Arc<dyn Intake>,
    page: usize,
    store: tod_core::ports::record_store::InMemoryRecordStore,
    skew: u64,
    hooks: Mutex<Vec<Hook>>,
}

impl Intake for Paged {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let read = self.inner.read(source, after, max.min(self.page));
        self.store.advance(self.skew);
        let hook = locked(&self.hooks).pop();
        if let Some(hook) = hook {
            hook();
        }
        read
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.inner.ack(source, through)
    }
}

fn paged(rig: &Rig, page: usize, skew: u64) -> (Arc<Paged>, Kernel) {
    let intake = Arc::new(Paged {
        inner: rig.ports.ports().intake,
        page,
        store: rig.ports.record_store().worker(),
        skew,
        hooks: Mutex::new(vec![]),
    });
    let mut ports: Ports = rig.ports.worker().ports();
    ports.intake = intake.clone();
    (
        intake,
        Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap()),
    )
}

#[test]
fn intake_reads_short_pages_until_the_source_is_drained_or_max_is_consumed() {
    let rig = Rig::new();
    let (_, kernel) = paged(&rig, 1, 0);
    let source = &rig.source;
    for key in ["a", "a", "b", "c"] {
        rig.ports.intake().push(source, arrival(key));
    }
    let last = rig.ports.intake().push(source, arrival("d"));
    let budget = kernel.intake(source, 3).unwrap();
    assert_eq!(
        (budget.stored.len(), budget.duplicates),
        (2, 1),
        "a page of only a repeat goes on"
    );
    let drained = kernel.intake(source, 8).unwrap();
    assert_eq!(
        (drained.stored.len(), drained.duplicates, drained.position),
        (2, 0, last)
    );
    assert_eq!(rig.ports.intake().acked(source), last);
    assert_eq!(rig.kernel.intake_health(source).unwrap().pending, 4);
}

#[test]
fn intake_stamps_a_check_with_the_store_time_after_the_read() {
    let rig = Rig::new();
    let (_, kernel) = paged(&rig, 8, 7);
    let source = &rig.source;
    rig.ports.intake().push(source, arrival("a"));
    kernel.intake(source, 8).unwrap();
    // The chunk that stored the event read at START + 7; the empty check that ended the call read at + 14.
    let (stored_at, after) = (
        Timestamp::from_millis(START + 7),
        Timestamp::from_millis(START + 14),
    );
    let health = rig.kernel.intake_health(source).unwrap();
    assert_eq!(
        (health.checked_at, health.oldest_pending_at),
        (Some(after), Some(stored_at))
    );
    rig.ports.intake().fail_next_reads(source, 1);
    assert_eq!(kernel.intake(source, 8), Err(KernelError::SourceUnreadable));
    let failed = rig
        .kernel
        .intake_health(source)
        .unwrap()
        .last_failure
        .unwrap();
    assert_eq!(failed.at(), rig.ports.record_store().now().unwrap());
}

#[test]
fn a_failed_read_stored_after_a_newer_good_check_leaves_the_check_standing() {
    let rig = Rig::new();
    let source = rig.source.clone();
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let (peer, clock) = (rig.other_worker(), rig.ports.record_store().worker());
    let checker = source.clone();
    // Between the failed read and the commit of its failure, another handle checks the source at a later time.
    store.before_commit(move || {
        clock.advance(3);
        assert!(peer.intake(&checker, 8).is_ok());
    });
    rig.ports.intake().fail_next_reads(&source, 1);
    assert_eq!(
        kernel.intake(&source, 8),
        Err(KernelError::SourceUnreadable)
    );
    let health = rig.kernel.intake_health(&source).unwrap();
    let now = rig.ports.record_store().now().unwrap();
    assert_eq!(
        (health.state, health.checked_at, health.last_failure),
        (HealthState::Quiet, Some(now), None)
    );
}

#[test]
fn health_reports_a_cursor_and_pending_events_of_one_state() {
    let rig = Rig::new();
    let source = rig.source.clone();
    let pushed = rig.ports.intake().push(&source, arrival("a"));
    let store = Hooked::over(&rig);
    let kernel = kernel_on(&rig, store.clone());
    let (peer, taken) = (rig.other_worker(), source.clone());
    // A chunk commits between the cursor's read and the scan of the events.
    store.after_get(Key::SourceCursor(source.clone()), move || {
        assert_eq!(peer.intake(&taken, 8).unwrap().stored.len(), 1);
    });
    let health = kernel.intake_health(&source).unwrap();
    let now = rig.ports.record_store().now().unwrap();
    assert_eq!(
        (health.position, health.pending, health.checked_at),
        (pushed, 1, Some(now))
    );
}
