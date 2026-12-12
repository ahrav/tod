//! The role steps: plain code over a slot context, each doing one enabled thing.

pub mod intake;
pub mod tasks;
pub mod waits;

use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{Event, EventStatus, OperationState, Task, TaskState, WaitState};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{Kernel, KernelError};

use crate::ports::Verb;
use crate::report::{Failure, FailureId};
use crate::slot::{Attempt, SlotContext};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Acted,
    Idle,
}

pub trait Role: Send {
    /// # Errors
    ///
    /// The failure that ends the case.
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure>;
}

/// `Refused` holds the refusals the contract names: `Denied`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`,
/// `OutcomeUnknown` and `SourceUnreadable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Refused,
    Unavailable,
    Absent,
    NotDue,
    OutOfRange,
    Moved,
}

/// The one classification of a verb's error. `moved` says that the caller found the record the verb needed in
/// another state after the call, so `IllegalTransition` names a state that moved under the call: a claim whose
/// task left `Pending` and `Running`, a park whose wait a nested settlement closed.
///
/// # Errors
///
/// `unclassified-error`, naming the value, for every other error.
pub fn classify(error: &KernelError, moved: bool) -> Result<Class, Failure> {
    use KernelError as E;
    Ok(match error {
        E::Denied(_) | E::LeaseLost | E::LeaseHeld | E::TaskCancelled => Class::Refused,
        E::OutcomeUnknown | E::SourceUnreadable => Class::Refused,
        E::Unavailable => Class::Unavailable,
        E::NotFound(_) => Class::Absent,
        E::NotDue => Class::NotDue,
        E::OutOfRange => Class::OutOfRange,
        E::IllegalTransition if moved => Class::Moved,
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

fn event_of<'a>(snapshot: &'a Snapshot, row: &Row) -> Option<&'a Event> {
    let ours = |event: &&Event| event.delivery_id == row.delivery && event.correlation_id.is_none();
    snapshot.events().filter(ours).last()
}

/// The stored task that the first row's event of `planned` is bound to.
pub fn task_of<'a>(snapshot: &'a Snapshot, planned: &PlannedTask) -> Option<&'a Task> {
    let event = event_of(snapshot, planned.rows.first()?)?;
    snapshot.task(event.task?)
}

/// Each row's state for `task`, as `end_work` closes a row: the row's event is `Handled` and bound to the task,
/// and its wait is stored for the task and not `Open`, or its operation, the first of the task's at the row's
/// destination in key order, is `Confirmed`.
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
                let mut ours = snapshot.operations();
                let operation = ours.find(|held| held.task == task.id && held.destination == *to);
                let written = |id| {
                    let log = snapshot.destinations().get(to);
                    log.is_some_and(|log| log.writes.iter().any(|write| write.operation == id))
                };
                match operation {
                    Some(held) if held.state == OperationState::Unknown && !written(held.id) => {
                        return RowState::Passed;
                    }
                    held => held.is_some_and(|held| held.state == OperationState::Confirmed),
                }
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

/// Runs `act` unless the memory holds `attempt` on the current state, and holds `attempt` there where `act`
/// changed nothing.
///
/// # Errors
///
/// `act`'s failure.
pub fn attempt(
    ctx: &mut SlotContext,
    attempt: Attempt,
    act: impl FnOnce(&mut SlotContext) -> Result<Did, Failure>,
) -> Result<Did, Failure> {
    if ctx.tried(attempt) {
        return Ok(Did::Idle);
    }
    let before = ctx.stamp();
    let did = act(ctx)?;
    if ctx.stamp() == before {
        ctx.remember(attempt, before);
    }
    Ok(did)
}

/// Calls a fenced verb under the slot's lease value, `None` where the slot holds none. `LeaseLost` and
/// `TaskCancelled` drop the lease value; the slot never tests the token or the expiry itself.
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

/// A task the slot may claim: `Pending` or `Running`, with an open row or with every row closed, and held by
/// the slot's own worker only past the stored expiry. A task whose rows that are not closed are all passed is no
/// candidate.
fn claimable(ctx: &SlotContext, snapshot: &Snapshot, task: &Task, planned: &PlannedTask) -> bool {
    let rows = rows(snapshot, task, planned);
    let work = rows.contains(&RowState::Open) || rows.iter().all(|&row| row == RowState::Closed);
    let own = task.lease_holder == Some(ctx.worker())
        && task
            .lease_expires_at
            .is_some_and(|expiry| snapshot.at() <= expiry);
    matches!(task.state, TaskState::Pending | TaskState::Running) && work && !own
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
        let key = Attempt::new("claim", ordinal, 0);
        let task = task_of(&snapshot, planned);
        if let Some(task) = task.filter(|task| claimable(ctx, &snapshot, task, planned))
            && !ctx.tried(key)
        {
            candidates.push((key, task.id));
        }
    }
    let Some(count) = u64::try_from(candidates.len())
        .ok()
        .filter(|&count| count > 0)
    else {
        return Ok(Did::Idle);
    };
    let pick = usize::try_from(ctx.draw(count)).expect("a draw below the count fits");
    let (key, task) = candidates[pick];
    attempt(ctx, key, |ctx| {
        match ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task)) {
            Ok(lease) => ctx.keep_lease(lease),
            Err(error) => {
                let now = ctx.world().snapshot();
                let state = now.task(task).map(|held| held.state);
                let moved = !matches!(state, Some(TaskState::Pending | TaskState::Running));
                classify(&error, moved)?;
            }
        }
        Ok(Did::Acted)
    })
}

/// Finishes the task of the slot's lease value once, when each of its rows is closed. The lease value is
/// dropped when the finish applies, or when the stored task is already `Done`.
///
/// # Errors
///
/// An unclassified error of the finish.
pub fn finish(ctx: &mut SlotContext, work: &ExpectedWork) -> Result<Did, Failure> {
    let Some(task) = ctx.lease().map(|lease| lease.task) else {
        return Ok(Did::Idle);
    };
    let snapshot = ctx.world().snapshot();
    let planned = work
        .tasks
        .iter()
        .enumerate()
        .find_map(|(ordinal, planned)| {
            let held = task_of(&snapshot, planned).filter(|held| held.id == task)?;
            Some((ordinal, held, planned))
        });
    let Some((ordinal, held, planned)) = planned else {
        return Ok(Did::Idle);
    };
    if held.state == TaskState::Done {
        ctx.drop_lease();
        return Ok(Did::Idle);
    }
    let closed = rows(&snapshot, held, planned)
        .iter()
        .all(|&row| row == RowState::Closed);
    if !closed || held.state != TaskState::Running {
        return Ok(Did::Idle);
    }
    let verb = Verb::CommitStep {
        handled: Vec::new(),
        waits: Vec::new(),
        destinations: Vec::new(),
    };
    attempt(ctx, Attempt::new("finish", ordinal, 0), |ctx| {
        let step = || Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step())) {
            Some(Ok(())) => ctx.drop_lease(),
            Some(Err(error)) => {
                let now = ctx.world().snapshot();
                let moved = now
                    .task(task)
                    .is_some_and(|held| held.state != TaskState::Running);
                classify(&error, moved)?;
            }
            None => {}
        }
        Ok(Did::Acted)
    })
}

#[cfg(test)]
mod tests {
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{
        DeliveryId, DeliveryKey, EffectKind, Key, OperationId, OperationState, TaskId, TaskState,
        Timestamp,
    };
    use tod_core::verbs::{EffectRequest, Step, StepEnd};
    use tod_kernel::{DenialKind, KernelError};

    use super::{Class, Did, attempt, claim, classify, fenced, finish};
    use crate::ports::Verb;
    use crate::ports::scripted::Seen;
    use crate::report::FailureId;
    use crate::slot::{Attempt, SlotContext};
    use crate::world::testing::{A, B, Rig, arrival, rig, source, to};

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

    /// The step that handles the row's event with its intent, and the dispatch of that intent.
    fn step_and_dispatch(rig: &Rig, slot: &mut SlotContext, task: TaskId) -> OperationState {
        let event = rig
            .shared
            .world
            .snapshot()
            .events()
            .next()
            .expect("an event")
            .id;
        let request = EffectRequest::new(
            EffectKind::new("send").expect("a label"),
            to(0),
            b"x".to_vec(),
        );
        let step = Step::new(vec![event], Vec::new(), vec![request], StepEnd::Continue);
        let verb = Verb::CommitStep {
            handled: vec![event],
            waits: Vec::new(),
            destinations: vec![to(0)],
        };
        let stepped = fenced(slot, verb, |kernel, lease| kernel.commit_step(lease, step));
        assert_eq!(stepped, Some(Ok(())));
        let snapshot = rig.shared.world.snapshot();
        let operation = snapshot
            .operations()
            .find(|held| held.task == task)
            .expect("the intent")
            .id;
        let sent = fenced(slot, Verb::Dispatch(operation), |kernel, lease| {
            kernel.dispatch(lease, operation)
        });
        sent.expect("a lease").expect("a dispatch")
    }

    #[test]
    fn a_refused_claim_is_remembered_until_the_store_clock_passes_the_expiry() {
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
        rig.shared.world.move_store(expiry);
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert!(second.lease().is_none(), "the lease is live at its expiry");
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
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert!(slot.lease().is_none());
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
        rig.shared.world.host().destination().drop_next_request();
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task),
            OperationState::Unknown
        );
        assert_eq!(
            finish(&mut slot, &work),
            Ok(Did::Idle),
            "the passed row bars the finish"
        );
        let mut other = rig.slot(B, 0);
        let expiry = slot.lease().expect("a lease").expires_at;
        rig.shared
            .world
            .move_store(Timestamp::from_millis(expiry.as_millis() + 1));
        assert_eq!(claim(&mut other, &work), Ok(Did::Idle));
        assert_eq!(starts(&rig, B, claims), 0);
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
        let held = rig
            .shared
            .world
            .snapshot()
            .task(task)
            .cloned()
            .expect("the task");
        let kind = EffectKind::new("send").expect("a label");
        let any = OperationId::derive(held.compartment, task, held.serves, &kind, &to(0));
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
        let key = Attempt::new("test", 0, 0);
        let mut runs = 0;
        let mut act = |_: &mut SlotContext| {
            runs += 1;
            Ok(Did::Acted)
        };
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Acted));
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Idle));
        rig.shared.world.push(0, arrival("k1"));
        assert_eq!(attempt(&mut slot, key, &mut act), Ok(Did::Acted));
        assert_eq!(runs, 2);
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
            (KernelError::LeaseLost, Class::Refused),
            (KernelError::LeaseHeld, Class::Refused),
            (KernelError::TaskCancelled, Class::Refused),
            (KernelError::OutcomeUnknown, Class::Refused),
            (KernelError::SourceUnreadable, Class::Refused),
            (KernelError::Unavailable, Class::Unavailable),
            (KernelError::NotFound(key), Class::Absent),
            (KernelError::NotDue, Class::NotDue),
            (KernelError::OutOfRange, Class::OutOfRange),
        ];
        for (error, class) in classes {
            assert_eq!(classify(&error, false), Ok(class));
        }
    }
}
