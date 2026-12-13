use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{
    DeliveryId, DeliveryKey, EffectKind, OperationId, OperationState, TaskId, Timestamp,
};
use tod_core::verbs::{EffectRequest, Step, StepEnd};
use tod_kernel::KernelError;

use crate::ports::Verb;
use crate::ports::scripted::Seen;
use crate::roles::{fenced, step_verb};
use crate::slot::SlotContext;
use crate::world::testing::{Rig, arrival, source, to};

pub(crate) fn always() -> super::intake::Pump {
    super::intake::Pump {
        batch: 0..=0,
        hold: Box::new(|_| false),
    }
}

/// One planned task of one effect row at the first destination, its event stored and bound by slot `A`.
pub(crate) fn planned(rig: &Rig, slot: &mut SlotContext) -> (ExpectedWork, TaskId) {
    let (planned, task) = another(rig, slot, "k1", 0);
    (ExpectedWork::new(vec![planned]), task)
}

pub(crate) fn starts(rig: &Rig, slot: crate::ports::SlotId, of: impl Fn(&Verb) -> bool) -> usize {
    let seen = rig.engine.seen();
    let started =
        |entry: &&Seen| matches!(entry, Seen::Start(at, verb, _) if *at == slot && of(verb));
    seen.iter().filter(started).count()
}

pub(crate) fn claims(verb: &Verb) -> bool {
    matches!(verb, Verb::Claim(_))
}

/// A further planned task of one effect row at destination `ordinal`, its event of delivery `key` stored
/// and bound by `slot`.
pub(crate) fn another(
    rig: &Rig,
    slot: &mut SlotContext,
    key: &str,
    ordinal: usize,
) -> (PlannedTask, TaskId) {
    rig.shared.world.push(0, arrival(key));
    let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
        kernel.intake(&source(0), 1)
    });
    let event = taken.expect("an intake").stored[0];
    let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
    let task = bound.expect("a bind").expect("a new task");
    let delivery = DeliveryId::new(source(0), DeliveryKey::new(key).expect("a valid key"));
    let row = Row::new(delivery, RowKind::Effect(to(ordinal)));
    (PlannedTask::new(vec![row], false), task)
}

pub(crate) fn step_and_dispatch(
    rig: &Rig,
    slot: &mut SlotContext,
    task: TaskId,
    delivery: &DeliveryId,
) -> OperationState {
    step_and_dispatch_to(rig, slot, task, delivery, 0)
}

/// Steps `task` over the one pending event of the planned row's `delivery` bound to it, with one intent at
/// destination `ordinal`, and returns the intent's operation id.
pub(crate) fn step_to(
    rig: &Rig,
    slot: &mut SlotContext,
    task: TaskId,
    delivery: &DeliveryId,
    ordinal: usize,
) -> OperationId {
    let snapshot = rig.shared.world.snapshot();
    let unhandled = |event: &&tod_core::records::Event| {
        event.delivery_id == *delivery
            && event.task == Some(task)
            && event.status == tod_core::records::EventStatus::Pending
    };
    let matches: Vec<_> = snapshot.events().filter(unhandled).collect();
    assert_eq!(
        matches.len(),
        1,
        "one pending event of the row's delivery is bound to the task"
    );
    let event = matches[0].id;
    let request = EffectRequest::new(
        EffectKind::new("send").expect("a label"),
        to(ordinal),
        b"x".to_vec(),
    );
    let step = Step::new(vec![event], Vec::new(), vec![request], StepEnd::Continue);
    let verb = step_verb(&step);
    let stepped = fenced(slot, verb, |kernel, lease| kernel.commit_step(lease, step));
    assert_eq!(stepped, Some(Ok(())));
    let snapshot = rig.shared.world.snapshot();
    snapshot
        .operations()
        .find(|held| held.task == task && held.destination == to(ordinal))
        .expect("the intent")
        .id
}

pub(crate) fn step_and_dispatch_to(
    rig: &Rig,
    slot: &mut SlotContext,
    task: TaskId,
    delivery: &DeliveryId,
    ordinal: usize,
) -> OperationState {
    let operation = step_to(rig, slot, task, delivery, ordinal);
    let sent = fenced(slot, Verb::Dispatch(operation), |kernel, lease| {
        kernel.dispatch(lease, operation)
    });
    let snapshot = rig.shared.world.snapshot();
    let stored = snapshot.operations().find(|held| held.id == operation);
    let state = stored.expect("the stored operation").state;
    let held = &snapshot.destinations()[&to(ordinal)].writes;
    let written = held.iter().any(|write| write.operation == operation);
    match state {
        OperationState::Confirmed => {
            assert_eq!(sent, Some(Ok(OperationState::Confirmed)));
            assert!(written, "a confirmed send holds its write");
        }
        OperationState::Unknown => assert!(
            matches!(
                sent,
                Some(Ok(OperationState::Unknown) | Err(KernelError::OutcomeUnknown))
            ),
            "an unknown outcome answers Unknown or OutcomeUnknown: {sent:?}"
        ),
        other => panic!("a dispatch left the operation {other:?}"),
    }
    state
}

pub(crate) fn past(expiry: Timestamp) -> Timestamp {
    Timestamp::from_millis(expiry.as_millis() + 1)
}

pub(crate) fn send_request() -> EffectRequest {
    EffectRequest::new(
        EffectKind::new("send").expect("a label"),
        to(0),
        b"x".to_vec(),
    )
}

pub(crate) fn before_calls(rig: &Rig, slot: crate::ports::SlotId) -> u32 {
    let seen = rig.engine.seen();
    let count = seen
        .iter()
        .filter(|entry| matches!(entry, Seen::Before(at, _) if *at == slot));
    u32::try_from(count.count()).expect("a small count")
}

pub(crate) fn marks(seen: &[Seen]) -> Vec<Seen> {
    let mark = |entry: &&Seen| matches!(entry, Seen::Start(..) | Seen::End(..));
    seen.iter().filter(mark).cloned().collect()
}

/// The operation of `task` at destination `ordinal`, with whether that destination holds its write and how
/// many of the destination's sends carry its id.
pub(crate) fn held_and_sent(
    snapshot: &tod_core::predicates::Snapshot,
    task: TaskId,
    ordinal: usize,
) -> (OperationId, bool, usize) {
    let mine =
        |held: &&tod_core::records::Operation| held.task == task && held.destination == to(ordinal);
    let id = snapshot
        .operations()
        .find(mine)
        .expect("the task's operation")
        .id;
    let log = &snapshot.destinations()[&to(ordinal)];
    let written = log.writes.iter().any(|write| write.operation == id);
    let sent = log.sends.iter().filter(|sent| **sent == id).count();
    (id, written, sent)
}
