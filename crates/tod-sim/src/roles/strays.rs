//! The role tests the kernel's refusal of three kinds of call: a call that names a record absent from the
//! store, a call under one task's lease that names another task's record, and a call that the stored state
//! of its own task refuses. The role expects a specific error for each form. If the kernel accepts the call,
//! the case fails.

use std::collections::BTreeSet;

use tod_core::predicates::Snapshot;
use tod_core::records::{
    CancelRule, CorrelationId, EventId, EventStatus, FencingToken, Key, OperationId,
    OperationState, Receipt, Serves, SourceId, TaskId, TaskState, Timestamp, Trigger, WaitState,
};
use tod_core::verbs::{Lease, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::{CheckStage, KernelError};

use crate::plan_tasks::request;
use crate::ports::Verb;
use crate::report::{Failure, FailureId};
use crate::roles::{
    Class, Did, Role, attempt, classify, fenced, planned, settled as dispatched, step_verb,
    unclassified,
};
use crate::slot::{Attempt, Phase, SlotContext};

pub const KIND_STRAY: u16 = 0x0701;

/// Counts each stray call that ends with an error other than its form's own.
pub const OTHER: &str = "stray.other";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    ClaimAbsent,
    BindAbsent,
    ReconcileAbsent,
    ReceiptAbsent,
    CancelAbsent,
    SettleAbsent,
    StepAbsent,
    DispatchAbsent,
    StepForeign,
    RegisterForeign,
    DispatchForeign,
    SettleForeign,
    StepBare,
    FinishEarly,
    DispatchUnknown,
    ReceiptFailed,
    IntakeAbsent,
    HealthAbsent,
    FinishWaiting,
    BindCompletion,
    StepCompletion,
    LeaseMade,
    LeaseAbsent,
    DispatchLeaseAbsent,
    RegisterParked,
    StepNamed,
}

impl Form {
    pub const ALL: [Self; 26] = [
        Self::ClaimAbsent,
        Self::BindAbsent,
        Self::ReconcileAbsent,
        Self::ReceiptAbsent,
        Self::CancelAbsent,
        Self::SettleAbsent,
        Self::StepAbsent,
        Self::DispatchAbsent,
        Self::StepForeign,
        Self::RegisterForeign,
        Self::DispatchForeign,
        Self::SettleForeign,
        Self::StepBare,
        Self::FinishEarly,
        Self::DispatchUnknown,
        Self::ReceiptFailed,
        Self::IntakeAbsent,
        Self::HealthAbsent,
        Self::FinishWaiting,
        Self::BindCompletion,
        Self::StepCompletion,
        Self::LeaseMade,
        Self::LeaseAbsent,
        Self::DispatchLeaseAbsent,
        Self::RegisterParked,
        Self::StepNamed,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ClaimAbsent => "stray.claim_absent",
            Self::BindAbsent => "stray.bind_absent",
            Self::ReconcileAbsent => "stray.reconcile_absent",
            Self::ReceiptAbsent => "stray.receipt_absent",
            Self::CancelAbsent => "stray.cancel_absent",
            Self::SettleAbsent => "stray.settle_absent",
            Self::StepAbsent => "stray.step_absent",
            Self::DispatchAbsent => "stray.dispatch_absent",
            Self::StepForeign => "stray.step_foreign",
            Self::RegisterForeign => "stray.register_foreign",
            Self::DispatchForeign => "stray.dispatch_foreign",
            Self::SettleForeign => "stray.settle_foreign",
            Self::StepBare => "stray.step_bare",
            Self::FinishEarly => "stray.finish_early",
            Self::DispatchUnknown => "stray.dispatch_unknown",
            Self::ReceiptFailed => "stray.receipt_failed",
            Self::IntakeAbsent => "stray.intake_absent",
            Self::HealthAbsent => "stray.health_absent",
            Self::FinishWaiting => "stray.finish_waiting",
            Self::BindCompletion => "stray.bind_completion",
            Self::StepCompletion => "stray.step_completion",
            Self::LeaseMade => "stray.lease_made",
            Self::LeaseAbsent => "stray.lease_absent",
            Self::DispatchLeaseAbsent => "stray.dispatch_lease_absent",
            Self::RegisterParked => "stray.register_parked",
            Self::StepNamed => "stray.step_named",
        }
    }
}

#[derive(Debug, Clone)]
enum Call {
    Claim(TaskId),
    Bind(EventId),
    Reconcile(OperationId),
    Receipt(OperationId),
    Cancel(TaskId),
    Settle(CorrelationId, EventId),
    Step(Vec<EventId>, StepEnd),
    Register(WaitRequest),
    Dispatch(OperationId),
    Intake(SourceId),
    Health(SourceId),
    StepAs(Lease),
    DispatchAs(Lease, OperationId),
    RegisterAs(Lease, WaitRequest),
    StepNaming(EventId, WaitRequest),
    StepNamed(WaitRequest),
}

fn stranger() -> Option<(TaskId, EventId)> {
    let start = Timestamp::from_millis(0);
    Some((TaskId::mint(start, 0)?, EventId::mint(start, 0)?))
}

fn far() -> Timestamp {
    Timestamp::from_millis(u64::MAX / 2)
}

fn absent_operation(view: &Snapshot, task: TaskId) -> Option<OperationId> {
    let home = view.cursors().next()?.compartment;
    let intent = request(0, Vec::new());
    let id = OperationId::derive(home, task, Serves::Goal, &intent.kind, &intent.destination);
    view.operation(id).is_none().then_some(id)
}

/// `ready` returns `None` when `view` lacks a row required by `form`. A fenced form requires a lease whose
/// task `view` holds `Running` under the lease's token.
fn ready(form: Form, view: &Snapshot, lease: Option<&Lease>) -> Option<Call> {
    use OperationState::{Failed, Intended, Unknown};
    let (task, event) = stranger()?;
    if view.task(task).is_some() || view.event(event).is_some() {
        return None;
    }
    let held = lease.filter(|lease| {
        view.task(lease.task).is_some_and(|task| {
            task.state == TaskState::Running && task.fencing_token == lease.token
        })
    });
    let own = held.map(|lease| lease.task);
    let mine = |owner: TaskId| own == Some(owner);
    Some(match form {
        Form::ClaimAbsent => Call::Claim(task),
        Form::BindAbsent => Call::Bind(event),
        Form::ReconcileAbsent => Call::Reconcile(absent_operation(view, task)?),
        Form::ReceiptAbsent => Call::Receipt(absent_operation(view, task)?),
        Form::CancelAbsent => Call::Cancel(task),
        Form::SettleAbsent => Call::Settle(view.waits().next()?.correlation_id, event),
        Form::StepAbsent => {
            own?;
            Call::Step(vec![event], StepEnd::Continue)
        }
        Form::DispatchAbsent => {
            own?;
            Call::Dispatch(absent_operation(view, task)?)
        }
        Form::StepForeign => {
            let own = own?;
            let foreign =
                |event: &&tod_core::records::Event| event.task.is_some_and(|bound| bound != own);
            let plain = view
                .events()
                .filter(foreign)
                .find(|event| event.correlation_id.is_none());
            let other = plain.or_else(|| view.events().find(foreign))?;
            match view.waits().find(|wait| wait.task == own) {
                Some(wait) => Call::StepNaming(
                    other.id,
                    WaitRequest::new(
                        wait.correlation_id,
                        wait.trigger,
                        wait.deadline,
                        wait.cancel_rule,
                    ),
                ),
                None => Call::Step(vec![other.id], StepEnd::Continue),
            }
        }
        Form::RegisterForeign => {
            let own = own?;
            let other = view.waits().find(|wait| wait.task != own)?;
            Call::Register(WaitRequest::new(
                other.correlation_id,
                other.trigger,
                other.deadline,
                other.cancel_rule,
            ))
        }
        Form::StepNamed => {
            let own = own?;
            let other = view.waits().find(|wait| wait.task != own)?;
            Call::StepNamed(WaitRequest::new(
                other.correlation_id,
                other.trigger,
                other.deadline,
                other.cancel_rule,
            ))
        }
        Form::DispatchForeign => {
            let own = own?;
            Call::Dispatch(view.operations().find(|held| held.task != own)?.id)
        }
        Form::SettleForeign => {
            let wait = view.waits().next()?.correlation_id;
            let other = view.events().find(|event| event.correlation_id.is_none())?;
            Call::Settle(wait, other.id)
        }
        Form::StepBare => {
            let bare = view.events().find(|event| {
                event.task.is_some_and(mine)
                    && event.status == EventStatus::Pending
                    && event.correlation_id.is_none()
            })?;
            Call::Step(vec![bare.id], StepEnd::Continue)
        }
        Form::FinishEarly | Form::FinishWaiting => {
            let own = own?;
            let open = |state| matches!(state, Intended | Failed);
            let mut operations = view.operations();
            operations.find(|held| held.task == own && open(held.state))?;
            let waiting =
                |wait: &tod_core::records::Wait| wait.task == own && wait.state == WaitState::Open;
            if view.waits().any(waiting) != (form == Form::FinishWaiting) {
                return None;
            }
            Call::Step(Vec::new(), StepEnd::Finish)
        }
        Form::DispatchUnknown => {
            let mut operations = view.operations();
            Call::Dispatch(
                operations
                    .find(|held| mine(held.task) && held.state == Unknown)?
                    .id,
            )
        }
        Form::ReceiptFailed => {
            let cancelled = |task: TaskId| {
                view.task(task)
                    .is_some_and(|held| held.state == TaskState::Cancelled)
            };
            let mut operations = view.operations();
            let unsent = operations.find(|held| {
                held.state == Failed || (held.state == Intended && cancelled(held.task))
            })?;
            Call::Receipt(unsent.id)
        }
        Form::LeaseMade => {
            let mut tasks = view.tasks();
            let fresh = tasks.find(|held| held.fencing_token == FencingToken::INITIAL)?;
            Call::StepAs(Lease::new(fresh.id, FencingToken::INITIAL, far()))
        }
        Form::LeaseAbsent => Call::StepAs(Lease::new(task, FencingToken::INITIAL, far())),
        Form::DispatchLeaseAbsent => {
            let made = Lease::new(task, FencingToken::INITIAL, far());
            Call::DispatchAs(made, absent_operation(view, task)?)
        }
        Form::RegisterParked => {
            let new = CorrelationId::mint(Timestamp::from_millis(0), 0)?;
            if view.wait(new).is_some() {
                return None;
            }
            let parked = view.tasks().find(|held| {
                matches!(held.state, TaskState::Waiting | TaskState::Pending)
                    && held.fencing_token != FencingToken::INITIAL
                    && held.lease_holder.is_some()
            })?;
            let copy = Lease::new(parked.id, parked.fencing_token, parked.lease_expires_at?);
            let wait = WaitRequest::new(new, Trigger::CompletionEvent, far(), CancelRule::WithTask);
            Call::RegisterAs(copy, wait)
        }
        Form::IntakeAbsent | Form::HealthAbsent => {
            let source = SourceId::new("stray").ok()?;
            if view.cursor(source.clone()).is_some() {
                return None;
            }
            if form == Form::IntakeAbsent {
                Call::Intake(source)
            } else {
                Call::Health(source)
            }
        }
        Form::BindCompletion => {
            let unbound = view.events().find(|event| {
                event.correlation_id.is_some()
                    && event.task.is_none()
                    && event.status == EventStatus::Pending
            })?;
            Call::Bind(unbound.id)
        }
        Form::StepCompletion => {
            let own = own?;
            let unsettled = |id: CorrelationId| {
                view.wait(id)
                    .is_none_or(|wait| wait.state == WaitState::Open)
            };
            let bound = view.events().find(|event| {
                event.task == Some(own)
                    && event.status == EventStatus::Pending
                    && event.correlation_id.is_some_and(unsettled)
            })?;
            let open = bound.correlation_id.and_then(|id| view.wait(id));
            match open.filter(|wait| wait.task == own) {
                Some(wait) => Call::StepNaming(
                    bound.id,
                    WaitRequest::new(
                        wait.correlation_id,
                        wait.trigger,
                        wait.deadline,
                        wait.cancel_rule,
                    ),
                ),
                None => Call::Step(vec![bound.id], StepEnd::Continue),
            }
        }
    })
}

fn owed(form: Form, call: &Call) -> KernelError {
    use KernelError as E;
    match (form, call) {
        (Form::BindCompletion, _) | (_, Call::StepNamed(_)) => E::NotBuilt,
        (_, Call::Intake(source) | Call::Health(source)) => {
            E::NotFound(Key::SourceCursor(source.clone()))
        }
        (_, Call::Claim(task) | Call::Cancel(task)) => E::NotFound(Key::Task(*task)),
        (_, Call::Bind(event)) => E::NotFound(Key::Event(*event)),
        (Form::ReceiptFailed, _) => E::IllegalTransition,
        (_, Call::Reconcile(id) | Call::Receipt(id)) => E::NotFound(Key::Operation(*id)),
        (Form::SettleAbsent, Call::Settle(_, event)) => E::NotFound(Key::Event(*event)),
        (_, Call::Settle(..)) => E::NotCorrelated,
        (Form::StepAbsent, Call::Step(handled, _)) => handled
            .first()
            .map_or(E::IllegalTransition, |id| E::NotFound(Key::Event(*id))),
        (Form::StepForeign, _) | (_, Call::Register(_)) => E::WrongTask,
        (Form::FinishEarly, _) => E::Unproven(CheckStage::Evidence),
        (_, Call::Step(..)) => E::IllegalTransition,
        (Form::DispatchAbsent, Call::Dispatch(id)) => E::NotFound(Key::Operation(*id)),
        (Form::DispatchUnknown, _) => E::OutcomeUnknown,
        (_, Call::Dispatch(_)) => E::WrongTask,
        (Form::LeaseMade, _) => E::NotLeased,
        (Form::RegisterParked, _) | (_, Call::StepNaming(..)) => E::IllegalTransition,
        (_, Call::StepAs(made) | Call::DispatchAs(made, _) | Call::RegisterAs(made, _)) => {
            E::NotFound(Key::Task(made.task))
        }
    }
}

fn make(
    ctx: &mut SlotContext,
    call: Call,
    verdict: &mut Result<(), Failure>,
) -> Option<Result<(), KernelError>> {
    match call {
        Call::Claim(task) => {
            let answer = ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
            Some(answer.map(|_| ()))
        }
        Call::Bind(event) => {
            let answer = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            Some(answer.map(|_| ()))
        }
        Call::Reconcile(id) => {
            let answer = ctx.call(Verb::Reconcile(id), None, |kernel| kernel.reconcile(id));
            Some(answer.map(|_| ()))
        }
        Call::Receipt(id) => {
            let receipt = Receipt::new("stray").ok()?;
            let verb = Verb::RecordReceipt(id);
            let answer = ctx.call(verb, None, |kernel| kernel.record_receipt(id, receipt));
            Some(answer.map(|_| ()))
        }
        Call::Cancel(task) => Some(ctx.call(Verb::CancelTask(task), None, |kernel| {
            kernel.cancel_task(task)
        })),
        Call::Settle(wait, event) => {
            let offer = Settlement::Completion(event);
            let verb = Verb::SettleWait(wait, offer);
            let answer = ctx.call(verb, None, |kernel| kernel.settle_wait(wait, offer));
            Some(answer.map(|_| ()))
        }
        Call::Step(handled, then) => {
            let step = Step::new(handled, Vec::new(), Vec::new(), then);
            let verb = step_verb(&step);
            fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
        }
        Call::StepNaming(event, wait) => {
            let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Continue);
            let verb = step_verb(&step);
            fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
        }
        Call::StepNamed(wait) => {
            let step = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Continue);
            let verb = step_verb(&step);
            fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
        }
        Call::Register(wait) => {
            let verb = Verb::RegisterWait(wait.correlation_id);
            let answer = fenced(ctx, verb, |kernel, lease| kernel.register_wait(lease, wait));
            answer.map(|answer| answer.map(|_| ()))
        }
        Call::Dispatch(id) => {
            let answer = fenced(ctx, Verb::Dispatch(id), |kernel, lease| {
                kernel.dispatch(lease, id)
            });
            *verdict = dispatched(ctx, answer.as_ref());
            answer.map(|answer| answer.map(|_| ()))
        }
        Call::Intake(source) => {
            let verb = Verb::Intake(source.clone());
            let answer = ctx.call(verb, None, |kernel| kernel.intake(&source, 1));
            Some(answer.map(|_| ()))
        }
        Call::Health(source) => Some(ctx.probe(&source).map(|_| ())),
        Call::StepAs(made) => {
            let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Continue);
            let verb = step_verb(&step);
            Some(ctx.call(verb, Some(&made), |kernel| kernel.commit_step(&made, step)))
        }
        Call::DispatchAs(made, id) => {
            let verb = Verb::Dispatch(id);
            let answer = ctx.call(verb, Some(&made), |kernel| kernel.dispatch(&made, id));
            *verdict = dispatched(ctx, Some(&answer));
            Some(answer.map(|_| ()))
        }
        Call::RegisterAs(made, wait) => {
            let verb = Verb::RegisterWait(wait.correlation_id);
            let answer = ctx.call(verb, Some(&made), |kernel| {
                kernel.register_wait(&made, wait)
            });
            Some(answer.map(|_| ()))
        }
    }
}

/// `moved` holds where the store after the call supports an `IllegalTransition` other than the form's own:
/// the lease's task has left `Running`, or an early finish meets an `Open` wait of its task.
fn moved(form: Form, after: &Snapshot, task: Option<TaskId>) -> bool {
    let Some(task) = task else {
        return false;
    };
    let left = after
        .task(task)
        .is_some_and(|held| held.state != TaskState::Running);
    let mut waits = after.waits();
    let waiting = form == Form::FinishEarly
        && waits.any(|wait| wait.task == task && wait.state == WaitState::Open);
    left || waiting
}

fn settled(form: Form, call: &Call, after: &Snapshot) -> bool {
    if let Call::StepNaming(_, wait) = call {
        let stored = after.wait(wait.correlation_id);
        return form == Form::StepCompletion
            && stored.is_none_or(|wait| wait.state != WaitState::Open);
    }
    let Call::Dispatch(id) = call else {
        return matches!(form, Form::BindCompletion | Form::StepNamed);
    };
    let stored = after.operation(*id).map(|held| held.state);
    form == Form::DispatchUnknown && stored.is_some_and(|state| state != OperationState::Unknown)
}

/// `Stray` skips error classification when `FinishWaiting` returns `Unproven(CheckStage::Evidence)` and the
/// post-call snapshot contains zero `Open` waits for the task.
fn passed(form: Form, error: &KernelError, after: &Snapshot, task: Option<TaskId>) -> bool {
    let mut waits = after.waits();
    let open = waits.any(|wait| Some(wait.task) == task && wait.state == WaitState::Open);
    form == Form::FinishWaiting && *error == KernelError::Unproven(CheckStage::Evidence) && !open
}

#[derive(Default)]
pub struct Stray {
    made: BTreeSet<Form>,
    named: bool,
}

impl Stray {
    /// The returned role treats `Form::StepNamed` as a candidate when `ready` returns `Some` and `made` does
    /// not contain the form.
    #[must_use]
    pub fn naming() -> Self {
        Self {
            made: BTreeSet::new(),
            named: true,
        }
    }
}

impl Role for Stray {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.phase() != Phase::Fault {
            return Ok(Did::Idle);
        }
        let view = ctx.world().snapshot();
        let lease = ctx.lease().cloned();
        let mut candidates = Vec::new();
        for (at, form) in Form::ALL.into_iter().enumerate() {
            if !self.made.contains(&form)
                && (self.named || form != Form::StepNamed)
                && let Some(call) = ready(form, &view, lease.as_ref())
            {
                candidates.push((at, (at, form, call)));
            }
        }
        let Some((at, form, call)) = ctx.pick(KIND_STRAY, candidates) else {
            return Ok(Did::Idle);
        };
        self.made.insert(form);
        let owed = owed(form, &call);
        let task = lease.map(|lease| lease.task);
        let plans = matches!(
            call,
            Call::Step(..)
                | Call::StepNaming(..)
                | Call::StepNamed(_)
                | Call::Register(_)
                | Call::StepAs(_)
                | Call::RegisterAs(..)
        );
        attempt(ctx, Attempt(form.name(), at, 0), |ctx| {
            let mut verdict = Ok(());
            let made = make(ctx, call.clone(), &mut verdict);
            verdict?;
            let class: Option<Class> = match made {
                None => None,
                Some(Err(error)) if error == owed => {
                    if plans && planned(ctx, &error, true) == Some(false) {
                        return Err(unclassified(&error));
                    }
                    ctx.count(form.name());
                    None
                }
                Some(Err(error)) => {
                    ctx.count(OTHER);
                    let after = ctx.world().snapshot();
                    if passed(form, &error, &after, task) {
                        None
                    } else {
                        let judged = plans.then(|| planned(ctx, &error, true)).flatten();
                        match judged {
                            Some(true) => Some(classify(&error, true)?),
                            Some(false) => return Err(unclassified(&error)),
                            None => Some(classify(&error, moved(form, &after, task))?),
                        }
                    }
                }
                Some(Ok(())) if settled(form, &call, &ctx.world().snapshot()) => {
                    if matches!(form, Form::BindCompletion | Form::StepNamed) {
                        ctx.count(form.name());
                    }
                    None
                }
                Some(Ok(())) => {
                    return Err(Failure {
                        id: FailureId::Clause(form.name().to_owned()),
                        detail: format!("the kernel took {call:?}"),
                    });
                }
            };
            Ok(class)
        })
    }
}
