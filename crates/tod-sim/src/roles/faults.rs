//! Role and slot behavior under deterministic port faults.

use std::sync::Arc;

use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{
    DeliveryId, DeliveryKey, FencingToken, Key, OperationState, TaskId, TaskState, Timestamp,
};
use tod_core::verbs::Lease;
use tod_kernel::KernelError;

use crate::ports::scripted::Seen;
use crate::ports::{Grant, Method, Verb};
use crate::roles::fixture::{
    always, another, before_calls, claims, marks, methods_since, operation_and_log, past, planned,
    send_request, starts, step_and_dispatch, step_to, written,
};
use crate::roles::intake::PUMP;
use crate::roles::{CLAIM, Did, Role, RowState, claim, fenced, finish, rows};
use crate::world::testing::{A, B, Rig, START, arrival, put_again, rig, source, to};

/// The zero-based offset of slot `A`'s first `method` call in a reference rig, counted among `A`'s port calls
/// from the verb that `run` makes. `run` sets up the reference rig, takes `before_calls` of slot `A` just ahead
/// of the verb, runs the verb and returns that count. A caller adds the judged rig's own `before_calls` to place
/// a grant.
///
/// # Panics
///
/// Where the verb makes no `method` call.
pub(crate) fn call_offset(
    method: Method,
    run: impl FnOnce(&Rig, &mut crate::slot::SlotContext) -> u32,
) -> u32 {
    let reference = rig();
    let mut slot = reference.slot(A, 0);
    let first = run(&reference, &mut slot);
    offset_in(&reference, first, method)
}

/// The zero-based offset of slot `A`'s first `method` call in `rig` among `A`'s port calls from its call
/// ordinal `first` on.
///
/// # Panics
///
/// Where slot `A` makes no `method` call from `first` on.
fn offset_in(rig: &Rig, first: u32, method: Method) -> u32 {
    let offset = methods_since(rig, A, first).position(|called| called == method);
    let offset = offset.unwrap_or_else(|| panic!("the verb makes a {method:?} call"));
    u32::try_from(offset).expect("a small count")
}

pub(crate) fn grant_delivery(target: &Rig, grant: Grant) {
    let offset = call_offset(Method::Deliver, |reference, slot| {
        let (work, task) = planned(reference, slot);
        assert_eq!(claim(slot, &work), Ok(Did::Acted));
        let start = before_calls(reference, A);
        assert_eq!(
            step_and_dispatch(reference, slot, task, &work.tasks[0].rows[0]),
            OperationState::Confirmed
        );
        start
    });
    let at = before_calls(target, A) + offset;
    let engine = Arc::downgrade(&target.engine);
    target.engine.nest(A, at, move || {
        let seen = engine.upgrade().expect("the rig is running").seen();
        assert!(
            matches!(seen.last(), Some(Seen::Before(A, call)) if call.method == Method::Deliver)
        );
    });
    target.engine.grant(A, at, grant);
}

#[test]
fn a_task_whose_only_open_row_is_unknown_with_no_write_is_not_claimed_until_a_write_lands() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, _) = planned(&rig, &mut slot);
    claim(&mut slot, &work).expect("a claim");
    let task = slot.lease().expect("a lease").task;
    let expiry = slot.lease().expect("a lease").expires_at;
    grant_delivery(&rig, Grant::FailBefore);
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    let snapshot = rig.shared.world.snapshot();
    let (id, log) = operation_and_log(&snapshot, task, &work.tasks[0].rows[0]);
    assert_eq!(
        log.sends,
        [id],
        "a dropped request: one send, of the operation"
    );
    assert!(log.writes.is_empty(), "a dropped request holds no write");
    assert_eq!(
        finish(&mut slot, &work),
        Ok(Did::Acted),
        "the passed row bars the finish, and the slot sets the blocked task aside"
    );
    assert!(slot.lease().is_none());
    assert_eq!(finish(&mut slot, &work), Ok(Did::Idle));
    assert_eq!(claim(&mut slot, &work), Ok(Did::Idle), "no candidate");
    let mut other = rig.slot(B, 0);
    rig.shared.world.move_store(past(expiry));
    assert_eq!(claim(&mut other, &work), Ok(Did::Idle));
    assert_eq!(claim(&mut slot, &work), Ok(Did::Idle));
    assert_eq!(starts(&rig, B, claims) + starts(&rig, A, claims), 1);
    let snapshot = rig.shared.world.snapshot();
    let held = snapshot.task(task).expect("the task");
    assert_eq!(
        held.state,
        TaskState::Running,
        "the blocked task stays unfinished"
    );
    let finishes =
        |verb: &Verb| matches!(verb, Verb::CommitStep { handled, .. } if handled.is_empty());
    assert_eq!(starts(&rig, A, finishes), 0);
    let payload = b"x";
    let operation = snapshot.operation(id).expect("the operation");
    assert_eq!(
        operation.payload_hash,
        tod_core::records::ContentHash::of(payload),
        "the late write carries the stored payload"
    );
    let destination = rig.shared.world.host().destination();
    tod_core::ports::destination::Destination::deliver(destination, operation, payload)
        .expect("a held write lands at the destination");
    assert_eq!(
        claim(&mut other, &work),
        Ok(Did::Acted),
        "a held write makes the set-aside task a candidate again"
    );
    assert_eq!(other.lease().map(|lease| lease.task), Some(task));
    let confirmed = other.call(Verb::Reconcile(id), None, |kernel| kernel.reconcile(id));
    assert_eq!(
        confirmed,
        Ok(OperationState::Confirmed),
        "a lookup finds the held write"
    );
    assert_eq!(finish(&mut other, &work), Ok(Did::Acted));
    let done = rig
        .shared
        .world
        .snapshot()
        .task(task)
        .map(|held| held.state);
    assert_eq!(done, Some(TaskState::Done));
}

#[test]
fn a_slot_that_set_a_blocked_task_aside_claims_other_work() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (first, blocked) = planned(&rig, &mut slot);
    rig.shared.world.push(0, arrival("k2"));
    let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
        kernel.intake(&source(0), 1)
    });
    let event = taken.expect("an intake").stored[0];
    let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
    let ready = bound.expect("a bind").expect("a new task");
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("k2").expect("a valid key"));
    let second = PlannedTask::new(vec![Row::new(delivery, RowKind::Effect(to(1)))], false);
    let work = ExpectedWork::new(vec![first.tasks[0].clone(), second]);
    assert_eq!(claim(&mut slot, &first), Ok(Did::Acted));
    assert_eq!(slot.lease().map(|lease| lease.task), Some(blocked));
    assert_eq!(rig.decisions(), [(A, CLAIM, 1 << 32)]);
    grant_delivery(&rig, Grant::FailBefore);
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, blocked, &first.tasks[0].rows[0]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
    assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
    assert_eq!(slot.lease().map(|lease| lease.task), Some(ready));
    let last = rig.decisions().last().copied();
    assert_eq!(
        last,
        Some((A, CLAIM, (1 << 32) | 1)),
        "one candidate, plan ordinal 1"
    );
}

#[test]
fn an_unknown_operation_with_a_write_held_leaves_its_task_claimable() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, task) = planned(&rig, &mut slot);
    claim(&mut slot, &work).expect("a claim");
    grant_delivery(&rig, Grant::ApplyAndFail);
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    let snapshot = rig.shared.world.snapshot();
    let (operation, log) = operation_and_log(&snapshot, task, &work.tasks[0].rows[0]);
    assert_eq!(
        log.sends,
        [operation],
        "a lost answer: one send, of the operation"
    );
    assert_eq!(
        written(log),
        [operation],
        "a lost answer: the operation's write alone is held"
    );
    let again = fenced(&mut slot, Verb::Dispatch(operation), |kernel, lease| {
        kernel.dispatch(lease, operation)
    });
    assert_eq!(again, Some(Err(KernelError::OutcomeUnknown)));
    assert!(
        slot.lease().is_some(),
        "OutcomeUnknown keeps the lease value"
    );
    let expiry = slot.lease().expect("a lease").expires_at;
    rig.shared.world.move_store(past(expiry));
    let mut other = rig.slot(B, 0);
    assert_eq!(claim(&mut other, &work), Ok(Did::Acted));
    assert_eq!(other.lease().map(|lease| lease.task), Some(task));
}

#[test]
fn an_unavailable_answer_keeps_the_lease_value() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, _) = planned(&rig, &mut slot);
    claim(&mut slot, &work).expect("a claim");
    let calls = rig
        .engine
        .seen()
        .iter()
        .filter(|entry| matches!(entry, Seen::Before(A, _)))
        .count();
    rig.engine.grant(
        A,
        u32::try_from(calls).expect("a small count"),
        Grant::FailBefore,
    );
    let verb = Verb::RequestEffect(to(0));
    let failed = fenced(&mut slot, verb, |kernel, lease| {
        kernel.request_effect(lease, send_request())
    });
    assert_eq!(failed, Some(Err(KernelError::Unavailable)));
    assert!(slot.lease().is_some());
}

/// A claim's commit and an intake's commit each apply under an apply-and-fail grant and answer `Unavailable`.
/// The slot keeps no lease value from the claim and the store holds the claim's lease, and since the applied
/// commit moved the state, the claim's attempt is not held in the memory. The intake's applied commit stores
/// the delivery once, and the reference kernel's intake leaves the acknowledgement behind, with no `Ack` call.
#[test]
fn a_claim_and_an_intake_whose_commits_applied_answer_unavailable() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, task) = planned(&rig, &mut slot);
    let claim_at = call_offset(Method::Commit, |reference, slot| {
        let (work, _) = planned(reference, slot);
        let start = before_calls(reference, A);
        claim(slot, &work).expect("a claim");
        start
    });
    rig.engine
        .grant(A, before_calls(&rig, A) + claim_at, Grant::ApplyAndFail);
    assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
    assert!(
        slot.lease().is_none(),
        "an Unavailable claim gives no lease value"
    );
    let held = rig
        .shared
        .world
        .snapshot()
        .task(task)
        .cloned()
        .expect("the task");
    assert_eq!(
        held.lease_holder,
        Some(slot.worker()),
        "the claim's commit applied"
    );
    assert!(
        !slot.tried(crate::slot::Attempt("claim", 0, 0)),
        "the applied commit moved the state"
    );
    let direct = crate::world::testing::rig();
    let mut caller = direct.slot(A, 0);
    let (_, unclaimed) = planned(&direct, &mut caller);
    direct
        .engine
        .grant(A, before_calls(&direct, A) + claim_at, Grant::ApplyAndFail);
    let answer = caller.call(Verb::Claim(unclaimed), None, |kernel| {
        kernel.claim(unclaimed)
    });
    assert_eq!(
        answer.map(|_| ()),
        Err(KernelError::Unavailable),
        "the claim verb answers Unavailable over its applied commit"
    );
    assert!(
        direct.engine.unused().is_empty(),
        "the grant met the claim's commit"
    );
    let holder = direct
        .shared
        .world
        .snapshot()
        .task(unclaimed)
        .and_then(|held| held.lease_holder);
    assert_eq!(holder, Some(caller.worker()), "the claim's commit applied");
    let intake_at = call_offset(Method::Commit, |reference, slot| {
        reference.shared.world.push(0, arrival("k9"));
        let start = before_calls(reference, A);
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        taken.expect("an intake");
        start
    });
    rig.shared.world.push(0, arrival("k9"));
    let first = before_calls(&rig, A);
    rig.engine.grant(A, first + intake_at, Grant::ApplyAndFail);
    let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
        kernel.intake(&source(0), 1)
    });
    assert_eq!(taken.map(|_| ()), Err(KernelError::Unavailable));
    assert!(rig.engine.unused().is_empty(), "both grants were used");
    let stored = rig.shared.world.snapshot();
    let k9 = DeliveryId::new(source(0), DeliveryKey::new("k9").expect("a valid key"));
    let count = stored
        .events()
        .filter(|event| event.delivery_id == k9)
        .count();
    assert_eq!(count, 1, "the intake's commit applied and stored k9 once");
    let log = &stored.sources()[&source(0)];
    assert_eq!(
        (log.stored, log.acked),
        (2, 1),
        "the reference kernel's intake stops ahead of its acknowledgement"
    );
    let acks = methods_since(&rig, A, first)
        .filter(|method| *method == Method::Ack)
        .count();
    assert_eq!(acks, 0, "the faulted intake makes no Ack call");
}

/// A pump step whose intake commit applies and answers `Unavailable` stores the delivery and leaves the
/// acknowledgement behind. The applied commit moved the state, so the pump's attempt is not held, and the same
/// slot's next step, with nothing between, acknowledges the stored position without storing the delivery again.
#[test]
fn a_pump_step_whose_intake_commit_applied_acknowledges_at_its_next_step() {
    let intake_at = call_offset(Method::Commit, |reference, slot| {
        reference.shared.world.push(0, arrival("k9"));
        let start = before_calls(reference, A);
        assert_eq!(always().step(slot), Ok(Did::Acted));
        start
    });
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    rig.shared.world.push(0, arrival("k9"));
    let mut pump = always();
    let first = before_calls(&rig, A);
    rig.engine.grant(A, first + intake_at, Grant::ApplyAndFail);
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    assert!(rig.engine.unused().is_empty(), "the grant was used");
    let log = |rig: &Rig| rig.shared.world.snapshot().sources()[&source(0)].clone();
    assert_eq!(
        (log(&rig).stored, log(&rig).acked),
        (1, 0),
        "the applied commit stored the delivery and the acknowledgement stayed behind"
    );
    assert!(
        !slot.tried(crate::slot::Attempt("pump", 0, 0)),
        "the applied commit moved the state"
    );
    let k9 = DeliveryId::new(source(0), DeliveryKey::new("k9").expect("a valid key"));
    let rows_of = |rig: &Rig| {
        let snapshot = rig.shared.world.snapshot();
        let rows = snapshot.records().values().filter(|held| {
            matches!(held.record(), tod_core::ports::record_store::Record::Event(event) if event.delivery_id == k9)
        });
        rows.cloned().collect::<Vec<_>>()
    };
    let stored = rows_of(&rig);
    assert_eq!(stored.len(), 1, "one event of k9 at the fault");
    let next = before_calls(&rig, A);
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    assert!(
        methods_since(&rig, A, next).any(|method| method == Method::Ack),
        "the next step acknowledges"
    );
    assert_eq!((log(&rig).stored, log(&rig).acked), (1, 1));
    assert_eq!(
        rows_of(&rig),
        stored,
        "the recovery leaves k9's one stored event as it was"
    );
}

#[test]
fn a_task_with_a_passed_row_and_an_open_row_stays_claimable_by_its_first_row() {
    let rig = rig();
    let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
    let (one, task) = planned(&rig, &mut first);
    let unread = DeliveryId::new(source(0), DeliveryKey::new("k9").expect("a valid key"));
    let mut both = one.tasks[0].rows.clone();
    both.push(Row::new(unread, RowKind::Effect(to(1))));
    let work = ExpectedWork::new(vec![PlannedTask::new(both, false)]);
    claim(&mut first, &work).expect("a claim");
    grant_delivery(&rig, Grant::FailBefore);
    assert_eq!(
        step_and_dispatch(&rig, &mut first, task, &one.tasks[0].rows[0]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    let snapshot = rig.shared.world.snapshot();
    let held = snapshot.task(task).expect("the task");
    assert_eq!(
        rows(&snapshot, held, &work.tasks[0]),
        [RowState::Passed, RowState::Open]
    );
    assert_eq!(
        finish(&mut first, &work),
        Ok(Did::Idle),
        "an open row: the task is neither finished nor set aside"
    );
    assert!(first.lease().is_some());
    let expiry = first.lease().expect("a lease").expires_at;
    rig.shared.world.move_store(past(expiry));
    assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
    assert_eq!(second.lease().map(|lease| lease.task), Some(task));
}

/// A task of two rows, the second arrival naming the task: the first row closes, the second passes behind
/// a dropped request. The holder sets the task aside, and no slot claims it.
#[test]
fn a_two_row_task_whose_open_row_is_passed_is_set_aside_and_not_claimed() {
    let rig = rig();
    let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
    let (one, task) = planned(&rig, &mut first);
    rig.shared.world.push(0, arrival("k2").with_task(task));
    let taken = first.call(Verb::Intake(source(0)), None, |kernel| {
        kernel.intake(&source(0), 1)
    });
    assert_eq!(taken.expect("an intake").stored.len(), 1);
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("k2").expect("a valid key"));
    let mut both = one.tasks[0].rows.clone();
    both.push(Row::new(delivery, RowKind::Effect(to(1))));
    let work = ExpectedWork::new(vec![PlannedTask::new(both, false)]);
    claim(&mut first, &work).expect("a claim");
    let expiry = first.lease().expect("a lease").expires_at;
    assert_eq!(
        step_and_dispatch(&rig, &mut first, task, &one.tasks[0].rows[0]),
        OperationState::Confirmed
    );
    let snapshot = rig.shared.world.snapshot();
    let held = snapshot.task(task).expect("the task");
    assert_eq!(
        rows(&snapshot, held, &work.tasks[0]),
        [RowState::Closed, RowState::Open]
    );
    assert_eq!(
        finish(&mut first, &work),
        Ok(Did::Idle),
        "no finish over the open second row"
    );
    assert!(first.lease().is_some());
    grant_delivery(&rig, Grant::FailBefore);
    assert_eq!(
        step_and_dispatch(&rig, &mut first, task, &work.tasks[0].rows[1]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    let snapshot = rig.shared.world.snapshot();
    let held = snapshot.task(task).expect("the task");
    assert_eq!(
        rows(&snapshot, held, &work.tasks[0]),
        [RowState::Closed, RowState::Passed]
    );
    assert_eq!(finish(&mut first, &work), Ok(Did::Acted), "set aside");
    assert!(first.lease().is_none());
    rig.shared.world.move_store(past(expiry));
    assert_eq!(claim(&mut second, &work), Ok(Did::Idle));
    assert_eq!(claim(&mut first, &work), Ok(Did::Idle));
    assert_eq!(starts(&rig, A, claims) + starts(&rig, B, claims), 1);
    let state = rig
        .shared
        .world
        .snapshot()
        .task(task)
        .map(|held| held.state);
    assert_eq!(state, Some(TaskState::Running), "the task is not finished");
}

#[test]
fn a_write_with_the_same_id_at_another_destination_leaves_the_row_passed() {
    use tod_core::ports::destination::Destination;

    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, task) = planned(&rig, &mut slot);
    assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
    grant_delivery(&rig, Grant::FailBefore);
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
        OperationState::Unknown
    );

    let world = &rig.shared.world;
    let mut other = world
        .task_operations(task)
        .pop()
        .expect("the stored operation");
    assert_eq!(other.destination, to(0));
    other.destination = to(1);
    world
        .host()
        .destination()
        .deliver(&other, b"x")
        .expect("a held write");
    let snapshot = world.snapshot();
    assert_eq!(
        snapshot.destinations()[&to(1)].writes[0].operation,
        other.id
    );
    assert_eq!(
        rows(&snapshot, snapshot.task(task).unwrap(), &work.tasks[0]),
        [RowState::Passed]
    );
    assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
    assert!(slot.lease().is_none());
    assert_eq!(world.task(task).unwrap().state, TaskState::Running);
}

#[test]
fn holds_write_answers_false_for_another_operation_s_write_at_the_same_destination() {
    use tod_core::ports::destination::Destination;
    use tod_core::records::{EffectKind, OperationId, Serves};

    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, task) = planned(&rig, &mut slot);
    assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
    let id = step_to(&rig, &mut slot, task, &work.tasks[0].rows[0]);
    let world = &rig.shared.world;
    let intent = world
        .task_operations(task)
        .pop()
        .expect("the stored operation");
    assert_eq!((intent.id, &intent.destination), (id, &to(0)));
    let stranger = TaskId::mint(START, 79).expect("an id");
    let kind = EffectKind::new("send").expect("a label");
    let mut other = intent.clone();
    other.id = OperationId::derive(intent.compartment, stranger, Serves::Goal, &kind, &to(0));
    assert_ne!(other.id, id);
    let destination = world.host().destination();
    destination.deliver(&other, b"x").expect("a held write");
    let held = destination.writes(&to(0));
    let held: Vec<_> = held.iter().map(|write| write.operation_id()).collect();
    assert_eq!(held, [other.id], "the destination holds one write");
    assert!(world.holds_write(&other));
    assert!(
        !world.holds_write(&intent),
        "the write at the operation's destination carries another operation's id"
    );
}

#[test]
fn a_row_reads_the_held_write_of_its_own_destination() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (other, task) = another(&rig, &mut slot, "k2", 1);
    let work = ExpectedWork::new(vec![other]);
    claim(&mut slot, &work).expect("a claim");
    grant_delivery(&rig, Grant::ApplyAndFail);
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
        OperationState::Unknown
    );
    assert!(
        rig.engine.unused().is_empty(),
        "the delivery\'s grant was used"
    );
    let snapshot = rig.shared.world.snapshot();
    let (operation, log) = operation_and_log(&snapshot, task, &work.tasks[0].rows[0]);
    assert_eq!(log.sends, [operation], "one send, of the operation");
    assert_eq!(
        written(log),
        [operation],
        "the second destination holds the operation's write alone"
    );
    let first = &snapshot.destinations()[&to(0)];
    assert!(
        first.writes.is_empty() && first.sends.is_empty(),
        "the first destination holds no write and no send"
    );
    let held = snapshot.task(task).expect("the task");
    assert_eq!(rows(&snapshot, held, &work.tasks[0]), [RowState::Open]);
    let moved = snapshot.destinations().values().map(|log| {
        let mut log = log.clone();
        if log.destination == to(0) {
            log.writes
                .clone_from(&snapshot.destinations()[&to(1)].writes);
        } else if log.destination == to(1) {
            log.writes.clear();
        }
        log
    });
    let elsewhere = Snapshot::new(
        snapshot.at(),
        snapshot.records().values().cloned(),
        snapshot.sources().values().cloned(),
        moved,
    );
    let held = elsewhere.task(task).expect("the task");
    assert_eq!(
        rows(&elsewhere, held, &work.tasks[0]),
        [RowState::Passed],
        "a matching write at another destination is not the row's"
    );
    let stranger = TaskId::mint(START, 79).expect("an id");
    let foreign = tod_core::records::OperationId::derive(
        snapshot
            .operation(operation)
            .expect("the operation")
            .compartment,
        stranger,
        tod_core::records::Serves::Goal,
        &tod_core::records::EffectKind::new("send").expect("a label"),
        &to(1),
    );
    assert_ne!(foreign, operation);
    let relabeled = snapshot.destinations().values().map(|log| {
        let mut log = log.clone();
        for write in &mut log.writes {
            write.operation = foreign;
        }
        log
    });
    let other = Snapshot::new(
        snapshot.at(),
        snapshot.records().values().cloned(),
        snapshot.sources().values().cloned(),
        relabeled,
    );
    assert_eq!(written(&other.destinations()[&to(1)]), [foreign]);
    let held = other.task(task).expect("the task");
    assert_eq!(
        rows(&other, held, &work.tasks[0]),
        [RowState::Passed],
        "another operation's write at the row's destination is not the row's"
    );
}

/// The finish's first port call fails before it takes effect, so the finish changed nothing.
#[test]
fn a_finish_answered_unavailable_is_held_until_the_state_moves() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let (work, task) = planned(&rig, &mut slot);
    claim(&mut slot, &work).expect("a claim");
    assert_eq!(
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
        OperationState::Confirmed
    );
    rig.engine
        .grant(A, before_calls(&rig, A), Grant::FailBefore);
    assert_eq!(finish(&mut slot, &work), Ok(Did::Acted), "Unavailable");
    assert!(rig.engine.unused().is_empty(), "the finish met its grant");
    assert!(slot.lease().is_some());
    assert_eq!(finish(&mut slot, &work), Ok(Did::Idle), "held");
    let finishes =
        |verb: &Verb| matches!(verb, Verb::CommitStep { handled, .. } if handled.is_empty());
    assert_eq!(starts(&rig, A, finishes), 1);
    let later = past(rig.shared.world.store_time());
    rig.shared.world.move_store(later);
    assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
    let state = rig
        .shared
        .world
        .snapshot()
        .task(task)
        .map(|held| held.state);
    assert_eq!(state, Some(TaskState::Done));
    assert_eq!(starts(&rig, A, finishes), 2);
}

/// A twin rig gives the ordinal of the finish's commit among the slot's port calls. In the judged rig that
/// commit applies and answers `Unavailable`, the duplicate form of a commit.
#[test]
fn a_finish_that_applied_and_answered_unavailable_is_set_aside_at_the_next_step() {
    let ready = || {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
            OperationState::Confirmed
        );
        (rig, slot, work, task)
    };
    let offset = {
        let (twin, mut slot, work, _) = ready();
        let first = before_calls(&twin, A);
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        offset_in(&twin, first, Method::Commit)
    };
    let (rig, mut slot, work, task) = ready();
    let commit = before_calls(&rig, A) + offset;
    rig.engine.grant(A, commit, Grant::ApplyAndFail);
    assert_eq!(finish(&mut slot, &work), Ok(Did::Acted), "Unavailable");
    assert!(rig.engine.unused().is_empty(), "the commit met its grant");
    assert!(
        slot.lease().is_some(),
        "an Unavailable answer keeps the lease value"
    );
    let state = rig
        .shared
        .world
        .snapshot()
        .task(task)
        .map(|held| held.state);
    assert_eq!(state, Some(TaskState::Done), "the finish applied");
    assert_eq!(
        finish(&mut slot, &work),
        Ok(Did::Acted),
        "the next step reads the task Done and sets the value aside"
    );
    assert!(slot.lease().is_none());
    assert_eq!(finish(&mut slot, &work), Ok(Did::Idle));
    let finishes =
        |verb: &Verb| matches!(verb, Verb::CommitStep { handled, .. } if handled.is_empty());
    assert_eq!(starts(&rig, A, finishes), 1, "the task is finished once");
}

/// A twin rig counts the port calls of one plan of the intake, the commit last. In the judged rig a nested
/// step ahead of each of the eight commits puts the cursor again and moves the store clock, so the intake
/// answers `Contended` over a state that moved.
#[test]
fn a_contended_intake_is_held_on_the_state_it_ended_on() {
    let plan_calls = 1 + call_offset(Method::Commit, |twin, slot| {
        twin.shared.world.push(0, arrival("a1"));
        let first = before_calls(twin, A);
        assert_eq!(always().step(slot), Ok(Did::Acted));
        first
    });
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    rig.shared.world.push(0, arrival("a1"));
    let mut pump = always();
    let first = before_calls(&rig, A);
    for plan in 0..8 {
        let world = Arc::clone(&rig.shared.world);
        let commit = first + plan_calls * plan + plan_calls - 1;
        rig.engine.nest(A, commit, move || {
            put_again(&world, &Key::SourceCursor(source(0)));
            let later = world.store_time().as_millis() + 1;
            world.move_store(Timestamp::from_millis(later));
        });
    }
    let began = slot.stamp();
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    assert!(
        rig.engine.unused().is_empty(),
        "each of the eight plans met its conflict"
    );
    assert_ne!(slot.stamp(), began, "the state moved under the intake");
    let stored = |rig: &Rig| rig.shared.world.snapshot().sources()[&source(0)].stored;
    assert_eq!(stored(&rig), 0);
    assert_eq!(
        pump.step(&mut slot),
        Ok(Did::Idle),
        "the Contended intake waits for another change"
    );
    let later = rig.shared.world.store_time().as_millis() + 1;
    rig.shared.world.move_store(Timestamp::from_millis(later));
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    assert_eq!(stored(&rig), 1);
    rig.engine.release();
}

/// The intake's second port call is the source's read. The failed read stores its failure, so the state
/// moved and the pump takes the failed source up again at once.
#[test]
fn a_read_that_failed_through_the_wrapper_is_made_again_at_the_next_step() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    rig.shared.world.push(0, arrival("a1"));
    let mut pump = always();
    rig.engine.grant(A, 1, Grant::FailBefore);
    assert_eq!(
        pump.step(&mut slot),
        Ok(Did::Acted),
        "SourceUnreadable is a refusal"
    );
    assert!(rig.engine.unused().is_empty(), "the read met its grant");
    let failed = rig.shared.world.snapshot().cursor(source(0)).cloned();
    assert!(failed.expect("the cursor").last_failure.is_some());
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    let snapshot = rig.shared.world.snapshot();
    assert_eq!(snapshot.sources()[&source(0)].stored, 1);
    let cursor = snapshot.cursor(source(0)).expect("the cursor");
    assert!(cursor.last_failure.is_none());
}

#[test]
fn a_held_source_is_left_out_and_the_other_source_is_taken() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    rig.shared.world.push(0, arrival("a1"));
    rig.shared.world.push(1, arrival("b1"));
    let mut pump = always();
    let calls = rig.engine.seen();
    let calls = calls
        .iter()
        .filter(|entry| matches!(entry, Seen::Before(A, _)));
    let next = u32::try_from(calls.count()).expect("a small count");
    rig.engine.grant(A, next, Grant::FailBefore);
    assert_eq!(
        pump.step(&mut slot),
        Ok(Did::Acted),
        "an Unavailable intake is a classified attempt"
    );
    let (_, kind, value) = rig.decisions()[0];
    assert_eq!((kind, value >> 32), (PUMP, 2), "two candidates");
    let failed = usize::try_from(value & 0xffff_ffff).expect("an ordinal");
    let other = 1 - failed;
    let stored = |rig: &Rig| {
        let snapshot = rig.shared.world.snapshot();
        [0, 1].map(|ordinal| snapshot.sources()[&source(ordinal)].stored)
    };
    assert_eq!(stored(&rig), [0, 0], "the failed read stored nothing");
    assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
    let (_, kind, value) = rig.decisions()[2];
    let lone = (1 << 32) | u64::try_from(other).expect("an ordinal");
    assert_eq!(
        (kind, value),
        (PUMP, lone),
        "the held source is no candidate"
    );
    assert_eq!(stored(&rig)[other], 1);
    assert_eq!(stored(&rig)[failed], 0);
    assert_eq!(
        pump.step(&mut slot),
        Ok(Did::Acted),
        "the other source's commit releases the held attempt"
    );
    assert_eq!(stored(&rig), [1, 1]);
    assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
    let seen = rig.engine.seen();
    let marked = seen.iter().filter_map(|entry| match entry {
        Seen::Start(_, Verb::Intake(marked), _) => Some(marked.clone()),
        _ => None,
    });
    assert_eq!(
        marked.collect::<Vec<_>>(),
        [failed, other, failed].map(source),
        "each intake's mark names the source it reads"
    );
}

#[test]
fn a_slot_reads_its_own_clock_and_a_crash_marks_it_dead_until_its_refill() {
    let rig = rig();
    let mut slot = rig.slot(A, 5_000);
    let at = |offset: i64| {
        let shifted = START.as_millis().checked_add_signed(offset);
        Timestamp::from_millis(shifted.expect("a time in range"))
    };
    assert_eq!(slot.clock(), at(5_000));
    assert!(!slot.is_dead());
    rig.engine.grant(A, 0, Grant::Crash);
    let crashed = slot.call(Verb::Intake(source(0)), None, |kernel| {
        kernel.intake(&source(0), 1)
    });
    assert!(matches!(crashed, Err(KernelError::Unavailable)));
    assert!(slot.is_dead());
    let verb = Verb::Intake(source(0));
    assert_eq!(
        marks(&rig.engine.seen()),
        [Seen::Start(A, verb.clone(), None), Seen::End(A, verb, None)],
        "a verb that returns an error has its end mark"
    );
    slot.refill(-2_000);
    assert!(!slot.is_dead(), "a fresh worker lives");
    assert_eq!(
        slot.clock(),
        at(-2_000),
        "the refill takes the offset it is given"
    );
}

#[test]
fn a_failed_probe_ends_without_an_answer() {
    let rig = rig();
    let mut slot = rig.slot(A, 0);
    let task = TaskId::mint(START, 2).expect("a time inside the id range");
    slot.keep_lease(Lease::new(task, FencingToken::INITIAL, START));
    rig.engine.grant(A, 0, Grant::FailBefore);
    let failed = slot.probe(&source(1));
    assert_eq!(failed, Err(KernelError::Unavailable));
    let verb = Verb::IntakeHealth(source(1));
    assert_eq!(
        marks(&rig.engine.seen()),
        [Seen::Start(A, verb.clone(), None), Seen::End(A, verb, None)],
        "a probe that returns an error has its end mark, with no answer"
    );
}
