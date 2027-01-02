//! The kernel verbs over the in-memory ports: early completions and settlements (invariant 3), the read gate
//! and the publish check through scope chains and notes (invariant 4), intake health (invariant 5), steps,
//! cancels and claims, the outcomes of a send, and a dead store.

use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, InMemoryRecordStore, IndexEntry, PageLimit,
    PendingSummary, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, CancelRule, Cause, Claim, ClaimId, ClaimState, CompartmentId, ContentHash,
    CorrelationId, Cost, DeliveryId, DeliveryKey, EffectKind, Event, EventId, EventKind,
    EventStatus, EvidenceRef, FaultClass, FaultCode, FencingToken, Key, Link, LinkId, LinkKind,
    Note, NoteId, Operation, OperationId, OperationState, Origin, Outcome, PayloadRef, Position,
    Receipt, RunId, Scope, ScopeId, Serves, SourceCursor, SourceId, Spend, Statement, Subject,
    SubjectId, SubjectKind, Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, TraceKind,
    Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::trace::{Manifest, TraceContext, TraceError, TracePayload};
use tod_core::verbs::{
    EffectRequest, HealthState, LEASE_TERM_MS, Lease, NOTE_CHAIN_DEPTH, SettleOutcome, Settlement,
    Step, StepEnd, WakeContext,
};
use tod_kernel::{
    CheckStage, DenialKind, EndCause, Kernel, KernelError, PassKind, RunLimits, Turn, Worker,
};

mod support;

use support::*;

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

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
    // Once the failed read is older than the bound too, the source reads `Stale`.
    store.advance(STALE_AFTER_MS);
    assert_eq!(state(&rig), HealthState::Stale);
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
    let (ports, store) = rig.worker_ports();
    store.records().kill_after(0);
    let dead = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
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
    assert!(store.records().killed());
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
    let writes = rig.ports.destination().writes(&tracker());
    let held: Vec<_> = writes
        .iter()
        .map(|write| (write.operation_id(), write.payload()))
        .collect();
    assert_eq!(held, vec![(operation, &b"body"[..])]);
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![operation]);
}

#[test]
fn a_dispatch_refuses_an_operation_of_another_compartment_before_a_lookup_or_a_payload_read() {
    let rig = Rig::new();
    let (lease, child) = rig.leased_apart();
    let blobs = BlobLog::over(&rig);
    let (mut ports, store) = rig.worker_ports();
    ports.blob_store = blobs.clone();
    ports.destination = rig.destination.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let (home, elsewhere) = (CompartmentId::of(rig.scope), CompartmentId::of(child));
    let (task, _) = rig.task(lease.task);
    assert_eq!((task.scope, task.compartment), (child, home));
    let hash = blobs
        .put(elsewhere, b"bytes of another compartment")
        .unwrap();
    let kind = EffectKind::new("comment").unwrap();
    let id = OperationId::derive(elsewhere, lease.task, Serves::Goal, &kind, &tracker());
    let at = rig.at();
    let mut operation = Operation::new(id, lease.task, hash, tracker(), child, elsewhere, at);
    let settled = [
        (OperationState::Confirmed, Ok(OperationState::Confirmed)),
        (OperationState::Failed, Ok(OperationState::Failed)),
        (OperationState::Unknown, Err(KernelError::OutcomeUnknown)),
    ];
    let receipt =
        |state| (state == OperationState::Confirmed).then(|| Receipt::new("held").unwrap());
    let open = [OperationState::Intended, OperationState::Dispatched];
    for state in open
        .into_iter()
        .chain(settled.clone().map(|(state, _)| state))
    {
        (operation.state, operation.receipt) = (state, receipt(state));
        rig.put(Record::Operation(operation.clone()));
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::WrongTask,
            || kernel.dispatch(&lease, id),
        );
        assert_eq!(
            rig.destination.log(),
            vec![],
            "{state:?}: no lookup or send"
        );
        assert_eq!(*locked(&blobs.gets), vec![], "{state:?}: no payload read");
    }
    operation.compartment = home;
    for (state, answer) in settled {
        (operation.state, operation.receipt) = (state, receipt(state));
        rig.put(Record::Operation(operation.clone()));
        assert_eq!(
            kernel.dispatch(&lease, id),
            answer,
            "{state:?}: the row in the task's compartment answers from its state"
        );
    }
    let effect = EffectRequest::new(kind, tracker(), b"body".to_vec());
    let own = kernel.request_effect(&lease, effect).unwrap();
    let stored = rig.operation(own);
    assert_eq!(kernel.dispatch(&lease, own), Ok(OperationState::Confirmed));
    assert_eq!(*locked(&blobs.gets), vec![(home, stored.payload_hash)]);
    let sent = vec![("deliver", own, b"body".to_vec())];
    assert_eq!(rig.destination.calls(), sent);
}

/// Using the task-derived `OperationId` makes `request_effect` and `commit_step` encounter the stored operation
/// despite its compartment mismatch. The two-effect case checks that `commit_step` rejects the mismatch before
/// writing even the lower-ID effect's payload.
#[test]
fn an_intent_over_a_stored_operation_of_another_compartment_is_refused_before_any_payload_put() {
    let rig = Rig::new();
    let (lease, child) = rig.leased_apart();
    let blobs = BlobLog::over(&rig);
    let (mut ports, store) = rig.worker_ports();
    ports.blob_store = blobs.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let (task, _) = rig.task(lease.task);
    let derived = |kind: &EffectKind| {
        OperationId::derive(task.compartment, task.id, task.serves, kind, &tracker())
    };
    let effect = |kind: &EffectKind| EffectRequest::new(kind.clone(), tracker(), b"new".to_vec());
    let mut kinds = ["comment", "label"].map(|kind| EffectKind::new(kind).unwrap());
    kinds.sort_by_key(|kind| derived(kind));
    let [first, kind] = kinds;
    let id = derived(&kind);
    let elsewhere = CompartmentId::of(child);
    let own = (child, CompartmentId::of(rig.scope));
    assert_eq!((task.scope, task.compartment), own);
    let hash = rig.ports.ports().blob_store.put(elsewhere, b"old").unwrap();
    let at = rig.at();
    let mut operation = Operation::new(id, task.id, hash, tracker(), child, elsewhere, at);
    let stepping = |park: bool, effects| {
        let (waits, then) = if park {
            let wait = wait_on(rig.correlation(), START + 50_000);
            (vec![wait], StepEnd::Park)
        } else {
            (vec![], StepEnd::Continue)
        };
        Step::new(vec![], waits, effects, then)
    };
    let (observer, caller) = (rig.observer(), store.records());
    let settled = [
        OperationState::Confirmed,
        OperationState::Failed,
        OperationState::Unknown,
    ];
    let receipt =
        |state| (state == OperationState::Confirmed).then(|| Receipt::new("held").unwrap());
    let open = [OperationState::Intended, OperationState::Dispatched];
    for state in open.into_iter().chain(settled) {
        (operation.state, operation.receipt) = (state, receipt(state));
        rig.put(Record::Operation(operation.clone()));
        let wrong = KernelError::WrongTask;
        let request = || kernel.request_effect(&lease, effect(&kind));
        assert_refused(observer, caller, &rig.destination, wrong.clone(), request);
        for park in [false, true] {
            let step = || kernel.commit_step(&lease, stepping(park, vec![effect(&kind)]));
            assert_refused(observer, caller, &rig.destination, wrong.clone(), step);
            let both = stepping(park, vec![effect(&first), effect(&kind)]);
            let step = || kernel.commit_step(&lease, both);
            assert_refused(observer, caller, &rig.destination, wrong.clone(), step);
        }
        assert_eq!(*locked(&blobs.puts), vec![], "{state:?}: no payload put");
    }

    operation.compartment = task.compartment;
    for state in settled {
        (operation.state, operation.receipt) = (state, receipt(state));
        rig.put(Record::Operation(operation.clone()));
        assert_eq!(
            kernel.request_effect(&lease, effect(&kind)),
            Ok(id),
            "{state:?}: the row in the task's compartment answers its id"
        );
        assert_eq!(*locked(&blobs.puts), vec![], "{state:?}: no payload put");
    }
    (operation.state, operation.receipt) = (OperationState::Intended, None);
    rig.put(Record::Operation(operation));
    assert_eq!(kernel.request_effect(&lease, effect(&kind)), Ok(id));
    let step = stepping(false, vec![effect(&first), effect(&kind)]);
    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
    let home = (task.compartment, b"new".to_vec());
    assert_eq!(
        *locked(&blobs.puts),
        vec![home.clone(), home.clone(), home.clone()]
    );
    for id in [id, derived(&first)] {
        let stored = rig.operation(id);
        assert_eq!(
            (stored.state, stored.compartment),
            (OperationState::Intended, task.compartment)
        );
        let bytes = rig
            .ports
            .ports()
            .blob_store
            .get(task.compartment, &stored.payload_hash);
        assert_eq!(bytes.unwrap(), Some(b"new".to_vec()));
    }
    let park = stepping(true, vec![effect(&first), effect(&kind)]);
    assert_eq!(
        kernel.commit_step(&lease, park),
        Ok(()),
        "a park over the rows of the task's compartment commits"
    );
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
    assert_eq!(*locked(&blobs.puts), vec![home; 5]);
}

/// The holder and finisher share the named effect's `OperationId` because they serve the same finding in `home`.
/// The named-effect lookup finds the holder's operation by `OperationId`, and an empty finish reads the
/// finisher's operations through its `OperationTask` index.
/// The finisher's scope `child` bounds `elsewhere` and its task row holds `home`, so the case separates the task's
/// compartment from `CompartmentId::of(child)`.
#[test]
fn a_finish_counts_a_confirmed_operation_of_its_own_compartment_alone() {
    let (rig, store) = Rig::over(NoScan::over);
    let home = CompartmentId::of(rig.scope);
    let child = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let delegated = rig.scope_record(child, Some(rig.scope), &[rig.scope]);
    rig.put(Record::Scope(delegated));
    let elsewhere = CompartmentId::of(child);
    assert_ne!(home, elsewhere);
    let kind = EffectKind::new("comment").unwrap();
    let finish = |named: bool| {
        let effect = EffectRequest::new(kind.clone(), tracker(), b"named".to_vec());
        let effects = if named { vec![effect] } else { vec![] };
        Step::new(vec![], vec![], effects, StepEnd::Finish)
    };
    for (own, named) in [(true, false), (true, true), (false, true)] {
        let serves = Serves::Finding(SubjectId::mint(rig.at(), rig.draw()).unwrap());
        let claimed = |scope: ScopeId| {
            let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let task = Task::new(id, serves, scope, home, rig.at());
            rig.put(Record::Task(task));
            rig.kernel.claim(id).unwrap()
        };
        let (holder, finisher) = (claimed(rig.scope), claimed(child));
        let scope_of = |task: TaskId| rig.task(task).0.scope;
        assert_eq!(CompartmentId::of(scope_of(finisher.task)), elsewhere);
        let id = OperationId::derive(home, finisher.task, serves, &kind, &tracker());
        let stored = |owner: TaskId, compartment: CompartmentId| {
            let (hash, scope) = (ContentHash::of(b"sent"), scope_of(owner));
            let mut operation =
                Operation::new(id, owner, hash, tracker(), scope, compartment, rig.at());
            operation.state = OperationState::Confirmed;
            operation.receipt = Some(Receipt::new("receipt").unwrap());
            rig.put(Record::Operation(operation));
            let own = IndexEntry::OperationTask(finisher.task);
            let indexed = rig.observer().records_with(&own, None, PageLimit::MAX);
            indexed.unwrap().len()
        };
        let refused = |named: bool, row: &str| {
            let commit = || rig.kernel.commit_step(&finisher, finish(named));
            let unproven = KernelError::Unproven(CheckStage::Evidence);
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                unproven,
                commit,
            );
            let state = rig.task(finisher.task).0.state;
            assert_eq!(state, TaskState::Running, "{row}");
        };
        assert_eq!(stored(holder.task, elsewhere), 0);
        refused(true, "the holder's row of another compartment, named");
        assert_eq!(stored(finisher.task, elsewhere), 1);
        refused(false, "the finisher's row of another compartment, unnamed");
        refused(true, "the finisher's row of another compartment, named");
        let owner = if own { finisher.task } else { holder.task };
        assert_eq!(stored(owner, home), usize::from(own));
        let committed = rig.kernel.commit_step(&finisher, finish(named));
        assert_eq!(committed, Ok(()), "own {own}, named {named}");
        assert_eq!(rig.task(finisher.task).0.state, TaskState::Done);
        assert_eq!(rig.operation(id).task, owner);
    }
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
    assert_eq!(failing.faults_ran(), 2, "both queued failures answered");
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
    let store = Hooked::over(rig.worker_store());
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
    let store = Hooked::over(rig.worker_store());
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
    let store = Hooked::over(rig.worker_store());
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
    assert_eq!(destination.faults_ran(), 1, "the queued failure answered");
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
        let answering = Scripted::over(&rig, successor_failures);
        let successor = kernel_with(&rig, answering.clone());
        let clock = rig.ports.record_store().worker();
        let expiry = lease.expires_at;
        paused.on_deliver(move || {
            clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
            let taken = successor.claim(lease.task).unwrap();
            let want = if refused_first {
                OperationState::Confirmed
            } else {
                OperationState::Unknown
            };
            assert_eq!(successor.dispatch(&taken, operation), Ok(want));
        });
        assert_eq!(
            holder.dispatch(&lease, operation),
            Ok(OperationState::Confirmed)
        );
        let ran = (
            paused.hooks_ran(),
            paused.faults_ran(),
            answering.faults_ran(),
        );
        let faults = (usize::from(refused_first), usize::from(!refused_first));
        assert_eq!(
            ran,
            (1, faults.0, faults.1),
            "refused first: {refused_first}"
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
fn a_late_answer_over_an_unknown_row_stores_nothing_and_reads_no_clock() {
    for late in [PortErrorKind::Refused, PortErrorKind::OutcomeUnknown] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        let store = Hooked::over(rig.worker_store());
        let paused = Scripted::over(&rig, vec![late]);
        let holder = kernel_of(&rig, store.clone(), paused.clone());
        let successor = kernel_with(&rig, Scripted::over(&rig, vec![]));
        let (clock, observer) = (rig.ports.record_store().worker(), rig.worker_store());
        let (task, expiry) = (lease.task, lease.expires_at);
        let (seen, counted) = (Arc::new(Mutex::new(None)), store.clone());
        let held = seen.clone();
        paused.on_deliver(move || {
            clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
            let taken = successor.claim(task).unwrap();
            let lost = successor.dispatch(&taken, operation);
            assert_eq!(
                lost,
                Ok(OperationState::Unknown),
                "the successor's answer is lost"
            );
            let counts = (counted.clock_reads(), counted.commit_attempts().len());
            *locked(&held) = Some((snapshot(&observer), counts));
        });
        rig.ports.destination().lose_next_response();
        let case = format!("the holder's answer: {late:?}");
        let answered = holder.dispatch(&lease, operation);
        assert_eq!(answered, Ok(OperationState::Unknown), "{case}");
        let ran = (paused.hooks_ran(), paused.faults_ran());
        assert_eq!(
            ran,
            (1, 1),
            "{case}: the takeover and the holder's answer ran"
        );
        let writes = rig.ports.destination().writes(&tracker());
        assert_eq!(writes.len(), 1, "{case}: the successor's write is held");
        let (before, counts) = locked(&seen).take().expect("the takeover ran");
        let rule = "a late answer over an Unknown row reads no clock and commits nothing";
        assert_eq!(snapshot(rig.observer()), before, "{case}: {rule}");
        let after = (store.clock_reads(), store.commit_attempts().len());
        assert_eq!(after, counts, "{case}: {rule}");
        let want = entry_set(&[
            "send UnknownOutcome destination-no-valid-answer",
            "send UnknownOutcome mark-without-outcome",
        ]);
        assert_eq!(rig.outcome_entries(operation), want, "{case}");
        rig.entries_in_form(lease.task);
    }
}

#[test]
fn a_failed_clock_reading_in_an_outcome_s_pass_answers_unavailable_and_stores_no_outcome() {
    for refused in [false, true] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        let store = Hooked::over(rig.worker_store());
        let answers = if refused {
            vec![PortErrorKind::Refused, PortErrorKind::Refused]
        } else {
            vec![]
        };
        let to = Scripted::over(&rig, answers);
        let worker = kernel_of(&rig, store.clone(), to.clone());
        let armed = store.clone();
        to.on_deliver(move || armed.fail_next_clock(PortErrorKind::Unavailable));
        let case = format!("the destination refuses: {refused}");
        let failed = worker.dispatch(&lease, operation);
        assert_eq!(failed, Err(KernelError::Unavailable), "{case}");
        let ran = (to.hooks_ran(), store.ran().clock_faults);
        let rule = "the clock reading behind the destination's answer failed";
        assert_eq!(ran, (1, 1), "{case}: {rule}");
        let stored = rig.operation(operation);
        let marked = (OperationState::Dispatched, None);
        let rule = "the mark stands with no outcome and no entry";
        assert_eq!((stored.state, stored.receipt), marked, "{case}: {rule}");
        let none = entry_set(&[]);
        assert_eq!(rig.outcome_entries(operation), none, "{case}: {rule}");
        rig.entries_in_form(lease.task);
        let writes = rig.ports.destination().writes(&tracker()).len();
        assert_eq!(writes, usize::from(!refused), "{case}");
        let left_open = "send UnknownOutcome mark-without-outcome";
        let (state, own) = if refused {
            let not_final = "send UnknownOutcome destination-refused-not-final";
            (OperationState::Unknown, not_final)
        } else {
            (OperationState::Confirmed, "receipt completed")
        };
        assert_eq!(worker.dispatch(&lease, operation), Ok(state), "{case}");
        assert_eq!(to.faults_ran(), 2 * usize::from(refused), "{case}");
        let rule = "the call that settles the operation writes the entry of the attempt left open";
        let want = entry_set(&[own, left_open]);
        assert_eq!(rig.outcome_entries(operation), want, "{case}: {rule}");
        rig.entries_in_form(lease.task);
        assert_eq!(store.ran().clock_faults, 1, "{case}");
    }
}

#[test]
fn a_refusal_whose_commit_meets_a_moved_row_plans_again_and_stores_unknown() {
    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let store = Hooked::over(rig.worker_store());
    let paused = Scripted::over(&rig, vec![PortErrorKind::Refused]);
    let holder = kernel_of(&rig, store.clone(), paused.clone());
    let unreached = Scripted::over(&rig, vec![PortErrorKind::Unavailable]);
    let successor = kernel_with(&rig, unreached.clone());
    let clock = rig.ports.record_store().worker();
    let (task, expiry, armed) = (lease.task, lease.expires_at, store.clone());
    paused.on_deliver(move || {
        armed.before_commit(move || {
            clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
            let taken = successor.claim(task).unwrap();
            let marked = successor.dispatch(&taken, operation);
            assert_eq!(marked, Err(KernelError::Unavailable));
        });
    });
    let answered = holder.dispatch(&lease, operation);
    assert_eq!(answered, Ok(OperationState::Unknown));
    let ran = (
        paused.hooks_ran(),
        store.ran().before_commit,
        paused.faults_ran(),
        unreached.faults_ran(),
    );
    let rule =
        "the refusal, the successor's mark ahead of the outcome's commit and its failure ran";
    assert_eq!(ran, (1, 1, 1, 1), "{rule}");
    let conflict = Err(CommitError::Conflict(Key::Operation(operation)));
    let rule = "the mark, the outcome's conflict on the moved row and its second pass";
    assert_eq!(
        store.commit_attempts(),
        [Ok(()), conflict, Ok(())],
        "{rule}"
    );
    assert_eq!(rig.operation(operation).state, OperationState::Unknown);
    let want = entry_set(&[
        "send UnknownOutcome destination-refused-not-final",
        "send UnknownOutcome mark-without-outcome",
    ]);
    let rule = "the second pass judges the call's own mark against the row it read again";
    assert_eq!(rig.outcome_entries(operation), want, "{rule}");
    rig.entries_in_form(lease.task);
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
fn a_claim_leaves_the_last_fencing_token_to_a_cancel() {
    let seed = tod_seed();
    let mut stream = Stream::new(seed, "a_claim_leaves_the_last_fencing_token_to_a_cancel");
    for claims in 0..=3 {
        let run = format!("TOD_SEED={seed}, {claims} claims");
        let (rig, store) = Rig::over(NoScan::over);
        rig.observer()
            .set(Timestamp::from_millis(START + stream.between(0, 1_000)));
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        let created = rig.observer().now().unwrap();
        let compartment = CompartmentId::of(rig.scope);
        let mut task = Task::new(id, Serves::Goal, rig.scope, compartment, created);
        task.fencing_token = FencingToken::new(u64::MAX - 1 - claims).unwrap();
        rig.put(Record::Task(task));
        for _ in 0..claims {
            let expiry = Timestamp::from_millis(created.as_millis() + LEASE_TERM_MS);
            let granted = rig.kernel.claim(id).map(|lease| lease.expires_at);
            assert_eq!(granted, Ok(expiry), "{run}");
        }
        let last = FencingToken::new(u64::MAX - 1).unwrap();
        assert_eq!(rig.task(id).0.fencing_token, last, "{run}");
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::OutOfRange,
            || rig.kernel.claim(id),
        );
        assert_eq!(rig.kernel.cancel_task(id), Ok(()), "{run}");
        let (cancelled, _) = rig.task(id);
        assert_eq!(
            (cancelled.state, cancelled.fencing_token.get()),
            (TaskState::Cancelled, u64::MAX),
            "{run}"
        );
    }
}

#[test]
fn a_renewal_refuses_an_absent_task_and_an_expiry_past_the_clock_range() {
    let (rig, store) = Rig::over(NoScan::over);
    let refused = |want: KernelError, lease: &Lease| {
        let call = || rig.kernel.renew(lease);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            want,
            call,
        );
    };
    let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let missing = Lease::new(absent, FencingToken::INITIAL, rig.at());
    refused(KernelError::NotFound(Key::Task(absent)), &missing);
    let running = rig.leased_task("running");
    let parked = rig.leased_task("parked");
    let wait = wait_on(rig.correlation(), START + 50);
    let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&parked, park), Ok(()));
    let edge = u64::MAX - LEASE_TERM_MS - 1;
    rig.observer().set(Timestamp::from_millis(edge));
    let last = Timestamp::from_millis(u64::MAX - 1);
    let renewed = rig.kernel.renew(&running).map(|lease| lease.expires_at);
    assert_eq!(renewed, Ok(last), "the last expiry the clock can pass");
    for at in [u64::MAX - LEASE_TERM_MS, u64::MAX - 1] {
        rig.observer().set(Timestamp::from_millis(at));
        refused(KernelError::OutOfRange, &running);
        refused(KernelError::IllegalTransition, &parked);
    }
}

#[test]
fn a_cancel_refuses_an_absent_root_and_a_live_task_at_the_last_token() {
    let (rig, store) = Rig::over(NoScan::over);
    let refused = |want: KernelError, task: TaskId| {
        let call = || rig.kernel.cancel_task(task);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            want,
            call,
        );
    };
    let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
    refused(KernelError::NotFound(Key::Task(absent)), absent);
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let created = rig.observer().now().unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let mut task = Task::new(id, Serves::Goal, rig.scope, compartment, created);
    task.fencing_token = FencingToken::new(u64::MAX).unwrap();
    rig.put(Record::Task(task));
    refused(KernelError::OutOfRange, id);

    let fixture = |parent: Option<TaskId>, token: FencingToken| {
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, rig.scope, compartment, created);
        task.parent_task = parent;
        task.fencing_token = token;
        rig.put(Record::Task(task));
        id
    };
    let root = fixture(None, FencingToken::INITIAL);
    let child = fixture(Some(root), FencingToken::new(u64::MAX).unwrap());
    let grandchild = fixture(Some(child), FencingToken::INITIAL);
    let below = [rig.row(&Key::Task(child)), rig.row(&Key::Task(grandchild))];
    assert_eq!(rig.kernel.cancel_task(root), Err(KernelError::OutOfRange));
    let (cancelled, _) = rig.task(root);
    assert_eq!(
        (cancelled.state, cancelled.fencing_token),
        (
            TaskState::Cancelled,
            FencingToken::INITIAL.successor().unwrap()
        ),
        "the root's cancel commit stands"
    );
    assert_eq!(
        [rig.row(&Key::Task(child)), rig.row(&Key::Task(grandchild))],
        below,
        "the walk stops at the child at the last token"
    );
    refused(KernelError::OutOfRange, root);
}

/// A parent cycle that stored rows hold, a task that is its own parent and two tasks that are each other's
/// parent, ends the cancel walk with every reached task `Cancelled`. The second read of a root's row panics, so
/// a walk that comes back to a node fails the case at once, and so does a seventh indexed read: each of the three
/// tasks has its children listed once and its open waits read once, so a walk that lists the children of a
/// task it met again fails the case where it would otherwise run on.
#[test]
fn a_cancel_ends_on_a_stored_parent_cycle() {
    let (rig, store) = Rig::over(Hooked::over);
    let created = rig.observer().now().unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let mint = || TaskId::mint(rig.at(), rig.draw()).unwrap();
    let (own, first, second) = (mint(), mint(), mint());
    let task = |id: TaskId, parent: TaskId| {
        let mut task = Task::new(id, Serves::Goal, rig.scope, compartment, created);
        task.parent_task = Some(parent);
        Record::Task(task)
    };
    rig.put(task(own, own));
    rig.put(task(first, second));
    rig.put(task(second, first));
    store.before_read(|| panic!("the walks make a seventh indexed read"));
    for _ in 0..6 {
        store.before_read(|| {});
    }
    for root in [own, first] {
        let key = Key::Task(root);
        store.before_get(key.clone(), || {});
        store.before_get(key, move || panic!("the walk reads {root} a second time"));
        assert_eq!(rig.kernel.cancel_task(root), Ok(()));
    }
    for id in [own, first, second] {
        assert_eq!(rig.task(id).0.state, TaskState::Cancelled, "{id}");
    }
    assert_eq!(
        store.ran().before_read,
        6,
        "six indexed reads in the two walks"
    );
}

#[test]
fn a_cancel_past_a_stored_parent_cycle_reaches_every_task_it_holds() {
    let (rig, _) = Rig::over(NoScan::over);
    let created = rig.observer().now().unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let [second, low, first, high] = [1, 2, 3, 4]
        .map(|millis| TaskId::mint(Timestamp::from_millis(millis), rig.draw()).unwrap());
    let task = |id: TaskId, parent: TaskId| {
        let mut task = Task::new(id, Serves::Goal, rig.scope, compartment, created);
        task.parent_task = Some(parent);
        Record::Task(task)
    };
    rig.put(task(first, second));
    for child in [second, low, high] {
        let parent = if child == second { first } else { second };
        rig.put(task(child, parent));
    }
    assert_eq!(rig.kernel.cancel_task(first), Ok(()));
    let rule = "the walk meets the task it began at between a child whose id sorts before that task and \
                one whose id sorts after it, skips it and goes on";
    for id in [first, second, low, high] {
        assert_eq!(rig.task(id).0.state, TaskState::Cancelled, "{rule}: {id}");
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
        task,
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
        let store = Hooked::over(rig.worker_store());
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
    // A finish over the parked step's open wait is refused, and the task stays running until a timeout
    // settles that wait.
    let lease = rig.kernel.claim(lease.task).unwrap();
    let finish = || Step::new(vec![], vec![], vec![], StepEnd::Finish);
    assert_eq!(
        rig.kernel.commit_step(&lease, finish()),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.task(lease.task).0.state, TaskState::Running);
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 50));
    assert_eq!(
        rig.kernel.settle_wait(correlation, Settlement::Timeout),
        Ok(SettleOutcome::Settled)
    );
    // A finished task's lease adds no wait and no intent.
    assert_eq!(rig.kernel.commit_step(&lease, finish()), Ok(()));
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
        let store = Hooked::over(rig.worker_store());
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
    let store = Hooked::over(rig.worker_store());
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
    let store = Hooked::over(rig.worker_store());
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
    let kernel = kernel_with(&rig, failing.clone());
    assert_eq!(
        kernel.dispatch(&lease, intended),
        Ok(OperationState::Failed)
    );
    assert_eq!(failing.faults_ran(), 1, "the refusal answered");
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
    scripted.on_deliver(move || {
        assert_eq!(
            recorder.record_receipt(racing, held),
            Ok(OperationState::Confirmed)
        );
    });
    let kernel = kernel_with(&rig, scripted.clone());
    assert_eq!(
        kernel.dispatch(&lease, racing),
        Ok(OperationState::Confirmed)
    );
    assert_eq!((scripted.hooks_ran(), scripted.faults_ran()), (1, 1));
    // A task with a `Failed` operation cannot finish, and it ends by a cancel.
    let finish = || Step::new(vec![], vec![], vec![], StepEnd::Finish);
    assert_eq!(
        rig.kernel.commit_step(&lease, finish()),
        Err(KernelError::Unproven(CheckStage::Evidence))
    );
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Cancelled);
    // A finished task refuses a cancel.
    let finished = rig.leased_task("finished");
    assert_eq!(rig.kernel.commit_step(&finished, finish()), Ok(()));
    let done = rig.row(&Key::Task(finished.task));
    assert_eq!(
        rig.kernel.cancel_task(finished.task),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.row(&Key::Task(finished.task)), done);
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
    let offered = (
        rig.row(&Key::Event(elsewhere)),
        rig.row(&Key::Event(theirs)),
    );
    assert_eq!(rig.event_status(elsewhere), EventStatus::Pending);
    assert_eq!(rig.event_status(theirs), EventStatus::Pending);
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
    let after = (
        rig.row(&Key::Event(elsewhere)),
        rig.row(&Key::Event(theirs)),
    );
    assert_eq!(
        after, offered,
        "the offered events and their versions stand"
    );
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
    let next = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"next".into(),
    );
    let step = Step::new(vec![event], vec![], vec![next], StepEnd::Continue);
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
    let (ports, crashing) = rig.worker_ports();
    crashing.records().kill_after(1);
    let dead = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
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
    // A continuing step marks an event handled only beside what continues it.
    let alone = Step::new(vec![own], vec![], vec![], StepEnd::Continue);
    let refused = Err(KernelError::IllegalTransition);
    assert_eq!(rig.kernel.commit_step(&lease, alone), refused);
    // A bound completion stays pending until its wait registers.
    let awaited = rig.correlation();
    let early = arrival("early").with_task(lease.task);
    let early = rig.take_in(early.with_correlation_id(awaited));
    let next = || EffectRequest::new(EffectKind::new("comment").unwrap(), tracker(), b"n".into());
    let consumed = Step::new(vec![early], vec![], vec![next()], StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, consumed), refused);
    assert_eq!(rig.event_status(early), EventStatus::Pending);
    let step = Step::new(vec![own], vec![], vec![next()], StepEnd::Continue);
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

fn comment(body: &[u8]) -> EffectRequest {
    EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        body.to_vec(),
    )
}

#[test]
fn a_continuing_step_marks_an_event_handled_only_beside_what_continues_it() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let own = |key: &str| rig.take_in(arrival(key).with_task(lease.task));
    let alone = own("alone");
    let before = rig.row(&Key::Task(lease.task));
    let step = Step::new(vec![alone], vec![], vec![], StepEnd::Continue);
    let refused = rig.kernel.commit_step(&lease, step);
    assert_eq!(refused, Err(KernelError::IllegalTransition));
    assert_eq!(rig.event_status(alone), EventStatus::Pending);
    assert_eq!(
        rig.row(&Key::Task(lease.task)),
        before,
        "the step wrote nothing"
    );
    // The same event marked beside an intent that continues it.
    let step = Step::new(
        vec![alone],
        vec![],
        vec![comment(b"next")],
        StepEnd::Continue,
    );
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(rig.event_status(alone), EventStatus::Handled);
    // An event marked beside a wait that continues it.
    let waited = own("waited");
    let correlation = rig.correlation();
    let wait = wait_on(correlation, START + 50);
    let step = Step::new(vec![waited], vec![wait], vec![], StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(rig.event_status(waited), EventStatus::Handled);
    assert_eq!(rig.wait(correlation).state, WaitState::Open);
    // An event marked in a park into `Waiting` on that open wait.
    let parked = own("parked");
    let step = Step::new(vec![parked], vec![], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(rig.event_status(parked), EventStatus::Handled);
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
    // An event marked in a finish as `Done`.
    let other = rig.leased_task("other");
    let last = rig.take_in(arrival("last").with_task(other.task));
    let step = Step::new(vec![last], vec![], vec![], StepEnd::Finish);
    assert_eq!(rig.kernel.commit_step(&other, step), Ok(()));
    assert_eq!(rig.event_status(last), EventStatus::Handled);
    assert_eq!(rig.task(other.task).0.state, TaskState::Done);
}

#[test]
fn a_step_marks_a_bound_completion_handled_only_beside_its_wait() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let awaited = rig.correlation();
    let early = arrival("early").with_task(lease.task);
    let early = rig.take_in(early.with_correlation_id(awaited));
    let before = rig.row(&Key::Task(lease.task));
    for then in [StepEnd::Continue, StepEnd::Finish] {
        let step = Step::new(vec![early], vec![], vec![comment(b"next")], then);
        let refused = rig.kernel.commit_step(&lease, step);
        assert_eq!(refused, Err(KernelError::IllegalTransition), "{then:?}");
    }
    assert_eq!(rig.event_status(early), EventStatus::Pending);
    assert_eq!(
        rig.row(&Key::Task(lease.task)),
        before,
        "the steps wrote nothing"
    );
    let operations = rig.ports.record_store().scan(RecordKind::Operation);
    assert_eq!(operations.unwrap(), vec![]);
    // The same event marked in a step that holds its wait completes that wait.
    let wait = wait_on(awaited, START + 50);
    let step = Step::new(vec![early], vec![wait], vec![], StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    let handled = rig.event(early);
    assert_eq!(
        (handled.status, handled.task),
        (EventStatus::Handled, Some(lease.task))
    );
    assert_eq!(rig.wait(awaited).state, WaitState::Completed);
    // A completion whose wait is stored `Open` stays pending beside an intent, and the same step marks it
    // once a timeout settled that wait.
    let later = rig.correlation();
    let registered = rig.kernel.register_wait(&lease, wait_on(later, START + 50));
    assert_eq!(registered, Ok(WaitState::Open));
    let late = arrival("late").with_task(lease.task);
    let late = rig.take_in(late.with_correlation_id(later));
    let step = || {
        Step::new(
            vec![late],
            vec![],
            vec![comment(b"after")],
            StepEnd::Continue,
        )
    };
    assert_eq!(
        rig.kernel.commit_step(&lease, step()),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.event_status(late), EventStatus::Pending);
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 50));
    assert_eq!(
        rig.kernel.settle_wait(later, Settlement::Timeout),
        Ok(SettleOutcome::Settled)
    );
    assert_eq!(rig.kernel.commit_step(&lease, step()), Ok(()));
    assert_eq!(rig.event_status(late), EventStatus::Handled);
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

/// An intake over the rig's shared one that returns at most `page` deliveries a read and advances the store
/// clock by `skew` inside each read.
struct Paged {
    inner: Arc<dyn Intake>,
    page: usize,
    store: tod_core::ports::record_store::InMemoryRecordStore,
    skew: u64,
}

impl Intake for Paged {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let read = self.inner.read(source, after, max.min(self.page));
        self.store.advance(self.skew);
        read
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.inner.ack(source, through)
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.inner.last(source)
    }
}

fn paged(rig: &Rig, page: usize, skew: u64) -> (Arc<Paged>, Kernel) {
    let intake = Arc::new(Paged {
        inner: rig.ports.ports().intake,
        page,
        store: rig.ports.record_store().worker(),
        skew,
    });
    let (mut ports, _) = rig.worker_ports();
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
    let store = Hooked::over(rig.worker_store());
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
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let (peer, taken) = (rig.other_worker(), source.clone());
    // A chunk commits between the cursor's read and the read of the pending summary.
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

#[test]
fn a_first_refusal_after_another_admitted_send_stores_unknown() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let paused = Scripted::over(&rig, vec![PortErrorKind::Refused]);
    let holder = kernel_with(&rig, paused.clone());
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = holder.request_effect(&lease, effect).unwrap();
    // The successor's send again is admitted and raises the version, and its call takes no effect.
    let unreached = Scripted::over(&rig, vec![PortErrorKind::Unavailable]);
    let successor = kernel_with(&rig, unreached.clone());
    let clock = rig.ports.record_store().worker();
    let expiry = lease.expires_at;
    paused.on_deliver(move || {
        clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
        let taken = successor.claim(lease.task).unwrap();
        assert_eq!(
            successor.dispatch(&taken, operation),
            Err(KernelError::Unavailable)
        );
    });
    assert_eq!(
        holder.dispatch(&lease, operation),
        Ok(OperationState::Unknown)
    );
    let ran = (
        paused.hooks_ran(),
        paused.faults_ran(),
        unreached.faults_ran(),
    );
    assert_eq!(ran, (1, 1, 1), "the pause and both queued failures ran");
    assert_eq!(rig.operation(operation).state, OperationState::Unknown);
    let receipt = Receipt::new("receipt-late").unwrap();
    assert_eq!(
        rig.kernel.record_receipt(operation, receipt),
        Ok(OperationState::Confirmed)
    );
}

#[test]
fn a_finish_is_refused_while_an_operation_waits_for_its_send() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = |body: &[u8]| {
        EffectRequest::new(
            EffectKind::new("comment").unwrap(),
            tracker(),
            body.to_vec(),
        )
    };
    let finish = |effects| Step::new(vec![], vec![], effects, StepEnd::Finish);
    let before = rig.row(&Key::Task(lease.task));
    let refused = rig
        .kernel
        .commit_step(&lease, finish(vec![effect(b"in the finish")]));
    assert_eq!(
        refused,
        Err(KernelError::Unproven(CheckStage::Evidence)),
        "its own new intent"
    );
    assert_eq!(rig.row(&Key::Task(lease.task)), before);
    assert_eq!(
        rig.ports
            .record_store()
            .scan(RecordKind::Operation)
            .unwrap(),
        vec![]
    );
    let operation = rig
        .kernel
        .request_effect(&lease, effect(b"earlier"))
        .unwrap();
    let refused = rig.kernel.commit_step(&lease, finish(vec![]));
    assert_eq!(
        refused,
        Err(KernelError::Unproven(CheckStage::Evidence)),
        "an earlier intent"
    );
    assert_eq!(
        rig.kernel.dispatch(&lease, operation),
        Ok(OperationState::Confirmed)
    );
    // A repeat of the sent action is no new intent.
    assert_eq!(
        rig.kernel
            .commit_step(&lease, finish(vec![effect(b"reworded")])),
        Ok(())
    );
    assert_eq!(rig.task(lease.task).0.state, TaskState::Done);
    // On a finished task the repeats answer from the store, and new work is refused.
    let done = rig.row(&Key::Operation(operation));
    assert_eq!(
        rig.kernel.request_effect(&lease, effect(b"again")),
        Ok(operation)
    );
    assert_eq!(rig.row(&Key::Operation(operation)), done);
    let send = rig.ports.destination().sends(&tracker());
    assert_eq!(
        rig.kernel.dispatch(&lease, operation),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(
        rig.ports.destination().sends(&tracker()),
        send,
        "no new send"
    );
}

#[test]
fn a_repeated_registration_answers_from_the_store_on_a_parked_or_woken_task() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let request = || wait_on(correlation, START + 50);
    let park = Step::new(vec![], vec![request()], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()));
    let wait = rig.row(&Key::Wait(correlation));
    assert_eq!(
        rig.kernel.register_wait(&lease, request()),
        Ok(WaitState::Open),
        "parked"
    );
    let fresh = rig.correlation();
    let refused = rig.kernel.register_wait(&lease, wait_on(fresh, START + 50));
    assert_eq!(refused, Err(KernelError::IllegalTransition));
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 50));
    let timeout = rig.kernel.settle_wait(correlation, Settlement::Timeout);
    assert_eq!(timeout, Ok(SettleOutcome::Settled));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Pending);
    let settled = rig.row(&Key::Wait(correlation));
    assert_ne!(settled, wait);
    assert_eq!(
        rig.kernel.register_wait(&lease, request()),
        Ok(WaitState::TimedOut),
        "woken"
    );
    assert_eq!(rig.row(&Key::Wait(correlation)), settled);
    assert_eq!(rig.ports.record_store().get(&Key::Wait(fresh)), Ok(None));
    // The holder's own claim of its woken task is granted at once with a raised token.
    let again = rig.kernel.claim(lease.task).unwrap();
    assert!(again.token > lease.token);
    assert_eq!(rig.task(lease.task).0.state, TaskState::Running);
}

/// A registration that finds its wait stored answers under the task version its lease check read. A peer's
/// cancel or claim lands after that read and raises the token: the call checks the lease again and answers
/// `LeaseLost`.
#[test]
fn a_repeated_registration_checks_its_lease_again_after_a_peer_raises_the_token() {
    for (cancel, left) in [(true, WaitState::Cancelled), (false, WaitState::Open)] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let correlation = rig.correlation();
        let request = || wait_on(correlation, START + LEASE_TERM_MS + 50);
        assert_eq!(
            rig.kernel.register_wait(&lease, request()),
            Ok(WaitState::Open)
        );
        // A current token still registers past its expiry, and a peer's claim is granted there.
        let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
        rig.ports.record_store().set(past);
        assert_eq!(
            rig.kernel.register_wait(&lease, request()),
            Ok(WaitState::Open)
        );
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let (peer, task, token) = (rig.other_worker(), lease.task, lease.token);
        store.after_get(Key::Task(task), move || {
            if cancel {
                assert_eq!(peer.cancel_task(task), Ok(()));
            } else {
                assert!(peer.claim(task).is_ok_and(|taken| taken.token > token));
            }
        });
        let commits = store.records().commits();
        assert_eq!(
            kernel.register_wait(&lease, request()),
            Err(KernelError::LeaseLost),
            "cancel: {cancel}"
        );
        assert_eq!(store.ran().after_get, 1, "the peer acted inside the call");
        assert_eq!(store.records().commits(), commits, "cancel: {cancel}");
        assert_eq!(rig.wait(correlation).state, left, "cancel: {cancel}");
        assert!(rig.task(task).0.fencing_token > token, "cancel: {cancel}");
    }
}

#[test]
fn registration_returns_the_wait_completed_by_a_concurrent_finish() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    rig.take_in(arrival("complete").with_correlation_id(correlation));
    let request = wait_on(correlation, START + 50);
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let (finisher, held, wait) = (rig.other_worker(), lease.clone(), request.clone());
    store.before_commit(move || {
        let finish = Step::new(vec![], vec![wait], vec![], StepEnd::Finish);
        assert_eq!(finisher.commit_step(&held, finish), Ok(()));
    });

    assert_eq!(
        kernel.register_wait(&lease, request),
        Ok(WaitState::Completed)
    );
    assert_eq!(store.ran().before_commit, 1);
    assert_eq!(
        store.commit_attempts(),
        [Err(CommitError::Conflict(Key::Task(lease.task)))]
    );
    assert_eq!(rig.task(lease.task).0.state, TaskState::Done);
    assert_eq!(rig.wait(correlation).state, WaitState::Completed);
}

#[test]
fn a_finish_between_the_read_and_the_commit_refuses_a_new_wait_and_a_new_intent() {
    for intent in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let (finisher, held) = (rig.other_worker(), lease.clone());
        store.before_commit(move || {
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(finisher.commit_step(&held, finish), Ok(()));
        });
        let refused = if intent {
            let effect = EffectRequest::new(
                EffectKind::new("comment").unwrap(),
                tracker(),
                b"x".to_vec(),
            );
            kernel.request_effect(&lease, effect).map(|_| ())
        } else {
            kernel
                .register_wait(&lease, wait_on(rig.correlation(), START + 50))
                .map(|_| ())
        };
        assert_eq!(
            refused,
            Err(KernelError::IllegalTransition),
            "intent: {intent}"
        );
        assert_eq!(rig.task(lease.task).0.state, TaskState::Done);
        assert_eq!(
            rig.ports.record_store().scan(RecordKind::Wait).unwrap(),
            vec![]
        );
        assert_eq!(
            rig.ports
                .record_store()
                .scan(RecordKind::Operation)
                .unwrap(),
            vec![]
        );
    }
}

/// A task under `child`, whose parent is the rig's root scope, with an intended comment, the kernel over a
/// hooked store and a scripted destination, and the lease.
fn child_task(
    rig: &Rig,
    child: ScopeId,
) -> (Lease, OperationId, Arc<Hooked>, Arc<Scripted>, Kernel) {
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
    let (store, destination) = (
        Hooked::over(rig.worker_store()),
        Scripted::over(rig, vec![]),
    );
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    ports.destination = destination.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (lease, operation, store, destination, kernel)
}

/// A scope record of the rig whose publish set is empty.
fn mute(rig: &Rig, id: ScopeId, parent: Option<ScopeId>) -> Scope {
    let mut scope = rig.scope_record(id, parent, &[rig.scope]);
    scope.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    scope
}

#[test]
fn a_dispatch_judges_one_state_of_the_chain_before_a_lookup_or_a_denial() {
    for held in [false, true] {
        let rig = Rig::new();
        let child = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        rig.put(Record::Scope(rig.scope_record(
            child,
            Some(rig.scope),
            &[rig.scope],
        )));
        let (lease, operation, store, destination, kernel) = child_task(&rig, child);
        // The first send leaves the operation dispatched, with its write held or not.
        if held {
            dispatched_with_write(&rig, &lease, operation);
        } else {
            let unreached = Scripted::over(&rig, vec![PortErrorKind::Unavailable]);
            let marking = kernel_with(&rig, unreached.clone());
            assert_eq!(
                marking.dispatch(&lease, operation),
                Err(KernelError::Unavailable)
            );
            assert_eq!(unreached.faults_ran(), 1, "the queued failure answered");
        }
        rig.put(Record::Scope(mute(&rig, rig.scope, None)));
        let marked = rig.row(&Key::Operation(operation));
        // Between the child's load and the root's, one commit takes the child's grant and restores the root's.
        let (narrowed, widened) = (
            mute(&rig, child, Some(rig.scope)),
            rig.scope_record(rig.scope, None, &[rig.scope]),
        );
        let peer = rig.ports.record_store().worker();
        let scope = rig.scope;
        store.after_get(Key::Scope(child), move || {
            let version = |key: &Key| Expect::Version(peer.get(key).unwrap().unwrap().version());
            let swap = Transaction::new()
                .put(Record::Scope(narrowed), version(&Key::Scope(child)))
                .put(Record::Scope(widened), version(&Key::Scope(scope)));
            assert_eq!(peer.commit(swap), Ok(()));
        });
        let denied = KernelError::Denied(DenialKind::Publish);
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Err(denied),
            "held: {held}"
        );
        assert_eq!(rig.row(&Key::Operation(operation)), marked);
        assert_eq!(destination.calls(), vec![], "no lookup and no send");
    }
}

/// A crash after the mark and the send leaves `operation` dispatched with its write held: the dispatching
/// handle applies the mark's commit and refuses the outcome's.
fn dispatched_with_write(rig: &Rig, lease: &Lease, operation: OperationId) {
    let (ports, crashing) = rig.worker_ports();
    crashing.records().kill_after(1);
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    assert_eq!(
        kernel.dispatch(lease, operation),
        Err(KernelError::Unavailable)
    );
    assert_eq!(rig.operation(operation).state, OperationState::Dispatched);
    assert_eq!(rig.ports.destination().writes(&tracker()).len(), 1);
}

#[test]
fn a_denial_on_a_mixed_view_reads_again_and_admits_what_each_state_grants() {
    let rig = Rig::new();
    let (root, at) = (rig.scope, rig.at());
    let (left, right, child) = (
        ScopeId::mint(at, rig.draw()).unwrap(),
        ScopeId::mint(at, rig.draw()).unwrap(),
        ScopeId::mint(at, rig.draw()).unwrap(),
    );
    let reset = || {
        for parent in [left, right] {
            rig.put(Record::Scope(rig.scope_record(parent, Some(root), &[root])));
        }
        rig.put(Record::Scope(rig.scope_record(child, Some(left), &[root])));
    };
    reset();
    let (lease, operation, store, destination, kernel) = child_task(&rig, child);
    let target = rig.note(vec![]);
    // Between the child's load and its parent's, the child moves to the right parent and the left one loses
    // both grants: each committed state grants the read and the send.
    let swap = || {
        let moved = rig.scope_record(child, Some(right), &[root]);
        let emptied = Scope {
            authority: Authority::empty(),
            ..rig.scope_record(left, Some(root), &[])
        };
        let peer = rig.ports.record_store().worker();
        store.after_get(Key::Scope(child), move || {
            let version = |key: &Key| Expect::Version(peer.get(key).unwrap().unwrap().version());
            let swap = Transaction::new()
                .put(Record::Scope(moved), version(&Key::Scope(child)))
                .put(Record::Scope(emptied), version(&Key::Scope(left)));
            assert_eq!(peer.commit(swap), Ok(()));
        });
    };
    swap();
    let stored = rig.row(&target).into_record();
    assert_eq!(kernel.read(lease.task, &target), Ok(stored));
    reset();
    swap();
    assert_eq!(
        kernel.dispatch(&lease, operation),
        Ok(OperationState::Confirmed)
    );
    let calls = destination.calls();
    assert_eq!(calls.len(), 1, "one send: {calls:?}");
}

#[test]
fn a_held_write_confirms_by_lookup_and_a_missing_one_stays_unknown() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let request = |kind: &str| {
        let effect = EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), kind.into());
        rig.kernel.request_effect(&lease, effect).unwrap()
    };
    let held = request("comment");
    dispatched_with_write(&rig, &lease, held);
    assert_eq!(rig.operation(held).receipt, None);
    let counting = Scripted::over(&rig, vec![]);
    let kernel = kernel_with(&rig, counting.clone());
    assert_eq!(kernel.dispatch(&lease, held), Ok(OperationState::Confirmed));
    assert_eq!(
        counting.calls(),
        vec![("lookup", held, vec![])],
        "a lookup and no send"
    );
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![held]);
    let writes = rig.ports.destination().writes(&tracker());
    assert_eq!(
        rig.operation(held).receipt.as_ref(),
        Some(writes[0].receipt())
    );
    // A dropped request leaves no write, and reconcile leaves the unknown outcome as it stands.
    let dropped = request("label");
    rig.ports.destination().drop_next_request();
    assert_eq!(
        rig.kernel.dispatch(&lease, dropped),
        Ok(OperationState::Unknown)
    );
    let unknown = rig.row(&Key::Operation(dropped));
    let sends = rig.ports.destination().sends(&tracker());
    assert_eq!(rig.kernel.reconcile(dropped), Ok(OperationState::Unknown));
    assert_eq!(rig.row(&Key::Operation(dropped)), unknown);
    assert_eq!(
        rig.ports.destination().sends(&tracker()),
        sends,
        "reconcile never sends"
    );
    // A send again refused after an unreached one rests in `Unknown` with no write.
    let retried = request("assign");
    let failing = Scripted::over(
        &rig,
        vec![PortErrorKind::Refused, PortErrorKind::Unavailable],
    );
    let kernel = kernel_with(&rig, failing.clone());
    assert_eq!(
        kernel.dispatch(&lease, retried),
        Err(KernelError::Unavailable)
    );
    assert_eq!(
        kernel.dispatch(&lease, retried),
        Ok(OperationState::Unknown)
    );
    assert_eq!(failing.faults_ran(), 2, "both queued failures answered");
    assert_eq!(
        kernel.dispatch(&lease, retried),
        Err(KernelError::OutcomeUnknown)
    );
    assert_eq!(rig.kernel.reconcile(retried), Ok(OperationState::Unknown));
    let held_ids: Vec<_> = rig
        .ports
        .destination()
        .writes(&tracker())
        .iter()
        .map(|write| write.operation_id())
        .collect();
    assert_eq!(
        held_ids,
        vec![held],
        "no write for the dropped or the refused operation"
    );
}

#[test]
fn a_late_receipt_settles_after_a_cancel_and_a_repeat_changes_nothing() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    rig.ports.destination().lose_next_response();
    assert_eq!(
        rig.kernel.dispatch(&lease, operation),
        Ok(OperationState::Unknown)
    );
    assert_eq!(rig.operation(operation).receipt, None);
    let receipt = rig.ports.destination().writes(&tracker())[0]
        .receipt()
        .clone();
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Cancelled);
    let no_answer = "send UnknownOutcome destination-no-valid-answer";
    let rule = "the lost answer's entry stands alone behind the cancel";
    let unknown = entry_set(&[no_answer]);
    assert_eq!(rig.outcome_entries(operation), unknown, "{rule}");
    rig.entries_in_form(lease.task);
    let recorded = rig.kernel.record_receipt(operation, receipt.clone());
    assert_eq!(recorded, Ok(OperationState::Confirmed));
    let confirmed = rig.row(&Key::Operation(operation));
    assert_eq!(rig.operation(operation).receipt, Some(receipt.clone()));
    let rule = "a receipt over an Unknown row of a cancelled task adds the receipt's entry alone";
    let want = entry_set(&[no_answer, "receipt completed"]);
    assert_eq!(rig.outcome_entries(operation), want, "{rule}");
    rig.entries_in_form(lease.task);
    let stored = rig.trace_entries();
    assert_eq!(
        rig.kernel.record_receipt(operation, receipt),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(rig.row(&Key::Operation(operation)), confirmed);
    let rule = "a repeated receipt keeps every stored trace entry";
    assert_eq!(rig.trace_entries(), stored, "{rule}");
}

/// An operation of a leased task settled at `state`, which is `Unknown`, `Confirmed` or `Failed`.
fn settled_comment(rig: &Rig, state: OperationState) -> (Lease, OperationId) {
    assert!(
        matches!(
            state,
            OperationState::Unknown | OperationState::Confirmed | OperationState::Failed
        ),
        "settled_comment builds no {state:?} operation"
    );
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    if state == OperationState::Failed {
        let refused = Scripted::over(rig, vec![PortErrorKind::Refused]);
        let refusing = kernel_with(rig, refused.clone());
        assert_eq!(refusing.dispatch(&lease, operation), Ok(state));
        assert_eq!(refused.faults_ran(), 1, "the refusal answered");
        return (lease, operation);
    }
    rig.ports.destination().lose_next_response();
    assert_eq!(
        rig.kernel.dispatch(&lease, operation),
        Ok(OperationState::Unknown)
    );
    if state == OperationState::Confirmed {
        assert_eq!(rig.kernel.reconcile(operation), Ok(state));
    }
    (lease, operation)
}

/// The stored rows of `task` and `operation`, read through a handle of its own.
fn rows_of(rig: &Rig, task: TaskId, operation: OperationId) -> (Versioned, Versioned) {
    (
        rig.row(&Key::Task(task)),
        rig.row(&Key::Operation(operation)),
    )
}

/// A read of the stored rows of a task and an operation through a handle of its own, for a peer's hook.
fn observer(
    rig: &Rig,
) -> impl FnOnce(TaskId, OperationId) -> (Versioned, Versioned) + Send + 'static {
    let store = rig.ports.record_store().worker();
    move |task, operation| {
        let row = |key: Key| store.get(&key).unwrap().expect("a stored record");
        (row(Key::Task(task)), row(Key::Operation(operation)))
    }
}

/// Queues `act` on `store` right after the first task read, or right ahead of the operation read, so that in
/// the second place a recheck of the task put ahead of the operation read misses it. `act` returns the rows
/// the peer left, which the returned cell holds once it ran.
fn between_the_reads(
    store: &Hooked,
    (task, operation): (TaskId, OperationId),
    ahead_of_operation: bool,
    act: impl FnOnce() -> (Versioned, Versioned) + Send + 'static,
) -> Arc<Mutex<Option<(Versioned, Versioned)>>> {
    let left = Arc::new(Mutex::new(None));
    let cell = left.clone();
    let hook = move || *locked(&cell) = Some(act());
    if ahead_of_operation {
        store.before_get(Key::Operation(operation), hook);
    } else {
        store.after_get(Key::Task(task), hook);
    }
    left
}

/// The settled states of an operation before and after a peer's act between the two reads of `dispatch`.
const RACES: [(OperationState, OperationState); 3] = [
    (OperationState::Unknown, OperationState::Unknown),
    (OperationState::Unknown, OperationState::Confirmed),
    (OperationState::Failed, OperationState::Failed),
];

#[test]
fn a_state_only_answer_reads_the_task_again_after_a_cancel_between_its_reads() {
    for ((before, after), ahead_of_operation) in RACES
        .into_iter()
        .flat_map(|race| [(race, false), (race, true)])
    {
        let case =
            format!("{before:?} then {after:?}, ahead of the operation read: {ahead_of_operation}");
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, before);
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let (peer, observer, task) = (rig.other_worker(), observer(&rig), lease.task);
        let left = between_the_reads(&store, (task, operation), ahead_of_operation, move || {
            assert_eq!(peer.cancel_task(task), Ok(()));
            if after == OperationState::Confirmed {
                assert_eq!(peer.reconcile(operation), Ok(after));
            }
            observer(task, operation)
        });
        store.before_commit(|| panic!("a refused dispatch commits nothing"));
        let sends = rig.ports.destination().sends(&tracker());
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Err(KernelError::TaskCancelled),
            "{case}"
        );
        let left = locked(&left)
            .clone()
            .expect("the peer acted between the reads");
        assert_eq!(
            rows_of(&rig, task, operation),
            left,
            "the refusal wrote nothing: {case}"
        );
        assert_eq!(rig.task(task).0.state, TaskState::Cancelled, "{case}");
        assert_eq!(rig.operation(operation).state, after, "{case}");
        assert_eq!(rig.ports.destination().sends(&tracker()), sends, "{case}");
    }
}

#[test]
fn a_state_only_answer_reads_the_task_again_after_a_takeover_between_its_reads() {
    for ((before, after), ahead_of_operation) in RACES
        .into_iter()
        .flat_map(|race| [(race, false), (race, true)])
    {
        let case =
            format!("{before:?} then {after:?}, ahead of the operation read: {ahead_of_operation}");
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, before);
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let (successor, observer, task) = (rig.other_worker(), observer(&rig), lease.task);
        let (clock, expiry) = (rig.ports.record_store().worker(), lease.expires_at);
        let left = between_the_reads(&store, (task, operation), ahead_of_operation, move || {
            clock.set(Timestamp::from_millis(expiry.as_millis() + 1));
            assert!(successor.claim(task).is_ok(), "the successor's claim");
            if after == OperationState::Confirmed {
                assert_eq!(successor.reconcile(operation), Ok(after));
            }
            observer(task, operation)
        });
        let sends = rig.ports.destination().sends(&tracker());
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Err(KernelError::LeaseLost),
            "{case}"
        );
        // The refusal's bare fence commits nothing, so the rows stand as the successor left them.
        let left = locked(&left)
            .clone()
            .expect("the successor acted between the reads");
        assert_eq!(
            rows_of(&rig, task, operation),
            left,
            "the refusal wrote nothing: {case}"
        );
        let (held, _) = rig.task(task);
        assert_eq!(held.state, TaskState::Running, "{case}");
        assert!(
            held.fencing_token.get() > lease.token.get(),
            "the token is raised: {case}"
        );
        assert_eq!(rig.operation(operation).state, after, "{case}");
        assert_eq!(rig.ports.destination().sends(&tracker()), sends, "{case}");
    }
}

#[test]
fn a_state_only_answer_with_its_task_unchanged_returns_the_state_and_writes_nothing() {
    let states = [
        OperationState::Unknown,
        OperationState::Confirmed,
        OperationState::Failed,
    ];
    for (state, touched) in states.into_iter().flat_map(|s| [(s, false), (s, true)]) {
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, state);
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        // With `touched`, a peer puts the stored task record again between the two reads, which raises its
        // version and keeps its state.
        if touched {
            let (held, _) = rig.task(lease.task);
            store.after_get(Key::Task(lease.task), peer_put(&rig, Record::Task(held)));
        }
        let rows = |rig: &Rig| {
            (
                rig.row(&Key::Task(lease.task)),
                rig.row(&Key::Operation(operation)),
            )
        };
        let before = rows(&rig);
        store.before_commit(|| panic!("a state-only answer commits nothing"));
        let sends = rig.ports.destination().sends(&tracker());
        let want = match state {
            OperationState::Unknown => Err(KernelError::OutcomeUnknown),
            state => Ok(state),
        };
        assert_eq!(
            kernel.dispatch(&lease, operation),
            want,
            "{state:?}, touched: {touched}"
        );
        let after = rows(&rig);
        assert_eq!(after.1, before.1, "the operation's row and version stand");
        assert_eq!(
            after.0.record(),
            before.0.record(),
            "the task's record stands"
        );
        let put = u64::from(touched);
        assert_eq!(
            after.0.version(),
            before.0.version() + put,
            "the peer's put landed once, touched: {touched}"
        );
        // Each plan reads the operation once, so a second read shows that the touched dispatch planned again.
        assert_eq!(
            store.reads(&Key::Operation(operation)),
            1 + usize::from(touched),
            "{state:?}, touched: {touched}"
        );
        assert_eq!(rig.ports.destination().sends(&tracker()), sends);
    }
}

#[test]
fn an_outcome_that_meets_a_stored_receipt_keeps_the_receipt_and_its_version() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    let store = Hooked::over(rig.worker_store());
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    rig.ports.destination().lose_next_response();
    // The mark commits first; the peer records the held write's receipt just before the outcome's commit.
    let (peer, destination) = (rig.other_worker(), rig.ports.ports().destination);
    let kept = Arc::new(Mutex::new(None));
    let row = kept.clone();
    let reader = rig.ports.record_store().worker();
    store.before_commit(move || {
        let stored = reader.get(&Key::Operation(operation)).unwrap().unwrap();
        let Record::Operation(sent) = stored.into_record() else {
            panic!("an operation")
        };
        let receipt = destination.lookup(&sent).unwrap().unwrap();
        assert_eq!(
            peer.record_receipt(operation, receipt),
            Ok(OperationState::Confirmed)
        );
        *locked(&row) = reader.get(&Key::Operation(operation)).unwrap();
    });
    store.before_commit(|| {});
    assert_eq!(
        kernel.dispatch(&lease, operation),
        Ok(OperationState::Confirmed)
    );
    let after = rig
        .ports
        .record_store()
        .get(&Key::Operation(operation))
        .unwrap();
    assert_eq!(after, *locked(&kept), "the peer's row and version stand");
    let held = rig.ports.destination().writes(&tracker())[0]
        .receipt()
        .clone();
    assert_eq!(rig.operation(operation).receipt, Some(held));
}

#[test]
fn each_scope_of_a_three_scope_chain_can_deny_a_send() {
    let rig = Rig::new();
    let (root, at) = (rig.scope, rig.at());
    let (middle, leaf) = (
        ScopeId::mint(at, rig.draw()).unwrap(),
        ScopeId::mint(at, rig.draw()).unwrap(),
    );
    rig.put(Record::Scope(rig.scope_record(middle, Some(root), &[root])));
    rig.put(Record::Scope(rig.scope_record(leaf, Some(middle), &[root])));
    let (lease, operation, _, _, _) = child_task(&rig, leaf);
    let denied = KernelError::Denied(DenialKind::Publish);
    for (scope, parent) in [(leaf, Some(middle)), (middle, Some(root)), (root, None)] {
        rig.put(Record::Scope(mute(&rig, scope, parent)));
        assert_eq!(
            rig.kernel.dispatch(&lease, operation),
            Err(denied.clone()),
            "{scope:?}"
        );
        assert_eq!(rig.operation(operation).state, OperationState::Intended);
        assert_eq!(rig.ports.destination().sends(&tracker()), vec![]);
        rig.put(Record::Scope(rig.scope_record(scope, parent, &[root])));
    }
    assert_eq!(
        rig.kernel.dispatch(&lease, operation),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![operation]);
}

#[test]
fn intake_asks_each_page_for_no_more_than_the_budget_left() {
    let rig = Rig::new();
    let (_, kernel) = paged(&rig, 2, 0);
    let source = &rig.source;
    let positions: Vec<_> = ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|key| rig.ports.intake().push(source, arrival(key)))
        .collect();
    let taken = kernel.intake(source, 3).unwrap();
    assert_eq!((taken.stored.len(), taken.position), (3, positions[2]));
    assert_eq!(rig.ports.intake().acked(source), positions[2]);
    let rest = kernel.intake(source, 8).unwrap();
    assert_eq!((rest.stored.len(), rest.position), (2, positions[4]));
}

#[test]
fn a_parked_task_still_sends_the_intent_of_its_park() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let waits = vec![wait_on(rig.correlation(), START + 50)];
    let park = Step::new(vec![], waits, vec![effect.clone()], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()));
    let refused = rig.kernel.request_effect(&lease, effect);
    assert_eq!(
        refused,
        Err(KernelError::IllegalTransition),
        "a parked task replaces no payload"
    );
    let stored = rig
        .ports
        .record_store()
        .scan(RecordKind::Operation)
        .unwrap();
    let [row] = &stored[..] else {
        panic!("one intent: {stored:?}")
    };
    let Record::Operation(intent) = row.record() else {
        panic!("an operation")
    };
    assert_eq!(
        rig.kernel.dispatch(&lease, intent.id),
        Ok(OperationState::Confirmed)
    );
}

#[test]
fn a_failure_at_the_tick_of_a_check_is_stored_unless_another_handle_wrote_between() {
    let rig = Rig::new();
    let source = rig.source.clone();
    assert!(rig.kernel.intake(&source, 8).is_ok());
    rig.ports.intake().fail_next_reads(&source, 1);
    assert_eq!(
        rig.kernel.intake(&source, 8),
        Err(KernelError::SourceUnreadable)
    );
    let health = rig.kernel.intake_health(&source).unwrap();
    let now = rig.ports.record_store().now().unwrap();
    let failed_at = health.last_failure.as_ref().map(|failure| failure.at());
    assert_eq!(
        (health.state, health.checked_at, failed_at),
        (HealthState::Unreadable, Some(now), Some(now))
    );
    // With the clock held, a peer's good check and then a peer's failure land between a failed read and its
    // commit; the peer's cursor row stands each time.
    for peer_fails in [false, true] {
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let (peer, checked) = (rig.other_worker(), source.clone());
        let (reader, key) = (
            rig.ports.record_store().worker(),
            Key::SourceCursor(source.clone()),
        );
        let kept = Arc::new(Mutex::new(None));
        let row = kept.clone();
        store.before_commit(move || {
            let _unasserted = peer.intake(&checked, 8);
            *locked(&row) = reader.get(&key).unwrap();
        });
        rig.ports
            .intake()
            .fail_next_reads(&source, if peer_fails { 2 } else { 1 });
        assert_eq!(
            kernel.intake(&source, 8),
            Err(KernelError::SourceUnreadable)
        );
        let cursor = rig
            .ports
            .record_store()
            .get(&Key::SourceCursor(source.clone()))
            .unwrap();
        assert_eq!(cursor, *locked(&kept), "peer fails: {peer_fails}");
        let state = if peer_fails {
            HealthState::Unreadable
        } else {
            HealthState::Quiet
        };
        assert_eq!(rig.kernel.intake_health(&source).unwrap().state, state);
    }
}

/// A blob store over the rig's shared one that advances the store clock by `skew` on each put.
struct SlowBlobs {
    inner: Arc<dyn BlobStore>,
    store: tod_core::ports::record_store::InMemoryRecordStore,
    skew: u64,
}

impl BlobStore for SlowBlobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.store.advance(self.skew);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

#[test]
fn a_check_is_dated_when_the_read_returns_and_its_events_after_their_payloads() {
    let rig = Rig::new();
    let (mut ports, _) = rig.worker_ports();
    ports.blob_store = Arc::new(SlowBlobs {
        inner: rig.ports.ports().blob_store,
        store: rig.ports.record_store().worker(),
        skew: STALE_AFTER_MS + 1,
    });
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    rig.ports.intake().push(&rig.source, arrival("a"));
    assert_eq!(kernel.intake(&rig.source, 1).unwrap().stored.len(), 1);
    let health = rig.kernel.intake_health(&rig.source).unwrap();
    let staged = Timestamp::from_millis(START + STALE_AFTER_MS + 1);
    assert_eq!(
        (health.state, health.checked_at, health.oldest_pending_at),
        (HealthState::Stale, Some(rig.at()), Some(staged))
    );
}

#[test]
fn a_step_keeps_the_last_wording_of_each_action_and_no_superseded_payload() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let effect = |kind: &str, body: &[u8]| {
        EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), body.to_vec())
    };
    let (first, last) = (b"a first wording".to_vec(), b"the last wording".to_vec());
    let effects = vec![
        effect("comment", &first),
        effect("label", b"a label"),
        effect("comment", &last),
    ];
    let step = Step::new(vec![], vec![], effects, StepEnd::Continue);
    assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
    let stored = rig
        .ports
        .record_store()
        .scan(RecordKind::Operation)
        .unwrap();
    assert_eq!(stored.len(), 2, "one intent for each action");
    let intent = OperationId::derive(
        CompartmentId::of(rig.scope),
        lease.task,
        Serves::Goal,
        &EffectKind::new("comment").unwrap(),
        &tracker(),
    );
    assert_eq!(
        rig.operation(intent).payload_hash,
        ContentHash::of(&last),
        "the step stores the last wording"
    );
    let blobs = rig.ports.ports().blob_store;
    let compartment = CompartmentId::of(rig.scope);
    assert_eq!(blobs.get(compartment, &ContentHash::of(&first)), Ok(None));
    let comment = rig
        .kernel
        .request_effect(&lease, effect("comment", &last))
        .unwrap();
    assert_eq!(rig.operation(comment).payload_hash, ContentHash::of(&last));
    assert_eq!(
        rig.kernel.dispatch(&lease, comment),
        Ok(OperationState::Confirmed)
    );
    let writes = rig.ports.destination().writes(&tracker());
    assert_eq!(writes[0].payload(), &last[..]);
}

/// `request_effect` and a step each reword an operation while it is `Intended`, and each leaves an operation
/// past its dispatch mark as stored, with no payload put for the wording it drops.
#[test]
fn a_later_wording_replaces_an_intended_operation_and_leaves_a_sent_one_as_stored() {
    for by_step in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let comment = |body: &[u8]| {
            EffectRequest::new(
                EffectKind::new("comment").unwrap(),
                tracker(),
                body.to_vec(),
            )
        };
        let reword = |body: &[u8]| {
            if by_step {
                let step = Step::new(vec![], vec![], vec![comment(body)], StepEnd::Continue);
                rig.kernel.commit_step(&lease, step)
            } else {
                rig.kernel.request_effect(&lease, comment(body)).map(|_| ())
            }
        };
        let (first, second, third) = (b"a first wording", b"a second wording", b"a third wording");
        let operation = rig.kernel.request_effect(&lease, comment(first)).unwrap();
        assert_eq!(reword(second), Ok(()), "by step: {by_step}");
        let intended = rig.operation(operation);
        assert_eq!(intended.state, OperationState::Intended);
        assert_eq!(
            intended.payload_hash,
            ContentHash::of(second),
            "by step: {by_step}"
        );
        assert_eq!(
            rig.kernel.dispatch(&lease, operation),
            Ok(OperationState::Confirmed)
        );
        let sent = rig.row(&Key::Operation(operation));
        assert_eq!(reword(third), Ok(()), "by step: {by_step}");
        assert_eq!(
            rig.row(&Key::Operation(operation)),
            sent,
            "by step: {by_step}"
        );
        let blobs = rig.ports.ports().blob_store;
        let dropped = blobs.get(CompartmentId::of(rig.scope), &ContentHash::of(third));
        assert_eq!(dropped, Ok(None), "by step: {by_step}");
        let writes = rig.ports.destination().writes(&tracker());
        assert_eq!(writes.len(), 1, "by step: {by_step}");
        assert_eq!(writes[0].payload(), &second[..]);
    }
}

/// A step's commit holds its fence, the task's put and one put for each new wait.
#[test]
fn a_step_whose_commit_exceeds_the_transaction_bound_answers_too_large_and_writes_nothing() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let park = |waits: usize| {
        let waits = (0..waits).map(|_| wait_on(rig.correlation(), START + 50));
        Step::new(vec![], waits.collect(), vec![], StepEnd::Park)
    };
    let before = snapshot(rig.observer());
    assert_eq!(
        rig.kernel.commit_step(&lease, park(TRANSACTION_BOUND)),
        Err(KernelError::TooLarge)
    );
    assert_eq!(
        snapshot(rig.observer()),
        before,
        "a refused step writes nothing"
    );
    assert_eq!(
        rig.kernel.commit_step(&lease, park(TRANSACTION_BOUND / 2)),
        Ok(())
    );
    let waits = rig.ports.record_store().scan(RecordKind::Wait).unwrap();
    assert_eq!(waits.len(), TRANSACTION_BOUND / 2);
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
}

#[test]
fn a_park_with_no_open_wait_stores_no_payload() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let payload = b"a payload of a refused park".to_vec();
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        payload.clone(),
    );
    let park = Step::new(vec![], vec![], vec![effect], StepEnd::Park);
    let before = rig.row(&Key::Task(lease.task));
    assert_eq!(
        rig.kernel.commit_step(&lease, park),
        Err(KernelError::IllegalTransition)
    );
    assert_eq!(rig.row(&Key::Task(lease.task)), before);
    let blobs = rig.ports.ports().blob_store;
    assert_eq!(
        blobs.get(CompartmentId::of(rig.scope), &ContentHash::of(&payload)),
        Ok(None)
    );
}

#[test]
fn health_reads_its_staleness_verdict_at_the_instant_of_its_summary_read() {
    let rig = Rig::new();
    let source = rig.source.clone();
    let event = rig.take_in(arrival("a"));
    rig.ports.record_store().advance(STALE_AFTER_MS);
    assert_eq!(
        rig.kernel.intake_health(&source).unwrap().state,
        HealthState::Busy,
        "at the bound"
    );
    // Between the first clock reading and the pending read, the clock passes the bound and the event is
    // handled.
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let clock = rig.ports.record_store().worker();
    let handled = Event {
        status: EventStatus::Handled,
        ..rig.event(event)
    };
    let put = peer_put(&rig, Record::Event(handled));
    store.before_read(move || {
        clock.advance(1);
        put();
    });
    let health = kernel.intake_health(&source).unwrap();
    assert_eq!(
        (health.state, health.pending, health.oldest_pending_at),
        (HealthState::Stale, 0, None)
    );
}

#[test]
fn reads_that_keep_changing_under_a_read_or_a_health_check_end_in_contended() {
    // Each pass reads the root scope twice, once in the walk and once in the check, and each read of it
    // lets a peer raise its version.
    for (bumps, admitted) in [(14, true), (16, false)] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let target = rig.note(vec![]);
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        for _ in 0..bumps {
            let root = rig.scope_record(rig.scope, None, &[rig.scope]);
            store.after_get(Key::Scope(rig.scope), peer_put(&rig, Record::Scope(root)));
        }
        let read = kernel.read(lease.task, &target);
        if admitted {
            assert_eq!(read, Ok(rig.row(&target).into_record()), "{bumps} changes");
        } else {
            assert_eq!(read, Err(KernelError::Contended), "{bumps} changes");
        }
    }
    let rig = Rig::new();
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let key = Key::SourceCursor(rig.source.clone());
    for _ in 0..16 {
        let Record::SourceCursor(cursor) = rig.row(&key).into_record() else {
            panic!("a cursor")
        };
        store.after_get(key.clone(), peer_put(&rig, Record::SourceCursor(cursor)));
    }
    let before = rig.ports.record_store().commits();
    let own = store.records().commits();
    let attempts = store.commit_attempts();
    assert_eq!(
        kernel.intake_health(&rig.source),
        Err(KernelError::Contended)
    );
    assert_eq!(
        store.commit_attempts(),
        attempts,
        "health itself commits nothing, applied or refused"
    );
    assert_eq!(
        rig.ports.record_store().commits(),
        before,
        "health itself commits nothing"
    );
    assert_eq!(
        store.records().commits(),
        own,
        "health commits nothing through the kernel's handle"
    );
    assert_eq!(store.ran().after_get, 16, "each placed peer write ran");
}

#[test]
fn a_park_whose_witness_wait_it_also_puts_plans_again() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let early = rig.take_in(arrival("early").with_correlation_id(correlation));
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    // After the step finds no wait under the id, a peer commits an open one for the same task.
    let deadline = Timestamp::from_millis(START + 50);
    let compartment = CompartmentId::of(rig.scope);
    let open = Wait::new(
        correlation,
        lease.task,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
        rig.scope,
        compartment,
        rig.at(),
    );
    store.after_get(Key::Wait(correlation), peer_put(&rig, Record::Wait(open)));
    let park = Step::new(
        vec![],
        vec![wait_on(correlation, START + 50)],
        vec![],
        StepEnd::Park,
    );
    let stored = Arc::new(Mutex::new(None));
    let row = stored.clone();
    let reader = rig.ports.record_store().worker();
    store.before_read(move || *locked(&row) = reader.get(&Key::Wait(correlation)).unwrap());
    assert_eq!(kernel.commit_step(&lease, park), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
    assert_eq!(
        Some(rig.row(&Key::Wait(correlation))),
        *locked(&stored),
        "the peer's wait stands"
    );
    assert_eq!(rig.event_status(early), EventStatus::Pending);
}

/// The park lists a completion and writes the wait with the same correlation ID. After the step reads the wait
/// key as absent, a peer commits an `Open` wait for the same task. The step's commit conflicts on
/// `Key::Wait(correlation)`, and the next plan refuses the park while the stored wait is `Open`.
#[test]
fn a_park_that_lists_the_completion_of_a_witness_wait_it_also_puts_plans_again() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let early = arrival("early")
        .with_task(lease.task)
        .with_correlation_id(correlation);
    let early = rig.take_in(early);
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let deadline = Timestamp::from_millis(START + 50);
    let compartment = CompartmentId::of(rig.scope);
    let open = Wait::new(
        correlation,
        lease.task,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
        rig.scope,
        compartment,
        rig.at(),
    );
    let (handoff, observer) = (Handoff::new(), rig.worker_store());
    let put = peer_put(&rig, Record::Wait(open));
    let handed = handoff.clone();
    store.after_get(Key::Wait(correlation), move || {
        put();
        handed.hand(&observer);
    });
    let park = Step::new(
        vec![early],
        vec![wait_on(correlation, START + 50)],
        vec![],
        StepEnd::Park,
    );
    let commit = || kernel.commit_step(&lease, park);
    assert_refused_after_hook(
        rig.observer(),
        store.records(),
        &rig.destination,
        &handoff,
        KernelError::IllegalTransition,
        commit,
    );
    assert_eq!(store.ran().after_get, 1, "the peer's commit ran");
    assert_eq!(
        store.commit_attempts(),
        vec![Err(CommitError::Conflict(Key::Wait(correlation)))],
        "the first plan's commit conflicts on the wait it puts"
    );
    assert_eq!(rig.task(lease.task).0.state, TaskState::Running);
    assert_eq!(rig.wait(correlation).state, WaitState::Open);
    assert_eq!(rig.event_status(early), EventStatus::Pending);
}

#[test]
fn a_park_that_lists_the_completion_of_a_witness_it_also_puts_conflicts_on_the_wait() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let early = rig.take_in(arrival("early").with_correlation_id(correlation));
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    // After the step finds no wait under the id, a peer commits an open one for the same task.
    let open = Wait::new(
        correlation,
        lease.task,
        Trigger::CompletionEvent,
        Timestamp::from_millis(START + 50),
        CancelRule::WithTask,
        rig.scope,
        CompartmentId::of(rig.scope),
        rig.at(),
    );
    store.after_get(Key::Wait(correlation), peer_put(&rig, Record::Wait(open)));
    let park = Step::new(
        vec![early],
        vec![wait_on(correlation, START + 50)],
        vec![],
        StepEnd::Park,
    );
    let task = rig.task(lease.task);
    let attempts = store.commit_attempts().len();
    assert_eq!(
        kernel.commit_step(&lease, park),
        Err(KernelError::WrongTask),
        "the second plan reads the peer's open wait and the listed completion unbound"
    );
    assert_eq!(store.ran().after_get, 1, "the peer's put ran");
    assert_eq!(
        store.commit_attempts()[attempts..],
        [Err(CommitError::Conflict(Key::Wait(correlation)))],
        "the first plan puts the wait it read as absent, and its one commit conflicts there"
    );
    assert_eq!(rig.task(lease.task), task, "the task's row stands equal");
    assert_eq!(rig.wait(correlation).state, WaitState::Open);
    assert_eq!(rig.event_status(early), EventStatus::Pending);
}

#[test]
fn a_finish_that_fills_the_transaction_bound_commits_after_one_read_of_its_scope() {
    for handled in [TRANSACTION_BOUND - 4, TRANSACTION_BOUND - 3] {
        let rig = Rig::new();
        let compartment = CompartmentId::of(rig.scope);
        let finding = SubjectId::mint(rig.at(), rig.draw()).unwrap();
        let kind = SubjectKind::new("finding").unwrap();
        let subject = Subject::new(finding, kind, rig.scope, compartment, rig.at());
        rig.put(Record::Subject(subject));
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        let serves = Serves::Finding(finding);
        let task = Task::new(id, serves, rig.scope, compartment, rig.at());
        rig.put(Record::Task(task));
        let lease = rig.kernel.claim(id).unwrap();
        let events: Vec<EventId> = (0..handled)
            .map(|n| rig.take_in(arrival(&format!("held-{n}")).with_task(id)))
            .collect();
        let store = Hooked::over(rig.worker_store());
        let kernel = kernel_on(&rig, store.clone());
        let sizes = Arc::new(Mutex::new(vec![]));
        let seen = sizes.clone();
        store.record_commits(move |transaction| locked(&seen).push(transaction.len()));
        let finish = Step::new(events, vec![], vec![], StepEnd::Finish);
        assert_eq!(kernel.commit_step(&lease, finish), Ok(()), "{handled}");
        assert_eq!(
            *locked(&sizes),
            [handled + 3],
            "one commit of the fence, the scope's check, each listed event and the task"
        );
        assert_eq!(
            store.reads(&Key::Scope(rig.scope)),
            1,
            "a finish within the bound reads its scope's row once: {handled}"
        );
        assert_eq!(rig.task(id).0.state, TaskState::Done);
    }
}

#[test]
fn an_ill_formed_scope_or_lease_grants_nothing() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let own = Key::Task(lease.task);
    assert!(matches!(
        rig.kernel.read(lease.task, &own),
        Ok(Record::Task(_))
    ));
    let mut misplaced = rig.scope_record(rig.scope, None, &[rig.scope]);
    misplaced.scope = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(misplaced));
    assert_eq!(rig.kernel.read(lease.task, &own), Err(DENIED));
    rig.put(Record::Scope(rig.scope_record(
        rig.scope,
        None,
        &[rig.scope],
    )));
    let (mut task, _) = rig.task(lease.task);
    task.lease_expires_at = None;
    rig.put(Record::Task(task));
    let step = Step::new(vec![], vec![], vec![], StepEnd::Continue);
    assert_eq!(
        rig.kernel.commit_step(&lease, step),
        Err(KernelError::NotLeased)
    );
}

#[test]
fn a_claim_over_half_a_lease_is_refused_and_writes_nothing() {
    let (rig, store) = Rig::over(Hooked::over);
    let lease = rig.leased_task("start");
    let rival_store = Hooked::over(rig.worker_store());
    let rival = kernel_on(&rig, rival_store.clone());
    let whole = rig.task(lease.task).0;
    let (mut holder_alone, mut expiry_alone) = (whole.clone(), whole.clone());
    holder_alone.lease_expires_at = None;
    expiry_alone.lease_holder = None;
    for half in [holder_alone, expiry_alone] {
        let form = (half.lease_holder, half.lease_expires_at);
        rig.put(Record::Task(half));
        let claims = [
            (&rig.kernel, store.records()),
            (&rival, rival_store.records()),
        ];
        for (kernel, caller) in claims {
            assert_refused(
                rig.observer(),
                caller,
                &rig.destination,
                KernelError::NotLeased,
                || kernel.claim(lease.task),
            );
        }
        assert_eq!(
            rig.task(lease.task).0.fencing_token,
            lease.token,
            "{form:?}"
        );
    }
    rig.put(Record::Task(whole));
    let again = rig.kernel.claim(lease.task).unwrap();
    assert_eq!(
        Some(again.token),
        lease.token.successor(),
        "the holder claims the row again once both lease fields stand"
    );
}

#[test]
fn a_read_by_an_actor_whose_lease_fields_are_half_set_is_denied_and_writes_nothing() {
    let (rig, store) = Rig::over(Hooked::over);
    let at = rig.at();
    let other = ScopeId::mint(at, rig.draw()).unwrap();
    rig.put(Record::Scope(rig.scope_record(other, None, &[other])));
    let reads_both = rig.scope_record(rig.scope, None, &[rig.scope, other]);
    rig.put(Record::Scope(reads_both));
    let target = Key::Scope(other);
    let actor = TaskId::mint(at, rig.draw()).unwrap();
    let task = Task::new(
        actor,
        Serves::Goal,
        rig.scope,
        CompartmentId::of(rig.scope),
        at,
    );
    let holder = WorkerId::mint(at, rig.draw()).unwrap();
    let expiry = Timestamp::from_millis(START + LEASE_TERM_MS);
    let mut holder_alone = task.clone();
    holder_alone.lease_holder = Some(holder);
    let mut expiry_alone = task.clone();
    expiry_alone.lease_expires_at = Some(expiry);
    for half in [holder_alone, expiry_alone] {
        let form = (half.lease_holder, half.lease_expires_at);
        rig.put(Record::Task(half));
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            DENIED,
            || rig.kernel.read(actor, &target),
        );
        assert_eq!(store.reads(&target), 0, "{form:?}: the target stays unread");
        let own = Key::Scope(rig.scope);
        assert_eq!(
            store.reads(&own),
            0,
            "{form:?}: the actor's scope stays unread"
        );
        for row in snapshot(rig.observer()) {
            let key = row.record().key();
            if key != Key::Task(actor) {
                assert_eq!(store.reads(&key), 0, "{form:?}: {key:?} stays unread");
            }
        }
        assert_ne!(
            store.reads(&Key::Task(actor)),
            0,
            "{form:?}: the denial rests on the actor's row"
        );
    }
    let mut leased = task;
    (leased.lease_holder, leased.lease_expires_at) = (Some(holder), Some(expiry));
    rig.put(Record::Task(leased));
    assert!(matches!(
        rig.kernel.read(actor, &target),
        Ok(Record::Scope(_))
    ));
    assert_ne!(store.reads(&target), 0, "the served read loads the target");
    assert!(
        rig.task(actor).0.read_private,
        "the served read commits its fact"
    );
}

#[test]
fn each_kernel_error_states_its_refusal_in_its_text() {
    let absent = Key::Task(TaskId::mint(Timestamp::from_millis(START), 7).unwrap());
    let texts = [
        (KernelError::NotBuilt, "the verb is not built".to_owned()),
        (DENIED, "read denied".to_owned()),
        (
            KernelError::Denied(DenialKind::Publish),
            "publish denied".to_owned(),
        ),
        (
            KernelError::Denied(DenialKind::Oversight),
            "the change needs the owner".to_owned(),
        ),
        (
            KernelError::Denied(DenialKind::Budget),
            "budget denied".to_owned(),
        ),
        (
            KernelError::Unproven(CheckStage::Evidence),
            "the finish fails the Evidence stage".to_owned(),
        ),
        (
            KernelError::Unproven(CheckStage::ProtectedCheck),
            "the finish fails the ProtectedCheck stage".to_owned(),
        ),
        (
            KernelError::Unproven(CheckStage::UnseenRun),
            "the finish fails the UnseenRun stage".to_owned(),
        ),
        (KernelError::LeaseLost, "the lease is lost".to_owned()),
        (
            KernelError::LeaseHeld,
            "another worker holds the lease".to_owned(),
        ),
        (
            KernelError::TaskCancelled,
            "the task is cancelled".to_owned(),
        ),
        (
            KernelError::OutcomeUnknown,
            "the outcome of the send is unknown".to_owned(),
        ),
        (
            KernelError::SourceUnreadable,
            "the source's read failed".to_owned(),
        ),
        (KernelError::Unavailable, "a port is unavailable".to_owned()),
        (
            KernelError::NotFound(absent.clone()),
            format!("no record at {absent:?}"),
        ),
        (
            KernelError::NotDue,
            "the wait's deadline is still ahead".to_owned(),
        ),
        (
            KernelError::IllegalTransition,
            "the record's state refuses the move".to_owned(),
        ),
        (
            KernelError::WrongTask,
            "the record is not bound to the call's task".to_owned(),
        ),
        (
            KernelError::NotCorrelated,
            "the event lacks the wait's correlation id".to_owned(),
        ),
        (
            KernelError::PayloadMissing,
            "the payload's bytes are missing".to_owned(),
        ),
        (
            KernelError::TooLarge,
            "the commit exceeds the transaction bound or a record's stored body exceeds its bound"
                .to_owned(),
        ),
        (
            KernelError::Contended,
            "the records kept changing under the call".to_owned(),
        ),
        (
            KernelError::OutOfRange,
            "a time, token, spend amount or record version is out of range".to_owned(),
        ),
        (
            KernelError::NotLeased,
            "no claim granted the lease".to_owned(),
        ),
        (
            KernelError::Trace(TraceError::UnknownTrace),
            "the trace refused: no trace entry has that id".to_owned(),
        ),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text, "{error:?}");
    }
}

/// Rows of every record kind that no verb of `no_verb_scans_a_record_kind` names, each of them a near miss:
/// for every `n` below `count`, a pending event of another source under the delivery key `arrival-{n}` bound
/// to `stranger` with the correlation id `shared`, an open wait and an intended operation of `stranger`, a
/// child scope, an owner link, a verified claim, a subject, a trace entry and a note. One pending event of
/// the rig's own source stands under the key `stored`, and the other source has its cursor.
fn bystanders(rig: &Rig, stranger: TaskId, shared: CorrelationId, count: usize) {
    let (at, scope) = (rig.at(), rig.scope);
    let compartment = CompartmentId::of(scope);
    let elsewhere = SourceId::new("elsewhere").unwrap();
    let cursor = SourceCursor::new(elsewhere.clone(), STALE_AFTER_MS, scope, compartment, at);
    rig.put(Record::SourceCursor(cursor));
    rig.put(Record::Spend(Spend::new(scope, compartment, at)));
    rig.connection();
    rig.put(Record::Task(Task::new(
        stranger,
        Serves::Goal,
        scope,
        compartment,
        at,
    )));
    let event = |source: &SourceId, key: &str| {
        let id = EventId::mint(at, rig.draw()).unwrap();
        let delivery = DeliveryId::new(source.clone(), DeliveryKey::new(key).unwrap());
        let (kind, hash) = (EventKind::new("build").unwrap(), ContentHash::of(b"x"));
        Event::new(id, delivery, kind, hash, scope, compartment, at)
    };
    rig.put(Record::Event(event(&rig.source, "stored")));
    let run = RunId::mint(at, rig.draw()).unwrap();
    for n in 0..count {
        let mut near = event(&elsewhere, &format!("arrival-{n}"));
        (near.correlation_id, near.task) = (Some(shared), Some(stranger));
        rig.put(Record::Event(near));
        let deadline = Timestamp::from_millis(START + 50);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(
            rig.correlation(),
            stranger,
            trigger,
            deadline,
            rule,
            scope,
            compartment,
            at,
        );
        rig.put(Record::Wait(wait));
        let kind = EffectKind::new(&format!("bystander-{n}")).unwrap();
        let id = OperationId::derive(compartment, stranger, Serves::Goal, &kind, &tracker());
        let hash = ContentHash::of(b"x");
        let operation = Operation::new(id, stranger, hash, tracker(), scope, compartment, at);
        rig.put(Record::Operation(operation));
        let child = ScopeId::mint(at, rig.draw()).unwrap();
        rig.put(Record::Scope(rig.scope_record(
            child,
            Some(scope),
            &[scope],
        )));
        let [from, to] = [(); 2].map(|()| SubjectId::mint(at, rig.draw()).unwrap());
        let subject_kind = SubjectKind::new("finding").unwrap();
        rig.put(Record::Subject(Subject::new(
            from,
            subject_kind,
            scope,
            compartment,
            at,
        )));
        let (link_kind, link) = (
            LinkKind::new("judges").unwrap(),
            LinkId::mint(at, rig.draw()),
        );
        let link = Link::new(
            link.unwrap(),
            from,
            to,
            link_kind,
            Origin::Owner,
            scope,
            compartment,
            at,
        );
        rig.put(Record::Link(link));
        let statement = Statement::new("the build is red").unwrap();
        let claim_id = ClaimId::mint(at, rig.draw()).unwrap();
        let mut claim = Claim::new(claim_id, to, statement, run, false, scope, compartment, at);
        claim.state = ClaimState::Verified;
        rig.put(Record::Claim(claim));
        let trace = TraceId::mint(at, rig.draw()).unwrap();
        let (kind, payload) = (TraceKind::new("request").unwrap(), PayloadRef::Stored(hash));
        let cost = Cost::from_billionths(1);
        let entry = TraceEntry::new(
            trace,
            stranger,
            run,
            kind,
            payload,
            cost,
            scope,
            compartment,
            at,
        );
        rig.put(Record::TraceEntry(entry));
        rig.note(vec![Key::Task(stranger)]);
    }
    for kind in RecordKind::ALL {
        assert!(
            !rig.observer().scan(kind).unwrap().is_empty(),
            "a bystander {kind:?}"
        );
    }
}

const NO_SCAN: &str = "no_verb_scans_a_record_kind";

/// Every serving verb answers over a store whose `scan` panics, beside bystander rows of every kind: intake
/// with a repeat inside one read and a key stored before it, health, an early completion at registration, a
/// park behind an `Open` wait of its task, a finish with one `Confirmed` operation and no `Open` wait, and a
/// cancel of another task. One registration runs over a hooked store whose commit record the case reads, with
/// the task's row and the wait as its puts, and two refused calls stand inside the refusal helper.
#[test]
fn no_verb_scans_a_record_kind() {
    let seed = tod_seed();
    let mut stream = Stream::new(seed, NO_SCAN);
    let (count, distinct, waits) = (
        1 + stream.index(3),
        2 + stream.index(6),
        1 + stream.index(3),
    );
    let repeat = stream.index(distinct);
    let (rig, store) = Rig::over(NoScan::over);
    let observer = rig.observer();
    let stranger = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let shared = rig.correlation();
    bystanders(&rig, stranger, shared, count);
    let run = format!("{NO_SCAN} at TOD_SEED={seed}");

    // Intake: the repeat of `arrival-{repeat}` and the key `stored` are duplicates, and the other source's
    // events under the same keys are not.
    let mut keys: Vec<String> = (0..distinct).map(|n| format!("arrival-{n}")).collect();
    keys.insert(
        repeat + 1 + stream.index(distinct - repeat),
        keys[repeat].clone(),
    );
    keys.insert(stream.index(keys.len() + 1), "stored".to_owned());
    for key in &keys {
        rig.ports.intake().push(&rig.source, arrival(key));
    }
    let outcome = rig.kernel.intake(&rig.source, 64).unwrap();
    assert_eq!(
        (outcome.stored.len(), outcome.duplicates),
        (distinct, 2),
        "{run}: one event for each new key"
    );
    let health = rig.kernel.intake_health(&rig.source).unwrap();
    assert_eq!(
        (health.state, health.pending, health.oldest_pending_at),
        (HealthState::Busy, distinct + 1, Some(rig.at())),
        "{run}: the rig's source holds its new events and the one stored before"
    );

    // Registration: the early completion of `shared` is the one event not bound to the stranger.
    let first = rig.leased_task("goal-a");
    let early = rig.take_in(arrival("early").with_correlation_id(shared));
    assert_eq!(
        rig.kernel
            .register_wait(&first, wait_on(shared, START + 50)),
        Ok(WaitState::Completed),
        "{run}"
    );
    assert_eq!(
        (rig.event_status(early), rig.event(early).task),
        (EventStatus::Handled, Some(first.task))
    );
    let others = rig.observer().records_with(
        &IndexEntry::PendingCorrelation(shared),
        None,
        PageLimit::MAX,
    );
    assert_eq!(
        others.map(|rows| rows.len()),
        Ok(count),
        "{run}: the near misses stay pending"
    );

    // A registration over the hooked store hands its one commit to the commit record.
    let hooked = Hooked::over(rig.worker_store());
    let committed = Arc::new(Mutex::new(Vec::new()));
    let record = committed.clone();
    hooked.record_commits(move |transaction| locked(&record).push(transaction.clone()));
    let scripted = rig.destination.sharing("hooked", vec![]);
    let peer = kernel_of(&rig, hooked.clone(), scripted.clone());
    let open = rig.correlation();
    let registered = peer.register_wait(&first, wait_on(open, START + 50));
    assert_eq!(registered, Ok(WaitState::Open), "{run}");
    let keys_of = |transaction: &Transaction| -> Vec<Key> {
        transaction.puts().iter().map(|put| put.key()).collect()
    };
    let recorded: Vec<Vec<Key>> = locked(&committed).iter().map(keys_of).collect();
    assert_eq!(
        recorded,
        vec![vec![Key::Task(first.task), Key::Wait(open)]],
        "{run}: the registration's commit puts its task's row and the wait"
    );
    assert_eq!((hooked.ran().recorded, hooked.records().commits()), (1, 1));

    // The park stands behind the open wait it reads as its witness.
    let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&first, park), Ok(()), "{run}");
    assert_eq!(rig.task(first.task).0.state, TaskState::Waiting);

    // The finish reads its task's operations, all `Confirmed`, and names its sent effect again.
    let second = rig.leased_task("goal-b");
    let kind = EffectKind::new("comment").unwrap();
    let effect = EffectRequest::new(kind.clone(), tracker(), b"body".to_vec());
    let compartment = CompartmentId::of(rig.scope);
    let sent = OperationId::derive(compartment, second.task, Serves::Goal, &kind, &tracker());
    let requested = rig.kernel.request_effect(&second, effect.clone());
    assert_eq!(requested, Ok(sent), "{run}");
    assert_eq!(
        rig.kernel.dispatch(&second, sent),
        Ok(OperationState::Confirmed)
    );
    let finish = Step::new(vec![], vec![], vec![effect], StepEnd::Finish);
    assert_eq!(rig.kernel.commit_step(&second, finish), Ok(()), "{run}");
    assert_eq!(rig.task(second.task).0.state, TaskState::Done);
    assert_eq!(
        rig.destination.calls(),
        vec![("deliver", sent, b"body".to_vec())],
        "{run}: one send"
    );
    assert_refused(
        observer,
        store.records(),
        &rig.destination,
        KernelError::IllegalTransition,
        || rig.kernel.cancel_task(second.task),
    );

    // The cancel of another task settles its own open waits and leaves the first task's wait open.
    let third = rig.leased_task("goal-c");
    let cancelled: Vec<CorrelationId> = (0..waits).map(|_| rig.correlation()).collect();
    for &correlation in &cancelled {
        let state = rig
            .kernel
            .register_wait(&third, wait_on(correlation, START + 50));
        assert_eq!(state, Ok(WaitState::Open), "{run}");
    }
    assert_eq!(rig.kernel.cancel_task(third.task), Ok(()), "{run}");
    for correlation in cancelled {
        assert_eq!(rig.wait(correlation).state, WaitState::Cancelled, "{run}");
    }
    assert_eq!(rig.wait(open).state, WaitState::Open, "{run}");

    // A peer's cancel lands inside the hooked registration's commit, so the registration loses its lease.
    let fourth = rig.leased_task("goal-d");
    let handoff = Handoff::new();
    let (hand, watch, canceller) = (handoff.clone(), rig.worker_store(), rig.other_worker());
    let task = fourth.task;
    hooked.before_commit(move || {
        assert_eq!(canceller.cancel_task(task), Ok(()));
        hand.hand(&watch);
    });
    assert_refused_after_hook(
        observer,
        hooked.records(),
        &scripted,
        &handoff,
        KernelError::LeaseLost,
        || peer.register_wait(&fourth, wait_on(rig.correlation(), START + 50)),
    );
    assert_eq!(rig.task(fourth.task).0.state, TaskState::Cancelled);
    assert_eq!(
        (hooked.ran().before_commit, hooked.ran().recorded),
        (1, 1),
        "{run}"
    );
}

#[test]
fn the_seed_reader_takes_decimal_u64_text_and_refuses_the_rest() {
    assert_eq!(parse_seed(None), Some(0), "unset");
    assert_eq!(parse_seed(Some("0")), Some(0));
    assert_eq!(parse_seed(Some("63")), Some(63));
    assert_eq!(parse_seed(Some("18446744073709551615")), Some(u64::MAX));
    for refused in ["", "+5", "-1", "18446744073709551616", " 5", "0x5"] {
        assert_eq!(parse_seed(Some(refused)), None, "{refused:?}");
    }
}

/// A case that reads its seed fails in a fresh process whose `TOD_SEED` does not parse, and passes under a
/// decimal value.
#[test]
fn a_case_fails_under_a_seed_that_does_not_parse() {
    let case = |seed: &str| {
        let binary = std::env::current_exe().expect("the path of this test binary");
        std::process::Command::new(binary)
            .args(["--exact", "no_verb_scans_a_record_kind"])
            .env("TOD_SEED", seed)
            .output()
            .expect("the test binary runs")
    };
    let refused = case("sixty-three");
    assert!(!refused.status.success(), "the case fails under a text");
    let said = String::from_utf8_lossy(&refused.stdout);
    let rule = "is not a decimal unsigned 64-bit value";
    assert!(said.contains(rule), "the failure names the seed: {said}");
    let replayed = case("63");
    let said = String::from_utf8_lossy(&replayed.stdout);
    assert!(replayed.status.success(), "the case passes at 63: {said}");
    assert!(said.contains("1 passed"), "the case ran: {said}");
}

#[test]
fn a_stream_follows_its_seed_and_its_label() {
    let draws = |seed, label| {
        let mut stream = Stream::new(seed, label);
        [stream.draw(), stream.draw(), stream.draw()]
    };
    assert_eq!(draws(7, "case"), draws(7, "case"), "one seed, one stream");
    assert_ne!(draws(7, "case"), draws(8, "case"), "another seed");
    assert_ne!(draws(7, "case"), draws(7, "other"), "another label");
    let mut stream = Stream::new(7, "case");
    for _ in 0..64 {
        assert!((3..=5).contains(&stream.between(3, 5)));
        assert!(stream.index(4) < 4);
    }
}

/// Each of the six indexed reads of the hooked store runs one queued hook before it reads, so the read returns
/// the record the hook's peer put, and counts the hook; a read with no queued hook counts none.
#[test]
fn each_indexed_read_runs_its_queued_hook_first_and_counts_it() {
    let rig = Rig::new();
    let store = Hooked::over(rig.worker_store());
    let compartment = CompartmentId::of(rig.scope);
    let task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let event = |n: usize| {
        let id = EventId::mint(rig.at(), rig.draw()).unwrap();
        let key = DeliveryKey::new(&format!("hooked-{n}")).unwrap();
        let delivery = DeliveryId::new(rig.source.clone(), key);
        let kind = EventKind::new("build").unwrap();
        let hash = ContentHash::of(b"payload");
        let mut event = Event::new(id, delivery, kind, hash, rig.scope, compartment, rig.at());
        event.correlation_id = Some(rig.correlation());
        event
    };
    let wait = |deadline: u64| {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let deadline = Timestamp::from_millis(deadline);
        let id = rig.correlation();
        Wait::new(
            id,
            task,
            trigger,
            deadline,
            rule,
            rig.scope,
            compartment,
            rig.at(),
        )
    };
    let keys =
        |rows: Vec<Versioned>| -> Vec<Key> { rows.iter().map(|row| row.record().key()).collect() };
    type Read = Box<dyn Fn(&Hooked) -> Vec<Key>>;
    let mut reads: Vec<(&str, Record, Read)> = Vec::new();
    let by_delivery = event(0);
    let delivery = by_delivery.delivery_id.clone();
    reads.push((
        "event_by_delivery",
        Record::Event(by_delivery),
        Box::new(move |store| {
            keys(
                store
                    .event_by_delivery(&delivery)
                    .unwrap()
                    .into_iter()
                    .collect(),
            )
        }),
    ));
    let correlated = event(1);
    let correlation = correlated.correlation_id.unwrap();
    reads.push((
        "pending_events_by_correlation",
        Record::Event(correlated),
        Box::new(move |store| {
            keys(
                store
                    .pending_events_by_correlation(correlation, None, PageLimit::MAX)
                    .unwrap(),
            )
        }),
    ));
    let open = wait(START + 10);
    reads.push((
        "open_waits_of_task",
        Record::Wait(open),
        Box::new(move |store| {
            keys(
                store
                    .open_waits_of_task(task, None, PageLimit::MAX)
                    .unwrap(),
            )
        }),
    ));
    let held = wait(START + 20);
    reads.push((
        "records_with",
        Record::Wait(held),
        Box::new(move |store| {
            let entry = IndexEntry::OpenWaitDeadline(Timestamp::from_millis(START + 20));
            keys(store.records_with(&entry, None, PageLimit::MAX).unwrap())
        }),
    ));
    let due = wait(START + 5);
    reads.push((
        "records_due",
        Record::Wait(due),
        Box::new(move |store| {
            let through = Timestamp::from_millis(START + 5);
            keys(
                store
                    .records_due(DueIndex::OpenWaitDeadline, through, None, PageLimit::MAX)
                    .unwrap(),
            )
        }),
    ));
    for (ran, (name, record, read)) in reads.into_iter().enumerate() {
        let key = record.key();
        assert_eq!(
            read(&store),
            vec![],
            "{name}: nothing before the hook's put"
        );
        assert_eq!(
            store.ran().before_read,
            ran,
            "{name}: a read with no hook counts none"
        );
        store.before_read(peer_put(&rig, record));
        assert_eq!(
            read(&store),
            vec![key],
            "{name}: the hook's put stands before the read"
        );
        assert_eq!(store.ran().before_read, ran + 1, "{name}: the hook counted");
    }
    let summarized = event(2);
    let pending = |store: &Hooked| store.pending_event_summary(&rig.source).unwrap().count();
    let before = pending(&store);
    store.before_read(peer_put(&rig, Record::Event(summarized)));
    assert_eq!(
        pending(&store),
        before + 1,
        "pending_event_summary: the hook's put is counted"
    );
    assert_eq!(
        store.ran().before_read,
        6,
        "pending_event_summary: the hook counted"
    );
}

/// Two handles that share a log: each handle's `calls` holds its own, and the log holds both under their labels.
#[test]
fn handles_that_share_a_log_keep_their_own_calls() {
    let (rig, _, operation, _) = refusal_control();
    let peer = rig.destination.sharing("peer", vec![]);
    assert!(rig.destination.deliver(&operation, b"first").is_ok());
    assert!(peer.deliver(&operation, b"second").is_ok());
    assert!(peer.lookup(&operation).is_ok());
    let id = operation.id;
    assert_eq!(
        rig.destination.calls(),
        vec![("deliver", id, b"first".to_vec())]
    );
    let own = vec![("deliver", id, b"second".to_vec()), ("lookup", id, vec![])];
    assert_eq!(peer.calls(), own);
    let handles: Vec<&str> = rig
        .destination
        .log()
        .iter()
        .map(|call| call.handle)
        .collect();
    assert_eq!(handles, ["rig", "peer", "peer"], "one log for both handles");
    assert_eq!(peer.log(), rig.destination.log());
}

/// A rig whose kernel runs over a handle the control keeps, an operation of a leased task, and a note that no
/// store holds yet.
fn refusal_control() -> (Rig, Arc<InMemoryRecordStore>, Operation, Record) {
    let (rig, caller) = Rig::over(Arc::new);
    let lease = rig.leased_task("start");
    let effect = EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        b"x".to_vec(),
    );
    let id = rig.kernel.request_effect(&lease, effect).unwrap();
    let operation = rig.operation(id);
    let note = NoteId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let body = ContentHash::of(b"a note");
    let note = Note::new(note, body, rig.scope, compartment, rig.at());
    (rig, caller, operation, Record::Note(note))
}

const REFUSED: KernelError = KernelError::IllegalTransition;

#[test]
#[should_panic(expected = "the call returns Err(IllegalTransition), got Err(NotBuilt)")]
fn the_refusal_helper_fails_another_variant() {
    let (rig, caller, _, _) = refusal_control();
    let call = || Err::<(), _>(KernelError::NotBuilt);
    assert_refused(rig.observer(), &caller, &rig.destination, REFUSED, call);
}

#[test]
#[should_panic(expected = "a refused call commits nothing")]
fn the_refusal_helper_fails_a_refusal_that_commits_through_the_caller() {
    let (rig, caller, _, note) = refusal_control();
    let call = || {
        assert_eq!(
            caller.commit(Transaction::new().put(note, Expect::Absent)),
            Ok(())
        );
        Err::<(), _>(REFUSED)
    };
    assert_refused(rig.observer(), &caller, &rig.destination, REFUSED, call);
}

#[test]
#[should_panic(expected = "a refused call writes nothing")]
fn the_refusal_helper_fails_a_refusal_that_writes_through_another_handle() {
    let (rig, caller, _, note) = refusal_control();
    let other = rig.worker_store();
    let call = || {
        assert_eq!(
            other.commit(Transaction::new().put(note, Expect::Absent)),
            Ok(())
        );
        Err::<(), _>(REFUSED)
    };
    assert_refused(rig.observer(), &caller, &rig.destination, REFUSED, call);
}

#[test]
#[should_panic(expected = "a refused call reaches no destination")]
fn the_refusal_helper_fails_a_refusal_that_delivers() {
    let (rig, caller, operation, _) = refusal_control();
    let call = || {
        assert!(rig.destination.deliver(&operation, b"x").is_ok());
        Err::<(), _>(REFUSED)
    };
    assert_refused(rig.observer(), &caller, &rig.destination, REFUSED, call);
}

#[test]
#[should_panic(expected = "the handoff holds no snapshot before the call")]
fn the_after_hook_helper_fails_a_handoff_filled_before_the_call() {
    let (rig, caller, _, _) = refusal_control();
    let handoff = Handoff::new();
    handoff.hand(rig.observer());
    let call = || Err::<(), _>(REFUSED);
    assert_refused_after_hook(
        rig.observer(),
        &caller,
        &rig.destination,
        &handoff,
        REFUSED,
        call,
    );
}

#[test]
#[should_panic(expected = "the placed hook handed its snapshot")]
fn the_after_hook_helper_fails_a_call_whose_hook_hands_nothing() {
    let (rig, caller, _, _) = refusal_control();
    let handoff = Handoff::new();
    let call = || Err::<(), _>(REFUSED);
    assert_refused_after_hook(
        rig.observer(),
        &caller,
        &rig.destination,
        &handoff,
        REFUSED,
        call,
    );
}

#[test]
#[should_panic(expected = "a refused call writes nothing after the hook's commits")]
fn the_after_hook_helper_fails_a_write_after_the_handoff() {
    let (rig, caller, _, note) = refusal_control();
    let (handoff, other) = (Handoff::new(), rig.worker_store());
    let call = || {
        handoff.hand(rig.observer());
        assert_eq!(
            other.commit(Transaction::new().put(note, Expect::Absent)),
            Ok(())
        );
        Err::<(), _>(REFUSED)
    };
    assert_refused_after_hook(
        rig.observer(),
        &caller,
        &rig.destination,
        &handoff,
        REFUSED,
        call,
    );
}

#[test]
#[should_panic(expected = "a kernel verb scans the Task records")]
fn the_scan_guard_panics_on_a_scan() {
    let rig = Rig::new();
    let _ = NoScan::over(rig.worker_store()).scan(RecordKind::Task);
}

#[test]
#[should_panic(expected = "a kernel verb scans the Task records")]
fn the_hooked_store_panics_on_a_scan() {
    let rig = Rig::new();
    let _ = Hooked::over(rig.worker_store()).scan(RecordKind::Task);
}

fn carrying(key: &str, bytes: &[u8]) -> Arrival {
    let kind = EventKind::new("build").unwrap();
    Arrival::new(DeliveryKey::new(key).unwrap(), kind, vec![], bytes.to_vec())
}

#[test]
fn a_duplicate_arrival_stores_no_event_and_puts_no_blob() {
    let rig = Rig::new();
    let blobs = rig.ports.ports().blob_store;
    let compartment = CompartmentId::of(rig.scope);
    let held = |bytes: &[u8]| {
        let blob = blobs.get(compartment, &ContentHash::of(bytes));
        blob.map(|blob| blob.is_some())
    };
    let handled = rig.take_in(arrival("handled"));
    let done = Event {
        status: EventStatus::Handled,
        ..rig.event(handled)
    };
    rig.put(Record::Event(done));
    rig.take_in(arrival("pending"));
    let events = || rig.observer().scan(RecordKind::Event).unwrap();
    let before = events();
    let read = [
        ("handled", &b"handled again"[..]),
        ("pending", b"pending again"),
        ("new", b"new"),
        ("new", b"new again"),
    ];
    for (key, bytes) in read {
        rig.ports.intake().push(&rig.source, carrying(key, bytes));
    }
    let outcome = rig.kernel.intake(&rig.source, 8).unwrap();
    assert_eq!(
        (outcome.stored.len(), outcome.duplicates),
        (1, 3),
        "a handled key, a pending key and a repeat inside the read are duplicates"
    );
    let after = events();
    assert_eq!(after.len(), before.len() + 1, "one new event");
    assert!(
        before.iter().all(|row| after.contains(row)),
        "the stored events keep their rows"
    );
    assert_eq!(held(b"new"), Ok(true), "the new arrival's payload");
    for bytes in [&b"handled again"[..], b"pending again", b"new again"] {
        assert_eq!(held(bytes), Ok(false), "a duplicate puts no payload");
    }
    rig.ports
        .intake()
        .push(&rig.source, carrying("handled", b"handled later"));
    let outcome = rig.kernel.intake(&rig.source, 8).unwrap();
    assert_eq!((outcome.stored.len(), outcome.duplicates), (0, 1));
    assert_eq!(events(), after, "a redelivered handled key stores no event");
    assert_eq!(held(b"handled later"), Ok(false));
}

/// A peer moves the first key's event to the second key between delivery lookups. The chunk's first commit ends in
/// a conflict, and the retry stores a new event for the first key.
#[test]
fn a_witness_moved_between_the_lookups_and_the_commit_refuses_the_chunk() {
    let (rig, store) = Rig::over(Hooked::over);
    let source = rig.source.clone();
    let found = rig.take_in(arrival("first"));
    let moved = DeliveryId::new(source.clone(), DeliveryKey::new("second").unwrap());
    let peer = rig.worker_store();
    let target = moved.clone();
    store.after_read(move || {
        let row = peer.get(&Key::Event(found)).unwrap().unwrap();
        let Record::Event(mut event) = row.record().clone() else {
            panic!("an event row");
        };
        event.delivery_id = target;
        let put = Transaction::new().put(Record::Event(event), Expect::Version(row.version()));
        assert_eq!(peer.commit(put), Ok(()));
    });
    let before = store.commit_attempts().len();
    for key in ["first", "second"] {
        rig.ports.intake().push(&source, arrival(key));
    }

    let outcome = rig.kernel.intake(&source, 2).unwrap();
    assert_eq!(store.ran().after_read, 1, "the peer's move ran");
    let attempts = store.commit_attempts()[before..].to_vec();
    assert!(
        matches!(attempts[..], [Err(CommitError::Conflict(_)), Ok(())]),
        "the chunk's first commit is refused: {attempts:?}"
    );
    assert_eq!((outcome.stored.len(), outcome.duplicates), (1, 1));
    let [stored] = outcome.stored[..] else {
        panic!("one stored event");
    };
    assert_ne!(stored, found, "a new event backs the first key");
    let first = DeliveryId::new(source.clone(), DeliveryKey::new("first").unwrap());
    assert_eq!(rig.event(stored).delivery_id, first);
    assert_eq!(rig.event(found).delivery_id, moved);
    let backing = |delivery: &DeliveryId| {
        let row = rig.observer().event_by_delivery(delivery).unwrap();
        row.map(|row| row.record().key())
    };
    assert_eq!(backing(&first), Some(Key::Event(stored)));
    assert_eq!(backing(&moved), Some(Key::Event(found)));
    assert_eq!(rig.ports.intake().acked(&source), outcome.position);
}

#[test]
fn a_failed_second_delivery_lookup_leaves_the_chunk_unstored() {
    let (rig, store) = Rig::over(Hooked::over);
    let source = &rig.source;
    let cursor = || {
        rig.observer()
            .get(&Key::SourceCursor(source.clone()))
            .unwrap()
    };
    let before = cursor();
    for key in ["first", "second"] {
        rig.ports.intake().push(source, arrival(key));
    }
    let faults = store.clone();
    store.after_read(move || faults.fail_next_read(PortErrorKind::Unavailable));

    assert_eq!(rig.kernel.intake(source, 2), Err(KernelError::Unavailable));
    assert_eq!((store.ran().after_read, store.ran().read_faults), (1, 1));
    assert_eq!(cursor(), before);
    assert_eq!(rig.ports.intake().acked(source), Position::START);
    assert!(rig.observer().scan(RecordKind::Event).unwrap().is_empty());
    let blobs = rig.ports.ports().blob_store;
    for bytes in [&b"first"[..], b"second"] {
        assert_eq!(
            blobs.get(CompartmentId::of(rig.scope), &ContentHash::of(bytes)),
            Ok(None)
        );
    }
}

#[test]
fn a_failed_indexed_read_ends_each_verb_with_unavailable() {
    type Call = fn(&Rig, &Lease) -> Result<(), KernelError>;
    let cases: [(&str, Call); 5] = [
        ("intake", |rig, _| {
            rig.kernel.intake(&rig.source, 8).map(drop)
        }),
        ("health", |rig, _| {
            rig.kernel.intake_health(&rig.source).map(drop)
        }),
        ("registration", |rig, lease| {
            let request = wait_on(rig.correlation(), START + 50);
            rig.kernel.register_wait(lease, request).map(drop)
        }),
        ("park", |rig, lease| {
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            rig.kernel.commit_step(lease, park)
        }),
        ("finish", |rig, lease| {
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            rig.kernel.commit_step(lease, finish)
        }),
    ];
    let fixture = || {
        let (rig, store) = Rig::over(Hooked::over);
        let lease = rig.leased_task("goal");
        let correlation = rig.correlation();
        let request = wait_on(correlation, START + 50);
        let open = rig.kernel.register_wait(&lease, request);
        assert_eq!(open, Ok(WaitState::Open));
        rig.ports.intake().push(&rig.source, arrival("goal"));
        (rig, store, lease, correlation)
    };
    for (name, call) in cases {
        let (rig, store, lease, correlation) = fixture();
        if name == "finish" {
            // The finish case settles the wait before fault injection so the read fault targets the finish call.
            let deadline = Timestamp::from_millis(START + 50);
            rig.ports.record_store().set(deadline);
            let settled = rig.kernel.settle_wait(correlation, Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        }
        store.fail_next_read(PortErrorKind::Unavailable);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::Unavailable,
            || call(&rig, &lease),
        );
        assert_eq!(store.ran().read_faults, 1, "{name}: the failure answered");
        assert_eq!(call(&rig, &lease), Ok(()), "{name}: the read answers");
    }
    // Settling the wait lets `StepEnd::Finish` pass the open-wait check and reach the fault on
    // `IndexEntry::OperationTask(lease.task)`.
    let (rig, store, lease, correlation) = fixture();
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 50));
    let settled = rig.kernel.settle_wait(correlation, Settlement::Timeout);
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    let operations = IndexEntry::OperationTask(lease.task);
    store.fail_read_of(operations.clone(), PortErrorKind::Unavailable);
    let finish = || {
        let step = Step::new(vec![], vec![], vec![], StepEnd::Finish);
        rig.kernel.commit_step(&lease, step)
    };
    let waits_read = store.wait_limits().len();
    assert_refused(
        rig.observer(),
        store.records(),
        &rig.destination,
        KernelError::Unavailable,
        finish,
    );
    let fault = vec![(operations, PortErrorKind::Unavailable)];
    assert_eq!(
        store.faults_at(),
        fault,
        "the operation page took the fault"
    );
    assert_eq!(
        store.wait_limits().len(),
        waits_read + 1,
        "the wait check read the task's open waits"
    );
    assert_eq!(store.ran().read_faults, 1, "one read failed");
    assert_eq!(rig.task(lease.task).0.state, TaskState::Running);
    assert_eq!(finish(), Ok(()), "the retry's operation page answers");
    assert_eq!(store.faults_at(), fault, "the retry took no fault");
    assert_eq!(rig.task(lease.task).0.state, TaskState::Done);
    let (rig, store, lease, _) = fixture();
    let open = || {
        rig.observer()
            .open_waits_of_task(lease.task, None, PageLimit::MAX)
    };
    let waits = open();
    assert_eq!(waits.as_ref().map(Vec::len), Ok(1));
    store.fail_next_read(PortErrorKind::Unavailable);
    assert_eq!(
        rig.kernel.cancel_task(lease.task),
        Err(KernelError::Unavailable)
    );
    assert_eq!(store.ran().read_faults, 1, "cancel: the failure answered");
    assert_eq!(rig.task(lease.task).0.state, TaskState::Cancelled);
    assert_eq!(open(), waits, "the failed read cancels no wait");
    assert_eq!(rig.kernel.cancel_task(lease.task), Ok(()));
    assert_eq!(open(), Ok(vec![]));
}

#[test]
fn a_failed_read_at_each_place_ends_the_queue_the_context_and_the_tree_cancel() {
    type Call = fn(&Rig, TaskId) -> Result<(), KernelError>;
    let cases: [(&str, usize, bool, Call); 3] = [
        ("next_work", 3, false, |rig, _| {
            rig.kernel.next_work(PageLimit::MAX).map(drop)
        }),
        ("wake_context", 3, false, |rig, task| {
            rig.kernel.wake_context(task).map(drop)
        }),
        ("cancel_task", 4, true, |rig, task| {
            rig.kernel.cancel_task(task)
        }),
    ];
    for (name, reads, commits, call) in cases {
        let mut nth = 1;
        loop {
            let (rig, store) = Rig::over(Hooked::over);
            let lease = rig.leased_task("goal");
            let (correlation, deadline) = (rig.correlation(), START + 50);
            let open = rig
                .kernel
                .register_wait(&lease, wait_on(correlation, deadline));
            assert_eq!(open, Ok(WaitState::Open));
            let child = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let compartment = CompartmentId::of(rig.scope);
            let mut below = Task::new(child, Serves::Goal, rig.scope, compartment, rig.at());
            below.parent_task = Some(lease.task);
            rig.put(Record::Task(below));
            rig.observer().set(Timestamp::from_millis(deadline));

            if nth == 1 {
                store.fail_next_read(PortErrorKind::Unavailable);
            } else {
                let faults = store.clone();
                store.after_read(move || faults.fail_next_read(PortErrorKind::Unavailable));
                (2..nth).for_each(|_| store.after_read(|| ()));
            }
            let poll = || {
                let before = snapshot(rig.observer());
                let count = store.records().commits();
                let result = call(&rig, lease.task);
                assert_eq!(
                    snapshot(rig.observer()),
                    before,
                    "{name}: poll changed records after read {nth}"
                );
                assert_eq!(
                    store.records().commits(),
                    count,
                    "{name}: poll committed after read {nth}"
                );
                result
            };
            if commits {
                let first = call(&rig, lease.task);
                if store.ran().read_faults == 0 {
                    assert_eq!(first, Ok(()), "{name}: every read answers");
                    break;
                }
                assert_eq!(first, Err(KernelError::Unavailable), "{name}: read {nth}");
            } else if nth > reads {
                assert_eq!(poll(), Ok(()), "{name}: every read answers");
                assert_eq!(store.ran().read_faults, 0, "{name}: {reads} indexed reads");
                break;
            } else {
                assert_refused(
                    rig.observer(),
                    store.records(),
                    &rig.destination,
                    KernelError::Unavailable,
                    || call(&rig, lease.task),
                );
                assert_eq!(store.ran().read_faults, 1, "{name}: read {nth} failed");
            }
            assert_eq!(
                if commits {
                    call(&rig, lease.task)
                } else {
                    poll()
                },
                Ok(()),
                "{name}: the repeat after read {nth}"
            );
            if commits {
                let states = [lease.task, child].map(|id| rig.task(id).0.state);
                assert_eq!(states, [TaskState::Cancelled; 2], "{name}: read {nth}");
                assert_eq!(rig.wait(correlation).state, WaitState::Cancelled);
            }
            nth += 1;
        }
        assert!(nth > reads, "{name}: {reads} reads or more can fail");
    }
}

/// Stores a pending event of the rig's source that carries `shared` and is bound to `bound`.
fn completion(rig: &Rig, key: &str, shared: CorrelationId, bound: Option<TaskId>) -> EventId {
    let id = EventId::mint(rig.at(), rig.draw()).unwrap();
    let delivery = DeliveryId::new(rig.source.clone(), DeliveryKey::new(key).unwrap());
    let (kind, hash) = (EventKind::new("build").unwrap(), ContentHash::of(b"x"));
    let compartment = CompartmentId::of(rig.scope);
    let stored = rig.ports.ports().blob_store.put(compartment, b"x").unwrap();
    assert_eq!(stored, hash);
    let mut event = Event::new(id, delivery, kind, hash, rig.scope, compartment, rig.at());
    (event.correlation_id, event.task) = (Some(shared), bound);
    rig.put(Record::Event(event));
    id
}

#[test]
fn registration_selects_the_first_event_of_an_inter_page_peer_commit() {
    for by_step in [false, true] {
        let (rig, store) = Rig::over(Hooked::over);
        let lease = rig.leased_task("goal");
        let other = rig.leased_task("other");
        let shared = rig.correlation();
        let early = EventId::mint(rig.at(), rig.draw()).unwrap();
        let first = completion(&rig, "theirs", shared, Some(other.task));
        for n in 1..PageLimit::MAX.get() {
            completion(&rig, &format!("theirs-{n}"), shared, Some(other.task));
        }
        let template = rig.event(first);
        let late = EventId::mint(rig.at(), rig.draw()).unwrap();
        let mut insert = Transaction::new();
        for (id, key) in [(early, "early"), (late, "late")] {
            let delivery_id = DeliveryId::new(rig.source.clone(), DeliveryKey::new(key).unwrap());
            let event = Event {
                id,
                task: None,
                delivery_id,
                ..template.clone()
            };
            insert = insert.put(Record::Event(event), Expect::Absent);
        }
        let peer = rig.worker_store();
        store.after_read(move || peer.commit(insert).unwrap());
        let request = wait_on(shared, START + 50);
        if by_step {
            let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
            rig.kernel.commit_step(&lease, step).unwrap();
        } else {
            assert_eq!(
                rig.kernel.register_wait(&lease, request),
                Ok(WaitState::Completed)
            );
        }
        assert_eq!(store.ran().after_read, 1);
        assert_eq!(rig.wait(shared).state, WaitState::Completed);
        assert_eq!(
            (rig.event_status(early), rig.event_status(late)),
            (EventStatus::Handled, EventStatus::Pending),
            "by step: {by_step}"
        );
    }
}

#[test]
fn a_registration_finds_its_completion_past_a_full_page_of_another_tasks_events() {
    for by_step in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("goal");
        let other = rig.leased_task("other");
        let shared = rig.correlation();
        let theirs: Vec<EventId> = (0..=PageLimit::MAX.get())
            .map(|n| completion(&rig, &format!("theirs-{n}"), shared, Some(other.task)))
            .collect();
        let unbound = completion(&rig, "unbound", shared, None);
        assert!(
            theirs.iter().all(|id| *id < unbound),
            "the unbound event sorts after more than a page of the other task's"
        );
        let request = wait_on(shared, START + 50);
        if by_step {
            let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
            assert_eq!(rig.kernel.commit_step(&lease, step), Ok(()));
        } else {
            let registered = rig.kernel.register_wait(&lease, request);
            assert_eq!(registered, Ok(WaitState::Completed));
        }
        assert_eq!(
            rig.wait(shared).state,
            WaitState::Completed,
            "by a step: {by_step}"
        );
        let found = rig.event(unbound);
        assert_eq!(
            (found.status, found.task),
            (EventStatus::Handled, Some(lease.task)),
            "by a step: {by_step}"
        );
        for id in theirs {
            assert_eq!(rig.event_status(id), EventStatus::Pending);
        }
    }
}

#[test]
fn health_reads_again_when_its_verdict_changes_after_the_summary_read() {
    let rig = Rig::new();
    let source = rig.source.clone();
    let event = rig.take_in(arrival("a"));
    rig.ports.record_store().advance(STALE_AFTER_MS);
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let clock = rig.ports.record_store().worker();
    let handled = Event {
        status: EventStatus::Handled,
        ..rig.event(event)
    };
    let put = peer_put(&rig, Record::Event(handled));
    // The summary read finds the pending event; before it returns, the event is handled and the clock
    // passes the bound.
    store.after_read(move || {
        put();
        clock.advance(1);
    });
    let health = kernel.intake_health(&source).unwrap();
    assert_eq!(store.ran().after_read, 1);
    assert_eq!(
        (health.state, health.pending, health.oldest_pending_at),
        (HealthState::Stale, 0, None),
        "the stale verdict stands beside the summary of its own instant"
    );
}

/// The event's `payload_hash` points to a missing blob.
fn lost_completion(rig: &Rig, key: &str, shared: CorrelationId, bound: Option<TaskId>) -> EventId {
    let id = completion(rig, key, shared, bound);
    let mut event = rig.event(id);
    event.payload_hash = ContentHash::of(b"bytes of a missing blob");
    rig.put(Record::Event(event));
    id
}

#[test]
fn a_wait_born_completed_beside_a_lost_payload_answers_payload_missing_and_commits_nothing() {
    for by_step in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("goal");
        let shared = rig.correlation();
        let event = lost_completion(&rig, "lost", shared, None);
        let row = rig.row(&Key::Event(event));
        let before = snapshot(rig.observer());
        let request = wait_on(shared, START + 50);
        if by_step {
            let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
            let answer = rig.kernel.commit_step(&lease, step);
            assert_eq!(answer, Err(KernelError::PayloadMissing));
        } else {
            let answer = rig.kernel.register_wait(&lease, request);
            assert_eq!(answer, Err(KernelError::PayloadMissing));
        }
        assert_eq!(snapshot(rig.observer()), before, "by step: {by_step}");
        let stored = rig.observer().get(&Key::Wait(shared)).unwrap();
        assert_eq!(
            stored.map(|wait| wait.version()),
            None,
            "by step: {by_step}"
        );
        assert_eq!(rig.row(&Key::Event(event)), row, "by step: {by_step}");
        assert_eq!(rig.event_status(event), EventStatus::Pending);
    }
}

#[test]
fn an_event_that_stands_handled_moves_with_no_read_of_its_payload() {
    let rig = Rig::new();
    let lease = rig.leased_task("goal");
    let mut ports: Ports = rig.ports.worker().ports();
    let blobs = Counted::under(&mut ports);
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let handled = |key: &str, shared: CorrelationId, bound: Option<TaskId>| {
        let id = lost_completion(&rig, key, shared, bound);
        let mut event = rig.event(id);
        event.status = EventStatus::Handled;
        rig.put(Record::Event(event));
        id
    };
    let gets = || blobs.gets.load(std::sync::atomic::Ordering::SeqCst);

    let listed = handled("listed", rig.correlation(), Some(lease.task));
    let own = wait_on(rig.correlation(), START + 50);
    let step = Step::new(vec![listed], vec![own], vec![], StepEnd::Continue);
    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(gets(), 0, "the listed event stands handled");

    let shared = rig.correlation();
    let request = wait_on(shared, START + 50);
    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
    let unbound = handled("unbound", shared, None);
    let settled = kernel.settle_wait(shared, Settlement::Completion(unbound));
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    assert_eq!(gets(), 0, "the completion stands handled");
    assert_eq!(rig.wait(shared).state, WaitState::Completed);
    let bound = rig.event(unbound);
    assert_eq!(
        (bound.status, bound.task),
        (EventStatus::Handled, Some(lease.task))
    );

    let late = lost_completion(&rig, "late", shared, None);
    let row = rig.row(&Key::Event(late));
    let offered = kernel.settle_wait(shared, Settlement::Completion(late));
    assert_eq!(offered, Err(KernelError::PayloadMissing));
    assert_eq!(
        gets(),
        1,
        "a pending completion of the settled wait is read"
    );
    assert_eq!(rig.row(&Key::Event(late)), row);

    let other = rig.leased_task("other").task;
    let foreign = lost_completion(&rig, "foreign", rig.correlation(), Some(other));
    let before = snapshot(rig.observer());
    let step = Step::new(vec![foreign], vec![], vec![], StepEnd::Continue);
    assert_eq!(
        kernel.commit_step(&lease, step),
        Err(KernelError::WrongTask)
    );
    assert_eq!(gets(), 1, "an event of another task is refused unread");
    assert_eq!(snapshot(rig.observer()), before);

    let open = rig.correlation();
    let request = wait_on(open, START + 50);
    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
    let beside = lost_completion(&rig, "beside", open, Some(lease.task));
    let before = snapshot(rig.observer());
    let step = Step::new(vec![beside], vec![], vec![], StepEnd::Continue);
    let answer = kernel.commit_step(&lease, step);
    assert_eq!(answer, Err(KernelError::IllegalTransition));
    assert_eq!(
        gets(),
        1,
        "a completion beside its open wait is refused unread"
    );
    assert_eq!(snapshot(rig.observer()), before);
}

#[test]
fn each_whole_move_of_a_pending_event_reads_its_payload_once() {
    let rig = Rig::new();
    let lease = rig.leased_task("goal");
    let mut ports: Ports = rig.ports.worker().ports();
    let blobs = Counted::under(&mut ports);
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let gets = || blobs.gets.load(std::sync::atomic::Ordering::SeqCst);
    let wait = |shared: CorrelationId| wait_on(shared, START + 50);

    let listed = rig.take_in(arrival("listed").with_task(lease.task));
    let own = wait(rig.correlation());
    let step = Step::new(vec![listed], vec![own], vec![], StepEnd::Continue);
    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(gets(), 1, "a step's handled list");

    let early = rig.correlation();
    let registered = completion(&rig, "registered", early, None);
    let answer = kernel.register_wait(&lease, wait(early));
    assert_eq!(answer, Ok(WaitState::Completed));
    assert_eq!(gets(), 2, "a registration born completed");

    let born = rig.correlation();
    let both = completion(&rig, "both", born, None);
    let step = Step::new(vec![both], vec![wait(born)], vec![], StepEnd::Continue);
    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
    assert_eq!(gets(), 3, "a step that lists its new wait's completion");

    let open = rig.correlation();
    let answer = kernel.register_wait(&lease, wait(open));
    assert_eq!(answer, Ok(WaitState::Open));
    let late = completion(&rig, "late", open, None);
    let settled = kernel.settle_wait(open, Settlement::Completion(late));
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    assert_eq!(gets(), 4, "a settlement");

    for (event, shared) in [(registered, early), (both, born), (late, open)] {
        assert_eq!(rig.event_status(event), EventStatus::Handled);
        assert_eq!(rig.wait(shared).state, WaitState::Completed);
    }
    assert_eq!(rig.event_status(listed), EventStatus::Handled);
}

#[test]
fn a_step_that_lists_a_lost_payload_answers_payload_missing_from_its_first_plan() {
    let rig = Rig::new();
    let lease = rig.leased_task("goal");
    let mut ports: Ports = rig.ports.worker().ports();
    let blobs = Counted::under(&mut ports);
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let gets = || blobs.gets.load(std::sync::atomic::Ordering::SeqCst);
    let missing = Err(KernelError::PayloadMissing);

    let alone = rig.take_in(arrival("alone").with_task(lease.task));
    let mut event = rig.event(alone);
    event.payload_hash = ContentHash::of(b"bytes of a missing blob");
    rig.put(Record::Event(event));
    let before = snapshot(rig.observer());
    let step = Step::new(vec![alone], vec![], vec![], StepEnd::Continue);
    assert_eq!(kernel.commit_step(&lease, step), missing);
    assert_eq!(gets(), 1, "a step that names no continuation reads first");
    assert_eq!(snapshot(rig.observer()), before);

    let (same, _) = rig.task(lease.task);
    blobs.on_get(peer_put(&rig, Record::Task(same)));
    let step = Step::new(vec![alone], vec![], vec![], StepEnd::Finish);
    assert_eq!(kernel.commit_step(&lease, step), missing);
    let ran = blobs.hooks_ran.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!((gets(), ran), (2, 1), "one plan behind a moved task row");
    assert_eq!(rig.event_status(alone), EventStatus::Pending);

    let shared = rig.correlation();
    let request = wait_on(shared, START + 50);
    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
    let whole = completion(&rig, "whole", shared, None);
    let settled = kernel.settle_wait(shared, Settlement::Completion(whole));
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    let second = lost_completion(&rig, "second", shared, Some(lease.task));
    let before = snapshot(rig.observer());
    let own = wait_on(rig.correlation(), START + 50);
    let step = Step::new(vec![second], vec![own], vec![], StepEnd::Continue);
    assert_eq!(kernel.commit_step(&lease, step), missing);
    assert_eq!(gets(), 4, "a completion beside its settled wait is read");
    assert_eq!(snapshot(rig.observer()), before);
}

#[test]
fn a_verb_over_a_page_that_repeats_returns_unavailable_and_commits_nothing() {
    let (rig, store) = Rig::over(Hooked::over);
    let lease = rig.leased_task("goal");
    let other = rig.leased_task("other");
    let compartment = CompartmentId::of(rig.scope);
    for n in 0..PageLimit::MAX.get() {
        let kind = EffectKind::new(&format!("effect-{n}")).unwrap();
        let id = OperationId::derive(compartment, lease.task, Serves::Goal, &kind, &tracker());
        let hash = ContentHash::of(b"x");
        let (scope, at) = (rig.scope, rig.at());
        let mut held = Operation::new(id, lease.task, hash, tracker(), scope, compartment, at);
        held.state = OperationState::Confirmed;
        held.receipt = Some(Receipt::new("receipt").unwrap());
        rig.put(Record::Operation(held));
    }
    let shared = rig.correlation();
    for n in 0..PageLimit::MAX.get() {
        completion(&rig, &format!("theirs-{n}"), shared, Some(other.task));
    }
    let finish = || Step::new(vec![], vec![], vec![], StepEnd::Finish);
    let request = || wait_on(shared, START + 50);
    store.repeat_pages();
    let calls: [&dyn Fn() -> Result<(), KernelError>; 3] = [
        &|| rig.kernel.commit_step(&lease, finish()),
        &|| rig.kernel.register_wait(&lease, request()).map(drop),
        &|| {
            let step = Step::new(vec![], vec![request()], vec![], StepEnd::Continue);
            rig.kernel.commit_step(&lease, step)
        },
    ];
    for (n, call) in calls.into_iter().enumerate() {
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::Unavailable,
            call,
        );
        assert_eq!(
            store.ran().repeated,
            n + 1,
            "one repeated page ends the walk"
        );
    }
    // The same calls answer over a store whose pages advance.
    let forward = rig.other_worker();
    assert_eq!(
        forward.register_wait(&lease, request()),
        Ok(WaitState::Open)
    );
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 50));
    assert_eq!(
        forward.settle_wait(shared, Settlement::Timeout),
        Ok(SettleOutcome::Settled)
    );
    assert_eq!(forward.commit_step(&lease, finish()), Ok(()));
    assert_eq!(rig.task(lease.task).0.state, TaskState::Done);
}

/// A correlation page whose first row is eligible and whose later row repeats or precedes it ends both
/// registrations with `Unavailable` before any commit: the matching helper checks every row of the page it
/// reads, also past its first match.
#[test]
fn a_registration_over_a_page_out_of_key_order_returns_unavailable_and_commits_nothing() {
    for how in [Misorder::Reverse, Misorder::RepeatHead] {
        let (rig, store) = Rig::over(Hooked::over);
        let lease = rig.leased_task("goal");
        let shared = rig.correlation();
        let first = completion(&rig, "first", shared, None);
        let second = completion(&rig, "second", shared, None);
        assert!(first < second, "the events sort in mint order");
        store.misorder_pages(how);
        let request = || wait_on(shared, START + 50);
        let calls: [&dyn Fn() -> Result<(), KernelError>; 2] = [
            &|| rig.kernel.register_wait(&lease, request()).map(drop),
            &|| {
                let step = Step::new(vec![], vec![request()], vec![], StepEnd::Continue);
                rig.kernel.commit_step(&lease, step)
            },
        ];
        for call in calls {
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                KernelError::Unavailable,
                call,
            );
        }
        // The same registration over a store whose pages keep key order handles the first event.
        let forward = rig.other_worker();
        assert_eq!(
            forward.register_wait(&lease, request()),
            Ok(WaitState::Completed),
            "{how:?}"
        );
        assert_eq!(rig.event(first).status, EventStatus::Handled, "{how:?}");
        assert_eq!(rig.event_status(second), EventStatus::Pending, "{how:?}");
    }
}

#[test]
#[should_panic(expected = "a walk over a repeating store ends")]
fn the_hooked_store_panics_on_a_walk_that_keeps_reading_a_repeated_page() {
    let rig = Rig::new();
    let store = Hooked::over(rig.worker_store());
    store.repeat_pages();
    let entry = IndexEntry::OperationTask(TaskId::mint(rig.at(), rig.draw()).unwrap());
    let cursor = Key::Task(TaskId::mint(rig.at(), rig.draw()).unwrap());
    for _ in 0..8 {
        let _ = store.records_with(&entry, Some(&cursor), PageLimit::MAX);
    }
}

#[test]
fn a_park_checks_the_first_open_wait_of_its_task_and_no_other() {
    let (rig, store) = Rig::over(Hooked::over);
    let lease = rig.leased_task("goal");
    let mut waits: Vec<CorrelationId> = (0..3).map(|_| rig.correlation()).collect();
    for &correlation in waits.iter().rev() {
        let request = wait_on(correlation, START + 50);
        let registered = rig.kernel.register_wait(&lease, request);
        assert_eq!(registered, Ok(WaitState::Open));
    }
    waits.sort_unstable();
    let committed = Arc::new(Mutex::new(Vec::new()));
    let record = committed.clone();
    store.record_commits(move |transaction| locked(&record).push(transaction.clone()));
    let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()));
    let committed = locked(&committed);
    let [park] = &committed[..] else {
        panic!("the park is one commit, got {}", committed.len());
    };
    let checked: Vec<&Key> = park
        .guards()
        .iter()
        .filter_map(|guard| match guard {
            Guard::Check(key, _) => Some(key),
            Guard::Fence(..) => None,
        })
        .collect();
    assert_eq!(checked, vec![&Key::Wait(waits[0])]);
    assert_eq!(
        store.wait_limits(),
        vec![1],
        "the witness read asks for one row"
    );
    assert_eq!(store.ran().recorded, 1);
}

#[test]
fn a_registration_dates_its_wait_before_its_pending_event_read() {
    let (rig, store) = Rig::over(Hooked::over);
    let lease = rig.leased_task("goal");
    let correlation = rig.correlation();
    let clock = rig.ports.record_store().worker();
    store.before_read(move || clock.advance(5));
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 50));
    assert_eq!(registered, Ok(WaitState::Open));
    assert_eq!(
        store.ran().before_read,
        1,
        "the clock moved inside the read"
    );
    assert_eq!(rig.wait(correlation).created_at, rig.at());
    assert_eq!(rig.observer().now(), Ok(Timestamp::from_millis(START + 5)));
}

const STREAM: &str = "the_stream_draws_inside_its_range_and_shuffles_a_permutation";

#[test]
fn the_stream_draws_inside_its_range_and_shuffles_a_permutation() {
    let seed = tod_seed();
    let mut stream = Stream::new(seed, STREAM);
    let run = format!("{STREAM} at TOD_SEED={seed}");
    let mut drawn = [false; 3];
    for _ in 0..256 {
        let value = stream.between(3, 5);
        assert!((3..=5).contains(&value), "{run}: {value} in 3..=5");
        drawn[(value - 3) as usize] = true;
    }
    assert_eq!(drawn, [true; 3], "{run}: every value of the range");
    assert_eq!(stream.between(9, 9), 9, "{run}");
    let mut twin = Stream::new(seed, STREAM);
    let full = Stream::new(seed, STREAM).between(0, u64::MAX);
    assert_eq!(full, twin.draw(), "{run}: the full range is the draw");
    let chances: Vec<bool> = (0..256).map(|_| stream.chance()).collect();
    assert!(chances.contains(&true) && chances.contains(&false), "{run}");
    let mut items: Vec<u32> = (0..16).collect();
    stream.shuffle(&mut items);
    assert_ne!(items, (0..16).collect::<Vec<_>>(), "{run}: a new order");
    items.sort_unstable();
    assert_eq!(items, (0..16).collect::<Vec<_>>(), "{run}: a permutation");
}

#[test]
#[should_panic(expected = "the range 5..=3 is inverted")]
fn the_stream_refuses_an_inverted_range() {
    let _ = Stream::new(tod_seed(), STREAM).between(5, 3);
}

#[test]
fn a_failure_queued_after_construction_answers_the_next_delivery_of_its_handle() {
    let rig = Rig::new();
    let lease = rig.leased_task("goal");
    let effect = EffectRequest::new(EffectKind::new("comment").unwrap(), tracker(), b"b".into());
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    let failing = rig.destination.sharing("failing", vec![]);
    failing.fail_next(PortErrorKind::Refused);
    let kernel = kernel_with(&rig, failing.clone());
    assert_eq!(
        kernel.dispatch(&lease, operation),
        Ok(OperationState::Failed)
    );
    assert_eq!(failing.faults_ran(), 1, "the queued refusal answered");
    assert_eq!(
        failing.calls(),
        vec![("deliver", operation, b"b".to_vec())],
        "the handle's own call"
    );
    assert_eq!(
        rig.destination.calls(),
        vec![],
        "the rig's handle made none"
    );
    assert_eq!(rig.destination.log().len(), 1, "one shared log");
}

/// `Shifted` makes a version-edge test panic if the kernel verb calls `scan`.
struct Shifted {
    inner: tod_core::ports::record_store::InMemoryRecordStore,
    key: Key,
}

impl Shifted {
    fn at(rig: &Rig, key: Key, version: u64) -> Arc<Self> {
        assert!(rig.ports.record_store().set_version(&key, version));
        let inner = rig.ports.record_store().worker();
        Arc::new(Self { inner, key })
    }

    /// The version this handle shows for its key.
    fn version(&self) -> u64 {
        self.get(&self.key).unwrap().unwrap().version()
    }
}

impl RecordStore for Shifted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a kernel verb scans the {kind:?} records")
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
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
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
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
}

/// A kernel over `rig`'s records that shows `operation` at `version`, with a destination that logs each call.
fn near_the_top(
    rig: &Rig,
    operation: OperationId,
    version: u64,
) -> (Arc<Shifted>, Arc<Scripted>, Kernel) {
    let store = Shifted::at(rig, Key::Operation(operation), version);
    let destination = Scripted::over(rig, vec![]);
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    ports.destination = destination.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (store, destination, kernel)
}

/// An `Intended` comment of a task leased by the rig's kernel.
fn intended_comment(rig: &Rig) -> (Lease, OperationId) {
    let lease = rig.leased_task("start");
    let operation = rig.kernel.request_effect(&lease, comment(b"x")).unwrap();
    (lease, operation)
}

/// The calls of `destination` by kind, `deliver` or `lookup`.
fn calls_of(destination: &Scripted) -> Vec<&'static str> {
    destination
        .calls()
        .into_iter()
        .map(|(call, _, _)| call)
        .collect()
}

#[test]
fn a_send_mark_takes_three_store_versions_so_an_unknown_outcome_still_settles() {
    // A first send `Intended` and a send again `Dispatched` after an unreached destination, each at three below
    // the largest version: the mark, a lost response's `Unknown` and the settlement take the three.
    for (again, by_lookup) in [(false, false), (false, true), (true, false), (true, true)] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        if again {
            let unreached =
                kernel_with(&rig, Scripted::over(&rig, vec![PortErrorKind::Unavailable]));
            assert_eq!(
                unreached.dispatch(&lease, operation),
                Err(KernelError::Unavailable)
            );
        }
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - 3);
        rig.ports.destination().lose_next_response();
        let case = format!("send again: {again}, by lookup: {by_lookup}");
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Ok(OperationState::Unknown),
            "{case}"
        );
        assert_eq!(store.version(), u64::MAX - 1, "{case}");
        let want = if again {
            vec!["lookup", "deliver"]
        } else {
            vec!["deliver"]
        };
        assert_eq!(calls_of(&destination), want, "{case}");
        let receipt = rig.ports.destination().writes(&tracker())[0]
            .receipt()
            .clone();
        let settled = if by_lookup {
            kernel.reconcile(operation)
        } else {
            kernel.record_receipt(operation, receipt.clone())
        };
        assert_eq!(settled, Ok(OperationState::Confirmed), "{case}");
        assert_eq!(store.version(), u64::MAX, "{case}");
        assert_eq!(
            rig.operation(operation).receipt,
            Some(receipt.clone()),
            "{case}"
        );
        // A repeated receipt at the largest version changes nothing.
        let confirmed = rig.row(&Key::Operation(operation));
        let repeated = kernel.record_receipt(operation, receipt);
        assert_eq!(repeated, Ok(OperationState::Confirmed), "{case}");
        assert_eq!(rig.row(&Key::Operation(operation)), confirmed, "{case}");
        assert_eq!(
            rig.ports.destination().sends(&tracker()),
            vec![operation],
            "{case}"
        );
        let no_answer = "send UnknownOutcome destination-no-valid-answer";
        let receipt = "receipt completed";
        let want = if again {
            entry_set(&[
                no_answer,
                "send UnknownOutcome mark-without-outcome",
                receipt,
            ])
        } else {
            entry_set(&[no_answer, receipt])
        };
        assert_eq!(rig.outcome_entries(operation), want, "{case}");
        rig.entries_in_form(lease.task);
    }
}

#[test]
fn a_task_the_worker_s_take_in_makes_holds_its_first_entry() {
    let rig = Rig::new();
    let limits = RunLimits::new(200, 600_000, PageLimit::new(1).unwrap());
    let runner = Arc::new(InMemoryRunner::default());
    let sources = vec![rig.source.clone()];
    let ports = rig.worker_ports().0;
    let mut worker = Worker::new(ports, runner, sources, limits).unwrap();
    rig.ports.intake().push(&rig.source, arrival("taken"));
    let took = worker.take_in();
    assert_eq!(
        (took.stored, took.bound),
        (1, 1),
        "the take-in stores and binds"
    );
    let events = rig.observer().scan(RecordKind::Event).unwrap();
    let [row] = &events[..] else {
        panic!("one stored event: {events:?}");
    };
    let Record::Event(event) = row.record() else {
        panic!("{row:?} under an event key");
    };
    let task = event
        .task
        .expect("the take-in bound the event to a new task");
    let first = rig.entry(task, "bind", &[]);
    let cause = Cause::By(Key::Event(event.id));
    assert_eq!(first.cause, cause, "the first entry cites the event");
}

#[test]
fn a_first_entry_and_a_failed_entry_hold_the_store_time_and_one_host_run() {
    let rig = Rig::new();
    let (store, clock) = (rig.observer(), rig.ports.clock());
    let bound_at = Timestamp::from_millis(START + 100);
    let failed_at = Timestamp::from_millis(START + 300);
    let event = rig.take_in(arrival("whole"));
    let other = rig.take_in(arrival("other"));
    let taken_at = rig.event(event).created_at;
    assert_ne!(
        taken_at, bound_at,
        "the event's time differs from the bind's"
    );
    store.set(bound_at);
    clock.set(Timestamp::from_millis(START + 7_000));
    let task = rig.kernel.bind(event).unwrap().expect("a new task");
    let other = rig.kernel.bind(other).unwrap().expect("a second task");
    let lease = rig.kernel.claim(task).unwrap();
    let effect = comment(b"the request's bytes");
    let operation = rig.kernel.request_effect(&lease, effect).unwrap();
    store.set(failed_at);
    let moved = Timestamp::from_millis(START + 9_000);
    clock.set(moved);
    assert_eq!(
        clock.now(),
        moved,
        "the worker's clock moved past the task's mint"
    );
    rig.destination.fail_next(PortErrorKind::Refused);
    let refused = rig.kernel.dispatch(&lease, operation);
    assert_eq!(refused, Ok(OperationState::Failed));
    assert_eq!(rig.destination.faults_ran(), 1, "the refusal ran");
    let none = ContentHash::of(b"");
    assert_ne!(rig.operation(operation).payload_hash, none);
    let first = rig.entry(task, "bind", &[]);
    let failed = rig.entry(task, "send", &[Key::Operation(operation)]);
    let whole = |entry: &TraceEntry, kind: &str, created_at, cause, inputs, outcome| TraceEntry {
        id: entry.id,
        task,
        run: entry.run,
        kind: TraceKind::new(kind).unwrap(),
        model_version: None,
        instruction_version: None,
        payload_ref: PayloadRef::Stored(none),
        cost: Cost::from_billionths(0),
        scope: rig.scope,
        compartment: CompartmentId::of(rig.scope),
        created_at,
        schema_version: RecordKind::TraceEntry.level(),
        trace: None,
        cause,
        inputs,
        started_at: None,
        ended_at: None,
        component: None,
        outcome: Some(outcome),
    };
    let cause = Cause::By(Key::Event(event));
    let want = whole(&first, "bind", bound_at, cause, vec![], Outcome::Completed);
    assert_eq!(first, want, "the task's first entry");
    let code = FaultCode::new("destination-refused").unwrap();
    let outcome = Outcome::failed(FaultClass::InvalidInput, code);
    let (cause, inputs) = (
        Cause::By(Key::TraceEntry(first.id)),
        vec![Key::Operation(operation)],
    );
    let want = whole(&failed, "send", failed_at, cause.clone(), inputs, outcome);
    assert_eq!(failed, want, "the failed entry");
    let settled_at = Timestamp::from_millis(START + 500);
    let label = EffectKind::new("label").unwrap();
    let effect = EffectRequest::new(label, tracker(), b"a second request".to_vec());
    let again = rig.kernel.request_effect(&lease, effect).unwrap();
    rig.destination.fail_next(PortErrorKind::Unavailable);
    let unreached = rig.kernel.dispatch(&lease, again);
    assert_eq!(unreached, Err(KernelError::Unavailable));
    assert_eq!(rig.destination.faults_ran(), 2, "the unreached send ran");
    store.set(settled_at);
    let sent = rig.kernel.dispatch(&lease, again);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    assert_ne!(rig.operation(again).created_at, settled_at);
    let inputs = vec![Key::Operation(again)];
    let receipt = rig.entry(task, "receipt", &inputs);
    let left_open = rig.entry(task, "send", &inputs);
    let completed = Outcome::Completed;
    let want = whole(
        &receipt,
        "receipt",
        settled_at,
        cause.clone(),
        inputs.clone(),
        completed,
    );
    assert_eq!(receipt, want, "the receipt's entry");
    let code = FaultCode::new("mark-without-outcome").unwrap();
    let outcome = Outcome::failed(FaultClass::UnknownOutcome, code);
    let want = whole(
        &left_open,
        "send",
        settled_at,
        cause.clone(),
        inputs,
        outcome,
    );
    assert_eq!(left_open, want, "the entry of the attempt left open");
    let lost_at = Timestamp::from_millis(START + 700);
    let close = EffectKind::new("close").unwrap();
    let effect = EffectRequest::new(close, tracker(), b"a third request".to_vec());
    let lost = rig.kernel.request_effect(&lease, effect).unwrap();
    store.set(lost_at);
    rig.ports.destination().lose_next_response();
    let unknown = rig.kernel.dispatch(&lease, lost);
    assert_eq!(unknown, Ok(OperationState::Unknown));
    let held = rig.ports.destination().writes(&tracker());
    let held: Vec<OperationId> = held.iter().map(|write| write.operation_id()).collect();
    let rule = "the destination holds the write whose answer was lost";
    assert_eq!(held, [again, lost], "{rule}");
    let inputs = vec![Key::Operation(lost)];
    let no_answer = rig.entry(task, "send", &inputs);
    let code = FaultCode::new("destination-no-valid-answer").unwrap();
    let outcome = Outcome::failed(FaultClass::UnknownOutcome, code);
    let want = whole(&no_answer, "send", lost_at, cause, inputs, outcome);
    assert_eq!(no_answer, want, "the entry of the lost answer");
    let entries = [&first, &failed, &receipt, &left_open, &no_answer];
    for (at, entry) in entries.iter().enumerate() {
        let time = &entry.id.to_bytes()[..6];
        assert_eq!(
            time,
            &task.to_bytes()[..6],
            "the time part of {:?}",
            entry.id
        );
        assert_eq!(entry.run, first.run, "the task's entries share one run");
        for later in &entries[at + 1..] {
            assert_ne!(entry.id, later.id, "each entry has an id of its own");
        }
    }
    let run = rig.entry(other, "bind", &[]).run;
    assert_ne!(
        run, first.run,
        "a second task's first entry holds its own run"
    );
}

#[test]
fn an_outcome_s_entries_hold_the_scope_and_the_compartment_of_the_operation_s_row() {
    let rig = Rig::new();
    let (lease, child) = rig.leased_apart();
    let (home, own) = (CompartmentId::of(rig.scope), CompartmentId::of(child));
    assert_ne!(home, own, "the task's compartment and its scope's own");
    let refused = rig.kernel.request_effect(&lease, comment(b"a request"));
    let refused = refused.unwrap();
    let label = EffectKind::new("label").unwrap();
    let effect = EffectRequest::new(label, tracker(), b"a second request".to_vec());
    let settled = rig.kernel.request_effect(&lease, effect).unwrap();
    for operation in [refused, settled] {
        let row = rig.operation(operation);
        assert_eq!((row.scope, row.compartment), (child, home), "{row:?}");
    }
    rig.destination.fail_next(PortErrorKind::Refused);
    let failed = rig.kernel.dispatch(&lease, refused);
    assert_eq!(failed, Ok(OperationState::Failed));
    rig.destination.fail_next(PortErrorKind::Unavailable);
    let unreached = rig.kernel.dispatch(&lease, settled);
    assert_eq!(unreached, Err(KernelError::Unavailable));
    assert_eq!(rig.destination.faults_ran(), 2, "both faults ran");
    let sent = rig.kernel.dispatch(&lease, settled);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    let entries = [
        ("send", refused, "destination-refused"),
        ("send", settled, "mark-without-outcome"),
        ("receipt", settled, "completed"),
    ];
    for (kind, operation, outcome) in entries {
        let entry = rig.entry(lease.task, kind, &[Key::Operation(operation)]);
        let held = match &entry.outcome {
            Some(Outcome::Failed { code, .. }) => code.as_str(),
            Some(Outcome::Completed) => "completed",
            None => "none",
        };
        assert_eq!(held, outcome, "the outcome of {entry:?}");
        let place = (entry.scope, entry.compartment);
        assert_eq!(place, (child, home), "the {outcome} entry");
    }
    let stored = rig.trace_entries().len();
    assert_eq!(stored, 3, "the store holds the three entries alone");
}

#[test]
fn a_first_entry_holds_the_scope_and_the_compartment_of_its_event() {
    let rig = Rig::new();
    let child = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let delegated = rig.scope_record(child, Some(rig.scope), &[rig.scope]);
    rig.put(Record::Scope(delegated));
    let (home, own) = (CompartmentId::of(rig.scope), CompartmentId::of(child));
    assert_ne!(home, own, "the event's compartment and its scope's own");
    let branch = SourceId::new("branch").unwrap();
    let cursor = SourceCursor::new(branch.clone(), STALE_AFTER_MS, child, home, rig.at());
    rig.put(Record::SourceCursor(cursor));
    rig.ports.intake().push(&branch, arrival("apart"));
    let outcome = rig.kernel.intake(&branch, 8).unwrap();
    let [event] = outcome.stored[..] else {
        panic!("intake stored {:?} for one arrival", outcome.stored);
    };
    let stored = rig.event(event);
    assert_eq!((stored.scope, stored.compartment), (child, home));
    let task = rig.kernel.bind(event).unwrap().expect("a new task");
    let (made, _) = rig.task(task);
    assert_eq!((made.scope, made.compartment), (child, home), "the task");
    let first = rig.entry(task, "bind", &[]);
    let place = (first.scope, first.compartment);
    assert_eq!(place, (child, home), "the task's first entry");
    assert_eq!(first.cause, Cause::By(Key::Event(event)));
}

/// With the same seed and arrival, `control` reproduces the task id and the first trace-entry key that
/// `rig.kernel.bind(event)` tries first. Planting only the trace entry isolates the conflict to that key.
#[test]
fn a_creating_bind_over_a_filled_first_entry_key_conflicts_once_and_commits_under_a_new_task_id() {
    let control = Rig::new();
    let event = control.take_in(arrival("filled"));
    let candidate = control.kernel.bind(event).unwrap().expect("a new task");
    let filled = control.entry(candidate, "bind", &[]);
    let key = Key::TraceEntry(filled.id);

    let (rig, store) = Rig::over(NoScan::over);
    let taken = rig.take_in(arrival("filled"));
    assert_eq!(taken, event, "both rigs mint one event id");
    rig.put(Record::TraceEntry(filled.clone()));
    let planted = rig.row(&key);
    let absent = rig.observer().get(&Key::Task(candidate));
    assert_eq!(absent, Ok(None), "the candidate task is not stored");
    let before = store.commit_attempts().len();
    let bound = rig.kernel.bind(event);
    let attempts = store.commit_attempts().split_off(before);
    let rule = "one conflict on the filled key, then one applied commit";
    let conflict = Err(CommitError::Conflict(key.clone()));
    assert_eq!(attempts, [conflict, Ok(())], "{rule}");
    let task = bound.unwrap().expect("a new task");
    assert_ne!(task, candidate, "the second pass mints another task id");
    let absent = rig.observer().get(&Key::Task(candidate));
    assert_eq!(absent, Ok(None), "the conflicting pass stores no task");
    assert_eq!(rig.row(&key), planted, "the filled key keeps its row");
    assert_eq!(rig.event(event).task, Some(task), "the event's binding");
    let first = rig.entry(task, "bind", &[]);
    assert_ne!(first.id, filled.id, "the new task's first entry key");
    let cause = Cause::By(Key::Event(event));
    assert_eq!(first.cause, cause, "the first entry cites the event");
    let stored = rig.trace_entries().len();
    assert_eq!(
        stored, 2,
        "the planted entry and the new task's first entry"
    );
}

#[test]
fn a_model_request_over_a_verb_s_entries_needs_the_blob_of_no_bytes() {
    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let sent = rig.kernel.dispatch(&lease, operation);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    let first = rig.entry(lease.task, "bind", &[]);
    let receipt = rig.entry(lease.task, "receipt", &[Key::Operation(operation)]);
    let home = CompartmentId::of(rig.scope);
    let none = ContentHash::of(b"");
    assert_eq!(
        rig.blobs.get(home, &none),
        Ok(None),
        "no payload of no bytes"
    );
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let context = TraceContext::new(lease.task, run, Cost::from_billionths(0), rig.scope, home);
    let parts = vec![EvidenceRef::Trace(first.id), EvidenceRef::Trace(receipt.id)];
    let manifest = Manifest::new(parts, vec![], 0, none).unwrap();
    let missing = Err(KernelError::Trace(TraceError::MissingPart(0)));
    let alone = vec![EvidenceRef::Trace(receipt.id)];
    let alone = Manifest::new(alone, vec![], 0, none).unwrap();
    let refused = rig.kernel.record_model_request(&context, &alone);
    assert_eq!(
        refused, missing,
        "a receipt's entry alone needs the blob of no bytes"
    );
    let absent = rig.kernel.record_model_request(&context, &manifest);
    assert_eq!(absent, missing, "the blob of no bytes is absent");
    assert_eq!(rig.blobs.put(home, b""), Ok(none));
    let request = rig
        .kernel
        .record_model_request(&context, &manifest)
        .unwrap();
    let prompt = rig.kernel.rebuild_prompt(request).unwrap();
    assert_eq!(prompt.bytes(), b"", "the prompt rebuilds with no bytes");
}

#[test]
fn a_send_mark_with_two_store_versions_left_is_refused_before_any_send() {
    for again in [false, true] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        if again {
            let unreached =
                kernel_with(&rig, Scripted::over(&rig, vec![PortErrorKind::Unavailable]));
            assert_eq!(
                unreached.dispatch(&lease, operation),
                Err(KernelError::Unavailable)
            );
        }
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - 2);
        let (task, held) = (
            rig.row(&Key::Task(lease.task)),
            rig.row(&Key::Operation(operation)),
        );
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Err(KernelError::OutOfRange),
            "again: {again}"
        );
        assert_eq!(rig.row(&Key::Task(lease.task)), task, "again: {again}");
        assert_eq!(
            rig.row(&Key::Operation(operation)),
            held,
            "no mark: {again}"
        );
        assert_eq!(store.version(), u64::MAX - 2);
        // A send again looks the write up first, and the lookup finds none.
        let want = if again { vec!["lookup"] } else { vec![] };
        assert_eq!(calls_of(&destination), want, "no send: {again}");
        assert_eq!(
            rig.ports.destination().sends(&tracker()),
            vec![],
            "again: {again}"
        );
    }
}

/// For `owner` alone the payload's load stands ahead of the version bound.
#[test]
fn an_owner_send_mark_with_two_store_versions_left_answers_for_its_payload_first() {
    let owner = tod_core::records::DestinationId::new(tod_core::message::OWNER).unwrap();
    let rows = [
        (
            "owner, its payload stored",
            &owner,
            true,
            KernelError::OutOfRange,
            1,
        ),
        (
            "owner, its payload absent",
            &owner,
            false,
            KernelError::PayloadMissing,
            1,
        ),
        (
            "tracker, its payload absent",
            &tracker(),
            false,
            KernelError::OutOfRange,
            0,
        ),
    ];
    for (row, to, present, want, loads) in rows {
        let rig = Rig::new();
        let Record::Scope(mut scope) = rig.row(&Key::Scope(rig.scope)).into_record() else {
            panic!("a record other than a scope under the root's key");
        };
        scope.authority = scope.authority.clone().with_publish(owner.clone());
        rig.put(Record::Scope(scope));
        let lease = rig.leased_task("start");
        let kind = EffectKind::new("notice").unwrap();
        let effect = EffectRequest::new(kind, to.clone(), b"x".to_vec());
        let operation = rig.kernel.request_effect(&lease, effect).unwrap();
        if !present {
            let mut lost = rig.operation(operation);
            lost.payload_hash = ContentHash::of(b"a hash that names no blob");
            rig.put(Record::Operation(lost));
        }
        let store = Shifted::at(&rig, Key::Operation(operation), u64::MAX - 2);
        let destination = Scripted::over(&rig, vec![]);
        let mut ports: Ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = destination.clone();
        let blobs = Counted::under(&mut ports);
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let held = rig.row(&Key::Operation(operation));
        let (before, commits) = (snapshot(rig.observer()), store.inner.commits());
        assert_eq!(kernel.dispatch(&lease, operation), Err(want), "{row}");
        let rule = "the mark at the version bound loads a payload for owner alone and puts no blob";
        let gets = blobs.gets.load(std::sync::atomic::Ordering::SeqCst);
        let calls = (gets, blobs.puts_since(0));
        assert_eq!(
            calls,
            (loads, vec![]),
            "{rule}: the blob gets and puts, {row}"
        );
        assert_eq!(rig.row(&Key::Operation(operation)), held, "no mark: {row}");
        let rule = "the answer at the version bound writes nothing";
        assert_eq!(snapshot(rig.observer()), before, "{rule}: the store, {row}");
        let caller = store.inner.commits();
        assert_eq!(caller, commits, "{rule}: the caller's commits, {row}");
        assert_eq!(store.version(), u64::MAX - 2, "{row}");
        assert_eq!(calls_of(&destination), Vec::<&str>::new(), "no send: {row}");
        assert_eq!(rig.ports.destination().sends(to), vec![], "no send: {row}");
    }
}

/// A request that rewords `intended_comment`'s effect to `bytes`.
fn reworded(bytes: &[u8]) -> EffectRequest {
    EffectRequest::new(
        EffectKind::new("comment").unwrap(),
        tracker(),
        bytes.to_vec(),
    )
}

/// Replaces the payload of `intended_comment`'s operation with `bytes`, through `request_effect` or through a
/// continuing `commit_step`, on `kernel`.
fn replace(kernel: &Kernel, lease: &Lease, by_step: bool, bytes: &[u8]) -> Result<(), KernelError> {
    if by_step {
        let step = Step::new(vec![], vec![], vec![reworded(bytes)], StepEnd::Continue);
        kernel.commit_step(lease, step)
    } else {
        kernel.request_effect(lease, reworded(bytes)).map(|_| ())
    }
}

#[test]
fn a_payload_replacement_that_leaves_a_send_too_few_versions_is_refused() {
    // At three below the largest version the replacement's put would leave two, and a send needs three.
    for by_step in [false, true] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - 3);
        let (task, held) = (
            rig.row(&Key::Task(lease.task)),
            rig.row(&Key::Operation(operation)),
        );
        let replaced = replace(&kernel, &lease, by_step, b"y");
        assert_eq!(replaced, Err(KernelError::OutOfRange), "by step: {by_step}");
        assert_eq!(rig.row(&Key::Task(lease.task)), task, "by step: {by_step}");
        assert_eq!(
            rig.row(&Key::Operation(operation)),
            held,
            "by step: {by_step}"
        );
        assert_eq!(store.version(), u64::MAX - 3, "by step: {by_step}");
        let blobs = rig.ports.ports().blob_store;
        let hash = ContentHash::of(b"y");
        assert_eq!(
            blobs.get(CompartmentId::of(rig.scope), &hash),
            Ok(None),
            "no blob put: {by_step}"
        );
        // A later dispatch sends the bytes the operation held before the refusal.
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Ok(OperationState::Confirmed),
            "by step: {by_step}"
        );
        assert_eq!(
            calls_of(&destination),
            vec!["deliver"],
            "by step: {by_step}"
        );
        let writes = rig.ports.destination().writes(&tracker());
        assert_eq!(writes.len(), 1, "by step: {by_step}");
        assert_eq!(writes[0].payload(), b"x", "by step: {by_step}");
    }
}

/// Each row isolates one condition of `plan_effect`'s owner guard on a stored `Intended` operation. `SlowBlobs`
/// advances the store clock by one millisecond per put, so an unchanged clock rules out a blob put at the
/// version bound.
#[test]
fn a_replacement_at_its_version_bound_answers_out_of_range_ahead_of_the_owner_guard() {
    let owner = tod_core::records::DestinationId::new(tod_core::message::OWNER).unwrap();
    let timed_puts = |rig: &Rig, operation: OperationId, version: u64| {
        let store = Shifted::at(rig, Key::Operation(operation), version);
        let destination = Scripted::over(rig, vec![]);
        let mut ports: Ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = destination.clone();
        ports.blob_store = Arc::new(SlowBlobs {
            inner: ports.blob_store.clone(),
            store: rig.worker_store(),
            skew: 1,
        });
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        (store, destination, kernel)
    };
    let plan = |kernel: &Kernel, lease: &Lease, by_step: bool, request: EffectRequest| {
        if by_step {
            let step = Step::new(vec![], vec![], vec![request], StepEnd::Continue);
            kernel.commit_step(lease, step)
        } else {
            kernel.request_effect(lease, request).map(|_| ())
        }
    };
    let rows = [
        (
            "a request to owner over a row to tracker",
            owner.clone(),
            tracker(),
            false,
        ),
        (
            "a request to tracker over a row to owner",
            tracker(),
            owner.clone(),
            false,
        ),
        (
            "a request to owner over an owner row of another compartment",
            owner.clone(),
            owner.clone(),
            true,
        ),
    ];
    for (row, requested, stored, moved) in rows {
        for by_step in [false, true] {
            let rig = Rig::new();
            let lease = rig.leased_task("start");
            let kind = EffectKind::new("notice").unwrap();
            let request =
                |bytes: &[u8]| EffectRequest::new(kind.clone(), requested.clone(), bytes.to_vec());
            let operation = rig.kernel.request_effect(&lease, request(b"x")).unwrap();
            let mut planted = rig.operation(operation);
            planted.destination = stored.clone();
            if moved {
                let elsewhere = ScopeId::mint(rig.at(), rig.draw()).unwrap();
                planted.compartment = CompartmentId::of(elsewhere);
            }
            rig.put(Record::Operation(planted));
            let case = format!("{row}, by step: {by_step}");
            let (by, refusal, bound_rule, at_bound) = if moved {
                (
                    "the compartment check",
                    KernelError::WrongTask,
                    "the compartment check answers ahead of the version bound",
                    KernelError::WrongTask,
                )
            } else {
                (
                    "the owner guard",
                    KernelError::Unavailable,
                    "the version bound answers ahead of the owner guard",
                    KernelError::OutOfRange,
                )
            };
            let rule = format!("with room for a replacement {by} refuses the row");
            let guarded = plan(&rig.kernel, &lease, by_step, request(b"y"));
            assert_eq!(guarded, Err(refusal.clone()), "{rule}: {case}");
            let Record::Scope(bare) = rig.row(&Key::Scope(rig.scope)).into_record() else {
                panic!("a record other than a scope under the root's key");
            };
            let mut granted = bare.clone();
            granted.authority = granted.authority.with_publish(owner.clone());
            rig.put(Record::Scope(granted));
            let rule = format!("under a chain that grants owner {by} refuses the row");
            let guarded = plan(&rig.kernel, &lease, by_step, request(b"y"));
            assert_eq!(guarded, Err(refusal), "{rule}: {case}");
            rig.put(Record::Scope(bare));
            let (store, destination, kernel) = timed_puts(&rig, operation, u64::MAX - 3);
            assert_eq!(store.version(), u64::MAX - 3, "{case}");
            let before = snapshot(rig.observer());
            let (commits, at) = (store.inner.commits(), rig.observer().now());
            let bound = plan(&kernel, &lease, by_step, request(b"y"));
            assert_eq!(bound, Err(at_bound), "{bound_rule}: {case}");
            let rule = "the answer at the version bound writes nothing";
            assert_eq!(
                snapshot(rig.observer()),
                before,
                "{rule}: the store, {case}"
            );
            let caller = store.inner.commits();
            assert_eq!(caller, commits, "{rule}: the caller's commits, {case}");
            let now = rig.observer().now();
            assert_eq!(now, at, "{rule}: the store clock, so no blob put, {case}");
            assert_eq!(store.version(), u64::MAX - 3, "{case}");
            assert_eq!(calls_of(&destination), Vec::<&str>::new(), "{case}");
        }
    }
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let kind = EffectKind::new("notice").unwrap();
    let request = |bytes: &[u8]| EffectRequest::new(kind.clone(), owner.clone(), bytes.to_vec());
    let operation = rig.kernel.request_effect(&lease, request(b"x")).unwrap();
    let (store, _, kernel) = timed_puts(&rig, operation, u64::MAX - 4);
    let at = rig.observer().now().unwrap().as_millis();
    let rule = "a replacement one version below the bound puts its payload once, and the put moves the clock";
    assert_eq!(
        plan(&kernel, &lease, false, request(b"y")),
        Ok(()),
        "{rule}"
    );
    let now = rig.observer().now().unwrap().as_millis();
    assert_eq!((now, store.version()), (at + 1, u64::MAX - 3), "{rule}");
}

#[test]
fn a_payload_replacement_that_leaves_a_send_three_versions_is_sent() {
    // At four below the largest version the replacement's put leaves the three a send needs.
    for by_step in [false, true] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - 4);
        assert_eq!(
            replace(&kernel, &lease, by_step, b"y"),
            Ok(()),
            "by step: {by_step}"
        );
        assert_eq!(store.version(), u64::MAX - 3, "by step: {by_step}");
        assert_eq!(rig.operation(operation).payload_hash, ContentHash::of(b"y"));
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Ok(OperationState::Confirmed),
            "by step: {by_step}"
        );
        assert_eq!(
            calls_of(&destination),
            vec!["deliver"],
            "by step: {by_step}"
        );
        let writes = rig.ports.destination().writes(&tracker());
        assert_eq!(writes.len(), 1, "by step: {by_step}");
        assert_eq!(writes[0].payload(), b"y", "by step: {by_step}");
    }
}

/// `commit_step` validates all effects before storing any payload.
#[test]
fn a_step_whose_later_effect_is_refused_stores_no_payload_of_an_earlier_one() {
    for below in [3, 4] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let effect = |kind: &str, body: &[u8]| {
            EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), body.to_vec())
        };
        let mut intents = ["comment", "label"].map(|kind| {
            let intent = rig.kernel.request_effect(&lease, effect(kind, b"x"));
            (intent.unwrap(), kind)
        });
        // A step's plan walks its effects in the order of their operation ids.
        intents.sort_unstable();
        let [(first, earlier), (last, later)] = intents;
        let (store, _, kernel) = near_the_top(&rig, last, u64::MAX - below);
        let (one, two) = (b"an earlier rewording", b"a later rewording");
        let effects = vec![effect(later, two), effect(earlier, one)];
        let step = Step::new(vec![], vec![], effects, StepEnd::Continue);
        let before = snapshot(rig.observer());
        let stepped = kernel.commit_step(&lease, step);
        let blobs = rig.ports.ports().blob_store;
        let stored = |body: &[u8]| {
            let held = blobs.get(CompartmentId::of(rig.scope), &ContentHash::of(body));
            held.unwrap().is_some()
        };
        if below == 3 {
            assert_eq!(stepped, Err(KernelError::OutOfRange));
            assert_eq!(
                snapshot(rig.observer()),
                before,
                "the refused step writes no record"
            );
            assert!(!stored(one), "the earlier effect's payload stays unstored");
            assert!(!stored(two), "the refused effect's payload stays unstored");
        } else {
            assert_eq!(stepped, Ok(()));
            assert_eq!(rig.operation(first).payload_hash, ContentHash::of(one));
            assert_eq!(rig.operation(last).payload_hash, ContentHash::of(two));
            assert_eq!(store.version(), u64::MAX - 3);
            assert!(stored(one) && stored(two), "a step that fits stores both");
        }
    }
}

/// The lower operation id names a replacement out of its version range, and the higher one names a stored
/// operation of another compartment. `commit_step` loads both rows before it checks a store version.
#[test]
fn a_step_refuses_a_row_of_another_compartment_behind_a_replacement_out_of_range() {
    refuses_a_row_apart_beside_a_replacement_out_of_range(false);
}

/// `commit_step` returns `WrongTask` for the foreign row before checking the replacement's store version.
#[test]
fn a_step_refuses_a_row_of_another_compartment_ahead_of_a_replacement_out_of_range() {
    refuses_a_row_apart_beside_a_replacement_out_of_range(true);
}

fn refuses_a_row_apart_beside_a_replacement_out_of_range(apart_first: bool) {
    let rig = Rig::new();
    let (lease, child) = rig.leased_apart();
    let (task, _) = rig.task(lease.task);
    let derived = |kind: &EffectKind| {
        OperationId::derive(task.compartment, task.id, task.serves, kind, &tracker())
    };
    let effect =
        |kind: &EffectKind, body: &[u8]| EffectRequest::new(kind.clone(), tracker(), body.to_vec());
    let mut kinds = ["comment", "label"].map(|kind| EffectKind::new(kind).unwrap());
    kinds.sort_by_key(|kind| derived(kind));
    if apart_first {
        kinds.reverse();
    }
    let [replaced, foreign] = kinds;
    let intent = rig.kernel.request_effect(&lease, effect(&replaced, b"x"));
    let (exhausted, apart) = (derived(&replaced), derived(&foreign));
    assert_eq!(intent, Ok(exhausted));
    let (first, second) = if apart_first {
        (apart, exhausted)
    } else {
        (exhausted, apart)
    };
    assert!(
        first < second,
        "the plan reaches the row of another compartment first: {apart_first}"
    );
    let elsewhere = CompartmentId::of(child);
    assert_ne!(task.compartment, elsewhere);
    let hash = rig.ports.ports().blob_store.put(elsewhere, b"old").unwrap();
    let mut row = Operation::new(apart, task.id, hash, tracker(), child, elsewhere, rig.at());
    rig.put(Record::Operation(row.clone()));
    // At three below the largest version a replacement's put would leave two, and a send needs three.
    let store = Shifted::at(&rig, Key::Operation(exhausted), u64::MAX - 3);
    let (blobs, destination) = (BlobLog::over(&rig), Scripted::over(&rig, vec![]));
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    ports.blob_store = blobs.clone();
    ports.destination = destination.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let stepping = |park: bool, effects| {
        let (waits, then) = if park {
            let wait = wait_on(rig.correlation(), START + 50_000);
            (vec![wait], StepEnd::Park)
        } else {
            (vec![], StepEnd::Continue)
        };
        Step::new(vec![], waits, effects, then)
    };
    let refused = |want: KernelError, park: bool, effects: Vec<EffectRequest>| {
        let step = || kernel.commit_step(&lease, stepping(park, effects));
        assert_refused(rig.observer(), &store.inner, &destination, want, step);
        assert_eq!(blobs.stored(), vec![], "park: {park}: no payload put");
    };
    for park in [false, true] {
        let alone = vec![effect(&replaced, b"y")];
        refused(KernelError::OutOfRange, park, alone);
        let both = vec![effect(&foreign, b"z"), effect(&replaced, b"y")];
        refused(KernelError::WrongTask, park, both);
    }
    // When the row at `apart` belongs to `task.compartment`, `commit_step` returns `OutOfRange` for the
    // replacement at `exhausted`.
    row.compartment = task.compartment;
    rig.put(Record::Operation(row));
    for park in [false, true] {
        let both = vec![effect(&foreign, b"z"), effect(&replaced, b"y")];
        refused(KernelError::OutOfRange, park, both);
    }
}

#[test]
fn a_state_only_answer_and_a_held_write_need_no_send_budget() {
    // A state-only answer writes nothing and stands at the largest version.
    for state in [
        OperationState::Unknown,
        OperationState::Confirmed,
        OperationState::Failed,
    ] {
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, state);
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX);
        let held = rig.row(&Key::Operation(operation));
        let want = match state {
            OperationState::Unknown => Err(KernelError::OutcomeUnknown),
            state => Ok(state),
        };
        assert_eq!(kernel.dispatch(&lease, operation), want, "{state:?}");
        assert_eq!(rig.row(&Key::Operation(operation)), held, "{state:?}");
        assert_eq!(store.version(), u64::MAX, "{state:?}");
        assert_eq!(calls_of(&destination), Vec::<&str>::new(), "{state:?}");
    }
    // An `Unknown` operation with one version left is settled by its receipt, or by a lookup of its write.
    for by_lookup in [false, true] {
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, OperationState::Unknown);
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - 1);
        let receipt = rig.ports.destination().writes(&tracker())[0]
            .receipt()
            .clone();
        let settled = if by_lookup {
            kernel.reconcile(operation)
        } else {
            kernel.record_receipt(operation, receipt.clone())
        };
        assert_eq!(
            settled,
            Ok(OperationState::Confirmed),
            "by lookup: {by_lookup}"
        );
        assert_eq!(store.version(), u64::MAX);
        assert_eq!(rig.operation(operation).receipt, Some(receipt));
        assert_eq!(
            kernel.dispatch(&lease, operation),
            Ok(OperationState::Confirmed)
        );
        let want = if by_lookup { vec!["lookup"] } else { vec![] };
        assert_eq!(calls_of(&destination), want, "by lookup: {by_lookup}");
    }
    // A held write is confirmed by its lookup with one version left; with none left the lookup's confirmation
    // is refused, and nothing is sent or written.
    for left in [1, 0] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        dispatched_with_write(&rig, &lease, operation);
        let (store, destination, kernel) = near_the_top(&rig, operation, u64::MAX - left);
        let held = rig.row(&Key::Operation(operation));
        let want = match left {
            0 => Err(KernelError::OutOfRange),
            _ => Ok(OperationState::Confirmed),
        };
        assert_eq!(kernel.dispatch(&lease, operation), want, "{left} left");
        assert_eq!(
            calls_of(&destination),
            vec!["lookup"],
            "a lookup and no send: {left} left"
        );
        assert_eq!(rig.ports.destination().sends(&tracker()), vec![operation]);
        if left == 0 {
            assert_eq!(rig.row(&Key::Operation(operation)), held);
        } else {
            assert_eq!(store.version(), u64::MAX);
            let writes = rig.ports.destination().writes(&tracker());
            assert_eq!(
                rig.operation(operation).receipt.as_ref(),
                Some(writes[0].receipt())
            );
            let want = entry_set(&[
                "receipt completed",
                "send UnknownOutcome mark-without-outcome",
            ]);
            assert_eq!(rig.outcome_entries(operation), want, "{left} left");
            rig.entries_in_form(lease.task);
        }
    }
}

/// The cases cover a small cap, SQLite's maximum version, and one less than the in-memory store's maximum version.
const BOUNDS: [u64; 3] = [8, i64::MAX.unsigned_abs(), u64::MAX - 1];

/// The worker kernel sees `bound` as the store's maximum version.
fn under_a_bound(
    rig: &Rig,
    operation: OperationId,
    bound: u64,
    version: u64,
) -> (Arc<NoScan>, Arc<Scripted>, Arc<BlobLog>, Kernel) {
    let key = Key::Operation(operation);
    assert!(rig.observer().set_version(&key, version));
    let store = NoScan::capped(rig.worker_store(), bound);
    let (destination, blobs) = (Scripted::over(rig, vec![]), BlobLog::over(rig));
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    ports.destination = destination.clone();
    ports.blob_store = blobs.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (store, destination, blobs, kernel)
}

/// The operation's row must stand three versions below `bound`. The send loses its response, so the mark, the
/// `Unknown` outcome and the receipt take the three versions.
fn sends_and_settles_at(
    rig: &Rig,
    kernel: &Kernel,
    lease: &Lease,
    operation: OperationId,
    bound: u64,
) {
    let key = Key::Operation(operation);
    assert_eq!(rig.row(&key).version(), bound - 3, "bound {bound}");
    rig.ports.destination().lose_next_response();
    let sent = kernel.dispatch(lease, operation);
    assert_eq!(sent, Ok(OperationState::Unknown), "bound {bound}");
    assert_eq!(rig.row(&key).version(), bound - 1, "bound {bound}");
    let writes = rig.ports.destination().writes(&tracker());
    let receipt = writes[0].receipt().clone();
    let settled = kernel.record_receipt(operation, receipt.clone());
    assert_eq!(settled, Ok(OperationState::Confirmed), "bound {bound}");
    assert_eq!(rig.row(&key).version(), bound, "bound {bound}");
    assert_eq!(rig.operation(operation).receipt, Some(receipt));
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![operation]);
}

#[test]
fn a_replacement_judges_its_version_room_by_the_bound_the_store_states() {
    let cases = BOUNDS.into_iter().flat_map(|bound| {
        ["request_effect", "a continuing step", "a parking step"]
            .into_iter()
            .flat_map(move |by| [false, true].map(|short| (bound, by, short)))
    });
    for (bound, by, short) in cases {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        // A replacement needs four versions: its own put and the three of a send.
        let version = bound - 4 + u64::from(short);
        let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, version);
        let case = format!("bound {bound}, by {by}, one version short: {short}");
        let replace = || {
            let (waits, then) = match by {
                "request_effect" => {
                    return kernel.request_effect(&lease, reworded(b"y")).map(|_| ());
                }
                "a parking step" => {
                    let wait = wait_on(rig.correlation(), START + 50_000);
                    (vec![wait], StepEnd::Park)
                }
                _ => (vec![], StepEnd::Continue),
            };
            let step = Step::new(vec![], waits, vec![reworded(b"y")], then);
            kernel.commit_step(&lease, step)
        };
        if short {
            let (observer, caller) = (rig.observer(), store.records());
            assert_refused(
                observer,
                caller,
                &destination,
                KernelError::OutOfRange,
                replace,
            );
            assert_eq!(blobs.stored(), vec![], "{case}: no payload put");
            continue;
        }
        assert_eq!(replace(), Ok(()), "{case}");
        let put = (CompartmentId::of(rig.scope), b"y".to_vec());
        assert_eq!(blobs.stored(), vec![put], "{case}: one payload put");
        sends_and_settles_at(&rig, &kernel, &lease, operation, bound);
        let sent = (calls_of(&destination), destination.calls()[0].2.clone());
        assert_eq!(sent, (vec!["deliver"], b"y".to_vec()), "{case}");
    }
}

#[test]
fn a_send_judges_its_version_room_by_the_bound_the_store_states() {
    let cases = BOUNDS.into_iter().flat_map(|bound| {
        [false, true]
            .into_iter()
            .flat_map(move |again| [false, true].map(|short| (bound, again, short)))
    });
    for (bound, again, short) in cases {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        if again {
            let unreached =
                kernel_with(&rig, Scripted::over(&rig, vec![PortErrorKind::Unavailable]));
            let marked = unreached.dispatch(&lease, operation);
            assert_eq!(marked, Err(KernelError::Unavailable));
        }
        // A send needs three versions: the mark, the outcome and the receipt.
        let version = bound - 3 + u64::from(short);
        let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, version);
        let case = format!("bound {bound}, send again: {again}, one version short: {short}");
        // On retry, the destination lookup misses because the unavailable dispatch left no write.
        let lookup = if again { vec!["lookup"] } else { vec![] };
        if short {
            let (before, commits) = (snapshot(rig.observer()), store.records().commits());
            let refused = kernel.dispatch(&lease, operation);
            assert_eq!(refused, Err(KernelError::OutOfRange), "{case}");
            assert_eq!(snapshot(rig.observer()), before, "{case}: no mark");
            assert_eq!(store.records().commits(), commits, "{case}");
            assert_eq!(calls_of(&destination), lookup, "{case}: no send");
            let sends = rig.ports.destination().sends(&tracker());
            assert_eq!(sends, vec![], "{case}: no send");
        } else {
            sends_and_settles_at(&rig, &kernel, &lease, operation, bound);
            let calls = [lookup, vec!["deliver"]].concat();
            assert_eq!(calls_of(&destination), calls, "{case}");
        }
        assert_eq!(blobs.stored(), vec![], "{case}: no payload put");
    }
}

#[test]
fn a_held_write_s_confirmation_judges_its_version_room_by_the_bound_the_store_states() {
    for (bound, short) in BOUNDS
        .into_iter()
        .flat_map(|bound| [(bound, false), (bound, true)])
    {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        dispatched_with_write(&rig, &lease, operation);
        let version = bound - 1 + u64::from(short);
        let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, version);
        let case = format!("bound {bound}, one version short: {short}");
        let (before, commits) = (snapshot(rig.observer()), store.records().commits());
        let confirmed = kernel.dispatch(&lease, operation);
        assert_eq!(calls_of(&destination), vec!["lookup"], "{case}: no send");
        let sends = rig.ports.destination().sends(&tracker());
        assert_eq!(sends, vec![operation], "{case}: the held write alone");
        assert_eq!(blobs.stored(), vec![], "{case}: no payload put");
        if short {
            assert_eq!(confirmed, Err(KernelError::OutOfRange), "{case}");
            assert_eq!(snapshot(rig.observer()), before, "{case}: no write");
            assert_eq!(store.records().commits(), commits, "{case}");
        } else {
            assert_eq!(confirmed, Ok(OperationState::Confirmed), "{case}");
            let row = rig.row(&Key::Operation(operation));
            assert_eq!(row.version(), bound, "{case}");
            let writes = rig.ports.destination().writes(&tracker());
            let receipt = Some(writes[0].receipt().clone());
            assert_eq!(rig.operation(operation).receipt, receipt, "{case}");
            let want = entry_set(&[
                "receipt completed",
                "send UnknownOutcome mark-without-outcome",
            ]);
            assert_eq!(rig.outcome_entries(operation), want, "{case}");
            rig.entries_in_form(lease.task);
        }
    }
}

#[test]
fn a_state_only_answer_takes_no_version_at_the_bound_the_store_states() {
    let states = [
        OperationState::Unknown,
        OperationState::Confirmed,
        OperationState::Failed,
    ];
    for (bound, state) in BOUNDS
        .into_iter()
        .flat_map(|bound| states.map(|state| (bound, state)))
    {
        let rig = Rig::new();
        let (lease, operation) = settled_comment(&rig, state);
        let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound);
        let case = format!("bound {bound}, {state:?}");
        let want = match state {
            OperationState::Unknown => Err(KernelError::OutcomeUnknown),
            state => Ok(state),
        };
        let (before, commits) = (snapshot(rig.observer()), store.records().commits());
        assert_eq!(kernel.dispatch(&lease, operation), want, "{case}");
        assert_eq!(snapshot(rig.observer()), before, "{case}: no write");
        assert_eq!(store.records().commits(), commits, "{case}");
        assert_eq!(calls_of(&destination), Vec::<&str>::new(), "{case}");
        assert_eq!(blobs.stored(), vec![], "{case}: no payload put");
    }
}

/// A replacement would take the operation's row from 1 to 2, its mark to 3 and an `Unknown` outcome to 4, which
/// puts the receipt at version 5, above the store's cap of 4.
#[test]
fn on_a_store_capped_at_four_no_write_is_sent_whose_receipt_has_no_version() {
    let (rig, store) = Rig::over(|records| NoScan::capped(records, 4));
    let (lease, operation) = intended_comment(&rig);
    let key = Key::Operation(operation);
    assert_eq!(rig.row(&key).version(), 1);
    let puts = rig.blobs.stored();
    for by_step in [false, true] {
        let replaced = || replace(&rig.kernel, &lease, by_step, b"y");
        let (observer, caller) = (rig.observer(), store.records());
        assert_refused(
            observer,
            caller,
            &rig.destination,
            KernelError::OutOfRange,
            replaced,
        );
        assert_eq!(
            rig.blobs.stored(),
            puts,
            "by step: {by_step}: no payload put"
        );
    }
    // Refusing the replacement preserves versions 2 to 4 for the dispatch mark, the `Unknown` outcome and the
    // receipt of the original payload.
    rig.ports.destination().lose_next_response();
    let sent = rig.kernel.dispatch(&lease, operation);
    assert_eq!(sent, Ok(OperationState::Unknown));
    assert_eq!(rig.row(&key).version(), 3);
    assert_eq!(
        rig.destination.calls(),
        vec![("deliver", operation, b"x".to_vec())]
    );
    let writes = rig.ports.destination().writes(&tracker());
    let receipt = writes[0].receipt().clone();
    let settled = rig.kernel.record_receipt(operation, receipt.clone());
    assert_eq!(settled, Ok(OperationState::Confirmed));
    assert_eq!(
        rig.row(&key).version(),
        4,
        "the receipt takes the last version"
    );
    assert_eq!(rig.operation(operation).receipt, Some(receipt));
    assert_eq!(rig.ports.destination().sends(&tracker()), vec![operation]);
}

/// A replacement needs four versions: one for the payload update and three for the send.
#[test]
fn a_step_judges_a_later_replacement_by_the_store_s_bound_before_an_earlier_payload() {
    let bound = BOUNDS[0];
    for (park, short) in [(false, false), (false, true), (true, false), (true, true)] {
        let rig = Rig::new();
        let lease = rig.leased_task("start");
        let effect = |kind: &str, body: &[u8]| {
            EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), body.to_vec())
        };
        let mut intents = ["comment", "label"].map(|kind| {
            let intent = rig.kernel.request_effect(&lease, effect(kind, b"x"));
            (intent.unwrap(), kind)
        });
        // A step's plan walks its effects in the order of their operation ids.
        intents.sort_unstable();
        let [(first, earlier), (last, later)] = intents;
        let room = rig.row(&Key::Operation(first)).version();
        assert_eq!(room, 1, "the earlier row has room");
        let version = bound - 4 + u64::from(short);
        let (store, destination, blobs, kernel) = under_a_bound(&rig, last, bound, version);
        let [one, two]: [&[u8]; 2] = [b"an earlier rewording", b"a later rewording"];
        let stepped = || {
            let (waits, then) = if park {
                let wait = wait_on(rig.correlation(), START + 50_000);
                (vec![wait], StepEnd::Park)
            } else {
                (vec![], StepEnd::Continue)
            };
            let effects = vec![effect(later, two), effect(earlier, one)];
            kernel.commit_step(&lease, Step::new(vec![], waits, effects, then))
        };
        let case = format!("park: {park}, one version short: {short}");
        if short {
            let (observer, caller) = (rig.observer(), store.records());
            assert_refused(
                observer,
                caller,
                &destination,
                KernelError::OutOfRange,
                stepped,
            );
            assert_eq!(store.commit_attempts(), vec![], "{case}: no commit attempt");
            assert_eq!(blobs.stored(), vec![], "{case}: neither payload is put");
            continue;
        }
        assert_eq!(stepped(), Ok(()), "{case}");
        assert_eq!(store.commit_attempts(), vec![Ok(())], "{case}: one commit");
        let home = CompartmentId::of(rig.scope);
        let puts = [one, two].map(|body| (home, body.to_vec()));
        assert_eq!(blobs.stored(), puts, "{case}: both payloads, earlier first");
        let hashes = [first, last].map(|id| rig.operation(id).payload_hash);
        assert_eq!(hashes, [one, two].map(ContentHash::of), "{case}");
        let row = rig.row(&Key::Operation(last));
        assert_eq!(row.version(), bound - 3, "{case}: the replacement's put");
    }
}

/// The intent's put stores version 1 of its row, and its send takes versions 2 to 4.
#[test]
fn a_new_intent_judges_its_version_room_by_the_bound_the_store_states() {
    let ways = ["request_effect", "a continuing step", "a parking step"];
    let cases = [3, 4]
        .into_iter()
        .flat_map(|bound| ways.map(|by| (bound, by)));
    for (bound, by) in cases {
        let (rig, store) = Rig::over(|records| NoScan::capped(records, bound));
        let event = rig.take_in(arrival("start"));
        let task = rig.kernel.bind(event).unwrap().expect("a new task");
        let lease = rig.kernel.claim(task).unwrap();
        let (row, _) = rig.task(task);
        let kind = EffectKind::new("comment").unwrap();
        let operation = OperationId::derive(row.compartment, row.id, row.serves, &kind, &tracker());
        let case = format!("bound {bound}, by {by}");
        let request = || {
            let (waits, then) = match by {
                "request_effect" => {
                    return rig
                        .kernel
                        .request_effect(&lease, reworded(b"x"))
                        .map(|_| ());
                }
                "a parking step" => {
                    let wait = wait_on(rig.correlation(), START + 50_000);
                    (vec![wait], StepEnd::Park)
                }
                _ => (vec![], StepEnd::Continue),
            };
            let step = Step::new(vec![event], waits, vec![reworded(b"x")], then);
            rig.kernel.commit_step(&lease, step)
        };
        let (attempts, puts) = (store.commit_attempts(), rig.blobs.stored());
        if bound == 3 {
            let (observer, caller) = (rig.observer(), store.records());
            assert_refused(
                observer,
                caller,
                &rig.destination,
                KernelError::OutOfRange,
                request,
            );
            let attempted = store.commit_attempts();
            assert_eq!(attempted, attempts, "{case}: no commit attempt");
            assert_eq!(rig.blobs.stored(), puts, "{case}: no payload put");
            let stored = rig.observer().get(&Key::Operation(operation));
            assert_eq!(stored, Ok(None), "{case}: no operation row");
            let status = rig.event_status(event);
            assert_eq!(status, EventStatus::Pending, "{case}: the event");
            continue;
        }
        assert_eq!(request(), Ok(()), "{case}");
        let attempted = store.commit_attempts();
        assert_eq!(attempted.len(), attempts.len() + 1, "{case}: one commit");
        assert_eq!(attempted.last(), Some(&Ok(())), "{case}: one commit");
        let put = (CompartmentId::of(rig.scope), b"x".to_vec());
        let stored = rig.blobs.stored();
        assert_eq!(stored[puts.len()..], [put], "{case}: one payload put");
        let intent = rig.operation(operation);
        let held = (intent.state, intent.payload_hash);
        let want = (OperationState::Intended, ContentHash::of(b"x"));
        assert_eq!(held, want, "{case}: the stored intent");
        if by != "request_effect" {
            let status = rig.event_status(event);
            assert_eq!(status, EventStatus::Handled, "{case}: the event");
        }
        sends_and_settles_at(&rig, &rig.kernel, &lease, operation, bound);
        let sent = rig.destination.calls();
        assert_eq!(sent, vec![("deliver", operation, b"x".to_vec())], "{case}");
        // At the version bound, a repeat request preserves the `Confirmed` operation row.
        let (settled, puts) = (rig.row(&Key::Operation(operation)), rig.blobs.stored());
        let again = rig.kernel.request_effect(&lease, reworded(b"y"));
        assert_eq!(again, Ok(operation), "{case}: a request on the bound");
        if by != "a parking step" {
            let step = Step::new(vec![], vec![], vec![reworded(b"y")], StepEnd::Continue);
            let stepped = rig.kernel.commit_step(&lease, step);
            assert_eq!(stepped, Ok(()), "{case}: a step on the bound");
        }
        let kept = rig.row(&Key::Operation(operation));
        assert_eq!(kept, settled, "{case}: the settled row");
        assert_eq!(rig.blobs.stored(), puts, "{case}: no further payload put");
    }
}

/// The transaction bound counts the fence and task put alongside one put per new wait.
#[test]
fn a_step_judges_a_new_intent_s_version_room_ahead_of_its_size() {
    for (bound, want) in [(3, KernelError::OutOfRange), (4, KernelError::TooLarge)] {
        let (rig, store) = Rig::over(|records| NoScan::capped(records, bound));
        let lease = rig.leased_task("start");
        let waits = (0..TRANSACTION_BOUND).map(|_| wait_on(rig.correlation(), START + 50_000));
        let step = Step::new(vec![], waits.collect(), vec![reworded(b"x")], StepEnd::Park);
        let (attempts, puts) = (store.commit_attempts(), rig.blobs.stored());
        let stepped = || rig.kernel.commit_step(&lease, step);
        let (observer, caller) = (rig.observer(), store.records());
        assert_refused(observer, caller, &rig.destination, want, stepped);
        let attempted = store.commit_attempts();
        assert_eq!(attempted, attempts, "bound {bound}: no commit attempt");
        assert_eq!(rig.blobs.stored(), puts, "bound {bound}: no payload put");
    }
}

#[test]
fn an_unchanged_request_three_below_the_bound_answers_its_operation_and_is_sent() {
    let bound = BOUNDS[0];
    for apart in ["task", "scope", "destination", "payload"] {
        let rig = Rig::new();
        let (lease, operation) = intended_comment(&rig);
        let mut row = rig.operation(operation);
        match apart {
            "task" => row.task = TaskId::mint(rig.at(), rig.draw()).unwrap(),
            "scope" => row.scope = ScopeId::mint(rig.at(), rig.draw()).unwrap(),
            "destination" => {
                row.destination = tod_core::records::DestinationId::new("mirror").unwrap();
            }
            _ => row.payload_hash = ContentHash::of(b"y"),
        }
        rig.put(Record::Operation(row));
        let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound - 3);
        let request = || kernel.request_effect(&lease, reworded(b"x"));
        let (observer, caller) = (rig.observer(), store.records());
        let want = KernelError::OutOfRange;
        assert_refused(observer, caller, &destination, want, request);
        let why = format!("a row that names another {apart}");
        assert_eq!(store.commit_attempts(), vec![], "{why}: no commit attempt");
        assert_eq!(blobs.stored(), vec![], "{why}: no payload put");
    }
    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound - 3);
    let refused = |why: &str, call: &dyn Fn() -> Result<(), KernelError>| {
        let (observer, caller) = (rig.observer(), store.records());
        assert_refused(
            observer,
            caller,
            &destination,
            KernelError::OutOfRange,
            call,
        );
        assert_eq!(store.commit_attempts(), vec![], "{why}: no commit attempt");
        assert_eq!(blobs.stored(), vec![], "{why}: no payload put");
    };
    refused("one changed byte", &|| {
        kernel.request_effect(&lease, reworded(b"y")).map(|_| ())
    });
    // At operation version `bound - 3`, `commit_step` returns `OutOfRange` for the same request that
    // `request_effect` resolves to the existing operation.
    for park in [false, true] {
        let stepped = || {
            let (waits, then) = if park {
                let wait = wait_on(rig.correlation(), START + 50_000);
                (vec![wait], StepEnd::Park)
            } else {
                (vec![], StepEnd::Continue)
            };
            let step = Step::new(vec![], waits, vec![reworded(b"x")], then);
            kernel.commit_step(&lease, step)
        };
        refused(&format!("the same bytes by a step, park: {park}"), &stepped);
    }
    let before = snapshot(rig.observer());
    let again = kernel.request_effect(&lease, reworded(b"x"));
    assert_eq!(again, Ok(operation), "the same bytes answer the operation");
    assert_eq!(
        snapshot(rig.observer()),
        before,
        "the answer writes nothing"
    );
    assert_eq!(store.commit_attempts(), vec![], "no commit attempt");
    assert_eq!(blobs.stored(), vec![], "no payload put");
    assert_eq!(destination.calls(), vec![], "no destination call");
    sends_and_settles_at(&rig, &kernel, &lease, operation, bound);
    let sent = ("deliver", operation, b"x".to_vec());
    assert_eq!(
        destination.calls(),
        vec![sent],
        "one send of the row's bytes"
    );

    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let wait = wait_on(rig.correlation(), START + 50_000);
    let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()));
    let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound - 3);
    let parked = || kernel.request_effect(&lease, reworded(b"x"));
    let (observer, caller) = (rig.observer(), store.records());
    let want = KernelError::IllegalTransition;
    assert_refused(observer, caller, &destination, want, parked);
    assert_eq!(blobs.stored(), vec![], "a parked task: no payload put");

    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound - 2);
    let again = kernel.request_effect(&lease, reworded(b"x"));
    assert_eq!(again, Ok(operation), "two below the bound");
    let send = || kernel.dispatch(&lease, operation);
    let (observer, caller) = (rig.observer(), store.records());
    let want = KernelError::OutOfRange;
    assert_refused(observer, caller, &destination, want, send);
    assert_eq!(store.commit_attempts(), vec![], "two below the bound");
    assert_eq!(blobs.stored(), vec![], "two below the bound");
}

#[test]
fn an_unchanged_request_to_owner_is_judged_by_the_envelope_of_its_scope_row() {
    let bound = BOUNDS[0];
    let owner = tod_core::records::DestinationId::new(tod_core::message::OWNER).unwrap();
    let kind = EffectKind::new("notice").unwrap();
    let request = |bytes: &[u8]| EffectRequest::new(kind.clone(), owner.clone(), bytes.to_vec());
    let scope_of = |rig: &Rig, id: ScopeId| {
        let Record::Scope(scope) = rig.row(&Key::Scope(id)).into_record() else {
            panic!("a record other than a scope under {id:?}");
        };
        scope
    };
    let refused = |rig: &Rig, lease: &Lease, operation: OperationId, bytes: &[u8], why: &str| {
        let (store, destination, blobs, kernel) = under_a_bound(rig, operation, bound, bound - 3);
        let call = || kernel.request_effect(lease, request(bytes));
        let (observer, caller) = (rig.observer(), store.records());
        assert_refused(
            observer,
            caller,
            &destination,
            KernelError::OutOfRange,
            call,
        );
        assert_eq!(store.commit_attempts(), vec![], "{why}: no commit attempt");
        assert_eq!(blobs.stored(), vec![], "{why}: no payload put");
    };

    let rig = Rig::new();
    let mut root = scope_of(&rig, rig.scope);
    root.authority = root.authority.clone().with_publish(owner.clone());
    rig.put(Record::Scope(root.clone()));
    let lease = rig.leased_task("start");
    let operation = rig.kernel.request_effect(&lease, request(b"x")).unwrap();
    refused(&rig, &lease, operation, b"y", "one changed byte");
    let mut renamed = root.clone();
    renamed.name = tod_core::records::ScopeName::new("renamed").unwrap();
    assert_ne!(renamed.name, root.name);
    rig.put(Record::Scope(renamed));
    refused(&rig, &lease, operation, b"x", "a renamed scope row");
    rig.put(Record::Scope(root.clone()));
    let (store, destination, blobs, kernel) = under_a_bound(&rig, operation, bound, bound - 3);
    let before = snapshot(rig.observer());
    let again = kernel.request_effect(&lease, request(b"x"));
    assert_eq!(again, Ok(operation), "the same bytes answer the operation");
    assert_eq!(
        snapshot(rig.observer()),
        before,
        "the answer writes nothing"
    );
    assert_eq!(store.commit_attempts(), vec![], "no commit attempt");
    assert_eq!(blobs.stored(), vec![], "no payload put");
    let sent = kernel.dispatch(&lease, operation);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    let envelope = tod_core::message::envelope(lease.task, rig.scope, &root.name, b"x");
    let call = ("deliver", operation, envelope);
    assert_eq!(destination.calls(), vec![call], "one send of the envelope");
    let row = rig.row(&Key::Operation(operation));
    assert_eq!(row.version(), bound - 1, "the mark and the receipt");

    for absent in [true, false] {
        let rig = Rig::new();
        let (lease, scope) = rig.leased_apart();
        let (mut task, _) = rig.task(lease.task);
        let name = scope_of(&rig, scope).name;
        if absent {
            task.scope = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            rig.put(Record::Task(task.clone()));
        }
        let envelope = tod_core::message::envelope(task.id, task.scope, &name, b"x");
        let hash = ContentHash::of(&envelope);
        let home = task.compartment;
        let id = OperationId::derive(home, task.id, task.serves, &kind, &owner);
        let row = Operation::new(id, task.id, hash, owner.clone(), task.scope, home, rig.at());
        rig.put(Record::Operation(row));
        let why = if absent {
            "an absent scope row"
        } else {
            "a scope row of another compartment"
        };
        refused(&rig, &lease, id, b"x", why);
    }
}

#[test]
fn an_unchanged_request_answers_under_the_task_version_it_read() {
    let rig = Rig::new();
    let (lease, operation) = intended_comment(&rig);
    let key = Key::Operation(operation);
    assert!(rig.observer().set_version(&key, u64::MAX - 3));
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let (task, version) = rig.task(lease.task);
    store.after_get(key, peer_put(&rig, Record::Task(task)));
    let again = kernel.request_effect(&lease, reworded(b"x"));
    assert_eq!(again, Ok(operation));
    assert_eq!(store.ran().after_get, 1, "the peer's put ran");
    assert_eq!(rig.task(lease.task).1, version + 1, "the task moved once");
    let reads = store.reads(&Key::Task(lease.task));
    assert_eq!(reads, 4, "each of two plans reads the task and checks it");
    assert_eq!(store.commit_attempts(), vec![], "no commit attempt");
}

#[test]
fn a_refused_request_checks_its_lease_again_after_a_peer_claims_the_task() {
    let rig = Rig::new();
    let lease = rig.leased_task("start");
    let correlation = rig.correlation();
    let waits = vec![wait_on(correlation, START + 50)];
    let park = Step::new(vec![], waits, vec![], StepEnd::Park);
    assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()));
    let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
    rig.ports.record_store().set(past);
    let timeout = rig.kernel.settle_wait(correlation, Settlement::Timeout);
    assert_eq!(timeout, Ok(SettleOutcome::Settled));
    let (pending, _) = rig.task(lease.task);
    assert_eq!(pending.state, TaskState::Pending);
    assert_eq!(pending.fencing_token, lease.token);
    let request = comment(b"x");
    let (kind, destination) = (&request.kind, &request.destination);
    let id = OperationId::derive(
        pending.compartment,
        pending.id,
        pending.serves,
        kind,
        destination,
    );
    let store = Hooked::over(rig.worker_store());
    let kernel = kernel_on(&rig, store.clone());
    let (peer, task, successor) = (rig.other_worker(), lease.task, lease.token.successor());
    store.before_get(Key::Operation(id), move || {
        assert_eq!(
            peer.claim(task).map(|taken| Some(taken.token)),
            Ok(successor)
        );
    });
    let answer = kernel.request_effect(&lease, request);
    assert_eq!(answer, Err(KernelError::LeaseLost));
    assert_eq!(
        store.ran().before_get,
        1,
        "the peer claimed inside the call"
    );
    assert_eq!(
        store.reads(&Key::Task(task)),
        3,
        "two lease reads and a check"
    );
    assert_eq!(
        store.gets(),
        vec![
            Key::Task(task),
            Key::Operation(id),
            Key::Task(task),
            Key::Task(task)
        ],
        "the second plan ends at its lease read"
    );
    assert_eq!(
        store.commit_attempts(),
        vec![Err(CommitError::Fenced(task))]
    );
    let (taken, _) = rig.task(task);
    assert_eq!(taken.state, TaskState::Running);
    assert_eq!(Some(taken.fencing_token), successor);
    assert_eq!(rig.observer().get(&Key::Operation(id)), Ok(None));
}

struct Capped {
    inner: Arc<Hooked>,
    bound: u64,
}

impl RecordStore for Capped {
    fn max_version(&self) -> u64 {
        self.bound
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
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
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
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
}

fn notice(bytes: &[u8]) -> EffectRequest {
    let owner = tod_core::records::DestinationId::new(tod_core::message::OWNER).unwrap();
    EffectRequest::new(EffectKind::new("notice").unwrap(), owner, bytes.to_vec())
}

/// `kernel` runs over `store` behind `Capped` and logs its blob puts in `blobs`. `peer` runs over a `NoScan`
/// store capped at the same bound and logs its destination calls in `sent`.
struct Retry {
    rig: Rig,
    lease: Lease,
    operation: OperationId,
    name: tod_core::records::ScopeName,
    store: Arc<Hooked>,
    blobs: Arc<BlobLog>,
    kernel: Kernel,
    peer: Arc<Kernel>,
    sent: Arc<Scripted>,
}

/// The fixture starts with a version-1 operation for `notice(b"x")`, on stores capped at `bound`.
fn retry_under(bound: u64) -> Retry {
    let (rig, _) = Rig::over(|records| NoScan::capped(records, bound));
    let Record::Scope(mut root) = rig.row(&Key::Scope(rig.scope)).into_record() else {
        panic!("a record other than a scope under the rig's scope key");
    };
    root.authority = root.authority.clone().with_publish(notice(b"").destination);
    let name = root.name.clone();
    rig.put(Record::Scope(root));
    let lease = rig.leased_task("start");
    let operation = rig.kernel.request_effect(&lease, notice(b"x")).unwrap();
    assert_eq!(rig.row(&Key::Operation(operation)).version(), 1);
    let store = Hooked::over(rig.worker_store());
    let (blobs, sent) = (BlobLog::over(&rig), Scripted::over(&rig, vec![]));
    let mut ports: Ports = rig.ports.worker().ports();
    let inner = store.clone();
    ports.record_store = Arc::new(Capped { inner, bound });
    ports.blob_store = blobs.clone();
    ports.destination = sent.sharing("retry", vec![]);
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let capped = NoScan::capped(rig.worker_store(), bound);
    let peer = Arc::new(kernel_of(&rig, capped, sent.clone()));
    Retry {
        rig,
        lease,
        operation,
        name,
        store,
        blobs,
        kernel,
        peer,
        sent,
    }
}

impl Retry {
    /// `kernel` returns the stored operation ID with zero blob puts and zero commit attempts. The shared log
    /// holds one call, the peer's delivery of the envelope of `bytes`, and the row is `Confirmed` at `version`.
    #[track_caller]
    fn answered(&self, again: Result<OperationId, KernelError>, bytes: &[u8], version: u64) {
        assert_eq!(again, Ok(self.operation), "the retry answers the stored id");
        assert_eq!(self.blobs.stored(), vec![], "no payload put");
        assert_eq!(self.store.commit_attempts(), vec![], "no commit attempt");
        let envelope =
            tod_core::message::envelope(self.lease.task, self.rig.scope, &self.name, bytes);
        let delivery = Call {
            handle: "scripted",
            verb: "deliver",
            operation: self.operation,
            payload: envelope,
        };
        assert_eq!(self.sent.log(), vec![delivery], "one delivery");
        let sends = self.rig.ports.destination().sends(&notice(b"").destination);
        assert_eq!(sends, vec![self.operation], "one send through every handle");
        let row = self.rig.row(&Key::Operation(self.operation));
        let state = self.rig.operation(self.operation).state;
        assert_eq!((state, row.version()), (OperationState::Confirmed, version));
    }
}

/// On stores capped at 4, the operation row at version 1 has three versions left.
#[test]
fn a_retry_over_a_row_dispatched_and_a_scope_renamed_under_it_answers_the_operation() {
    let fx = retry_under(4);
    let (rig, lease, operation) = (&fx.rig, fx.lease.clone(), fx.operation);
    let Record::Scope(mut renamed) = rig.row(&Key::Scope(rig.scope)).into_record() else {
        panic!("a record other than a scope under the rig's scope key");
    };
    renamed.name = tod_core::records::ScopeName::new("renamed").unwrap();
    assert_ne!(renamed.name, fx.name);
    let (peer, rename) = (fx.peer.clone(), peer_put(rig, Record::Scope(renamed)));
    fx.store.before_get(Key::Scope(rig.scope), move || {
        let sent = peer.dispatch(&lease, operation);
        assert_eq!(sent, Ok(OperationState::Confirmed));
        rename();
    });
    let task = rig.row(&Key::Task(fx.lease.task));
    let again = fx.kernel.request_effect(&fx.lease, notice(b"x"));
    assert_eq!(
        fx.store.ran().before_get,
        1,
        "the dispatch and the rename ran"
    );
    assert_eq!(
        rig.row(&Key::Task(fx.lease.task)),
        task,
        "the task row stands"
    );
    // The mark and the receipt take versions 2 and 3.
    fx.answered(again, b"x", 3);
}

/// On stores capped at 5, a peer's step under the same lease parks the task and rewords the notice in one
/// commit. After the retry's first task read, the park advances the operation row to version 2, leaving three
/// versions available.
#[test]
fn a_retry_that_read_its_task_before_a_park_reworded_the_row_answers_the_operation() {
    for (dispatch_at, task_hooks) in [("the scope read", 0), ("the second plan's task read", 3)] {
        let fx = retry_under(5);
        let (rig, lease, operation) = (&fx.rig, fx.lease.clone(), fx.operation);
        let task = Key::Task(lease.task);
        let wait = wait_on(rig.correlation(), START + 50_000);
        let park = Step::new(vec![], vec![wait], vec![notice(b"y")], StepEnd::Park);
        let peer = fx.peer.clone();
        fx.store.after_get(task.clone(), move || {
            assert_eq!(peer.commit_step(&lease, park), Ok(()));
        });
        let (peer, lease) = (fx.peer.clone(), fx.lease.clone());
        let dispatch = move || {
            let sent = peer.dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
        };
        if task_hooks == 0 {
            fx.store.before_get(Key::Scope(rig.scope), dispatch);
        } else {
            // The first plan reads the task row twice: the lease read and the version check.
            fx.store.before_get(task.clone(), || {});
            fx.store.before_get(task.clone(), || {});
            fx.store.before_get(task, dispatch);
        }
        let again = fx.kernel.request_effect(&fx.lease, notice(b"x"));
        let ran = fx.store.ran();
        let hooks = (ran.after_get, ran.before_get);
        assert_eq!(hooks, (1, task_hooks.max(1)), "a dispatch at {dispatch_at}");
        let (parked, _) = rig.task(fx.lease.task);
        assert_eq!(parked.state, TaskState::Waiting, "{dispatch_at}");
        // The step's put, the mark and the receipt take versions 2, 3 and 4.
        fx.answered(again, b"y", 4);
    }
}

#[test]
fn a_request_over_a_tight_owner_row_of_another_task_is_refused_ahead_of_the_scope_read() {
    let fx = retry_under(5);
    let rig = &fx.rig;
    let mut row = rig.operation(fx.operation);
    row.task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Operation(row));
    let planted = rig.row(&Key::Operation(fx.operation));
    assert_eq!(planted.version(), 2, "three below the bound");
    let scope = Key::Scope(rig.scope);
    fx.store
        .fail_get_of(scope.clone(), PortErrorKind::Unavailable);
    let request = || fx.kernel.request_effect(&fx.lease, notice(b"x"));
    let (observer, caller) = (rig.observer(), fx.store.records());
    let want = KernelError::OutOfRange;
    assert_refused(observer, caller, &fx.sent, want, request);
    assert_eq!(fx.store.reads(&scope), 0, "no scope read");
    assert_eq!(fx.store.ran().read_faults, 0, "the armed failure stands");
    assert_eq!(fx.blobs.stored(), vec![], "no payload put");
    assert_eq!(fx.store.commit_attempts(), vec![], "no commit attempt");
}

#[test]
fn a_wake_context_lists_a_pending_event_of_another_compartment_and_its_id_grants_no_read() {
    let (rig, store) = Rig::over(NoScan::over);
    let local = rig.take_in(arrival("goal"));
    let task = rig.kernel.bind(local).unwrap().expect("a new task");
    let lease = rig.kernel.claim(task).unwrap();
    let kind = EffectKind::new("known").unwrap();
    let home = CompartmentId::of(rig.scope);
    let operation = OperationId::derive(home, task, Serves::Goal, &kind, &tracker());
    let effect = EffectRequest::new(kind, tracker(), vec![]);
    assert_eq!(rig.kernel.request_effect(&lease, effect), Ok(operation));
    let correlation = rig.correlation();
    let registered = rig
        .kernel
        .register_wait(&lease, wait_on(correlation, START + 100 * LEASE_TERM_MS));
    assert_eq!(registered, Ok(WaitState::Open));
    let foreign = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(foreign);
    let elsewhere = SourceId::new("elsewhere").unwrap();
    let cursor = SourceCursor::new(
        elsewhere.clone(),
        STALE_AFTER_MS,
        foreign,
        compartment,
        rig.at(),
    );
    rig.put(Record::SourceCursor(cursor));
    let wake = || {
        let (before, commits) = (snapshot(rig.observer()), store.records().commits());
        let context = rig.kernel.wake_context(task).unwrap();
        assert_eq!(snapshot(rig.observer()), before, "the wake writes nothing");
        assert_eq!(
            store.records().commits(),
            commits,
            "the wake commits nothing on the kernel's handle"
        );
        context
    };
    let scope = match rig.row(&Key::Scope(rig.scope)).into_record() {
        Record::Scope(scope) => scope,
        other => panic!("{other:?} under a scope key"),
    };
    let judge = |context: &WakeContext, pending: &[EventId], what: &str| {
        assert_eq!(context.task, rig.task(task).0, "{what}: the task row");
        assert_eq!(
            context.goal_versions,
            vec![scope.goal_version],
            "{what}: the chain's goal version"
        );
        assert_eq!(
            context.operations,
            vec![rig.operation(operation)],
            "{what}: the task's operation"
        );
        assert_eq!(
            context.waits,
            vec![rig.wait(correlation)],
            "{what}: the task's wait"
        );
        assert_eq!(context.pending_events, pending, "{what}: the pending ids");
    };
    judge(&wake(), &[local], "before the foreign intake");

    rig.ports
        .intake()
        .push(&elsewhere, arrival("foreign").with_task(task));
    let outcome = rig.kernel.intake(&elsewhere, 8).unwrap();
    let [event] = outcome.stored[..] else {
        panic!("intake stored {:?} for one arrival", outcome.stored);
    };
    let stored = rig.event(event);
    assert_eq!(
        (stored.compartment, stored.task, stored.status),
        (compartment, Some(task), EventStatus::Pending),
        "the source's compartment, bound to the task"
    );
    assert!(
        !scope.authority.can_read(compartment),
        "the chain lacks the event's compartment"
    );
    let mut pending = vec![local, event];
    pending.sort_unstable();
    judge(&wake(), &pending, "every bound pending id");
    let read = || rig.kernel.read(task, &Key::Event(event));
    assert_refused(
        rig.observer(),
        store.records(),
        &rig.destination,
        DENIED,
        read,
    );
}

#[test]
fn a_wake_context_answers_contended_when_its_task_row_moves_before_the_scope_loads_or_after_the_lists()
 {
    let (rig, hooked) = Rig::over(Hooked::over);
    let compartment = CompartmentId::of(rig.scope);
    let mut placed = [(); 2].map(|()| {
        let id = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        rig.put(Record::Scope(rig.scope_record(id, Some(rig.scope), &[])));
        id
    });
    placed.sort();
    let [old, new] = placed;
    let task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let row = Task::new(task, Serves::Goal, old, compartment, rig.at());
    rig.put(Record::Task(row));
    let call = || rig.kernel.wake_context(task);
    assert_refused(
        rig.observer(),
        hooked.records(),
        &rig.destination,
        DENIED,
        call,
    );

    let (row, version) = rig.task(task);
    let widened = rig.scope_record(old, Some(rig.scope), &[rig.scope]);
    let swap = Transaction::new()
        .put(
            Record::Task(Task {
                scope: new,
                ..row.clone()
            }),
            Expect::Version(version),
        )
        .put(
            Record::Scope(widened),
            Expect::Version(rig.row(&Key::Scope(old)).version()),
        );
    let handoff = Handoff::new();
    let (hand, watch) = (handoff.clone(), rig.worker_store());
    hooked.after_get(Key::Task(task), move || {
        assert_eq!(watch.commit(swap), Ok(()));
        hand.hand(&watch);
    });
    let call = || rig.kernel.wake_context(task);
    let contended = KernelError::Contended;
    assert_refused_after_hook(
        rig.observer(),
        hooked.records(),
        &rig.destination,
        &handoff,
        contended,
        call,
    );
    assert_eq!(hooked.ran().after_get, 1, "the task moved after its read");
    let call = || rig.kernel.wake_context(task);
    assert_refused(
        rig.observer(),
        hooked.records(),
        &rig.destination,
        DENIED,
        call,
    );

    rig.put(Record::Task(Task {
        scope: old,
        ..rig.task(task).0
    }));
    let stored = rig.row(&Key::Task(task));
    let handoff = Handoff::new();
    let (hand, watch) = (handoff.clone(), rig.worker_store());
    let bump = peer_put(&rig, stored.record().clone());
    hooked.after_read(move || {
        bump();
        hand.hand(&watch);
    });
    hooked.after_read(|| ());
    hooked.after_read(|| ());
    let call = || rig.kernel.wake_context(task);
    let contended = KernelError::Contended;
    assert_refused_after_hook(
        rig.observer(),
        hooked.records(),
        &rig.destination,
        &handoff,
        contended,
        call,
    );
    assert_eq!(
        hooked.ran().after_read,
        3,
        "the task's version rose after the third indexed read"
    );
    assert_eq!(
        rig.row(&Key::Task(task)),
        Versioned::new(stored.record().clone(), stored.version() + 1),
        "the peer raised the task's version and kept its record"
    );

    let (before, commits) = (snapshot(rig.observer()), hooked.records().commits());
    let served = rig.kernel.wake_context(task).unwrap();
    assert_eq!(snapshot(rig.observer()), before, "the wake writes nothing");
    assert_eq!(
        hooked.records().commits(),
        commits,
        "the wake commits nothing"
    );
    assert_eq!(
        (served.task.scope, served.goal_versions.len()),
        (old, 2),
        "served once the task's own scope grants"
    );
}

fn held_by(rows: &InMemoryRecordStore, task: TaskId) -> ((bool, bool), TaskState) {
    let row = rows.get(&Key::Task(task)).unwrap();
    match row.map(Versioned::into_record) {
        Some(Record::Task(task)) => ((task.exposed, task.read_private), task.state),
        other => panic!("{other:?} under a task key"),
    }
}

/// A leased task that holds `facts` as (`exposed`, `read_private`).
fn holding(rig: &Rig, facts: (bool, bool)) -> Lease {
    let lease = rig.leased_task(&format!("task-{}", rig.draw()));
    let (mut task, _) = rig.task(lease.task);
    (task.exposed, task.read_private) = facts;
    rig.put(Record::Task(task));
    lease
}

#[test]
fn a_private_read_of_one_task_reaches_no_send_through_a_second_task() {
    let rig = Rig::new();
    let apart = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let both = rig.scope_record(rig.scope, None, &[rig.scope, apart]);
    rig.put(Record::Scope(both));
    let secret = rig.connection_in(apart, CompartmentId::of(apart));
    let event = rig.take_in(arrival("first"));
    let first = rig.kernel.bind(event).unwrap().unwrap();
    let [first, second] = [rig.kernel.claim(first).unwrap(), rig.leased_task("second")];
    assert!(rig.kernel.read(first.task, &secret).is_ok());
    let row = rig.kernel.request_effect(&first, comment(b"x")).unwrap();
    assert!(rig.kernel.read(second.task, &Key::Event(event)).is_ok());
    assert_eq!(held_by(rig.observer(), second.task).0, (true, false));
    assert!(rig.kernel.read(second.task, &Key::Operation(row)).is_ok());
    let send = rig.kernel.request_effect(&second, comment(b"y")).unwrap();
    let got = (rig.kernel.dispatch(&second, send), rig.destination.log());
    assert_eq!(got, (Err(KernelError::Denied(DenialKind::Publish)), vec![]));
}

#[test]
fn a_row_of_another_task_gives_its_reader_that_task_s_facts_in_one_commit() {
    let (rig, store) = Rig::over(Hooked::over);
    let [n, e, p, b] = [(false, false), (true, false), (false, true), (true, true)];
    for (theirs, held) in [(n, n), (e, n), (p, n), (p, e), (b, n), (b, p)] {
        let writer = holding(&rig, theirs);
        let wait = wait_on(rig.correlation(), START + LEASE_TERM_MS);
        let (key, task) = (Key::Wait(wait.correlation_id), Key::Task(writer.task));
        rig.kernel.register_wait(&writer, wait).unwrap();
        let effect = rig.kernel.request_effect(&writer, comment(b"x"));
        let entry = Key::TraceEntry(rig.entry(writer.task, "bind", &[]).id);
        let nested = rig.note(vec![rig.note(vec![key.clone()])]);
        let operation = Key::Operation(effect.unwrap());
        let keys = [key, operation, entry, task.clone(), nested];
        let reads = |reader, key, facts: (bool, bool), commits| {
            let (row, before) = (rig.row(key), store.records().commits());
            assert_eq!(rig.kernel.read(reader, key), Ok(row.clone().into_record()));
            let made = store.records().commits() - before;
            let got = (held_by(rig.observer(), reader).0, made);
            assert_eq!(got, (facts, commits), "{theirs:?} {held:?} {key:?}");
            assert_eq!(rig.row(key), row, "the row that is served is not written");
        };
        let gets = store.reads(&task);
        keys.iter().for_each(|at| reads(writer.task, at, theirs, 0));
        assert_eq!(store.reads(&task) - gets, 12, "two gets for six rows");
        let union = (theirs.0 || held.0, theirs.1 || held.1);
        for key in &keys {
            let reader = holding(&rig, held).task;
            reads(reader, key, union, u64::from(union != held));
            reads(reader, key, union, 0);
        }
    }
}

#[test]
fn a_note_gives_its_reader_the_facts_of_each_task_that_its_cited_rows_name() {
    let (rig, store) = Rig::over(Hooked::over);
    let [writer, ended] = [(true, false), (false, true)].map(|facts| holding(&rig, facts));
    let effect = rig.kernel.request_effect(&writer, comment(b"x"));
    let mut entry = rig.entry(ended.task, "bind", &[]);
    assert_eq!(rig.kernel.cancel_task(ended.task), Ok(()));
    let [one, other] = [Key::Operation(effect.unwrap()), Key::TraceEntry(entry.id)];
    let orders = [[one.clone(), other.clone()], [other, one]];
    let notes = orders.map(|cited| rig.note(cited.into()));
    for note in &notes {
        let reader = holding(&rig, (false, false)).task;
        let before = store.records().commits();
        assert!(rig.kernel.read(reader, note).is_ok());
        let made = store.records().commits() - before;
        assert_eq!((held_by(rig.observer(), reader).0, made), ((true, true), 1));
    }
    entry.task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::TraceEntry(entry));
    let reader = holding(&rig, (false, false)).task;
    let (read, calls) = (|| rig.kernel.read(reader, &notes[0]), store.records());
    assert_refused(rig.observer(), calls, &rig.destination, DENIED, read);
}

/// A host's `record_trace` can name a task of another compartment than the entry's own. The wait and the operation
/// name one here once the row of their task has moved.
#[test]
fn the_task_that_a_row_names_is_admitted_as_a_row_that_is_read() {
    for (at_home, exposed) in [(true, false), (false, true)] {
        let (rig, store) = Rig::over(Hooked::over);
        let lease = holding(&rig, (exposed, false));
        let wait = wait_on(rig.correlation(), START + LEASE_TERM_MS);
        let mut keys = vec![Key::Wait(wait.correlation_id)];
        rig.kernel.register_wait(&lease, wait).unwrap();
        let effect = rig.kernel.request_effect(&lease, comment(b"x"));
        keys.push(Key::Operation(effect.unwrap()));
        keys.retain(|_| at_home);
        let (writer, apart) = (lease.task, ScopeId::mint(rig.at(), rig.draw()).unwrap());
        altered(&rig, writer, move |task| {
            task.compartment = CompartmentId::of(apart)
        })();
        let at = CompartmentId::of(if at_home { rig.scope } else { apart });
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        let context = TraceContext::new(writer, run, Cost::from_billionths(0), rig.scope, at);
        let (kind, payload) = (TraceKind::new("receipt"), TracePayload::Bytes(vec![]));
        let entry = rig.kernel.record_trace(&context, kind.unwrap(), payload);
        keys.push(Key::TraceEntry(entry.unwrap()));
        let notes = keys.clone().into_iter().map(|key| rig.note(vec![key]));
        let grant = |to: &[_]| rig.put(Record::Scope(rig.scope_record(rig.scope, None, to)));
        for key in notes.chain(keys) {
            let reader = holding(&rig, (false, false)).task;
            let (read, calls) = (|| rig.kernel.read(reader, &key), store.records());
            grant(&[rig.scope]);
            assert_refused(rig.observer(), calls, &rig.destination, DENIED, read);
            grant(&[rig.scope, apart]);
            let (row, before) = (rig.row(&key).into_record(), calls.commits());
            assert_eq!([read(), read()], [Ok(row.clone()), Ok(row)]);
            let made = calls.commits() - before;
            let got = (held_by(rig.observer(), reader).0, made);
            assert_eq!(got, ((exposed, true), 1), "at home: {at_home}, {key:?}");
        }
    }
}

#[test]
fn a_task_row_that_moves_behind_its_load_gives_the_reader_what_then_stands() {
    for (moves, exposed) in [(1, false), (2, false), (1, true)] {
        let (rig, store) = Rig::over(Hooked::over);
        let [writer, reader] = [exposed, false].map(|exposed| holding(&rig, (exposed, false)));
        let id = rig.kernel.request_effect(&writer, comment(b"x")).unwrap();
        let (mut row, (mut task, _)) = (rig.operation(id), rig.task(writer.task));
        (task.exposed, task.read_private) = (true, true);
        row.payload_hash = ContentHash::of(b"read there");
        let keys = [Key::Task(writer.task), Key::Operation(id)];
        let puts = [Record::Task(task), Record::Operation(row)].map(|row| peer_put(&rig, row));
        let peer = move || puts.into_iter().take(moves).for_each(|put| put());
        store.after_get(keys[moves - 1].clone(), peer);
        let served = rig.kernel.read(reader.task, &keys[1]);
        assert_eq!(served, Ok(rig.row(&keys[1]).into_record()), "{moves}");
        assert_eq!(held_by(rig.observer(), reader.task).0, (true, true));
    }
}

#[test]
fn a_row_whose_task_is_absent_or_does_not_load_is_not_served() {
    let (rig, store) = Rig::over(Hooked::over);
    let [writer, reader] = [(); 2].map(|()| holding(&rig, (false, false)));
    let mut entry = rig.entry(writer.task, "bind", &[]);
    let key = Key::TraceEntry(entry.id);
    store.fail_get_of(Key::Task(writer.task), PortErrorKind::Unavailable);
    let refused = |want| {
        let (read, calls) = (|| rig.kernel.read(reader.task, &key), store.records());
        assert_refused(rig.observer(), calls, &rig.destination, want, read);
    };
    refused(KernelError::Unavailable);
    entry.task = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let (mut late, row) = (rig.task(writer.task).0, Record::TraceEntry(entry.clone()));
    (late.id, late.read_private) = (entry.task, true);
    rig.put(row.clone());
    refused(DENIED);
    // The named task is stored behind the load that found it absent.
    store.after_get(Key::Task(late.id), peer_put(&rig, Record::Task(late)));
    assert_eq!(rig.kernel.read(reader.task, &key), Ok(row));
    assert_eq!(held_by(rig.observer(), reader.task).0, (false, true));
}

#[test]
fn a_failed_commit_of_another_task_s_facts_serves_nothing() {
    let (rig, store) = Rig::over(Hooked::over);
    let [writer, reader] = [(true, true), (false, false)].map(|facts| holding(&rig, facts));
    let row = rig.kernel.request_effect(&writer, comment(b"x")).unwrap();
    store.refuse_attempt_after(store.commit_attempts().len(), CommitError::Unavailable);
    let read = || rig.kernel.read(reader.task, &Key::Operation(row));
    let (calls, want) = (store.records(), KernelError::Unavailable);
    assert_refused(rig.observer(), calls, &rig.destination, want, read);
}

struct Peer<F>(F);

impl<F: FnMut(Option<&RunReply>) -> PeerMove + Send> ScriptedPeer for Peer<F> {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        (self.0)(reply)
    }
}

type Row = (&'static str, OperationState);
type Seen = (RunReply, ((bool, bool), TaskState));

fn of_kind(kind: &str) -> EffectRequest {
    EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), b"x".to_vec())
}

/// The id of the effect of `kind` that `task` asks for while it serves `serves`.
fn id_of(rig: &Rig, kind: &str, task: TaskId, serves: Serves) -> OperationId {
    let (home, kind) = (CompartmentId::of(rig.scope), EffectKind::new(kind));
    OperationId::derive(home, task, serves, &kind.unwrap(), &tracker())
}

fn sent_by(rig: &Rig, writer: &Lease, kind: &str) -> Operation {
    let id = rig.kernel.request_effect(writer, of_kind(kind)).unwrap();
    let sent = rig.kernel.dispatch(writer, id);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    rig.operation(id)
}

/// A peer's put of `change` over the row of `task` as it then stands.
fn altered(rig: &Rig, task: TaskId, change: impl FnOnce(&mut Task) + Send + 'static) -> Hook {
    let store = rig.worker_store();
    Box::new(move || {
        let row = store.get(&Key::Task(task)).unwrap().unwrap();
        let (at, mut record) = (Expect::Version(row.version()), row.into_record());
        if let Record::Task(task) = &mut record {
            change(task);
        }
        let put = Transaction::new().put(record, at);
        assert_eq!(store.commit(put), Ok(()));
    })
}

/// A bound task, and one leased writer that holds each of `facts`, all of one finding.
fn of_one_finding<const N: usize>(rig: &Rig, facts: [(bool, bool); N]) -> (TaskId, [Lease; N]) {
    let reader = rig.kernel.bind(rig.take_in(arrival("r"))).unwrap().unwrap();
    let writers = facts.map(|facts| holding(rig, facts));
    let serves = Serves::Finding(SubjectId::mint(rig.at(), rig.draw()).unwrap());
    for task in writers.iter().map(|lease| lease.task).chain([reader]) {
        altered(rig, task, move |task| task.serves = serves)();
    }
    (reader, writers)
}

/// A run of `reader` over `store` makes each request of `asks`, and `arm` runs just ahead of the relay of the first.
/// It gives each reply with what the reader's row then held, each turn, and the cause of each end.
fn relayed(
    (rig, store): (&Rig, &Arc<Hooked>),
    reader: TaskId,
    asks: Vec<RunRequest>,
    arm: impl FnOnce() + Send + 'static,
) -> (Vec<Seen>, Vec<Turn>, Vec<EndCause>) {
    let (got, seen) = (Arc::new(Mutex::new(vec![])), rig.worker_store());
    let (runner, kept) = (Arc::new(InMemoryRunner::default()), got.clone());
    let script = Arc::new(Mutex::new((asks.into_iter(), Some(arm))));
    runner.on_submit(Box::new(move |_| {
        let (script, seen, kept) = (script.clone(), seen.worker(), kept.clone());
        Box::new(Peer(move |reply: Option<&RunReply>| {
            locked(&kept).extend(reply.map(|reply| (reply.clone(), held_by(&seen, reader))));
            let (asks, arm) = &mut *locked(&script);
            arm.take().into_iter().for_each(|arm| arm());
            asks.next().map_or(PeerMove::Hang, PeerMove::Ask)
        }))
    }));
    let limits = RunLimits::new(200, 600_000, PageLimit::new(1).unwrap());
    let (mut ports, sources) = (rig.worker_ports().0, vec![rig.source.clone()]);
    ports.record_store = store.clone();
    let mut worker = Worker::new(ports, runner, sources, limits).unwrap();
    let (mut turns, mut ends) = (vec![], vec![]);
    for _ in 0..12 {
        match worker.pass().did {
            PassKind::Relayed(turn) => turns.push(turn),
            PassKind::Ended(cause) => ends.push(cause),
            _ => {}
        }
    }
    (locked(&got).clone(), turns, ends)
}

/// A run of one task beside a leased writer of its finding makes the request `ask` about the operation that both
/// name, and then asks for a send of its own, which is held where the run's task then has both facts. `rows` gives
/// whose that operation is and its state: as the run starts, and then behind each later look. A peer moves the row
/// of the run's task ahead of its commits: for a `slow` row ahead of seven, for a `contended` one of eight behind the
/// first, and for a `raised` one of eight, where it also stores the private fact. A `revoked` row costs the run its
/// home read, and a `full` one has no version left for a takeover. The answer holds the operation's id, the first
/// reply, whether its request reached a send's mark, and the run's gets of the operation.
fn told_over(ask: RunRequest, rows: &[Row]) -> (OperationId, Seen, bool, usize) {
    let rig = Rig::new();
    let late = rows.len() > 1 && matches!(ask, RunRequest::RequestEffect(_));
    let apart = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let grant = |reads: &[_]| Record::Scope(rig.scope_record(rig.scope, None, reads));
    rig.put(grant(&[rig.scope, apart]));
    let (reader, [writer]) = of_one_finding(&rig, [(false, !late)]);
    let stored = sent_by(&rig, &writer, "comment");
    let (id, key) = (stored.id, Key::Operation(stored.id));
    let moved = |&(whose, state): &Row| {
        let mut row = stored.clone();
        row.state = state;
        row.receipt = row.receipt.filter(|_| state == OperationState::Confirmed);
        if whose.starts_with("own") {
            row.task = reader;
        } else if whose == "absent" {
            row.task = TaskId::mint(rig.at(), rig.draw()).unwrap();
        }
        if whose.contains("other") {
            row.payload_hash = ContentHash::of(b"other");
        }
        if whose.ends_with("apart") {
            row.compartment = CompartmentId::of(apart);
        }
        Record::Operation(row)
    };
    rig.put(moved(&rows[0]));
    let (first, store) = (rows[0].0, Hooked::over(rig.worker_store()));
    if late {
        let raise = altered(&rig, writer.task, |task| task.read_private = true);
        store.after_get(key.clone(), raise);
    }
    for row in &rows[1..] {
        let revoked = row.0.ends_with("revoked").then(|| grant(&[]));
        let puts = [Some(moved(row)), revoked].map(|row| row.map(|row| peer_put(&rig, row)));
        store.after_get(key.clone(), move || {
            puts.into_iter().flatten().for_each(|put| put())
        });
    }
    if first.ends_with("full") {
        (0..30).for_each(|_| rig.put(moved(&rows[0])));
        store.cap(rig.row(&key).version() + 3);
    }
    let (raised, spare) = (first == "own, raised", first == "contended");
    let count = 7 * usize::from(first == "slow") + 8 * usize::from(raised || spare);
    let bump = |_| altered(&rig, reader, move |task| task.read_private |= raised);
    let mut bumps: Vec<Hook> = (0..count).map(bump).collect();
    bumps.extend(spare.then(|| Box::new(|| {}) as Hook));
    let hooked = store.clone();
    let arm = move || bumps.into_iter().for_each(|put| hooked.before_commit(put));
    let own = id_of(&rig, "label", reader, rig.task(reader).0.serves);
    let asks = vec![ask, RunRequest::RequestEffect(of_kind("label"))];
    let (got, turns, _) = relayed((&rig, &store), reader, asks, arm);
    let clean = store.commit_attempts().iter().all(Result::is_ok);
    assert!(clean || rows.len() > 1 || count > 0, "{rows:?} conflicts");
    let (reply, (facts, state)) = got.first().expect("a first reply").clone();
    let (held, done) = (facts == (true, true), state == TaskState::Done);
    let publish = held.then_some(KernelError::Denied(DenialKind::Publish));
    let next = match &publish {
        Some(_) => RunReply::Refused(RunRefusal::Denied),
        None => RunReply::Effect(own, OperationState::Confirmed),
    };
    let second = got.get(1).map(|(reply, _)| (reply, &turns[1].refused));
    assert_eq!(second, (!done).then_some((&next, &publish)), "{rows:?}");
    let told = matches!(reply, RunReply::Effect(..));
    let mine = told && rows.last() == Some(&("own", OperationState::Intended));
    let mut sends = Vec::from_iter(mine.then_some(("deliver", id)));
    sends.extend((!held && !done).then_some(("deliver", own)));
    let log = rig.destination.log();
    let sent = log[1..].iter().map(|call| (call.verb, call.operation));
    assert!(sent.eq(sends), "{rows:?}: {log:?}");
    let marked = turns.first().is_some_and(|turn| turn.dispatched);
    (id, (reply, (facts, state)), marked, store.reads(&key))
}

#[test]
fn a_run_is_told_of_another_task_s_operation_behind_that_task_s_facts() {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    use RunRefusal::{Busy, Denied, Invalid, OutcomeUnknown, WrongTask};
    let [sent, absent, revoked, apart, mine] =
        ["theirs", "absent", "revoked", "apart", "own"].map(|whose| (whose, Confirmed));
    let [own, theirs, full, lost] =
        ["own", "theirs", "full", "own, apart"].map(|whose| (whose, Intended));
    let [unknown, flying, failed] = [Unknown, Dispatched, Failed].map(|state| ("theirs", state));
    // The last column says whether the run's request reached the mark of a send.
    for (rows, told, held, marked) in [
        (vec![sent], Ok(Confirmed), true, false),
        (vec![failed], Ok(Failed), true, false),
        (vec![unknown], Ok(Unknown), true, false),
        (vec![flying], Err(WrongTask), true, true),
        (vec![absent], Err(Denied), false, false),
        (vec![full], Err(Invalid), true, false),
        (vec![mine], Ok(Confirmed), false, false),
        (vec![sent, revoked], Err(Denied), false, false),
        (vec![full, sent], Ok(Confirmed), true, false),
        (vec![full, mine], Ok(Confirmed), false, false),
        (vec![unknown, sent], Ok(Confirmed), true, false),
        (vec![unknown, flying], Err(WrongTask), true, true),
        (vec![unknown, own], Ok(Confirmed), false, true),
        (vec![sent, apart], Err(WrongTask), false, false),
        (vec![sent; 40], Err(Busy), false, false),
        (vec![own, theirs], Err(WrongTask), true, true),
        (vec![own, theirs, own], Err(OutcomeUnknown), false, true),
        (vec![own, theirs, sent], Ok(Confirmed), true, true),
        (vec![own, theirs, apart], Err(WrongTask), false, true),
        (vec![own, lost], Err(WrongTask), false, true),
    ] {
        let ask = RunRequest::RequestEffect(comment(b"x"));
        let (id, got, mark, _) = told_over(ask, &rows);
        let told = told.map_or_else(RunReply::Refused, |state| RunReply::Effect(id, state));
        let want = (told, ((true, held), TaskState::Running));
        assert_eq!((got, mark), (want, marked), "{rows:?}");
    }
}

#[test]
fn a_finish_serves_the_row_of_another_task_that_it_names_ahead_of_its_judgment() {
    use OperationState::{Confirmed, Intended, Unknown};
    use RunRefusal::{Busy, Denied, Invalid, OutcomeUnknown};
    use StepEnd::{Continue, Finish};
    let [sent, own, absent, revoked] =
        ["theirs", "own", "absent", "revoked"].map(|whose| (whose, Confirmed));
    let [apart, contended, slow, raised] =
        ["apart", "contended", "slow", "own, raised"].map(|whose| (whose, Confirmed));
    let [theirs, full, own_full, taken] =
        ["theirs", "full", "own, other, full", "own, revoked"].map(|whose| (whose, Intended));
    let unknown = ("theirs", Unknown);
    let step = |waits, named, then| {
        let id = CorrelationId::mint(Timestamp::from_millis(START), 1 << 40).unwrap();
        let waits = vec![wait_on(id, START + LEASE_TERM_MS); waits];
        RunRequest::CommitStep(Step::new(vec![], waits, vec![comment(b"x"); named], then))
    };
    for (rows, waits, then, refused, held) in [
        (vec![sent], 0, Finish, None, true),
        (vec![slow], 0, Finish, None, true),
        (vec![("slow", Unknown)], 0, Finish, Some(Invalid), true),
        (vec![unknown], 0, Finish, Some(Invalid), true),
        (vec![unknown, sent], 0, Finish, None, true),
        (vec![apart], 0, Finish, Some(Invalid), false),
        (vec![absent], 0, Finish, Some(Denied), false),
        (vec![sent, revoked], 0, Finish, Some(Denied), false),
        (vec![theirs, taken], 0, Finish, Some(Invalid), false),
        (vec![own], 0, Finish, None, false),
        (vec![raised], 0, Finish, Some(Busy), true),
        (vec![sent, apart], 0, Finish, Some(Invalid), false),
        (vec![sent; 40], 0, Finish, Some(Busy), false),
        (vec![contended], 0, Finish, Some(OutcomeUnknown), true),
        (vec![sent], 1, Finish, Some(Invalid), false),
        (vec![absent], 1, Finish, Some(Invalid), false),
        (vec![sent], 0, Continue, None, false),
        (vec![full], 0, Continue, Some(Invalid), true),
        (vec![full, sent], 0, Continue, None, false),
        (vec![own_full], 0, Continue, Some(Invalid), false),
    ] {
        let (_, got, ..) = told_over(step(waits, 1, then), &rows);
        let done = then == Finish && refused.is_none();
        let told = refused.map_or(RunReply::Stepped, RunReply::Refused);
        let state = [TaskState::Running, TaskState::Done][usize::from(done)];
        let want = (told, ((true, held), state));
        assert_eq!(got, want, "{rows:?} {then:?}, {waits} open waits");
    }
    let gets = |ask, row| told_over(ask, &[row]).3;
    let finish = |named| step(0, named, Finish);
    assert_eq!(gets(finish(3), sent), gets(finish(1), sent));
    // A row of the run's own is loaded as often as the default branch loads it.
    let ask = || RunRequest::RequestEffect(comment(b"x"));
    assert_eq!([gets(ask(), own), gets(ask(), own_full)], [2, 2]);
    let goes_on = step(0, 1, Continue);
    assert_eq!([gets(finish(1), own), gets(goes_on, own_full)], [1, 1]);
}

/// The finishing step that names an effect of each of `kinds`.
fn finish_of(kinds: &[&str]) -> Vec<RunRequest> {
    let effects = kinds.iter().map(|kind| of_kind(kind)).collect();
    let step = Step::new(vec![], vec![], effects, StepEnd::Finish);
    vec![RunRequest::CommitStep(step)]
}

#[test]
fn a_finish_takes_the_facts_of_two_rows_in_the_order_of_its_step() {
    use RunRefusal::{Denied, Invalid};
    use TaskState::{Done, Running};
    let refused = RunReply::Refused;
    let [one, two] = ["comment", "label"];
    for (kinds, orphan, facts) in [
        ([one, two], false, (true, true)),
        ([two, one], false, (true, true)),
        ([one, two], true, (true, false)),
        ([two, one], true, (false, false)),
    ] {
        let rig = Rig::new();
        let (reader, writers) = of_one_finding(&rig, [(true, false), (false, true)]);
        altered(&rig, reader, |task| task.exposed = false)();
        sent_by(&rig, &writers[0], one);
        let mut row = sent_by(&rig, &writers[1], two);
        if orphan {
            row.task = TaskId::mint(rig.at(), rig.draw()).unwrap();
            rig.put(Record::Operation(row));
        }
        let store = Hooked::over(rig.worker_store());
        let (got, ..) = relayed((&rig, &store), reader, finish_of(&kinds), || {});
        let wants = [(RunReply::Stepped, Done), (refused(Denied), Running)];
        let (reply, state) = wants[usize::from(orphan)].clone();
        assert_eq!(
            got,
            [(reply, (facts, state))],
            "{kinds:?}, orphan: {orphan}"
        );
    }
    // An operation that is absent at its one load proves nothing, also where a peer stores it right behind.
    let rig = Rig::new();
    let (reader, [writer]) = of_one_finding(&rig, [(false, true)]);
    let mut late = sent_by(&rig, &writer, one);
    late.id = id_of(&rig, two, reader, rig.task(reader).0.serves);
    let (store, key) = (Hooked::over(rig.worker_store()), Key::Operation(late.id));
    store.after_get(key.clone(), peer_put(&rig, Record::Operation(late)));
    let (got, ..) = relayed((&rig, &store), reader, finish_of(&[two]), || {});
    assert_eq!(got, [(refused(Invalid), ((true, false), Running))]);
    assert_eq!(store.reads(&key), 1);
}

#[test]
fn a_failed_read_of_a_finish_ends_its_run_as_unsettled() {
    for moved in [false, true] {
        let rig = Rig::new();
        let (reader, [writer]) = of_one_finding(&rig, [(false, true)]);
        let row = Record::Operation(sent_by(&rig, &writer, "comment"));
        let Serves::Finding(finding) = rig.task(reader).0.serves else {
            panic!("the reader serves a finding");
        };
        let store = Hooked::over(rig.worker_store());
        let (hooked, put) = (store.clone(), peer_put(&rig, row));
        let arm = move || {
            let failed = PortErrorKind::Unavailable;
            if moved {
                // The third indexed read of the finish fails, and the operation's row moves just ahead of it.
                hooked.before_read(put);
                (0..2).for_each(|_| hooked.before_read(|| {}));
                hooked.fail_read_of(IndexEntry::OwnerLinkTo(finding), failed);
            } else {
                hooked.fail_get_of(Key::Task(reader), failed);
            }
        };
        let (got, _, ends) = relayed((&rig, &store), reader, finish_of(&["comment"]), arm);
        assert_eq!((got, ends), (vec![], vec![EndCause::Unsettled]), "{moved}");
        let state = rig.task(reader).0.state;
        assert_eq!((state, store.ran().read_faults), (TaskState::Running, 1));
    }
}

#[test]
fn a_request_is_answered_by_the_operation_that_its_own_plan_named() {
    let ask = || vec![RunRequest::RequestEffect(comment(b"x"))];
    // The task's finding moves between the relay's load of the task and the verb's.
    let rig = Rig::new();
    let (reader, [writer]) = of_one_finding(&rig, [(false, true)]);
    let id = rig.kernel.request_effect(&writer, comment(b"old")).unwrap();
    let mut row = rig.operation(id);
    row.task = reader;
    rig.put(Record::Operation(row));
    let serves = Serves::Finding(SubjectId::mint(rig.at(), rig.draw()).unwrap());
    let named = id_of(&rig, "comment", reader, serves);
    let store = Hooked::over(rig.worker_store());
    let moves = altered(&rig, reader, move |task| task.serves = serves);
    let hooked = store.clone();
    let arm = move || hooked.after_get(Key::Task(reader), moves);
    let (got, ..) = relayed((&rig, &store), reader, ask(), arm);
    assert_eq!(got[0].0, RunReply::Effect(named, OperationState::Confirmed));
    let log = rig.destination.log();
    assert!(log.iter().map(|call| call.operation).eq([named]), "{log:?}");

    // Another task holds the operation, settled, right behind the commit of the run's own intent.
    let rig = Rig::new();
    let (reader, [writer]) = of_one_finding(&rig, [(false, true)]);
    let theirs = sent_by(&rig, &writer, "comment");
    let (id, mut open) = (theirs.id, theirs.clone());
    (open.state, open.receipt) = (OperationState::Intended, None);
    rig.put(Record::Operation(open));
    let store = Hooked::over(rig.worker_store());
    let mut put = Some(peer_put(&rig, Record::Operation(theirs)));
    store.record_commits(move |made| {
        let mut puts = made.puts().iter();
        let stores = puts.any(|put| put.key() == Key::Operation(id));
        put.take_if(|_| stores).into_iter().for_each(|put| put());
    });
    let (got, turns, _) = relayed((&rig, &store), reader, ask(), || {});
    let told = RunReply::Effect(id, OperationState::Confirmed);
    assert_eq!(got, [(told, ((true, true), TaskState::Running))]);
    assert!(turns[0].dispatched);
}

#[test]
fn a_cancel_ends_a_run_that_names_another_task_s_operation_in_flight() {
    let rig = Rig::new();
    let (reader, [writer]) = of_one_finding(&rig, [(true, false)]);
    let mut row = sent_by(&rig, &writer, "comment");
    (row.state, row.receipt) = (OperationState::Dispatched, None);
    let (key, store) = (Key::Operation(row.id), Hooked::over(rig.worker_store()));
    rig.put(Record::Operation(row));
    // The relay loads the row behind the last look that the verb's plan takes at the task.
    let other = rig.other_worker();
    store.after_get(key.clone(), || {});
    store.after_get(key, move || other.cancel_task(reader).unwrap());
    let ask = vec![RunRequest::RequestEffect(comment(b"x"))];
    let (got, _, ends) = relayed((&rig, &store), reader, ask, || {});
    assert_eq!((got, ends), (vec![], vec![EndCause::Cancelled]));
    assert_eq!(store.ran().after_get, 2);
}
