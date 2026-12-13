use tod_core::predicates::{DestinationLog, ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryId, DeliveryKey, DestinationId, EffectKind, EventStatus,
    OperationId, OperationState, TaskId, Timestamp, Trigger,
};
use tod_core::verbs::{EffectRequest, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use crate::ports::Verb;
use crate::ports::scripted::Seen;
use crate::roles::{fenced, step_verb};
use crate::slot::SlotContext;
use crate::world::testing::{Rig, START, arrival, source, to};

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

/// The destination of the effect row `row`.
///
/// # Panics
///
/// Where `row` is a wait row.
pub(crate) fn destination_of(row: &Row) -> &DestinationId {
    match &row.kind {
        RowKind::Effect(to) => to,
        RowKind::Wait(_) => panic!("an effect row: {row:?}"),
    }
}

/// The one operation of `task` at `destination`.
///
/// # Panics
///
/// Where the snapshot holds no operation of the task at the destination, or two.
pub(crate) fn operation_at(
    snapshot: &Snapshot,
    task: TaskId,
    destination: &DestinationId,
) -> OperationId {
    let mut mine = snapshot
        .operations()
        .filter(|held| held.task == task && held.destination == *destination);
    let id = mine
        .next()
        .expect("the task's operation at the destination")
        .id;
    assert!(
        mine.next().is_none(),
        "one operation of the task at the destination"
    );
    id
}

/// Steps `task` over the one event of the effect row `row`, with one intent at the row's destination, and
/// returns the intent's operation id.
///
/// # Panics
///
/// Where `row` is a wait row, where the store holds other than one event of the row's delivery, where that
/// event carries a correlation id, is bound to another task or is not `Pending`, and where the step fails.
pub(crate) fn step_to(rig: &Rig, slot: &mut SlotContext, task: TaskId, row: &Row) -> OperationId {
    let destination = destination_of(row).clone();
    let snapshot = rig.shared.world.snapshot();
    let of_delivery: Vec<_> = snapshot
        .events()
        .filter(|event| event.delivery_id == row.delivery)
        .collect();
    let [event] = of_delivery.as_slice() else {
        panic!("one event of the row's delivery: {of_delivery:?}");
    };
    assert!(
        event.correlation_id.is_none()
            && event.task == Some(task)
            && event.status == EventStatus::Pending,
        "the row's event is uncorrelated, bound to the task and pending: {event:?}"
    );
    let request = EffectRequest::new(
        EffectKind::new("send").expect("a label"),
        destination.clone(),
        b"x".to_vec(),
    );
    let step = Step::new(vec![event.id], Vec::new(), vec![request], StepEnd::Continue);
    let verb = step_verb(&step);
    let stepped = fenced(slot, verb, |kernel, lease| kernel.commit_step(lease, step));
    assert_eq!(stepped, Some(Ok(())));
    operation_at(&rig.shared.world.snapshot(), task, &destination)
}

/// Steps `task` over the effect row `row` as `step_to` does, dispatches the intent and returns the stored
/// operation's state, `Confirmed` with the write held at the row's destination or `Unknown`.
pub(crate) fn step_and_dispatch(
    rig: &Rig,
    slot: &mut SlotContext,
    task: TaskId,
    row: &Row,
) -> OperationState {
    let operation = step_to(rig, slot, task, row);
    let sent = fenced(slot, Verb::Dispatch(operation), |kernel, lease| {
        kernel.dispatch(lease, operation)
    });
    let snapshot = rig.shared.world.snapshot();
    let state = snapshot
        .operation(operation)
        .expect("the stored operation")
        .state;
    let held = &snapshot.destinations()[destination_of(row)].writes;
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

/// The one operation of `task` at destination `ordinal`, with that destination's log.
pub(crate) fn operation_and_log(
    snapshot: &Snapshot,
    task: TaskId,
    ordinal: usize,
) -> (OperationId, &DestinationLog) {
    let destination = to(ordinal);
    let id = operation_at(snapshot, task, &destination);
    (id, &snapshot.destinations()[&destination])
}

/// The ids of the operations whose writes `log` holds, in the log's order.
pub(crate) fn written(log: &DestinationLog) -> Vec<OperationId> {
    log.writes.iter().map(|write| write.operation).collect()
}

/// The deadline of the waits that the tests park on, ten minutes past the store's start.
pub(crate) const PARK_DEADLINE: Timestamp = Timestamp::from_millis(START.as_millis() + 600_000);

/// The step that handles the store's first event and parks its task on a completion wait of `id` with
/// `deadline`, cancelled with the task.
pub(crate) fn park_step(rig: &Rig, id: CorrelationId, deadline: Timestamp) -> Step {
    let snapshot = rig.shared.world.snapshot();
    let event = snapshot.events().next().expect("an event").id;
    let wait = WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);
    Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park)
}

/// Commits `park_step` under the slot's lease value and asserts that it applied; the slot keeps its lease
/// value.
pub(crate) fn park(rig: &Rig, slot: &mut SlotContext, id: CorrelationId, deadline: Timestamp) {
    let step = park_step(rig, id, deadline);
    let parked = fenced(slot, step_verb(&step), |kernel, lease| {
        kernel.commit_step(lease, step)
    });
    assert_eq!(parked, Some(Ok(())));
}
