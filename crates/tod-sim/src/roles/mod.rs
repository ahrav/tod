//! The role steps: plain code over a slot context, each doing one enabled thing.

pub mod intake;
pub mod tasks;
pub mod waits;

use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{
    Event, EventStatus, Operation, OperationState, Task, TaskState, WaitState,
};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{DenialKind, Kernel, KernelError};

use crate::ports::Verb;
use crate::report::{Failure, FailureId};
use crate::slot::{Attempt, SlotContext};

/// The decision kind of a claim's pick: the candidate count and the chosen task's plan ordinal.
pub const CLAIM: u16 = 0x0200;

/// `Acted`: the step took an action, whatever its verb answered. `Idle`: nothing was enabled, or the only
/// enabled attempt is held on unchanged state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Acted,
    Idle,
}

/// One role's step over a slot context: it does one enabled thing and says whether it did, and it reports a
/// failure of the case by its return value.
pub trait Role: Send {
    /// # Errors
    ///
    /// The failure that ends the case.
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure>;
}

/// `Refused` holds the refusals the contract names: `Denied(Read)`, `Denied(Publish)`, `LeaseLost`, `LeaseHeld`,
/// `TaskCancelled`, `OutcomeUnknown` and `SourceUnreadable`. `Contended` is a correct kernel's answer where the
/// records kept changing under the call; the decision file of the error classes lists its sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Refused,
    Unavailable,
    Absent,
    NotDue,
    OutOfRange,
    Moved,
    Contended,
}

/// The one classification of a verb's error. `moved` says that the caller found the record the verb needed in
/// another state after the call, so `IllegalTransition` names a state that moved under the call: a claim whose
/// task is `Done` or `Cancelled`, a park whose wait a nested settlement closed.
///
/// # Errors
///
/// `unclassified-error`, naming the value, for every other error.
pub fn classify(error: &KernelError, moved: bool) -> Result<Class, Failure> {
    use KernelError as E;
    Ok(match error {
        E::Denied(DenialKind::Read | DenialKind::Publish) => Class::Refused,
        E::LeaseLost | E::LeaseHeld | E::TaskCancelled => Class::Refused,
        E::OutcomeUnknown | E::SourceUnreadable => Class::Refused,
        E::Unavailable => Class::Unavailable,
        E::NotFound(_) => Class::Absent,
        E::NotDue => Class::NotDue,
        E::OutOfRange => Class::OutOfRange,
        E::IllegalTransition if moved => Class::Moved,
        E::Contended => Class::Contended,
        other => {
            let detail = format!("{other:?}");
            return Err(Failure {
                id: FailureId::UnclassifiedError,
                detail,
            });
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Open,
    /// The row's operation is `Unknown` with no write held: it counts as passed for the next row and bars the
    /// finish.
    Passed,
    Closed,
}

/// The one event of the row's delivery, where it carries no correlation id. A delivery with two events resolves
/// to none, so no choice reads which of them sorts first.
fn event_of<'a>(snapshot: &'a Snapshot, row: &Row) -> Option<&'a Event> {
    let ours = |event: &&Event| event.delivery_id == row.delivery;
    let mut ours = snapshot.events().filter(ours);
    let only = ours.next().filter(|_| ours.next().is_none());
    only.filter(|event| event.correlation_id.is_none())
}

/// The stored task that the first row's event of `planned` is bound to.
pub fn task_of<'a>(snapshot: &'a Snapshot, planned: &PlannedTask) -> Option<&'a Task> {
    let event = event_of(snapshot, planned.rows.first()?)?;
    snapshot.task(event.task?)
}

/// Each row's state for `task`, as `end_work` closes a row: the row's event is `Handled` and bound to the task,
/// and its wait is stored for the task and not `Open`, or the one operation of the task at the row's
/// destination is `Confirmed`. Two operations of the task at that destination leave the row open. A passed row
/// reads the operation alone.
pub fn rows(snapshot: &Snapshot, task: &Task, planned: &PlannedTask) -> Vec<RowState> {
    let row_state = |row: &Row| {
        let handled = event_of(snapshot, row).is_some_and(|event| {
            event.status == EventStatus::Handled && event.task == Some(task.id)
        });
        let closed = match &row.kind {
            RowKind::Wait(id) => snapshot
                .wait(*id)
                .is_some_and(|wait| wait.task == task.id && wait.state != WaitState::Open),
            RowKind::Effect(to) => {
                let mine = |held: &&Operation| held.task == task.id && held.destination == *to;
                let mut ours = snapshot.operations();
                let operation = ours.find(mine).filter(|_| ours.find(mine).is_none());
                let written = |id| {
                    let log = snapshot.destinations().get(to);
                    log.is_some_and(|log| log.writes.iter().any(|write| write.operation == id))
                };
                let unknown = |held: &&Operation| held.state == OperationState::Unknown;
                if operation
                    .filter(unknown)
                    .is_some_and(|held| !written(held.id))
                {
                    return RowState::Passed;
                }
                operation.is_some_and(|held| held.state == OperationState::Confirmed)
            }
        };
        if handled && closed {
            RowState::Closed
        } else {
            RowState::Open
        }
    };
    planned.rows.iter().map(row_state).collect()
}

/// Runs `act`, which returns the class of its verb's error, unless the memory holds `attempt` on the current
/// state. The memory holds `attempt` where `act` changed nothing, and after `Contended` with the state the
/// attempt ended on. A state change by any slot makes `attempt` eligible to run again.
///
/// # Errors
///
/// `act`'s failure.
pub fn attempt(
    ctx: &mut SlotContext,
    attempt: Attempt,
    act: impl FnOnce(&mut SlotContext) -> Result<Option<Class>, Failure>,
) -> Result<Did, Failure> {
    if ctx.tried(attempt) {
        return Ok(Did::Idle);
    }
    let before = ctx.stamp();
    let class = act(ctx)?;
    if class == Some(Class::Contended) || ctx.stamp() == before {
        ctx.remember(attempt, ctx.stamp());
    }
    Ok(Did::Acted)
}

/// Calls a fenced verb under the slot's lease value, `None` where the slot holds none. `LeaseLost` and
/// `TaskCancelled` drop the lease value. The held lease goes to the kernel as it is, with no test of its token
/// or its expiry.
#[must_use = "a fenced verb's error is classified by the caller"]
pub fn fenced<T>(
    ctx: &mut SlotContext,
    verb: Verb,
    run: impl FnOnce(&Kernel, &Lease) -> Result<T, KernelError>,
) -> Option<Result<T, KernelError>> {
    let lease = ctx.lease()?.clone();
    let result = ctx.call(verb, Some(&lease), |kernel| run(kernel, &lease));
    if matches!(
        result,
        Err(KernelError::LeaseLost | KernelError::TaskCancelled)
    ) {
        ctx.drop_lease();
    }
    Some(result)
}

/// The start mark of `step`: its handled events, its waits' correlation ids and its intents' destinations, so
/// the mark the call rules read is the step the kernel commits.
pub fn step_verb(step: &Step) -> Verb {
    Verb::CommitStep {
        handled: step.handled.clone(),
        waits: step.waits.iter().map(|wait| wait.correlation_id).collect(),
        destinations: step
            .effects
            .iter()
            .map(|to| to.destination.clone())
            .collect(),
    }
}

/// A task the slot may claim: `Pending` or `Running`, with an open row or with every row closed, and held by
/// the slot's own worker only past the stored expiry. A task whose rows that are not closed are all passed is no
/// candidate.
fn claimable(ctx: &SlotContext, snapshot: &Snapshot, task: &Task, planned: &PlannedTask) -> bool {
    if !matches!(task.state, TaskState::Pending | TaskState::Running) {
        return false;
    }
    let rows = rows(snapshot, task, planned);
    let work = rows.contains(&RowState::Open) || !rows.contains(&RowState::Passed);
    let live = task.lease_expires_at.is_some_and(|at| snapshot.at() <= at);
    let own_live = live && task.lease_holder == Some(ctx.worker());
    work && !own_live
}

/// A slot with no lease value claims one planned task, drawn among the candidates in plan order. It accepts
/// every classified result of the claim.
///
/// # Errors
///
/// An unclassified error of the claim.
pub fn claim(ctx: &mut SlotContext, work: &ExpectedWork) -> Result<Did, Failure> {
    if ctx.lease().is_some() {
        return Ok(Did::Idle);
    }
    let snapshot = ctx.world().snapshot();
    let mut candidates = Vec::new();
    for (ordinal, planned) in work.tasks.iter().enumerate() {
        let key = Attempt("claim", ordinal, 0);
        let task = task_of(&snapshot, planned);
        if let Some(task) = task.filter(|task| claimable(ctx, &snapshot, task, planned))
            && !ctx.tried(key)
        {
            candidates.push((ordinal, (key, task.id)));
        }
    }
    let Some((key, task)) = ctx.pick(CLAIM, candidates) else {
        return Ok(Did::Idle);
    };
    attempt(ctx, key, |ctx| {
        let error = match ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task)) {
            Ok(lease) => {
                ctx.keep_lease(lease);
                return Ok(None);
            }
            Err(error) => error,
        };
        let now = ctx.world().snapshot();
        let state = now.task(task).map(|held| held.state);
        let moved = matches!(state, Some(TaskState::Done | TaskState::Cancelled));
        classify(&error, moved).map(Some)
    })
}

/// Finishes the task of the slot's lease value once, when each of its rows is closed. The lease value is
/// dropped when the finish answers `Ok`. Where the stored task is other than `Running`, or no row is open and
/// one is passed, the step sets the value aside and returns `Did::Acted`; a later claim takes up the task where
/// it has work again. Every error of the finish is judged with `moved` false: a token-keeping move of the task
/// inside the call is no answer of the reference kernel.
///
/// # Errors
///
/// An unclassified error of the finish.
pub fn finish(ctx: &mut SlotContext, work: &ExpectedWork) -> Result<Did, Failure> {
    let Some(task) = ctx.lease().map(|lease| lease.task) else {
        return Ok(Did::Idle);
    };
    let snapshot = ctx.world().snapshot();
    let mut tasks = work.tasks.iter().enumerate();
    let planned = tasks.find_map(|(ordinal, planned)| {
        let held = task_of(&snapshot, planned).filter(|held| held.id == task)?;
        Some((ordinal, held, planned))
    });
    let Some((ordinal, held, planned)) = planned else {
        return Ok(Did::Idle);
    };
    let rows = rows(&snapshot, held, planned);
    let blocked = !rows.contains(&RowState::Open) && rows.contains(&RowState::Passed);
    if blocked || held.state != TaskState::Running {
        ctx.drop_lease();
        return Ok(Did::Acted);
    }
    if !rows.iter().all(|&row| row == RowState::Closed) {
        return Ok(Did::Idle);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
    attempt(ctx, Attempt("finish", ordinal, 0), |ctx| {
        let verb = step_verb(&step);
        let Some(Err(error)) = fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
        else {
            ctx.drop_lease();
            return Ok(None);
        };
        classify(&error, false).map(Some)
    })
}

#[cfg(test)]
mod tests {
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{
        CancelRule, CorrelationId, DeliveryId, DeliveryKey, EffectKind, Key, OperationState,
        TaskId, TaskState, Timestamp, Trigger,
    };
    use tod_core::verbs::{EffectRequest, Step, StepEnd, WaitRequest};
    use tod_kernel::{CheckStage, DenialKind, KernelError};

    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::record_store::{Record, Versioned};
    use tod_core::predicates::Snapshot;
    use tod_core::records::{EventId, OperationId, WaitState};

    use super::{Class, Did, RowState, attempt, claim, classify, fenced, finish, rows, step_verb};
    use crate::ports::scripted::Seen;
    use crate::ports::{Grant, Method, SlotId, Verb};
    use crate::report::FailureId;
    use crate::seed::below;
    use crate::slot::{Attempt, Phase, SlotContext};
    use crate::world::testing::{A, B, Rig, START, arrival, put_again, rig, source, to};

    /// One planned task of one effect row at the first destination, its event stored and bound by slot `A`.
    fn planned(rig: &Rig, slot: &mut SlotContext) -> (ExpectedWork, TaskId) {
        rig.shared.world.push(0, arrival("k1"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("k1").expect("a valid key"));
        let row = Row::new(delivery, RowKind::Effect(to(0)));
        (
            ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]),
            task,
        )
    }

    fn starts(rig: &Rig, slot: crate::ports::SlotId, of: impl Fn(&Verb) -> bool) -> usize {
        let seen = rig.engine.seen();
        let started =
            |entry: &&Seen| matches!(entry, Seen::Start(at, verb, _) if *at == slot && of(verb));
        seen.iter().filter(started).count()
    }

    fn claims(verb: &Verb) -> bool {
        matches!(verb, Verb::Claim(_))
    }

    /// A further planned task of one effect row at destination `ordinal`, its event of delivery `key` stored
    /// and bound by `slot`.
    fn another(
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

    fn step_and_dispatch(rig: &Rig, slot: &mut SlotContext, task: TaskId) -> OperationState {
        step_and_dispatch_to(rig, slot, task, 0)
    }

    /// The step that handles the row's event with its intent at destination `ordinal`, and the dispatch of
    /// that intent.
    fn step_and_dispatch_to(
        rig: &Rig,
        slot: &mut SlotContext,
        task: TaskId,
        ordinal: usize,
    ) -> OperationState {
        let snapshot = rig.shared.world.snapshot();
        let mut events = snapshot.events();
        let unhandled = |event: &&tod_core::records::Event| {
            event.task == Some(task) && event.status == tod_core::records::EventStatus::Pending
        };
        let event = events.find(unhandled).expect("an event").id;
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
        let operation = snapshot
            .operations()
            .find(|held| held.task == task && held.destination == to(ordinal))
            .expect("the intent")
            .id;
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

    #[test]
    fn a_refused_claim_is_remembered_until_the_store_state_moves() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        assert_eq!(claim(&mut first, &work), Ok(Did::Acted));
        let expiry = first.lease().expect("the claim's lease").expires_at;
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert!(
            second.lease().is_none(),
            "another worker's live lease refuses the claim"
        );
        assert_eq!(claim(&mut second, &work), Ok(Did::Idle));
        assert_eq!(
            starts(&rig, B, claims),
            1,
            "the refused claim is not made again on unchanged state"
        );
        rig.shared
            .world
            .move_store(Timestamp::from_millis(expiry.as_millis() - 1));
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(
            starts(&rig, B, claims),
            2,
            "a moved store clock admits the claim again"
        );
        assert!(
            second.lease().is_none(),
            "the lease is live before its expiry"
        );
        let past = Timestamp::from_millis(expiry.as_millis() + 1);
        rig.shared.world.move_store(past);
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(second.lease().map(|lease| lease.task), Some(task));
        assert_eq!(
            claim(&mut first, &work),
            Ok(Did::Idle),
            "a slot that holds a lease value claims nothing"
        );
    }

    #[test]
    fn a_task_whose_rows_are_closed_is_finished_once() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        assert_eq!(finish(&mut slot, &work), Ok(Did::Idle), "no lease value");
        claim(&mut slot, &work).expect("a claim");
        assert_eq!(finish(&mut slot, &work), Ok(Did::Idle), "the row is open");
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
            OperationState::Confirmed
        );
        let held = slot.lease().cloned().expect("the claim's lease");
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert!(slot.lease().is_none());
        let seen = rig.engine.seen();
        let marked = seen.iter().rev().find_map(|entry| match entry {
            Seen::Start(A, Verb::CommitStep { .. }, lease) => Some(lease.clone()),
            _ => None,
        });
        assert_eq!(
            marked,
            Some(Some(held)),
            "fenced marks the slot's whole lease"
        );
        let snapshot = rig.shared.world.snapshot();
        assert_eq!(
            snapshot.task(task).map(|held| held.state),
            Some(TaskState::Done)
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Idle));
        assert_eq!(
            claim(&mut slot, &work),
            Ok(Did::Idle),
            "a done task is no candidate"
        );
        let finishes =
            |verb: &Verb| matches!(verb, Verb::CommitStep { handled, .. } if handled.is_empty());
        assert_eq!(starts(&rig, A, finishes), 1);
    }

    #[test]
    fn a_task_whose_only_open_row_is_unknown_with_no_write_is_not_claimed() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, _) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let task = slot.lease().expect("a lease").task;
        let expiry = slot.lease().expect("a lease").expires_at;
        rig.shared.world.host().destination().drop_next_request();
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
            OperationState::Unknown
        );
        let snapshot = rig.shared.world.snapshot();
        let log = &snapshot.destinations()[&to(0)];
        assert!(
            log.writes.is_empty() && log.sends.len() == 1,
            "a dropped request"
        );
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
        assert_eq!(rig.decisions(), [(A, super::CLAIM, 1 << 32)]);
        rig.shared.world.host().destination().drop_next_request();
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, blocked),
            OperationState::Unknown
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        assert_eq!(slot.lease().map(|lease| lease.task), Some(ready));
        let last = rig.decisions().last().copied();
        assert_eq!(
            last,
            Some((A, super::CLAIM, (1 << 32) | 1)),
            "one candidate, plan ordinal 1"
        );
    }

    #[test]
    fn lease_lost_and_task_cancelled_drop_the_lease_value() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        claim(&mut first, &work).expect("a claim");
        let expiry = first.lease().expect("a lease").expires_at;
        rig.shared
            .world
            .move_store(Timestamp::from_millis(expiry.as_millis() + 1));
        claim(&mut second, &work).expect("a claim past the expiry");
        let requested = fenced(&mut second, Verb::RequestEffect(to(0)), |kernel, lease| {
            kernel.request_effect(lease, send_request())
        });
        let any = requested.expect("a lease").expect("an intent");
        let verb = Verb::CommitStep {
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: Vec::new(),
        };
        let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Continue);
        let stale = fenced(&mut first, verb, |kernel, lease| {
            kernel.commit_step(lease, step)
        });
        assert_eq!(stale, Some(Err(KernelError::LeaseLost)));
        assert!(first.lease().is_none());
        let cancelled = first.call(Verb::CancelTask(task), None, |kernel| {
            kernel.cancel_task(task)
        });
        assert_eq!(cancelled, Ok(()));
        let refused = fenced(&mut second, Verb::Dispatch(any), |kernel, lease| {
            kernel.dispatch(lease, any)
        });
        assert_eq!(refused, Some(Err(KernelError::TaskCancelled)));
        assert!(second.lease().is_none());
        assert_eq!(
            fenced(&mut second, Verb::Dispatch(any), |kernel, lease| kernel
                .dispatch(lease, any)),
            None
        );
    }

    #[test]
    fn an_attempt_that_changed_nothing_waits_for_the_state_to_change() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let key = Attempt("test", 0, 0);
        let mut runs = 0;
        let mut act = |_: &mut SlotContext| {
            runs += 1;
            Ok(None)
        };
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Acted));
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Idle));
        rig.shared.world.push(0, arrival("k1"));
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Acted));
        assert_eq!(runs, 2);
        let (held, other) = (Attempt("test", 1, 2), Attempt("test", 2, 1));
        assert_eq!(attempt(&mut slot, held, |_| Ok(None)), Ok(Did::Acted));
        assert_eq!(attempt(&mut slot, held, |_| Ok(None)), Ok(Did::Idle));
        assert_eq!(
            attempt(&mut slot, other, |_| Ok(None)),
            Ok(Did::Acted),
            "each attempt is held under its own ordinals"
        );
    }

    #[test]
    fn an_unclassified_error_fails_the_case_and_names_its_value() {
        let failure = classify(&KernelError::WrongTask, false).expect_err("no class");
        assert_eq!(
            (failure.id, failure.detail.as_str()),
            (FailureId::UnclassifiedError, "WrongTask")
        );
        assert!(classify(&KernelError::IllegalTransition, false).is_err());
        assert_eq!(
            classify(&KernelError::IllegalTransition, true),
            Ok(Class::Moved)
        );
        let key = Key::Task(TaskId::mint(Timestamp::from_millis(1), 1).expect("an id"));
        let classes = [
            (KernelError::Denied(DenialKind::Publish), Class::Refused),
            (KernelError::Denied(DenialKind::Read), Class::Refused),
            (KernelError::LeaseLost, Class::Refused),
            (KernelError::LeaseHeld, Class::Refused),
            (KernelError::TaskCancelled, Class::Refused),
            (KernelError::OutcomeUnknown, Class::Refused),
            (KernelError::SourceUnreadable, Class::Refused),
            (KernelError::Unavailable, Class::Unavailable),
            (KernelError::NotFound(key), Class::Absent),
            (KernelError::NotDue, Class::NotDue),
            (KernelError::OutOfRange, Class::OutOfRange),
            (KernelError::Contended, Class::Contended),
        ];
        for (error, class) in classes {
            assert_eq!(classify(&error, false), Ok(class));
        }
    }

    fn past(expiry: Timestamp) -> Timestamp {
        Timestamp::from_millis(expiry.as_millis() + 1)
    }

    fn send_request() -> EffectRequest {
        EffectRequest::new(
            EffectKind::new("send").expect("a label"),
            to(0),
            b"x".to_vec(),
        )
    }

    #[test]
    fn a_task_its_own_worker_holds_is_claimed_only_past_the_stored_expiry() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let expiry = slot.lease().expect("a lease").expires_at;
        slot.drop_lease();
        assert_eq!(claim(&mut slot, &work), Ok(Did::Idle));
        rig.shared.world.move_store(expiry);
        assert_eq!(
            claim(&mut slot, &work),
            Ok(Did::Idle),
            "the lease is live at its expiry"
        );
        assert_eq!(starts(&rig, A, claims), 1);
        rig.shared.world.move_store(past(expiry));
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        let own = |verb: &Verb| matches!(verb, Verb::Claim(at) if *at == task);
        assert_eq!(
            starts(&rig, A, own),
            2,
            "the claim starts past the expiry; the contract leaves its answer open"
        );
    }

    #[test]
    fn a_waiting_task_is_not_claimed() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("k1").expect("a valid key"));
        let row = Row::new(delivery, RowKind::Wait(correlation));
        let work = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
        claim(&mut slot, &work).expect("a claim");
        let event = rig
            .shared
            .world
            .snapshot()
            .events()
            .next()
            .expect("an event")
            .id;
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = WaitRequest::new(correlation, trigger, deadline, rule);
        let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
        let parked = fenced(&mut slot, step_verb(&step), |kernel, lease| {
            kernel.commit_step(lease, step)
        });
        assert_eq!(parked, Some(Ok(())));
        let state = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .map(|held| held.state);
        assert_eq!(state, Some(TaskState::Waiting));
        let expiry = slot.lease().expect("a lease").expires_at;
        rig.shared.world.move_store(past(expiry));
        let mut other = rig.slot(B, 0);
        assert_eq!(claim(&mut other, &work), Ok(Did::Idle));
        assert_eq!(starts(&rig, B, claims), 0);
    }

    #[test]
    fn a_row_whose_event_is_still_pending_bars_the_finish() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, _) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let verb = Verb::RequestEffect(to(0));
        let id = fenced(&mut slot, verb, |kernel, lease| {
            kernel.request_effect(lease, send_request())
        });
        let id = id.expect("a lease").expect("an intent");
        let sent = fenced(&mut slot, Verb::Dispatch(id), |kernel, lease| {
            kernel.dispatch(lease, id)
        });
        assert_eq!(sent, Some(Ok(OperationState::Confirmed)));
        assert_eq!(
            finish(&mut slot, &work),
            Ok(Did::Idle),
            "the row's event is not handled"
        );
    }

    #[test]
    fn an_unknown_operation_with_a_write_held_leaves_its_task_claimable() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        rig.shared.world.host().destination().lose_next_response();
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
            OperationState::Unknown
        );
        let snapshot = rig.shared.world.snapshot();
        assert_eq!(
            snapshot.destinations()[&to(0)].writes.len(),
            1,
            "a lost answer"
        );
        let operation = snapshot.operations().next().expect("the operation").id;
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

    #[test]
    fn an_attempt_that_changed_the_state_or_met_another_phase_runs_again() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let key = Attempt("test", 0, 0);
        let world = std::sync::Arc::clone(&rig.shared.world);
        let pushing = |_: &mut SlotContext| {
            world.push(0, arrival("k1"));
            Ok(None)
        };
        assert_eq!(attempt(&mut slot, key, pushing), Ok(Did::Acted));
        assert!(!slot.tried(key), "an attempt that pushed is not held");
        assert_eq!(attempt(&mut slot, key, |_| Ok(None)), Ok(Did::Acted));
        assert!(slot.tried(key));
        slot.set_phase(Phase::Liveness);
        assert!(!slot.tried(key), "the liveness phase is another state");
        let world = std::sync::Arc::clone(&rig.shared.world);
        let contended = |_: &mut SlotContext| {
            world.push(0, arrival("k2"));
            Ok(Some(Class::Contended))
        };
        assert_eq!(attempt(&mut slot, key, contended), Ok(Did::Acted));
        assert!(
            slot.tried(key),
            "after Contended the attempt waits for another change"
        );
        rig.shared.world.push(0, arrival("k3"));
        assert!(!slot.tried(key));
    }

    fn host_kernel(world: &crate::world::World) -> tod_kernel::Kernel {
        let worker = tod_core::records::WorkerId::mint(START, 99).expect("an id");
        tod_kernel::Kernel::new(world.host().ports(), worker)
    }

    fn before_calls(rig: &Rig, slot: crate::ports::SlotId) -> u32 {
        let seen = rig.engine.seen();
        let count = seen
            .iter()
            .filter(|entry| matches!(entry, Seen::Before(at, _) if *at == slot));
        u32::try_from(count.count()).expect("a small count")
    }

    #[test]
    fn a_claim_whose_task_a_nested_cancel_ended_is_a_moved_outcome() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        let world = std::sync::Arc::clone(&rig.shared.world);
        rig.engine.nest(A, before_calls(&rig, A), move || {
            host_kernel(&world).cancel_task(task).expect("a cancel");
        });
        assert_eq!(
            claim(&mut slot, &work),
            Ok(Did::Acted),
            "Moved, not a failure"
        );
        assert!(slot.lease().is_none());
        let state = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .map(|held| held.state);
        assert_eq!(state, Some(TaskState::Cancelled));
        assert!(rig.engine.unused().is_empty(), "the nested cancel ran");
        rig.engine.release();
    }

    #[test]
    fn finish_sets_aside_a_done_or_cancelled_task_as_an_action() {
        for cancel in [false, true] {
            let rig = rig();
            let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
            let (work, task) = planned(&rig, &mut first);
            claim(&mut first, &work).expect("a claim");
            let expiry = first.lease().expect("a lease").expires_at;
            if cancel {
                host_kernel(&rig.shared.world)
                    .cancel_task(task)
                    .expect("a cancel");
            } else {
                rig.shared.world.move_store(past(expiry));
                claim(&mut second, &work).expect("a claim past the expiry");
                step_and_dispatch(&rig, &mut second, task);
                assert_eq!(finish(&mut second, &work), Ok(Did::Acted));
            }
            let state = rig
                .shared
                .world
                .snapshot()
                .task(task)
                .map(|held| held.state);
            let terminal = if cancel {
                TaskState::Cancelled
            } else {
                TaskState::Done
            };
            assert_eq!(state, Some(terminal));
            assert_eq!(first.lease().map(|lease| lease.task), Some(task));
            assert_eq!(
                finish(&mut first, &work),
                Ok(Did::Acted),
                "cancel: {cancel}"
            );
            assert!(first.lease().is_none());
            assert_eq!(finish(&mut first, &work), Ok(Did::Idle));
            let finishes = |verb: &Verb| matches!(verb, Verb::CommitStep { handled, .. } if handled.is_empty());
            assert_eq!(starts(&rig, A, finishes), 0);
        }
    }

    #[test]
    fn step_verb_marks_every_handled_event_wait_and_intent_of_the_step() {
        let events =
            [4, 5].map(|draw| tod_core::records::EventId::mint(START, draw).expect("an id"));
        let waits = [6, 7].map(|draw| CorrelationId::mint(START, draw).expect("an id"));
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let requests = waits.map(|id| WaitRequest::new(id, trigger, deadline, rule));
        let effects = [0, 1].map(|ordinal| {
            let kind = EffectKind::new("send").expect("a label");
            EffectRequest::new(kind, to(ordinal), b"x".to_vec())
        });
        let step = Step::new(
            events.to_vec(),
            requests.to_vec(),
            effects.to_vec(),
            StepEnd::Park,
        );
        let expected = Verb::CommitStep {
            handled: events.to_vec(),
            waits: waits.to_vec(),
            destinations: vec![to(0), to(1)],
        };
        assert_eq!(step_verb(&step), expected);
    }

    #[test]
    fn a_finish_refused_over_an_unsent_intent_is_unclassified() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        step_and_dispatch(&rig, &mut slot, task);
        let other = EffectRequest::new(
            EffectKind::new("send").expect("a label"),
            to(1),
            b"y".to_vec(),
        );
        let requested = fenced(&mut slot, Verb::RequestEffect(to(1)), |kernel, lease| {
            kernel.request_effect(lease, other)
        });
        assert!(matches!(requested, Some(Ok(_))));
        let failure = finish(&mut slot, &work).expect_err("no class");
        assert_eq!(
            (failure.id, failure.detail.as_str()),
            (FailureId::UnclassifiedError, "IllegalTransition")
        );
        assert!(slot.lease().is_some());
        let state = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .map(|held| held.state);
        assert_eq!(state, Some(TaskState::Running));
    }

    #[test]
    fn finish_sets_aside_the_lease_of_a_task_that_is_not_running() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("k1").expect("a valid key"));
        let row = Row::new(delivery, RowKind::Wait(correlation));
        let work = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
        claim(&mut slot, &work).expect("a claim");
        let snapshot = rig.shared.world.snapshot();
        let event = snapshot.events().next().expect("an event").id;
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = WaitRequest::new(correlation, trigger, deadline, rule);
        let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
        let parked = fenced(&mut slot, step_verb(&step), |kernel, lease| {
            kernel.commit_step(lease, step)
        });
        assert_eq!(parked, Some(Ok(())));
        let state = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .map(|held| held.state);
        assert_eq!(state, Some(TaskState::Waiting));
        assert!(
            slot.lease().is_some(),
            "the test keeps the value past the park"
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert!(slot.lease().is_none());
        assert_eq!(finish(&mut slot, &work), Ok(Did::Idle));
    }

    #[test]
    fn a_claim_draws_among_the_tasks_in_plan_order_and_leaves_a_held_attempt_out() {
        let rig = rig();
        let mut first = rig.slot(A, 0);
        let (one, held) = planned(&rig, &mut first);
        let (other, free) = another(&rig, &mut first, "k2", 1);
        let work = ExpectedWork::new(vec![one.tasks[0].clone(), other]);
        assert_eq!(claim(&mut first, &one), Ok(Did::Acted));
        assert_eq!(first.lease().map(|lease| lease.task), Some(held));
        let lands_on_the_first = |slot: &SlotId| {
            let stream = InMemoryEntropy::new(u64::from(slot.0));
            below(&stream, 2) == 0
        };
        let id = (1..16).map(SlotId).find(lands_on_the_first);
        let id = id.expect("a slot stream whose first draw below 2 is 0");
        let mut second = rig.slot(id, 0);
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert!(
            second.lease().is_none(),
            "draw 0 of two takes plan ordinal 0, which the first slot holds"
        );
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(second.lease().map(|lease| lease.task), Some(free));
        assert_eq!(
            rig.decisions()[1..],
            [
                (id, super::CLAIM, 2 << 32),
                (id, super::CLAIM, (1 << 32) | 1)
            ],
            "the refused claim is held, so the other task is the one candidate"
        );
    }

    #[test]
    fn a_task_left_with_every_row_closed_is_claimed_and_finished_by_another_slot() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        claim(&mut first, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut first, task),
            OperationState::Confirmed
        );
        let expiry = first.lease().expect("a lease").expires_at;
        rig.shared.world.move_store(past(expiry));
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(second.lease().map(|lease| lease.task), Some(task));
        assert_eq!(finish(&mut second, &work), Ok(Did::Acted));
        let state = |rig: &Rig| {
            let snapshot = rig.shared.world.snapshot();
            snapshot.task(task).map(|held| held.state)
        };
        assert_eq!(state(&rig), Some(TaskState::Done));
        let mut third = rig.slot(SlotId(2), 0);
        assert_eq!(claim(&mut third, &work), Ok(Did::Idle));
        assert_eq!(
            starts(&rig, SlotId(2), claims),
            0,
            "a done task is no candidate of a slot that never held it"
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
        rig.shared.world.host().destination().drop_next_request();
        assert_eq!(
            step_and_dispatch(&rig, &mut first, task),
            OperationState::Unknown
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
            step_and_dispatch(&rig, &mut first, task),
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
        rig.shared.world.host().destination().drop_next_request();
        assert_eq!(
            step_and_dispatch_to(&rig, &mut first, task, 1),
            OperationState::Unknown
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

    /// The lease term is 30 seconds. A slot whose clock runs a minute ahead leaves its own live lease alone,
    /// and a slot whose clock runs a minute behind claims its own task once the store's time passed the expiry.
    #[test]
    fn a_skewed_slot_reads_its_own_lease_by_the_store_s_time() {
        for offset in [60_000, -60_000] {
            let rig = rig();
            let mut slot = rig.slot(A, offset);
            let (work, _) = planned(&rig, &mut slot);
            claim(&mut slot, &work).expect("a claim");
            let expiry = slot.lease().expect("a lease").expires_at;
            slot.drop_lease();
            assert_eq!(claim(&mut slot, &work), Ok(Did::Idle), "offset {offset}");
            assert_eq!(starts(&rig, A, claims), 1, "offset {offset}");
            rig.shared.world.move_store(past(expiry));
            assert_eq!(claim(&mut slot, &work), Ok(Did::Acted), "offset {offset}");
            assert_eq!(starts(&rig, A, claims), 2, "offset {offset}");
        }
    }

    #[test]
    fn a_row_reads_the_held_write_of_its_own_destination() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (other, task) = another(&rig, &mut slot, "k2", 1);
        let work = ExpectedWork::new(vec![other]);
        claim(&mut slot, &work).expect("a claim");
        rig.shared.world.host().destination().lose_next_response();
        assert_eq!(
            step_and_dispatch_to(&rig, &mut slot, task, 1),
            OperationState::Unknown
        );
        let snapshot = rig.shared.world.snapshot();
        let writes = [0, 1].map(|ordinal| snapshot.destinations()[&to(ordinal)].writes.len());
        assert_eq!(writes, [0, 1], "the second destination holds the write");
        let held = snapshot.task(task).expect("the task");
        assert_eq!(rows(&snapshot, held, &work.tasks[0]), [RowState::Open]);
    }

    /// The finish's first port call fails before it takes effect, so the finish changed nothing.
    #[test]
    fn a_finish_answered_unavailable_is_held_until_the_state_moves() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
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

    #[test]
    fn a_stale_holder_s_finish_is_refused_and_drops_its_lease_value() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        claim(&mut first, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut first, task),
            OperationState::Confirmed
        );
        let expiry = first.lease().expect("a lease").expires_at;
        rig.shared.world.move_store(past(expiry));
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(second.lease().map(|lease| lease.task), Some(task));
        assert_eq!(
            finish(&mut first, &work),
            Ok(Did::Acted),
            "LeaseLost is a refusal, not a failure of the case"
        );
        assert!(first.lease().is_none());
        let state = |rig: &Rig| {
            let snapshot = rig.shared.world.snapshot();
            snapshot.task(task).map(|held| held.state)
        };
        assert_eq!(state(&rig), Some(TaskState::Running));
        assert_eq!(finish(&mut second, &work), Ok(Did::Acted));
        assert_eq!(state(&rig), Some(TaskState::Done));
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
                step_and_dispatch(&rig, &mut slot, task),
                OperationState::Confirmed
            );
            (rig, slot, work, task)
        };
        let commit = {
            let (twin, mut slot, work, _) = ready();
            let first = before_calls(&twin, A);
            assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
            let seen = twin.engine.seen();
            let calls = seen.iter().filter_map(|entry| match entry {
                Seen::Before(A, call) => Some(call.method),
                _ => None,
            });
            let mut finish_calls = calls.skip(usize::try_from(first).expect("a small count"));
            let at = finish_calls.position(|method| method == Method::Commit);
            first + u32::try_from(at.expect("the finish commits")).expect("a small count")
        };
        let (rig, mut slot, work, task) = ready();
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

    /// The holder's finish runs as a nested step ahead of the claim's first port call.
    #[test]
    fn a_claim_whose_task_a_nested_finish_ended_is_a_moved_outcome() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut second);
        claim(&mut second, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut second, task),
            OperationState::Confirmed
        );
        let plan = work.clone();
        rig.engine.nest(A, before_calls(&rig, A), move || {
            assert_eq!(finish(&mut second, &plan), Ok(Did::Acted));
        });
        assert_eq!(
            claim(&mut first, &work),
            Ok(Did::Acted),
            "Moved, not a failure"
        );
        assert!(first.lease().is_none());
        assert!(rig.engine.unused().is_empty(), "the nested finish ran");
        let state = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .map(|held| held.state);
        assert_eq!(state, Some(TaskState::Done));
        rig.engine.release();
    }

    #[test]
    fn finish_finds_the_task_of_the_lease_among_the_planned_tasks() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (one, open) = planned(&rig, &mut slot);
        let (other, task) = another(&rig, &mut slot, "k2", 1);
        let alone = ExpectedWork::new(vec![other.clone()]);
        let work = ExpectedWork::new(vec![one.tasks[0].clone(), other]);
        assert_eq!(claim(&mut slot, &alone), Ok(Did::Acted));
        assert_eq!(slot.lease().map(|lease| lease.task), Some(task));
        assert_eq!(
            step_and_dispatch_to(&rig, &mut slot, task, 1),
            OperationState::Confirmed
        );
        let unplanned = ExpectedWork::new(vec![one.tasks[0].clone()]);
        assert_eq!(finish(&mut slot, &unplanned), Ok(Did::Idle));
        assert!(
            slot.lease().is_some(),
            "a plan that lacks the lease's task changes nothing"
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        let snapshot = rig.shared.world.snapshot();
        let state = |id| snapshot.task(id).map(|held| held.state);
        assert_eq!(
            (state(open), state(task)),
            (Some(TaskState::Pending), Some(TaskState::Done))
        );
    }

    /// `base` with `records` in place of its own, each at store version 1, and with every held write dropped
    /// where `writes` is false.
    fn with_records(base: &Snapshot, records: Vec<Record>, writes: bool) -> Snapshot {
        let held = records.into_iter().map(|record| Versioned::new(record, 1));
        let mut logs: Vec<_> = base.destinations().values().cloned().collect();
        if !writes {
            logs.iter_mut().for_each(|log| log.writes.clear());
        }
        Snapshot::new(base.at(), held, base.sources().values().cloned(), logs)
    }

    fn records(base: &Snapshot) -> Vec<Record> {
        let held = base.records().values();
        held.map(|held| held.record().clone()).collect()
    }

    /// The rows of the one planned task in `base` after `edit` changed each of its records.
    fn rows_after(
        base: &Snapshot,
        task: TaskId,
        planned: &PlannedTask,
        writes: bool,
        edit: impl Fn(&mut Record),
    ) -> Vec<RowState> {
        let mut all = records(base);
        all.iter_mut().for_each(edit);
        let snapshot = with_records(base, all, writes);
        rows(&snapshot, snapshot.task(task).expect("the task"), planned)
    }

    #[test]
    fn an_effect_row_closes_on_its_one_handled_event_and_its_one_confirmed_operation() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
            OperationState::Confirmed
        );
        let base = rig.shared.world.snapshot();
        let planned = &work.tasks[0];
        let after = |writes: bool, edit: &dyn Fn(&mut Record)| {
            rows_after(&base, task, planned, writes, edit)
        };
        assert_eq!(after(true, &|_| ()), [RowState::Closed], "the history");
        let stranger = TaskId::mint(START, 77).expect("an id");
        let rebound = |record: &mut Record| {
            if let Record::Event(event) = record {
                event.task = Some(stranger);
            }
        };
        assert_eq!(
            after(true, &rebound),
            [RowState::Open],
            "an event handled under another task"
        );
        let correlated = |record: &mut Record| {
            if let Record::Event(event) = record {
                event.correlation_id = Some(CorrelationId::mint(START, 9).expect("an id"));
            }
        };
        assert_eq!(after(true, &correlated), [RowState::Open], "a completion");
        let state = |to: OperationState| {
            move |record: &mut Record| {
                if let Record::Operation(operation) = record {
                    operation.state = to;
                }
            }
        };
        for open in [
            OperationState::Intended,
            OperationState::Dispatched,
            OperationState::Unknown,
        ] {
            assert_eq!(
                after(true, &state(open)),
                [RowState::Open],
                "{open:?} with its write held"
            );
        }
        assert_eq!(
            after(false, &state(OperationState::Unknown)),
            [RowState::Passed],
            "Unknown with no write held"
        );
        assert_eq!(
            after(false, &state(OperationState::Dispatched)),
            [RowState::Open],
            "Dispatched with no write held"
        );
        let requested_ahead = |record: &mut Record| match record {
            Record::Event(event) => event.status = tod_core::records::EventStatus::Pending,
            Record::Operation(operation) => operation.state = OperationState::Unknown,
            _ => {}
        };
        assert_eq!(
            after(false, &requested_ahead),
            [RowState::Passed],
            "a passed row reads the operation alone, also behind a Pending event"
        );

        let mut twice = records(&base);
        let event = base.events().next().expect("the event").clone();
        let mut again = event.clone();
        again.id = EventId::mint(START, 78).expect("an id");
        let key = event.delivery_id.key().clone();
        again.delivery_id = DeliveryId::new(source(1), key);
        twice.push(Record::Event(again.clone()));
        let elsewhere = with_records(&base, twice.clone(), true);
        let held = elsewhere.task(task).expect("the task");
        assert_eq!(
            rows(&elsewhere, held, planned),
            [RowState::Closed],
            "another source's delivery of the same key is not the row's"
        );
        twice.pop();
        again.delivery_id = event.delivery_id.clone();
        twice.push(Record::Event(again));
        let doubled = with_records(&base, twice, true);
        let held = doubled.task(task).expect("the task");
        assert_eq!(
            rows(&doubled, held, planned),
            [RowState::Open],
            "two events of the row's delivery"
        );
        let mut twice = records(&base);
        let operation = base.operations().next().expect("the operation").clone();
        let mut again = operation.clone();
        let kind = EffectKind::new("other").expect("a label");
        again.id = OperationId::derive(
            operation.compartment,
            task,
            tod_core::records::Serves::Goal,
            &kind,
            &to(0),
        );
        assert_ne!(again.id, operation.id);
        twice.push(Record::Operation(again));
        let doubled = with_records(&base, twice, true);
        let held = doubled.task(task).expect("the task");
        assert_eq!(
            rows(&doubled, held, planned),
            [RowState::Open],
            "two operations of the task at the row's destination"
        );
    }

    #[test]
    fn a_wait_row_closes_on_its_task_s_settled_wait() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("k1").expect("a valid key"));
        let row = Row::new(delivery, RowKind::Wait(correlation));
        let work = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
        claim(&mut slot, &work).expect("a claim");
        let event = rig.shared.world.snapshot().events().next().map(|e| e.id);
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = WaitRequest::new(correlation, trigger, deadline, rule);
        let handled = vec![event.expect("an event")];
        let step = Step::new(handled, vec![wait], Vec::new(), StepEnd::Park);
        let parked = fenced(&mut slot, step_verb(&step), |kernel, lease| {
            kernel.commit_step(lease, step)
        });
        assert_eq!(parked, Some(Ok(())));
        let base = rig.shared.world.snapshot();
        let planned = &work.tasks[0];
        let settle = |to: WaitState, of: Option<TaskId>| {
            move |record: &mut Record| {
                if let Record::Wait(wait) = record {
                    wait.state = to;
                    wait.task = of.unwrap_or(wait.task);
                }
            }
        };
        let after = |edit: &dyn Fn(&mut Record)| rows_after(&base, task, planned, true, edit);
        assert_eq!(after(&|_| ()), [RowState::Open], "the wait is Open");
        for settled in [
            WaitState::Completed,
            WaitState::TimedOut,
            WaitState::Cancelled,
        ] {
            assert_eq!(
                after(&settle(settled, None)),
                [RowState::Closed],
                "{settled:?}"
            );
        }
        let stranger = TaskId::mint(START, 77).expect("an id");
        assert_eq!(
            after(&settle(WaitState::Completed, Some(stranger))),
            [RowState::Open],
            "another task's wait"
        );
        let unstored = |record: &mut Record| {
            if let Record::Wait(wait) = record {
                wait.correlation_id = CorrelationId::mint(START, 10).expect("an id");
            }
        };
        assert_eq!(after(&unstored), [RowState::Open], "no wait under the id");
    }

    /// Each plan of a claim makes three port calls: the task's read, the store's time and the commit. A nested
    /// step ahead of each of the eight commits puts the task again and moves the store clock, so the claim
    /// answers `Contended` over a state that moved.
    #[test]
    fn a_contended_claim_is_held_on_the_state_it_ended_on() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        let first = before_calls(&rig, A);
        for plan in 0..8 {
            let world = std::sync::Arc::clone(&rig.shared.world);
            rig.engine.nest(A, first + 3 * plan + 2, move || {
                put_again(&world, &Key::Task(task));
                world.move_store(past(world.store_time()));
            });
        }
        let began = slot.stamp();
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        assert!(slot.lease().is_none());
        assert!(
            rig.engine.unused().is_empty(),
            "each of the eight plans met its conflict"
        );
        assert_ne!(slot.stamp(), began, "the state moved under the claim");
        assert_eq!(
            claim(&mut slot, &work),
            Ok(Did::Idle),
            "the Contended claim waits for another change"
        );
        assert_eq!(starts(&rig, A, claims), 1);
        let later = past(rig.shared.world.store_time());
        rig.shared.world.move_store(later);
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        assert_eq!(slot.lease().map(|lease| lease.task), Some(task));
        rig.engine.release();
    }

    #[test]
    fn every_other_error_takes_the_wildcard_arm() {
        let others = [
            KernelError::NotBuilt,
            KernelError::Unproven(CheckStage::Evidence),
            KernelError::WrongTask,
            KernelError::NotCorrelated,
            KernelError::PayloadMissing,
            KernelError::TooLarge,
            KernelError::NotLeased,
            KernelError::Denied(DenialKind::Oversight),
            KernelError::Trace(tod_core::trace::TraceError::UnknownTrace),
        ];
        for error in others {
            for moved in [false, true] {
                let failure = classify(&error, moved).expect_err("no class");
                assert_eq!(failure.id, FailureId::UnclassifiedError);
                assert_eq!(failure.detail, format!("{error:?}"));
            }
        }
    }
}
