//! The role steps: plain code over a slot context, each doing one enabled thing.

pub mod intake;
pub mod operator;
pub mod restarts;
pub mod reviewer;
pub mod tasks;
pub mod waits;
pub mod worker;

use tod_core::message::{self, is_owner_bound};
use tod_core::ports::record_store::Record;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot};
use tod_core::records::{
    CorrelationId, DestinationId, Event, EventStatus, Key, Operation, OperationId, OperationState,
    Task, TaskId, TaskState, WaitState,
};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{CheckStage, DenialKind, Kernel, KernelError};

use crate::ports::{Found, Stage, Verb, Window};
use crate::report::{Failure, FailureId};
use crate::slot::{Attempt, SlotContext};
use crate::world::World;

/// The decision kind of a claim's pick: the candidate count and the chosen task's plan ordinal.
pub const CLAIM: u16 = 0x0200;

pub const FINISH_UNPROVEN: &str = "finish.unproven";

pub const BIND_TOO_LARGE: &str = "bound.bind_too_large";
pub const MARK_TOO_LARGE: &str = "bound.mark_too_large";
pub const FINISH_TOO_LARGE: &str = "bound.finish_too_large";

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
/// `TaskCancelled`, `OutcomeUnknown` and `SourceUnreadable`, and the two refusals of `claim`, `Paused` and
/// `RestartBound`. `Contended` is a correct kernel's answer where the records kept changing under the call; the
/// decision file of the error classes lists its sources.
/// For `Unproven(ProtectedCheck)`, `finish_class` returns `Refused` when `judged` is true and `window` is `None`
/// or contains a `Window` with `refused` set to true. `Unproven(UnseenRun)` requires a judged finish and
/// a recorded refusal in the unseen window.
/// For `TooLarge`, `windowed` returns `Refused` when `size` is `None` or contains a `Window` with `refused` set to
/// true.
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

/// `moved` records the caller's observation that the verb's precondition no longer holds.
///
/// # Errors
///
/// `unclassified-error`, naming the value, for every other error.
pub fn classify(error: &KernelError, moved: bool) -> Result<Class, Failure> {
    use KernelError as E;
    Ok(match error {
        E::Denied(DenialKind::Read | DenialKind::Publish) => Class::Refused,
        E::LeaseLost | E::LeaseHeld | E::TaskCancelled => Class::Refused,
        E::Paused | E::RestartBound => Class::Refused,
        E::OutcomeUnknown | E::SourceUnreadable => Class::Refused,
        E::Unavailable => Class::Unavailable,
        E::NotFound(_) => Class::Absent,
        E::NotDue => Class::NotDue,
        E::OutOfRange => Class::OutOfRange,
        E::IllegalTransition if moved => Class::Moved,
        E::Contended => Class::Contended,
        other => {
            return Err(Failure {
                id: FailureId::UnclassifiedError,
                detail: format!("{other:?}"),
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
    let mut events = snapshot
        .events()
        .filter(|event| event.delivery_id == row.delivery);
    let first = events.next()?;
    (first.correlation_id.is_none() && events.next().is_none()).then_some(first)
}

/// Each row's state for `task`, as `end_work` closes a row: the row's event is `Handled` and bound to the task,
/// and its wait is stored for the task and not `Open`, or the one operation of the task at the row's
/// destination is `Confirmed`. Two operations of the task at that destination leave the row open. A passed row
/// reads the operation alone.
pub fn rows(snapshot: &Snapshot, task: &Task, planned: &PlannedTask) -> Vec<RowState> {
    row_states(
        planned,
        |row| event_of(snapshot, row).is_some_and(|event| handled(event, task.id)),
        |id| {
            snapshot
                .wait(id)
                .is_some_and(|wait| wait.task == task.id && wait.state != WaitState::Open)
        },
        |to| {
            effect_state(
                snapshot
                    .operations()
                    .filter(|op| op.task == task.id && &op.destination == to),
                |op| {
                    snapshot
                        .destinations()
                        .get(to)
                        .is_some_and(|log| log.writes.iter().any(|write| write.operation == op.id))
                },
            )
        },
    )
    .collect()
}

fn handled(event: &Event, task: TaskId) -> bool {
    event.status == EventStatus::Handled && event.task == Some(task)
}

fn effect_state<'a>(
    mut matches: impl Iterator<Item = &'a Operation>,
    written: impl FnOnce(&Operation) -> bool,
) -> RowState {
    match matches.next().filter(|_| matches.next().is_none()) {
        Some(op) if op.state == OperationState::Confirmed => RowState::Closed,
        Some(op) if op.state == OperationState::Unknown && !written(op) => RowState::Passed,
        _ => RowState::Open,
    }
}

fn row_states(
    planned: &PlannedTask,
    handled: impl Fn(&Row) -> bool,
    settled: impl Fn(CorrelationId) -> bool,
    mut effect: impl FnMut(&DestinationId) -> RowState,
) -> impl Iterator<Item = RowState> {
    planned.rows.iter().map(move |row| {
        let progress = match &row.kind {
            RowKind::Wait(id) if settled(*id) => RowState::Closed,
            RowKind::Wait(_) => RowState::Open,
            RowKind::Effect(to) => effect(to),
        };
        if progress == RowState::Closed && !handled(row) {
            RowState::Open
        } else {
            progress
        }
    })
}

fn live_progress(world: &World, task: TaskId, planned: &PlannedTask, first: &Event) -> RowState {
    let mut operations = None;
    let rows = row_states(
        planned,
        |row| {
            if row.delivery == first.delivery_id {
                handled(first, task)
            } else {
                world
                    .unique_event(&row.delivery)
                    .is_some_and(|event| handled(&event, task))
            }
        },
        |id| matches!(world.read(&Key::Wait(id)), Some(Record::Wait(wait)) if wait.task == task && wait.state != WaitState::Open),
        |to| {
            let ops = operations.get_or_insert_with(|| world.task_operations(task));
            effect_state(ops.iter().filter(|op| &op.destination == to), |op| {
                world.holds_write(op)
            })
        },
    );
    let mut progress = RowState::Closed;
    for row in rows {
        match row {
            RowState::Open => return RowState::Open,
            RowState::Passed => progress = RowState::Passed,
            RowState::Closed => (),
        }
    }
    progress
}

/// `passed_unknowns` returns `Some(count)` of `task`'s `Unknown` operations when `worker::first_task` yields a
/// `held.id` equal to `task` for an entry in `work.tasks` and `live_progress` returns `RowState::Passed` for that
/// match.
pub(crate) fn passed_unknowns(world: &World, task: TaskId, work: &ExpectedWork) -> Option<u32> {
    let (planned, first) = work.tasks.iter().find_map(|planned| {
        let (first, held) = worker::first_task(planned, world)?;
        (held.id == task).then_some((planned, first))
    })?;
    let passed = live_progress(world, task, planned, &first) == RowState::Passed;
    let operations = passed.then(|| world.task_operations(task))?;
    let unknown = operations
        .iter()
        .filter(|op| op.state == OperationState::Unknown);
    Some(u32::try_from(unknown.count()).unwrap_or(u32::MAX))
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
    if class == Some(Class::Contended) {
        ctx.remember_contended(attempt, ctx.stamp());
    } else if ctx.stamp() == before {
        ctx.remember(attempt, ctx.stamp());
    } else {
        ctx.forget(attempt);
    }
    Ok(Did::Acted)
}

/// Calls a fenced verb under the slot's lease value, `None` where the slot holds none. `LeaseLost` and
/// `TaskCancelled` drop the lease value. The held lease goes to the kernel as it is, with no test of its token
/// or its expiry.
///
/// # Panics
///
/// Where the slot holds a lease value and `verb` is not fenced, as `SlotContext::call` panics: `IntakeHealth`,
/// and every verb other than `CommitStep`, `RegisterWait`, `RequestEffect` and `Dispatch`. With no lease value
/// `fenced` returns `None` and judges no verb.
#[must_use = "a fenced verb's error is classified by the caller"]
pub fn fenced<T>(
    ctx: &mut SlotContext,
    verb: Verb,
    run: impl FnOnce(&Kernel, &Lease) -> Result<T, KernelError>,
) -> Option<Result<T, KernelError>> {
    use KernelError::{LeaseLost, TaskCancelled};
    let lease = ctx.lease()?.clone();
    let result = ctx.call(verb, Some(&lease), |kernel| run(kernel, &lease));
    if matches!(result, Err(LeaseLost | TaskCancelled)) {
        ctx.drop_lease();
    }
    Some(result)
}

pub fn step_verb(step: &Step) -> Verb {
    let destinations = step.effects.iter().map(|e| e.destination.clone()).collect();
    Verb::CommitStep {
        then: step.then,
        handled: step.handled.clone(),
        waits: step.waits.iter().map(|wait| wait.correlation_id).collect(),
        destinations,
    }
}

/// A task the slot may claim: `Pending` or `Running`, with an open row or with every row closed, and held by
/// the slot's own worker only past the stored expiry. A task whose rows that are not closed are all passed is no
/// candidate.
fn claimable(ctx: &SlotContext, first: &Event, task: &Task, planned: &PlannedTask) -> bool {
    if !matches!(task.state, TaskState::Pending | TaskState::Running) {
        return false;
    }
    if task.lease_holder == Some(ctx.worker())
        && task
            .lease_expires_at
            .is_some_and(|at| ctx.world().store_time() <= at)
    {
        return false;
    }
    live_progress(ctx.world(), task.id, planned, first) != RowState::Passed
}

/// The class of a claim's `error`. For `IllegalTransition` the claim reads the stored task through `stored`
/// after the call, and the task moved where it is `Done` or `Cancelled`, the two states from which the reference
/// kernel's claim refuses; an absent task and every other state read as not moved. Every other error is
/// classified with `moved` false and leaves `stored` unread.
fn claim_class(
    error: &KernelError,
    stored: impl FnOnce() -> Option<TaskState>,
) -> Result<Class, Failure> {
    let moved = matches!(error, KernelError::IllegalTransition)
        && matches!(stored(), Some(TaskState::Done | TaskState::Cancelled));
    classify(error, moved)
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
    let mut candidates = Vec::new();
    for (ordinal, planned) in work.tasks.iter().enumerate() {
        let key = Attempt("claim", ordinal, 0);
        if !ctx.tried(key)
            && let Some(first) = planned
                .rows
                .first()
                .and_then(|row| ctx.world().unique_event(&row.delivery))
            && let Some(task) = first.task.and_then(|id| ctx.world().task(id))
            && claimable(ctx, &first, &task, planned)
        {
            candidates.push((ordinal, (key, task.id)));
        }
    }
    let Some((key, task)) = ctx.pick(CLAIM, candidates) else {
        return Ok(Did::Idle);
    };
    attempt(ctx, key, |ctx| {
        match ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task)) {
            Ok(lease) => {
                ctx.keep_lease(lease);
                Ok(None)
            }
            Err(error) => {
                let stored = || ctx.world().task(task).map(|held| held.state);
                claim_class(&error, stored).map(Some)
            }
        }
    })
}

/// A judged finish can report `ProtectedCheck` with a refused or absent window. `UnseenRun` requires
/// a window that observed the visible stage pass and the unseen stage fail in the same state.
fn finish_class(
    error: &KernelError,
    window: Option<Window>,
    judged: bool,
) -> Result<Class, Failure> {
    let supported = match error {
        KernelError::Unproven(CheckStage::ProtectedCheck) => window.is_none_or(|w| w.refused),
        KernelError::Unproven(CheckStage::UnseenRun) => window.is_some_and(|w| w.refused),
        _ => false,
    };
    if supported && judged {
        return Ok(Class::Refused);
    }
    classify(error, false)
}

/// `windowed` returns `Ok(Class::Refused)` for `TooLarge` when `size` is `None` or the window's `refused` field
/// is `true`. It delegates every other error to `classify(error, false)`.
///
/// # Errors
///
/// If `error` is `TooLarge` and `size` contains a window with `refused == false`, `windowed` returns a
/// `Failure` with `id` set to `FailureId::UnclassifiedError` and `detail` set to the debug representation of
/// `error`.
pub fn windowed(error: &KernelError, size: Option<Window>) -> Result<Class, Failure> {
    if *error == KernelError::TooLarge && size.is_none_or(|window| window.refused) {
        return Ok(Class::Refused);
    }
    classify(error, false)
}

/// `sized` increments `counter` once per successfully classified `KernelError::TooLarge`.
fn sized(
    ctx: &mut SlotContext,
    error: &KernelError,
    counter: &'static str,
) -> Result<Class, Failure> {
    let class = windowed(error, ctx.window(Stage::Size))?;
    if *error == KernelError::TooLarge {
        ctx.count(counter);
    }
    Ok(class)
}

/// `found` returns clause `answer.found` when `ctx.found()` is `Some(watched)` and `watched != Some(answer)`,
/// including when `watched` is `None`.
///
/// # Errors
///
/// The failure detail includes `watched` and `answer` in debug format.
pub fn found(ctx: &SlotContext, answer: Found) -> Result<(), Failure> {
    match ctx.found() {
        Some(watched) if watched != Some(answer) => Err(Failure {
            id: FailureId::Clause("answer.found".to_owned()),
            detail: format!("the stored rows give {watched:?} and the kernel answered {answer:?}"),
        }),
        _ => Ok(()),
    }
}

/// `settled` checks a dispatch's answer against the slot's watch.
///
/// # Errors
///
/// `found` can return clause `answer.found`. A failed `Denied(Publish)` watch check returns `unclassified-error`
/// with the debug representation of the kernel error.
pub fn settled(
    ctx: &SlotContext,
    operation: OperationId,
    sent: &Result<OperationState, KernelError>,
) -> Result<(), Failure> {
    let error = match sent {
        Ok(state) => return found(ctx, Found::Settled(*state)),
        Err(KernelError::OutcomeUnknown) => {
            return found(ctx, Found::Settled(OperationState::Unknown));
        }
        Err(error @ KernelError::Denied(DenialKind::Publish)) => error,
        Err(_) => return Ok(()),
    };
    if misaddressed(ctx, operation) {
        return Ok(());
    }
    found(ctx, Found::Denied).map_err(|_| Failure {
        id: FailureId::UnclassifiedError,
        detail: format!("{error:?}"),
    })
}

/// `Kernel::mark` denies an owner-bound send whose payload header differs from the task's id and scope.
fn misaddressed(ctx: &SlotContext, operation: OperationId) -> bool {
    let held = match ctx.world().read(&Key::Operation(operation)) {
        Some(Record::Operation(held)) if is_owner_bound(&held.destination) => held,
        _ => return false,
    };
    let stored = tasks::payload(ctx, &held).zip(ctx.world().task(held.task));
    stored.is_some_and(|(payload, task)| {
        let header = message::read(&payload).map(|header| (header.task, header.scope));
        header != Some((task.id, task.scope))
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
    let mut tasks = work.tasks.iter().enumerate();
    let planned = tasks.find_map(|(ordinal, planned)| {
        let first = ctx.world().unique_event(&planned.rows.first()?.delivery)?;
        (first.task == Some(task)).then_some((ordinal, first, planned))
    });
    let Some((ordinal, first, planned)) = planned else {
        return Ok(Did::Idle);
    };
    let Some(held) = ctx.world().task(task) else {
        return Ok(Did::Idle);
    };
    if held.state == TaskState::Running {
        match live_progress(ctx.world(), task, planned, &first) {
            RowState::Open => return Ok(Did::Idle),
            RowState::Passed => {
                ctx.drop_lease();
                return Ok(Did::Acted);
            }
            RowState::Closed => (),
        }
    } else {
        ctx.drop_lease();
        return Ok(Did::Acted);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
    attempt(ctx, Attempt("finish", ordinal, 0), |ctx| {
        let verb = step_verb(&step);
        let Some(Err(error)) = fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
        else {
            ctx.drop_lease();
            return Ok(None);
        };
        let judged = ctx.world().judged().is_some();
        let class = if error == KernelError::TooLarge {
            sized(ctx, &error, FINISH_TOO_LARGE)?
        } else {
            let stage = if error == KernelError::Unproven(CheckStage::UnseenRun) {
                Stage::Unseen
            } else {
                Stage::Protected
            };
            finish_class(&error, ctx.window(stage), judged)?
        };
        if matches!(error, KernelError::Unproven(_)) {
            ctx.count(FINISH_UNPROVEN);
        }
        Ok(Some(class))
    })
}

#[cfg(test)]
pub(crate) mod faults;
#[cfg(test)]
pub(crate) mod fixture;

#[cfg(test)]
mod tests {
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{
        CancelRule, ClaimState, CorrelationId, DeliveryId, DeliveryKey, EffectKind, EventKind, Key,
        OperationState, TaskId, TaskState, Timestamp, Trigger,
    };
    use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Lease, Step, StepEnd, WaitRequest};
    use tod_kernel::{CheckStage, DenialKind, KernelError};

    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::record_store::{CommitError, Record, Versioned};
    use tod_core::predicates::Snapshot;
    use tod_core::records::{EventId, OperationId, WaitState};

    use super::fixture::{
        PARK_DEADLINE, another, before_calls, claims, methods_since, operation_at, park, park_step,
        past, planned, send_request, starts, step_and_dispatch, step_to,
    };
    use super::{
        Class, Did, FINISH_TOO_LARGE, FINISH_UNPROVEN, RowState, attempt, claim, classify, fenced,
        finish, finish_class, rows, step_verb, windowed,
    };
    use crate::ports::scripted::{Scripted, Seen};
    use crate::ports::{Call, Engine, Grant, Method, Outcome, Probe, SlotId, Stage, Verb, Window};
    use crate::report::FailureId;
    use crate::roles::faults::grant_delivery;
    use crate::seed::below;
    use crate::slot::grounds;
    use crate::slot::{Attempt, Phase, SlotContext};
    use crate::world::testing::{
        A, B, Rig, START, arrival, fixture, put_again, rig, rig_with, source, to,
    };

    /// The claim's classification reads the stored task after an `IllegalTransition` alone: a `Done` or
    /// `Cancelled` task is `Moved`, every other reading an unclassified error, and every other error leaves the
    /// reading unmade.
    #[test]
    fn a_claim_classifies_illegal_transition_by_the_stored_task_alone() {
        use super::claim_class;
        use TaskState::{Cancelled, Done, Pending, Running, Waiting};
        for state in [Some(Done), Some(Cancelled)] {
            let class = claim_class(&KernelError::IllegalTransition, || state);
            assert_eq!(class, Ok(Class::Moved), "{state:?}");
        }
        for state in [None, Some(Pending), Some(Running), Some(Waiting)] {
            let failure =
                claim_class(&KernelError::IllegalTransition, || state).expect_err("no class");
            assert_eq!(
                (failure.id, failure.detail.as_str()),
                (FailureId::UnclassifiedError, "IllegalTransition"),
                "{state:?}"
            );
        }
        let unread = || -> Option<TaskState> {
            panic!("the stored task is read for IllegalTransition alone")
        };
        assert_eq!(
            claim_class(&KernelError::LeaseHeld, unread),
            Ok(Class::Refused)
        );
        assert_eq!(
            claim_class(&KernelError::Unavailable, unread),
            Ok(Class::Unavailable)
        );
    }

    /// The claim's decision record stands ahead of its verb's start mark, with no port call between, and names
    /// the chosen task's plan ordinal: the plan lists the tasks against the order of their keys, so a record
    /// that read the key order would name the other task.
    #[test]
    fn a_claim_s_decision_stands_ahead_of_its_start_mark_and_names_the_plan_ordinal() {
        let rig = rig();
        let mut binder = rig.slot(A, 0);
        let (first, one) = another(&rig, &mut binder, "k1", 0);
        let (second, two) = another(&rig, &mut binder, "k2", 1);
        let (plan, ids) = if one > two {
            (vec![first, second], [one, two])
        } else {
            (vec![second, first], [two, one])
        };
        let work = ExpectedWork::new(plan);
        let world = &rig.shared.world;
        let planned_ids: Vec<_> = work
            .tasks
            .iter()
            .map(|planned| {
                let first = world.unique_event(&planned.rows.first()?.delivery)?;
                world.task(first.task?).map(|held| held.id)
            })
            .collect();
        assert_eq!(
            planned_ids,
            ids.map(Some),
            "the plan resolves to the two tasks"
        );
        assert!(ids[0] > ids[1], "the plan order runs against the key order");
        let stamps = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (sink, engine) = (
            std::sync::Arc::clone(&stamps),
            std::sync::Arc::clone(&rig.engine),
        );
        let mut shared = rig.shared.clone();
        shared.decide = std::sync::Arc::new(move |slot, kind, value| {
            let at = engine.seen().len();
            crate::ports::hold(&sink, "stamps").push((slot, kind, value, at));
        });
        let mut claimer = SlotContext::new(B, shared, InMemoryEntropy::new(3), 0);
        assert_eq!(claim(&mut claimer, &work), Ok(Did::Acted));
        let stamped = crate::ports::hold(&stamps, "stamps").clone();
        let [(slot, kind, value, at)] = stamped.as_slice() else {
            panic!("one decision: {stamped:?}");
        };
        let reference = InMemoryEntropy::new(3);
        let expected = below(&reference, 2);
        assert_eq!(
            (*slot, *kind, *value),
            (B, super::CLAIM, (2 << 32) | expected),
            "two candidates, and the plan ordinal of the claimer's first draw"
        );
        assert_eq!(
            claimer.draw(u64::MAX),
            below(&reference, u64::MAX),
            "the claim draws once, for its pick"
        );
        let task = ids[usize::try_from(expected).expect("a small ordinal")];
        assert_eq!(claimer.lease().map(|lease| lease.task), Some(task));
        let seen = rig.engine.seen();
        assert!(
            matches!(&seen[*at], Seen::Start(B, Verb::Claim(claimed), None) if *claimed == task),
            "the next entry behind the decision is the claim's start mark: {:?}",
            seen[*at]
        );
    }

    /// The claimer's draw selects the task of the higher key; a cancel of that task nested ahead of the claim's
    /// first port call makes the kernel answer `IllegalTransition`. The claim reads the selected task after the
    /// call, `Cancelled`, and classifies the answer `Moved`, while the other task stands `Pending`: a reader of
    /// the lower key's task would leave the error unclassified.
    #[test]
    fn a_claim_reads_the_selected_task_after_a_nested_cancel() {
        let rig = rig();
        let mut binder = rig.slot(A, 0);
        let (first, one) = another(&rig, &mut binder, "k1", 0);
        let (second, two) = another(&rig, &mut binder, "k2", 1);
        let (plan, ids) = if one > two {
            (vec![first, second], [one, two])
        } else {
            (vec![second, first], [two, one])
        };
        let work = ExpectedWork::new(plan);
        let seed = (0..64)
            .find(|&seed| below(&InMemoryEntropy::new(seed), 2) == 0)
            .expect("a seed whose first draw picks plan ordinal 0");
        let (selected, bystander) = (ids[0], ids[1]);
        assert!(selected > bystander, "the selected task has the higher key");
        let mut claimer = SlotContext::new(B, rig.shared.clone(), InMemoryEntropy::new(seed), 0);
        let world = std::sync::Arc::clone(&rig.shared.world);
        rig.engine.nest(B, before_calls(&rig, B), move || {
            host_kernel(&world).cancel_task(selected).expect("a cancel");
        });
        assert_eq!(claim(&mut claimer, &work), Ok(Did::Acted), "Moved");
        assert!(rig.engine.unused().is_empty(), "the nested cancel ran");
        assert!(claimer.lease().is_none());
        let seen = rig.engine.seen();
        let marked = seen.iter().find_map(|entry| match entry {
            Seen::Start(B, Verb::Claim(claimed), None) => Some(*claimed),
            _ => None,
        });
        assert_eq!(marked, Some(selected));
        let snapshot = rig.shared.world.snapshot();
        let state = |id| snapshot.task(id).map(|held| held.state);
        assert_eq!(
            (state(selected), state(bystander)),
            (Some(TaskState::Cancelled), Some(TaskState::Pending))
        );
        rig.engine.release();
    }

    #[test]
    fn claim_and_finish_select_and_close_a_task_without_full_snapshots() {
        use std::sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        };
        let mut rig = rig();
        let builds = Arc::new(AtomicU64::new(0));
        Arc::get_mut(&mut rig.shared.world)
            .expect("the rig has no slots")
            .snapshot_builds = Some(Arc::clone(&builds));
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        assert_eq!(finish(&mut slot, &work), Ok(Did::Idle));
        assert_eq!(builds.load(Ordering::Relaxed), 0);
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
            OperationState::Confirmed
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert_eq!(builds.load(Ordering::Relaxed), 0);
        assert_eq!(rig.shared.world.task(task).unwrap().state, TaskState::Done);
    }

    #[test]
    fn a_task_with_only_an_unknown_unwritten_operation_is_set_aside() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        let expiry = slot.lease().expect("a claimed task").expires_at;
        let id = super::fixture::step_to(&rig, &mut slot, task, &work.tasks[0].rows[0]);
        let snapshot = rig.shared.world.snapshot();
        let mut operation = snapshot.operation(id).expect("the intent").clone();
        operation.state = OperationState::Unknown;
        let version = snapshot.records()[&Key::Operation(id)].version();
        let put = Transaction::new().put(Record::Operation(operation), Expect::Version(version));
        rig.shared
            .world
            .host()
            .record_store()
            .commit(put)
            .expect("an unknown outcome without a write");
        assert!(
            rig.shared.world.snapshot().destinations()[&to(0)]
                .writes
                .is_empty()
        );
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert!(slot.lease().is_none());
        rig.shared.world.move_store(past(expiry));
        assert_eq!(claim(&mut slot, &work), Ok(Did::Idle));
        assert_eq!(starts(&rig, A, claims), 1);
        assert_eq!(
            rig.shared
                .world
                .snapshot()
                .task(task)
                .expect("the unfinished task")
                .state,
            TaskState::Running
        );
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
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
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
            then: StepEnd::Continue,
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
            (KernelError::Paused, Class::Refused),
            (KernelError::RestartBound, Class::Refused),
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
        let (mut work, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        work.tasks[0].rows[0].kind = RowKind::Wait(correlation);
        claim(&mut slot, &work).expect("a claim");
        park(&rig, &mut slot, &work.tasks[0].rows[0], PARK_DEADLINE);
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

    /// The four port calls of a claim that commits at its first plan: the store's scope row, the task, the
    /// store's time and the commit. A step nested ahead of either `Get` runs behind the role's selection, and a
    /// step nested ahead of `Now` or `Commit` runs behind the claim's read of the task as well.
    const CLAIM_CALLS: [Method; 4] = [Method::Get, Method::Get, Method::Now, Method::Commit];

    /// Nests `step` ahead of the `nth` port call that `slot` makes from now on, and has it assert that this call
    /// is `method`.
    fn nest_at(
        rig: &Rig,
        slot: SlotId,
        nth: usize,
        method: Method,
        step: impl FnOnce() + Send + 'static,
    ) {
        let engine = std::sync::Arc::downgrade(&rig.engine);
        let at = before_calls(rig, slot) + u32::try_from(nth).expect("a small count");
        rig.engine.nest(slot, at, move || {
            let seen = engine.upgrade().expect("the rig is running").seen();
            assert!(
                matches!(seen.last(), Some(Seen::Before(at, call)) if *at == slot && call.method == method),
                "the step runs ahead of the call's {method:?}"
            );
            step();
        });
    }

    /// The holder parks the task inside the contender's claim, behind the role's selection, with the holder's
    /// lease past its expiry. `Kernel::claim` grants a parked task whose lease has expired, so the slot keeps
    /// the granted lease. Where the park runs behind the claim's read of the task as `Running`, the claim's
    /// first commit conflicts and its second plan reads the task `Waiting`.
    #[test]
    fn a_claim_takes_over_a_task_that_a_nested_step_parked() {
        for (nth, method) in CLAIM_CALLS.into_iter().enumerate() {
            let rig = rig();
            let (mut holder, mut contender) = (rig.slot(A, 0), rig.slot(B, 0));
            let (mut work, task) = planned(&rig, &mut holder);
            let id = CorrelationId::mint(START, 9).expect("an id");
            work.tasks[0].rows[0].kind = RowKind::Wait(id);
            claim(&mut holder, &work).expect("the first claim");
            let lease = holder.lease().cloned().expect("a lease");
            let step = park_step(&rig, task, &work.tasks[0].rows[0], PARK_DEADLINE);
            let now = past(lease.expires_at);
            rig.shared.world.move_store(now);
            nest_at(&rig, B, nth, method, move || {
                let parked = fenced(&mut holder, step_verb(&step), |kernel, lease| {
                    kernel.commit_step(lease, step)
                });
                assert_eq!(parked, Some(Ok(())));
            });
            assert_eq!(claim(&mut contender, &work), Ok(Did::Acted), "{method:?}");
            assert!(rig.engine.unused().is_empty(), "the nested park ran");
            let token = lease.token.successor().expect("a next token");
            let expires_at = Timestamp::from_millis(now.as_millis() + LEASE_TERM_MS);
            let granted = Lease::new(task, token, expires_at);
            assert_eq!(
                contender.lease(),
                Some(&granted),
                "{method:?}: the slot keeps the lease that `Kernel::claim` grants on the parked task"
            );
            let commits = commits(&rig, B);
            let (applied, conflicted) = commits.split_last().expect("a commit");
            assert_eq!(*applied, Outcome::Done);
            assert_eq!(
                conflicted.len(),
                usize::from(method != Method::Get),
                "{method:?}: a park behind the claim's read conflicts with the claim's first commit"
            );
            let on_task = Outcome::Refused(CommitError::Conflict(Key::Task(task)));
            assert!(
                conflicted.iter().all(|outcome| *outcome == on_task),
                "{method:?}: the claim's first commit meets Conflict on the task's key: {conflicted:?}"
            );
            let plans = 1 + conflicted.len();
            let sequence: Vec<Method> = methods_since(&rig, B, 0).collect();
            assert_eq!(
                sequence,
                CLAIM_CALLS.repeat(plans),
                "{method:?}: the contender's calls, one read, clock and commit for each plan"
            );
            let snapshot = rig.shared.world.snapshot();
            let held = snapshot.task(task).expect("the claimed task");
            assert_eq!(held.state, TaskState::Running);
            assert_eq!(held.fencing_token, token);
            assert_eq!(held.lease_holder, Some(contender.worker()));
            assert_eq!(held.lease_expires_at, Some(expires_at));
            assert_eq!(snapshot.wait(id).expect("the wait").state, WaitState::Open);
            assert_eq!(
                finish(&mut contender, &work),
                Ok(Did::Idle),
                "the row's wait is open, so the slot neither finishes nor sets the value aside"
            );
            assert_eq!(contender.lease(), Some(&granted));
            assert_eq!(
                claim(&mut contender, &work),
                Ok(Did::Idle),
                "a slot that holds a lease value claims nothing"
            );
            assert_eq!(starts(&rig, B, claims), 1);
        }
    }

    /// The old holder's dispatch meets a dropped request inside the contender's claim, behind the role's
    /// selection, with the holder's lease past its expiry. The dispatch puts the operation and its failed entry,
    /// so the task keeps its version and the claim's first commit applies: the contender holds a lease on a task
    /// whose one row is passed. `finish` then sets the lease value aside.
    #[test]
    fn a_claim_commits_over_a_nested_dispatch_that_blocked_its_task() {
        for (nth, method) in CLAIM_CALLS.into_iter().enumerate() {
            let rig = rig();
            let (mut holder, mut contender) = (rig.slot(A, 0), rig.slot(B, 0));
            let (work, task) = planned(&rig, &mut holder);
            claim(&mut holder, &work).expect("the first claim");
            let lease = holder.lease().cloned().expect("a lease");
            grant_delivery(&rig, Grant::FailBefore);
            let operation = step_to(&rig, &mut holder, task, &work.tasks[0].rows[0]);
            let now = past(lease.expires_at);
            rig.shared.world.move_store(now);
            nest_at(&rig, B, nth, method, move || {
                let sent = fenced(&mut holder, Verb::Dispatch(operation), |kernel, lease| {
                    kernel.dispatch(lease, operation)
                });
                assert!(
                    matches!(
                        sent,
                        Some(Ok(OperationState::Unknown) | Err(KernelError::OutcomeUnknown))
                    ),
                    "an unknown outcome answers Unknown or OutcomeUnknown: {sent:?}"
                );
                assert_eq!(
                    sent,
                    Some(Ok(OperationState::Unknown)),
                    "the send that meets the dropped request stores Unknown and answers it"
                );
            });
            let selected = rig.shared.world.snapshot();
            assert_eq!(claim(&mut contender, &work), Ok(Did::Acted), "{method:?}");
            assert!(
                rig.engine.unused().is_empty(),
                "the nested dispatch ran and its request was dropped"
            );
            let token = lease.token.successor().expect("a next token");
            let expires_at = Timestamp::from_millis(now.as_millis() + LEASE_TERM_MS);
            let granted = Lease::new(task, token, expires_at);
            assert_eq!(
                contender.lease(),
                Some(&granted),
                "{method:?}: the claim's answer"
            );
            assert_eq!(commits(&rig, B), [Outcome::Done], "the claim's first plan");
            let claimed = rig.shared.world.snapshot();
            let held = claimed.task(task).expect("the claimed task");
            assert_eq!(held.state, TaskState::Running);
            assert_eq!(held.fencing_token, token);
            assert_eq!(held.lease_holder, Some(contender.worker()));
            assert_eq!(
                held.lease_expires_at,
                Some(expires_at),
                "the claim stores its expiry"
            );
            let stored = claimed.operation(operation).expect("the operation");
            assert_eq!(stored.state, OperationState::Unknown);
            let log = &claimed.destinations()[&to(0)];
            assert!(
                log.writes.is_empty() && log.sends == [operation],
                "one send and no held write"
            );
            assert_eq!(rows(&claimed, held, &work.tasks[0]), [RowState::Passed]);
            let keys = selected.records().keys().chain(claimed.records().keys());
            let moved = |key: &&Key| selected.records().get(*key) != claimed.records().get(*key);
            let written = keys
                .filter(moved)
                .collect::<std::collections::BTreeSet<_>>();
            let failed = claimed.records().iter().filter(|(_, row)| {
                let Record::TraceEntry(entry) = row.record() else {
                    return false;
                };
                let outcome = entry.outcome.as_ref();
                let failed = matches!(outcome, Some(tod_core::records::Outcome::Failed { .. }));
                entry.task == task && entry.inputs == [Key::Operation(operation)] && failed
            });
            let failed: Vec<&Key> = failed.map(|(key, _)| key).collect();
            let [entry] = failed[..] else {
                panic!("the store holds one failed entry of the operation: {failed:?}");
            };
            assert_eq!(
                written.into_iter().collect::<Vec<_>>(),
                [&Key::Task(task), &Key::Operation(operation), entry],
                "the claim put the task, and the dispatch the operation and its failed entry"
            );
            let calls = before_calls(&rig, B);
            assert_eq!(
                finish(&mut contender, &work),
                Ok(Did::Acted),
                "no row is open and one is passed: the slot sets the value aside"
            );
            assert!(contender.lease().is_none());
            assert_eq!(
                rig.shared.world.snapshot(),
                claimed,
                "the set-aside writes nothing: the stored token and holder stay the contender's"
            );
            assert_eq!(before_calls(&rig, B), calls, "and makes no port call");
            assert_eq!(finish(&mut contender, &work), Ok(Did::Idle));
            rig.shared.world.move_store(past(expires_at));
            let mut third = rig.slot(SlotId(2), 0);
            for slot in [&mut contender, &mut third] {
                assert_eq!(
                    claim(slot, &work),
                    Ok(Did::Idle),
                    "past the contender's expiry the blocked task is no candidate"
                );
            }
            assert_eq!(starts(&rig, B, claims), 1);
            assert_eq!(starts(&rig, SlotId(2), claims), 0);
        }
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

    /// The outcome of each commit that `slot` made, in call order.
    fn commits(rig: &Rig, slot: SlotId) -> Vec<Outcome> {
        let seen = rig.engine.seen();
        let commit = |entry: &Seen| match entry {
            Seen::After(at, call, outcome) if *at == slot && call.method == Method::Commit => {
                Some(outcome.clone())
            }
            _ => None,
        };
        seen.iter().filter_map(commit).collect()
    }

    fn host_kernel(world: &crate::world::World) -> tod_kernel::Kernel {
        let worker = tod_core::records::WorkerId::mint(START, 99).expect("an id");
        tod_kernel::Kernel::new(world.host().ports(), worker)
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

    /// A cancel nested behind the finish's read of its task, ahead of its read of the task's open waits (the
    /// staged finish of ticket 58): the finish's commit meets
    /// the raised token, the refusal is classified, the lease value is dropped, and the task stays `Cancelled`.
    #[test]
    fn a_finish_behind_a_nested_cancel_is_refused_and_drops_its_lease_value() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let row = &work.tasks[0].rows[0];
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task, row),
            OperationState::Confirmed
        );
        let world = std::sync::Arc::clone(&rig.shared.world);
        nest_at(&rig, A, 1, Method::OpenWaitsOfTask, move || {
            host_kernel(&world).cancel_task(task).expect("a cancel");
        });
        let before = commits(&rig, A).len();
        assert_eq!(finish(&mut slot, &work), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty(), "the nested cancel ran");
        assert!(slot.lease().is_none(), "the refusal drops the lease value");
        let snapshot = rig.shared.world.snapshot();
        assert_eq!(
            snapshot.task(task).map(|held| held.state),
            Some(TaskState::Cancelled)
        );
        let made = commits(&rig, A).split_off(before);
        assert_eq!(
            made,
            [Outcome::Refused(CommitError::Fenced(task))],
            "the finish makes one commit, refused by the fence"
        );
        rig.engine.release();
    }

    /// A park registers the row's wait and leaves the task `Waiting`; the wait's timeout, due inside the
    /// holder's lease term, settles it and wakes the task to `Pending`. The holder's `finish`, under a live lease,
    /// reads a task that is not `Running` and sets its lease value aside; past the expiry a later claim takes the
    /// task up again through another slot, since every row is closed, and finishes it.
    #[test]
    fn finish_sets_aside_the_lease_of_a_task_that_a_settled_wait_woke_to_pending() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (mut work, task) = planned(&rig, &mut slot);
        let id = CorrelationId::mint(START, 9).expect("an id");
        work.tasks[0].rows[0].kind = RowKind::Wait(id);
        claim(&mut slot, &work).expect("a claim");
        let expiry = slot.lease().expect("a lease").expires_at;
        let deadline = Timestamp::from_millis(expiry.as_millis() - 1_000);
        park(&rig, &mut slot, &work.tasks[0].rows[0], deadline);
        rig.shared.world.move_store(past(deadline));
        let timeout = tod_core::verbs::Settlement::Timeout;
        host_kernel(&rig.shared.world)
            .settle_wait(id, timeout)
            .expect("a due timeout");
        let snapshot = rig.shared.world.snapshot();
        assert_eq!(
            snapshot.task(task).map(|held| held.state),
            Some(TaskState::Pending)
        );
        assert_eq!(
            snapshot.wait(id).map(|wait| wait.state),
            Some(WaitState::TimedOut)
        );
        assert_eq!(
            slot.lease().map(|lease| lease.expires_at),
            Some(expiry),
            "the holder still keeps its lease value"
        );
        assert!(
            rig.shared.world.store_time() < expiry,
            "the lease is live at the finish"
        );
        let calls = before_calls(&rig, A);
        assert_eq!(
            finish(&mut slot, &work),
            Ok(Did::Acted),
            "the set-aside is an action"
        );
        assert!(slot.lease().is_none());
        assert_eq!(
            before_calls(&rig, A),
            calls,
            "the set-aside makes no port call"
        );
        rig.shared.world.move_store(past(expiry));
        let mut other = rig.slot(B, 0);
        assert_eq!(
            claim(&mut other, &work),
            Ok(Did::Acted),
            "every row closed: a candidate"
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
                step_and_dispatch(&rig, &mut second, task, &work.tasks[0].rows[0]);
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
            then: StepEnd::Park,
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
        step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]);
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
            (FailureId::UnclassifiedError, "Unproven(Evidence)")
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
        let (mut work, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        work.tasks[0].rows[0].kind = RowKind::Wait(correlation);
        claim(&mut slot, &work).expect("a claim");
        park(&rig, &mut slot, &work.tasks[0].rows[0], PARK_DEADLINE);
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
            step_and_dispatch(&rig, &mut first, task, &work.tasks[0].rows[0]),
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
    fn a_stale_holder_s_finish_is_refused_and_drops_its_lease_value() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        claim(&mut first, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut first, task, &work.tasks[0].rows[0]),
            OperationState::Confirmed
        );
        let expiry = first.lease().expect("a lease").expires_at;
        rig.shared.world.move_store(past(expiry));
        assert_eq!(claim(&mut second, &work), Ok(Did::Acted));
        assert_eq!(second.lease().map(|lease| lease.task), Some(task));
        let before = commits(&rig, A).len();
        assert_eq!(
            finish(&mut first, &work),
            Ok(Did::Acted),
            "LeaseLost is a refusal, not a failure of the case"
        );
        assert_eq!(
            commits(&rig, A).split_off(before),
            [Outcome::Refused(CommitError::Fenced(task))],
            "the kernel's fence refuses the stale holder's finish"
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

    /// The holder's finish runs as a nested step ahead of the claim's first port call.
    #[test]
    fn a_claim_whose_task_a_nested_finish_ended_is_a_moved_outcome() {
        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut second);
        claim(&mut second, &work).expect("a claim");
        assert_eq!(
            step_and_dispatch(&rig, &mut second, task, &work.tasks[0].rows[0]),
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
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[1].rows[0]),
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
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]),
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
        again.payload_hash = tod_core::records::ContentHash::of(b"another payload");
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
        let again = sibling(&operation, task, "other", &to(0));
        assert_ne!(again.id, operation.id);
        twice.push(Record::Operation(again));
        let doubled = with_records(&base, twice, true);
        let held = doubled.task(task).expect("the task");
        assert_eq!(
            rows(&doubled, held, planned),
            [RowState::Open],
            "two operations of the task at the row's destination"
        );
        let mut beside = records(&base);
        let stranger = TaskId::mint(START, 79).expect("an id");
        let mut foreign = sibling(&operation, stranger, "other", &to(0));
        foreign.state = OperationState::Intended;
        beside.push(Record::Operation(foreign));
        let shared = with_records(&base, beside, true);
        let held = shared.task(task).expect("the task");
        assert_eq!(
            rows(&shared, held, planned),
            [RowState::Closed],
            "another task's operation at the row's destination is not the row's"
        );
    }

    /// The store holds two events of the first row's delivery that differ in their payload hash and their
    /// status. The row resolves to neither, so the plan finds no task. Past the holder's expiry, while the task
    /// stands `Running` and would be a candidate, no slot claims it; once the host cancels the task, the holder's
    /// `finish`, which would set the value of a resolved task aside, finds no planned task and keeps it.
    #[test]
    fn claim_and_finish_pass_over_a_delivery_with_two_differing_events() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        let rig = rig();
        let (mut first, mut second) = (rig.slot(A, 0), rig.slot(B, 0));
        let (work, task) = planned(&rig, &mut first);
        claim(&mut first, &work).expect("a claim");
        let event = rig
            .shared
            .world
            .snapshot()
            .events()
            .next()
            .expect("an event")
            .clone();
        let mut again = event.clone();
        again.id = EventId::mint(START, 78).expect("an id");
        again.payload_hash = tod_core::records::ContentHash::of(b"another payload");
        again.status = tod_core::records::EventStatus::Handled;
        assert_ne!(
            again.payload_hash, event.payload_hash,
            "the payloads differ"
        );
        assert_ne!(again.status, event.status, "the statuses differ");
        let put = Transaction::new().put(Record::Event(again), Expect::Absent);
        let store = rig.shared.world.host().record_store();
        store.commit(put).expect("a second event of the delivery");
        let calls = (before_calls(&rig, A), before_calls(&rig, B));
        let expiry = first.lease().expect("a lease").expires_at;
        rig.shared.world.move_store(past(expiry));
        let state = |rig: &Rig| {
            let snapshot = rig.shared.world.snapshot();
            snapshot.task(task).map(|held| held.state)
        };
        assert_eq!(state(&rig), Some(TaskState::Running));
        assert_eq!(claim(&mut second, &work), Ok(Did::Idle), "no task to claim");
        host_kernel(&rig.shared.world)
            .cancel_task(task)
            .expect("a cancel");
        assert_eq!(state(&rig), Some(TaskState::Cancelled));
        let held = first.lease().cloned();
        assert_eq!(
            finish(&mut first, &work),
            Ok(Did::Idle),
            "no planned task to finish or set aside"
        );
        assert_eq!(first.lease().cloned(), held, "the lease value stays");
        assert_eq!(
            (before_calls(&rig, A), before_calls(&rig, B)),
            calls,
            "neither makes a port call"
        );
        assert_eq!(starts(&rig, B, claims), 0);
    }

    /// The fixture's step refuses a row whose delivery the store holds two events of, even where only one of
    /// them is pending and bound to the task.
    #[test]
    #[should_panic(expected = "one event of the row's delivery")]
    fn the_fixture_s_step_refuses_a_delivery_with_two_events() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let snapshot = rig.shared.world.snapshot();
        let mut again = snapshot.events().next().expect("an event").clone();
        again.id = EventId::mint(START, 78).expect("an id");
        again.status = tod_core::records::EventStatus::Handled;
        let put = Transaction::new().put(Record::Event(again), Expect::Absent);
        let store = rig.shared.world.host().record_store();
        store.commit(put).expect("a second event of the delivery");
        let _ = step_to(&rig, &mut slot, task, &work.tasks[0].rows[0]);
    }

    /// The fixture's operation lookup refuses two operations of one task at one destination, and takes another
    /// task's operation there, or the task's operation at another destination, for no second one.
    #[test]
    fn the_fixture_s_operation_lookup_refuses_two_operations_of_a_task_at_a_destination() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        claim(&mut slot, &work).expect("a claim");
        let id = step_to(&rig, &mut slot, task, &work.tasks[0].rows[0]);
        let snapshot = rig.shared.world.snapshot();
        let operation = snapshot.operation(id).expect("the intent").clone();
        let store = rig.shared.world.host().record_store();
        let elsewhere = |task, kind: &str, destination: tod_core::records::DestinationId| {
            let other = sibling(&operation, task, kind, &destination);
            Transaction::new().put(Record::Operation(other), Expect::Absent)
        };
        let stranger = TaskId::mint(START, 79).expect("an id");
        store
            .commit(elsewhere(stranger, "send", to(0)))
            .expect("another task's operation at the destination");
        store
            .commit(elsewhere(task, "send", to(1)))
            .expect("the task's operation at another destination");
        assert_eq!(operation_at(&rig.shared.world.snapshot(), task, &to(0)), id);
        store
            .commit(elsewhere(task, "page", to(0)))
            .expect("a second operation of the task at the destination");
        let doubled = rig.shared.world.snapshot();
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            operation_at(&doubled, task, &to(0))
        }));
        let message = refused.expect_err("two operations of the task at the destination");
        assert_eq!(
            message.downcast_ref::<&str>(),
            Some(&"one operation of the task at the destination")
        );
    }

    /// A copy of `operation` under `task`, effect kind `kind` and `destination`, with the id those derive.
    fn sibling(
        operation: &tod_core::records::Operation,
        task: TaskId,
        kind: &str,
        destination: &tod_core::records::DestinationId,
    ) -> tod_core::records::Operation {
        let mut other = operation.clone();
        other.task = task;
        other.destination = destination.clone();
        other.id = OperationId::derive(
            operation.compartment,
            task,
            tod_core::records::Serves::Goal,
            &EffectKind::new(kind).expect("a label"),
            destination,
        );
        other
    }

    #[test]
    fn a_wait_row_closes_on_its_task_s_settled_wait() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (mut work, task) = planned(&rig, &mut slot);
        let correlation = CorrelationId::mint(START, 9).expect("an id");
        work.tasks[0].rows[0].kind = RowKind::Wait(correlation);
        claim(&mut slot, &work).expect("a claim");
        park(&rig, &mut slot, &work.tasks[0].rows[0], PARK_DEADLINE);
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

    /// Each plan of a claim makes the port calls of `CLAIM_CALLS`. A nested step ahead of each of the eight
    /// commits puts the task again and moves the store clock, so the claim answers `Contended` over a state that
    /// moved.
    #[test]
    fn a_contended_claim_is_held_on_the_state_it_ended_on() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (work, task) = planned(&rig, &mut slot);
        let commit = CLAIM_CALLS
            .iter()
            .position(|method| *method == Method::Commit);
        let commit = commit.expect("a claim's plan commits");
        for plan in 0..8 {
            let world = std::sync::Arc::clone(&rig.shared.world);
            let nth = CLAIM_CALLS.len() * plan + commit;
            nest_at(&rig, A, nth, Method::Commit, move || {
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
    fn a_refused_protected_check_is_a_refusal_where_a_state_inside_the_call_fails_it() {
        let unproven = KernelError::Unproven(CheckStage::ProtectedCheck);
        let window = |passed, refused| Some(Window { passed, refused });
        for held in [None, window(false, true), window(true, true)] {
            assert_eq!(finish_class(&unproven, held, true), Ok(Class::Refused));
        }
        let unclassified = [
            (&unproven, window(true, false), true),
            (&unproven, window(false, true), false),
            (&unproven, None, false),
            (&KernelError::Unproven(CheckStage::Evidence), None, true),
            (&KernelError::TooLarge, window(false, true), true),
        ];
        for (error, held, judged) in unclassified {
            let failure = finish_class(error, held, judged).expect_err("no class");
            assert_eq!(failure.id, FailureId::UnclassifiedError);
            assert_eq!(failure.detail, format!("{error:?}"));
        }
        let lost = finish_class(&KernelError::LeaseLost, window(true, false), true);
        assert_eq!(lost, Ok(Class::Refused));
    }

    #[test]
    fn an_unseen_refusal_needs_its_witness_even_without_an_oracle_window() {
        let error = KernelError::Unproven(CheckStage::UnseenRun);
        let window = |passed, refused| Some(Window { passed, refused });
        for held in [None, window(true, false), window(false, false)] {
            let failure = finish_class(&error, held, true).unwrap_err();
            assert_eq!(failure.id, FailureId::UnclassifiedError);
            assert_eq!(failure.detail, "Unproven(UnseenRun)");
        }
        for held in [window(true, true), window(false, true)] {
            assert_eq!(finish_class(&error, held, true), Ok(Class::Refused));
        }
    }

    #[derive(Clone, Copy)]
    struct StagedWindow(Stage, Option<Window>);

    impl From<Option<Window>> for StagedWindow {
        fn from(window: Option<Window>) -> Self {
            Self(Stage::Protected, window)
        }
    }

    struct Windowed<W> {
        inner: std::sync::Arc<Scripted>,
        slot: SlotId,
        window: W,
    }

    impl<W: Copy + Into<StagedWindow> + Send + Sync> Engine for Windowed<W> {
        fn before(&self, slot: SlotId, call: &Call) -> Grant {
            self.inner.before(slot, call)
        }

        fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome) {
            self.inner.after(slot, call, outcome);
        }

        fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>) {
            self.inner.start(slot, verb, lease);
        }

        fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
            self.inner.end(slot, verb, probe);
        }

        fn local(&self, slot: SlotId) -> bool {
            self.inner.local(slot)
        }

        fn window(&self, slot: SlotId, stage: Stage) -> Option<Window> {
            let StagedWindow(held_stage, window) = self.window.into();
            window.filter(|_| slot == self.slot && stage == held_stage)
        }
    }

    pub(super) fn windowed_rig(ladder: usize, stage: Stage, window: Option<Window>) -> Rig {
        let mut laddered = fixture();
        laddered.ladders = vec![ladder];
        let mut rig = rig_with(laddered);
        rig.shared.engine = std::sync::Arc::new(Windowed {
            inner: std::sync::Arc::clone(&rig.engine),
            slot: A,
            window: StagedWindow(stage, window),
        });
        rig
    }

    fn finding_work(rig: &Rig, slot: &mut SlotContext) -> (ExpectedWork, TaskId) {
        let world = &rig.shared.world;
        let kind = EventKind::new("request").expect("a valid label");
        let key = DeliveryKey::new("k1").expect("a valid key");
        let about = vec![world.subject(0)];
        let pushed = tod_core::ports::intake::Arrival::new(key.clone(), kind, about, Vec::new());
        world.push(0, pushed);
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let row = Row::new(DeliveryId::new(source(0), key), RowKind::Effect(to(0)));
        let planned = PlannedTask::new(vec![row], false);
        (ExpectedWork::new(vec![planned]), task)
    }

    #[test]
    fn a_finish_classes_a_refused_protected_check_by_the_window_of_its_slot() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
        let window = |passed, refused| Some(Window { passed, refused });
        let unclassified = (FailureId::UnclassifiedError, "Unproven(ProtectedCheck)");
        let rows = [
            ("verified", A, window(true, false), Ok(Did::Acted), 0),
            ("disputed", A, window(true, false), Err(unclassified), 0),
            ("disputed", A, window(true, true), Ok(Did::Acted), 1),
            ("disputed", A, window(false, true), Ok(Did::Acted), 1),
            ("disputed", B, window(true, false), Ok(Did::Acted), 1),
            ("lost", A, window(true, false), Ok(Did::Acted), 0),
        ];
        for (state, windowed, held, answer, unproven) in rows {
            let mut linked = fixture();
            linked.links = 1;
            let mut rig = rig_with(linked);
            rig.shared.engine = std::sync::Arc::new(Windowed {
                inner: std::sync::Arc::clone(&rig.engine),
                slot: windowed,
                window: held,
            });
            let (mut slot, mut other) = (rig.slot(A, 0), rig.slot(B, 0));
            let (work, task) = finding_work(&rig, &mut slot);
            claim(&mut slot, &work).expect("a claim");
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]);
            let world = &rig.shared.world;
            if state == "disputed" {
                let judged = world.judged().expect("a world with links");
                let store = world.host().record_store();
                let key = Key::Claim(judged.last[0]);
                let read = store.get(&key).expect("a read").expect("the result");
                let Record::Claim(mut result) = read.record().clone() else {
                    panic!("a claim row");
                };
                result.state = ClaimState::Disputed;
                let expect = Expect::Version(read.version());
                let put = Transaction::new().put(Record::Claim(result), expect);
                store.commit(put).expect("the result's put");
            }
            if state == "lost" {
                let expiry = slot.lease().expect("a lease").expires_at;
                world.move_store(past(expiry));
                assert_eq!(claim(&mut other, &work), Ok(Did::Acted));
            }
            let finished = finish(&mut slot, &work);
            let finished = finished.map_err(|failure| (failure.id, failure.detail));
            let answer = answer.map_err(|(id, detail)| (id, detail.to_owned()));
            let counted = slot.counters().get(FINISH_UNPROVEN).copied().unwrap_or(0);
            let label = format!("{state}, the window {held:?} of {windowed:?}");
            assert_eq!((finished, counted), (answer, unproven), "{label}");
            let done = world.task(task).map(|held| held.state) == Some(TaskState::Done);
            assert_eq!(done, state == "verified", "{label}");
        }
    }

    #[test]
    fn a_finish_classes_a_size_refusal_by_the_size_window_of_its_slot() {
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
        let window = |passed, refused| Some(Window { passed, refused });
        let unclassified = Err((FailureId::UnclassifiedError, "TooLarge".to_owned()));
        let rows = [
            (63, Stage::Size, window(true, false), unclassified, 0),
            (63, Stage::Size, window(true, true), Ok(Did::Acted), 1),
            (63, Stage::Protected, window(true, false), Ok(Did::Acted), 1),
            (62, Stage::Size, window(true, false), Ok(Did::Acted), 0),
        ];
        for (depth, stage, held, answer, counted) in rows {
            let rig = windowed_rig(depth - 2, stage, held);
            let mut slot = rig.slot(A, 0);
            let (work, task) = finding_work(&rig, &mut slot);
            claim(&mut slot, &work).expect("a claim");
            step_and_dispatch(&rig, &mut slot, task, &work.tasks[0].rows[0]);
            let world = &rig.shared.world;
            let scope = world.task(task).expect("the task").scope;
            let store = world.host().record_store();
            let read = store.get(&Key::Scope(scope)).expect("a read");
            let read = read.expect("the task's scope");
            let Record::Scope(mut hung) = read.record().clone() else {
                panic!("a scope row");
            };
            hung.parent = Some(world.ladders()[0][0]);
            let put = Transaction::new().put(Record::Scope(hung), Expect::Version(read.version()));
            store.commit(put).expect("the hang's put");
            let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
            let state = world.snapshot();
            let grounds = grounds(&step_verb(&step), slot.lease(), &state, false);
            let size = grounds.iter().find(|ground| ground.stage() == Stage::Size);
            let label = format!("{depth} scopes, the window {held:?} of {stage:?}");
            let holds = size.expect("the size ground of a finish").holds(&state);
            assert_eq!(holds, depth == 63, "{label}");
            let finished = finish(&mut slot, &work);
            let finished = finished.map_err(|failure| (failure.id, failure.detail));
            let sized = slot.counters().get(FINISH_TOO_LARGE).copied().unwrap_or(0);
            assert_eq!((finished, sized), (answer, counted), "{label}");
            let unproven = slot.counters().get(FINISH_UNPROVEN).copied();
            assert_eq!(unproven, None, "{label}");
            let done = world.task(task).map(|held| held.state) == Some(TaskState::Done);
            assert_eq!(done, depth == 62, "{label}");
        }
    }

    #[test]
    fn a_size_refusal_is_a_refusal_where_a_state_inside_the_call_holds_it() {
        let window = |passed, refused| Some(Window { passed, refused });
        let windows = [
            None,
            window(false, true),
            window(true, true),
            window(true, false),
        ];
        let too_large = KernelError::TooLarge;
        for size in &windows[..3] {
            assert_eq!(windowed(&too_large, *size), Ok(Class::Refused), "{size:?}");
        }
        let failure = windowed(&too_large, windows[3]).expect_err("no class");
        assert_eq!(failure.id, FailureId::UnclassifiedError);
        assert_eq!(failure.detail, "TooLarge");
        let landed = [
            (KernelError::Denied(DenialKind::Publish), Class::Refused),
            (KernelError::LeaseLost, Class::Refused),
            (KernelError::Contended, Class::Contended),
        ];
        for (error, class) in landed {
            for size in windows {
                assert_eq!(windowed(&error, size), Ok(class), "{error:?} {size:?}");
            }
        }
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
