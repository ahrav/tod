use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore};
use tod_core::predicates::{DestinationLog, ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{
    CancelRule, DeliveryId, DeliveryKey, DestinationId, EffectKind, EventId, EventStatus, Key,
    Operation, OperationId, OperationState, TaskId, Timestamp, Trigger,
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
    one_operation(snapshot.operations(), task, destination)
}

fn one_operation<'a>(
    operations: impl Iterator<Item = &'a Operation>,
    task: TaskId,
    destination: &DestinationId,
) -> OperationId {
    let mut mine = operations.filter(|held| held.task == task && held.destination == *destination);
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

/// The id of the one event of `row`'s delivery, which carries no correlation id, is bound to `task` and is
/// `Pending`.
///
/// # Panics
///
/// Where the store holds other than one event of the row's full delivery id, counted before any other test, or
/// where that event carries a correlation id, is bound to another task or is not `Pending`.
pub(crate) fn row_event(rig: &Rig, task: TaskId, row: &Row) -> EventId {
    let store = rig.shared.world.host().record_store();
    let entry = IndexEntry::Delivery(row.delivery.clone());
    let two = PageLimit::new(2).expect("two fits in one page");
    let rows = store.records_with(&entry, None, two).expect("a read");
    let of_delivery: Vec<_> = rows
        .into_iter()
        .filter_map(|held| match held.into_record() {
            Record::Event(event) => Some(event),
            _ => None,
        })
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
    event.id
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
    let event = row_event(rig, task, row);
    let request = EffectRequest::new(
        EffectKind::new("send").expect("a label"),
        destination.clone(),
        b"x".to_vec(),
    );
    let step = Step::new(vec![event], Vec::new(), vec![request], StepEnd::Continue);
    let verb = step_verb(&step);
    let stepped = fenced(slot, verb, |kernel, lease| kernel.commit_step(lease, step));
    assert_eq!(stepped, Some(Ok(())));
    let operations = rig.shared.world.task_operations(task);
    one_operation(operations.iter(), task, &destination)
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
    let Some(Record::Operation(stored)) = rig.shared.world.read(&Key::Operation(operation)) else {
        panic!("the stored operation")
    };
    let state = stored.state;
    assert_eq!(
        &stored.destination,
        destination_of(row),
        "dispatch keeps the operation's destination"
    );
    match state {
        OperationState::Confirmed => {
            assert_eq!(sent, Some(Ok(OperationState::Confirmed)));
            assert!(
                rig.shared.world.holds_write(&stored),
                "a confirmed send holds its write"
            );
            let host = rig.shared.world.host();
            let log = host.destination().writes(&stored.destination);
            assert!(
                log.iter().any(|write| write.operation_id() == operation),
                "the destination's own log holds a write of the dispatched id: {log:?}"
            );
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
    u32::try_from(methods_since(rig, slot, 0).count()).expect("a small count")
}

/// The methods of `slot`'s port calls from its call ordinal `first` on, in call order; the ordinal counts the
/// slot's `Before` entries alone.
pub(crate) fn methods_since(
    rig: &Rig,
    slot: crate::ports::SlotId,
    first: u32,
) -> impl Iterator<Item = crate::ports::Method> {
    let skip = usize::try_from(first).expect("a small count");
    let calls = rig
        .engine
        .seen()
        .into_iter()
        .filter_map(move |entry| match entry {
            Seen::Before(at, call) if at == slot => Some(call.method),
            _ => None,
        });
    calls.skip(skip)
}

pub(crate) fn marks(seen: &[Seen]) -> Vec<Seen> {
    let mark = |entry: &&Seen| matches!(entry, Seen::Start(..) | Seen::End(..));
    seen.iter().filter(mark).cloned().collect()
}

/// The one operation of `task` at the effect row `row`'s destination, with that destination's log.
///
/// # Panics
///
/// Where `row` is a wait row, or the snapshot holds other than one operation of the task there.
pub(crate) fn operation_and_log<'a>(
    snapshot: &'a Snapshot,
    task: TaskId,
    row: &Row,
) -> (OperationId, &'a DestinationLog) {
    let destination = destination_of(row);
    let id = operation_at(snapshot, task, destination);
    (id, &snapshot.destinations()[destination])
}

/// The ids of the operations whose writes `log` holds, in the log's order.
pub(crate) fn written(log: &DestinationLog) -> Vec<OperationId> {
    log.writes.iter().map(|write| write.operation).collect()
}

/// The deadline of the waits that the tests park on, ten minutes past the store's start.
pub(crate) const PARK_DEADLINE: Timestamp = Timestamp::from_millis(START.as_millis() + 600_000);

/// The step that handles the one event of the wait row `row` and parks `task` on a completion wait of the
/// row's correlation id with `deadline`, cancelled with the task.
///
/// # Panics
///
/// Where `row` is an effect row, or as `row_event` panics.
pub(crate) fn park_step(rig: &Rig, task: TaskId, row: &Row, deadline: Timestamp) -> Step {
    let RowKind::Wait(id) = row.kind else {
        panic!("a wait row: {row:?}");
    };
    let event = row_event(rig, task, row);
    let wait = WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);
    Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park)
}

/// Commits `park_step` for the task of the slot's lease value under that value and asserts that it applied;
/// the slot keeps its lease value.
pub(crate) fn park(rig: &Rig, slot: &mut SlotContext, row: &Row, deadline: Timestamp) {
    let task = slot.lease().expect("a lease value").task;
    let step = park_step(rig, task, row, deadline);
    let parked = fenced(slot, step_verb(&step), |kernel, lease| {
        kernel.commit_step(lease, step)
    });
    assert_eq!(parked, Some(Ok(())));
}

pub(crate) struct Windowed {
    pub(crate) inner: std::sync::Arc<crate::ports::scripted::Scripted>,
    pub(crate) slot: crate::ports::SlotId,
    pub(crate) window: Option<crate::ports::Window>,
    pub(crate) stage: crate::ports::Stage,
}

impl crate::ports::Engine for Windowed {
    fn before(&self, slot: crate::ports::SlotId, call: &crate::ports::Call) -> crate::ports::Grant {
        self.inner.before(slot, call)
    }

    fn after(
        &self,
        slot: crate::ports::SlotId,
        call: &crate::ports::Call,
        outcome: &crate::ports::Outcome,
    ) {
        self.inner.after(slot, call, outcome);
    }

    fn start(
        &self,
        slot: crate::ports::SlotId,
        verb: &Verb,
        lease: Option<&tod_core::verbs::Lease>,
    ) {
        self.inner.start(slot, verb, lease);
    }

    fn end(&self, slot: crate::ports::SlotId, verb: &Verb, probe: Option<&crate::ports::Probe>) {
        self.inner.end(slot, verb, probe);
    }

    fn local(&self, slot: crate::ports::SlotId) -> bool {
        self.inner.local(slot)
    }

    fn window(
        &self,
        slot: crate::ports::SlotId,
        stage: crate::ports::Stage,
    ) -> Option<crate::ports::Window> {
        self.window
            .filter(|_| slot == self.slot && stage == self.stage)
    }
}
