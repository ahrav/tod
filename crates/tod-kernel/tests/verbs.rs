//! The kernel verbs over the in-memory ports: early completions and settlements (invariant 3), the read gate
//! and the publish check through scope chains and notes (invariant 4), intake health (invariant 5), steps,
//! cancels and claims, the outcomes of a send, and a dead store.

use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::{Destination, InMemoryDestination};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CancelRule, Claim, ClaimId, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryKey, DestinationId, EffectKind, EventId, EventKind, EventStatus, Key, Note, NoteId,
    Operation, OperationId, OperationState, Position, Receipt, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Statement, SubjectId, Task, TaskId, TaskState, Timestamp, Trigger,
    WaitState, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, HealthState, Lease, NOTE_CHAIN_DEPTH, SettleOutcome, Settlement, Step, StepEnd,
    WaitRequest,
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

    fn event_status(&self, id: EventId) -> EventStatus {
        match self.row(&Key::Event(id)).into_record() {
            Record::Event(event) => event.status,
            other => panic!("{other:?} under an event key"),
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
    let event = |rig: &Rig| match rig.row(&Key::Event(early)).into_record() {
        Record::Event(event) => event,
        other => panic!("{other:?} under an event key"),
    };
    assert_eq!(event(&rig).status, EventStatus::Pending);
    let lease = rig.leased_task("start");
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 50));
    assert_eq!(registered, Ok(WaitState::Completed));
    let handled = event(&rig);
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

/// A destination over the in-memory one whose next `deliver` calls fail with the queued kinds, last first,
/// before they reach it.
struct Failing {
    inner: InMemoryDestination,
    next: Mutex<Vec<PortErrorKind>>,
}

impl Destination for Failing {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let queued = self
            .next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        match queued {
            Some(kind) => Err(PortError::new(kind, "a queued failure")),
            None => self.inner.deliver(operation, payload),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.inner.lookup(operation)
    }
}

#[test]
fn an_unreached_destination_keeps_the_mark_and_a_refusal_stores_failed() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let failing = Arc::new(Failing {
        inner: InMemoryDestination::new(),
        next: Mutex::new(vec![PortErrorKind::Refused, PortErrorKind::Unavailable]),
    });
    let mut ports: Ports = rig.ports.ports();
    ports.destination = failing.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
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
    let writes = failing.inner.writes(&tracker());
    assert_eq!(writes.len(), 1, "one write, for the confirmed operation");
    assert_eq!(
        rig.operation(comment).receipt.as_ref(),
        Some(writes[0].receipt())
    );
}
