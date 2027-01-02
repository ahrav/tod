//! The relay acts on behalf of `lease.task`. It keeps the wait rule of one run: the waits this run stored, what
//! its model calls charged under an open one, and whether such a call was made.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::model_access::{ModelFault, ModelRecovery, StopReason};
use tod_core::ports::record_store::Record;
use tod_core::records::{
    CorrelationId, Cost, IntakeFailure, Key, Operation, OperationId, OperationState, RunId, TaskId,
    Wait, WaitState,
};
use tod_core::run::{
    MAX_FRAME_BODY_LEN, MAX_RESULT_STORED_LEN, MAX_ROW_KEYS, RunRefusal, RunReply, RunRequest,
    render_tool_result,
};
use tod_core::verbs::{
    EffectRequest, Lease, ModelOutcome, ModelPolicy, ProviderPolicy, Step, StepEnd, WaitRequest,
};

use super::{EndCause, RequestKind, Turn};
use crate::ledger::operation_id;
use crate::model::{KeptRun, MAX_ANSWER_LEN};
use crate::{Kernel, KernelError};

pub(super) struct Answer {
    pub reply: RunReply,
    pub turn: Turn,
    pub then: Option<EndCause>,
}

enum Refused {
    ByRelay(RunRefusal),
    ByVerb(KernelError),
    /// The run ends with no answer.
    Ends(EndCause),
}

pub(super) enum Policy {
    Model {
        policy: ModelPolicy,
        wait_budget: Cost,
    },
    Provider {
        policy: ProviderPolicy,
        wait_budget: Cost,
    },
}

/// The wait rule's state for one run, in the worker's memory. `waits` holds each wait this run stored.
/// `charged` is what this run's model calls charged under an open wait of the set, and never falls. `budgeted`
/// is true from the first such call that the limit did not refuse until a reload finds no wait of the set
/// `Open`.
pub(super) struct Rule {
    policy: Option<Arc<Policy>>,
    waits: Vec<Joined>,
    index: BTreeMap<CorrelationId, usize>,
    charged: Cost,
    budgeted: bool,
    kept: KeptRun,
}

/// A wait of the run's set. `settled` turns true once a load found it settled or stored with another task, so
/// no later load reads it.
struct Joined {
    id: CorrelationId,
    settled: bool,
}

const fn sum(a: Cost, b: Cost) -> Cost {
    Cost::from_billionths(a.billionths().saturating_add(b.billionths()))
}

const fn rest(a: Cost, b: Cost) -> Cost {
    Cost::from_billionths(a.billionths().saturating_sub(b.billionths()))
}

impl Rule {
    pub(super) const fn new(run_id: RunId, policy: Option<Arc<Policy>>) -> Self {
        Self {
            policy,
            waits: Vec::new(),
            index: BTreeMap::new(),
            charged: Cost::from_billionths(0),
            budgeted: false,
            kept: KeptRun::of(run_id),
        }
    }

    fn join(&mut self, id: CorrelationId) {
        if let Entry::Vacant(entry) = self.index.entry(id) {
            entry.insert(self.waits.len());
            self.waits.push(Joined { id, settled: false });
        }
    }

    fn observed(&mut self, wait: &Wait, task: TaskId) {
        if wait.task == task && wait.state == WaitState::Open {
            return;
        }
        if let Some(&at) = self.index.get(&wait.correlation_id) {
            self.waits[at].settled = true;
        }
    }

    /// Loads by key each wait of the set that may still count and answers whether one is stored `Open` with
    /// `task`. A failed load is `Busy`.
    fn reload(&mut self, kernel: &Kernel, task: TaskId) -> Result<bool, RunRefusal> {
        let mut open = false;
        for joined in self.waits.iter_mut().filter(|joined| !joined.settled) {
            match kernel.load::<Wait>(&Key::Wait(joined.id)) {
                Ok(None) => {}
                Ok(Some((wait, _))) if wait.task == task && wait.state == WaitState::Open => {
                    open = true;
                }
                Ok(Some(_)) => joined.settled = true,
                Err(_) => return Err(RunRefusal::Busy),
            }
        }
        self.budgeted &= open;
        Ok(open)
    }

    /// `admit` reloads for effects, tool calls, questions, and steps with an effect. It refuses those requests when
    /// `self.budgeted` is true after the reload. `admit` accepts every other request directly.
    fn admit(
        &mut self,
        kernel: &Kernel,
        task: TaskId,
        request: &RunRequest,
    ) -> Result<(), Refused> {
        let held = match request {
            RunRequest::RequestEffect(_) | RunRequest::RunTool(_) | RunRequest::AskPerson(_) => {
                true
            }
            RunRequest::CommitStep(step) => !step.effects.is_empty(),
            RunRequest::WakeContext
            | RunRequest::Read(_)
            | RunRequest::RegisterWait(_)
            | RunRequest::ModelCall(_)
            | RunRequest::JobRead { .. }
            | RunRequest::RowKeys { .. }
            | RunRequest::ProviderCall(_) => false,
        };
        if !held {
            return Ok(());
        }
        match self.reload(kernel, task) {
            Err(refusal) => Err(Refused::ByRelay(refusal)),
            Ok(_) if self.budgeted => Err(Refused::ByRelay(RunRefusal::Quiet)),
            Ok(_) => Ok(()),
        }
    }

    fn call(
        &mut self,
        kernel: &Kernel,
        task: TaskId,
        budget: Cost,
        charged_call: impl FnOnce(
            &mut KeptRun,
            Option<Cost>,
        ) -> (Result<ModelOutcome, KernelError>, Cost),
    ) -> Result<ModelOutcome, Refused> {
        if !self.reload(kernel, task).map_err(Refused::ByRelay)? {
            let limit = Some(Cost::from_billionths(u64::MAX));
            return verb(charged_call(&mut self.kept, limit).0);
        }
        let limit = (budget.billionths() > 0).then(|| rest(budget, self.charged));
        let (outcome, charge) = charged_call(&mut self.kept, limit);
        if !matches!(outcome, Ok(ModelOutcome::OverLimit)) {
            self.charged = sum(self.charged, charge);
            self.budgeted = true;
        }
        verb(outcome)
    }
}

pub(super) fn relay(
    kernel: &Kernel,
    lease: &Lease,
    request: RunRequest,
    rule: &mut Rule,
) -> Result<Answer, EndCause> {
    let task = lease.task;
    let mut turn = Turn {
        request: kind_of(&request),
        refused: None,
        dispatched: false,
    };
    let mut then = match &request {
        RunRequest::CommitStep(step) => stepped_end(step.then),
        _ => None,
    };
    let settling = then.is_some();
    let answered = match rule.admit(kernel, task, &request) {
        Err(refused) => Err(refused),
        Ok(()) => match request {
            RunRequest::WakeContext => context(kernel, task),
            RunRequest::Read(key) => verb(kernel.read(task, &key).map(served)),
            RunRequest::CommitStep(step) => commit(kernel, lease, step, rule),
            RunRequest::RegisterWait(wait) => register(kernel, lease, wait, rule),
            RunRequest::RequestEffect(effect) => effect_request(kernel, lease, effect, &mut turn),
            RunRequest::RunTool(tool) => joined(rule, kernel.run_tool(lease, tool)),
            RunRequest::AskPerson(question) => joined(rule, kernel.ask_person(lease, question)),
            RunRequest::ModelCall(bytes) => model(kernel, lease, &bytes, rule, &mut then),
            RunRequest::JobRead { job, from, max } => {
                job_read(kernel, lease, (job, from, max), rule)
            }
            RunRequest::RowKeys { after } => row_keys(kernel, task, after.as_ref()),
            RunRequest::ProviderCall(body) => provider(kernel, lease, &body, rule, &mut then),
        },
    };
    let refusal = match answered {
        Ok(reply) => return Ok(Answer { reply, turn, then }),
        Err(Refused::Ends(cause)) => return Err(cause),
        Err(Refused::ByRelay(refusal)) => refusal,
        Err(Refused::ByVerb(error)) => {
            let refusal = map(&error, settling, turn.dispatched)?;
            turn.refused = Some(error);
            refusal
        }
    };
    Ok(Answer {
        reply: RunReply::Refused(refusal),
        turn,
        then: None,
    })
}

fn verb<T>(result: Result<T, KernelError>) -> Result<T, Refused> {
    result.map_err(Refused::ByVerb)
}

/// The id that `run_tool` or `ask_person` returned joins the run's wait set.
fn joined(
    rule: &mut Rule,
    stored: Result<CorrelationId, KernelError>,
) -> Result<RunReply, Refused> {
    let id = verb(stored)?;
    rule.join(id);
    Ok(RunReply::Correlation(id))
}

/// Each wait the step names whose load found it absent joins the run's wait set before the next wait's load,
/// even if `commit_own_step` later fails. Ahead of a finish, `commit` serves the run's task each operation that the
/// step names and that stands in the task's compartment under another task.
fn commit(
    kernel: &Kernel,
    lease: &Lease,
    step: Step,
    rule: &mut Rule,
) -> Result<RunReply, Refused> {
    let waits = step.waits.iter().map(|wait| wait.correlation_id);
    owned(kernel, lease.task, waits, RunRefusal::Busy, rule, true).map_err(Refused::ByRelay)?;
    if step.then == StepEnd::Finish && !step.effects.is_empty() {
        let (task, _) = verb(kernel.leased(lease))?;
        for effect in &step.effects {
            let (id, home) = (operation_id(&task, effect), task.compartment);
            let stored = verb(kernel.load::<Operation>(&Key::Operation(id)))?;
            if stored.is_some_and(|(row, _)| row.task != task.id && row.compartment == home) {
                told(kernel, task.id, id)?;
            }
        }
    }
    verb(kernel.commit_own_step(lease, step)).map(|()| RunReply::Stepped)
}

/// `told` returns the operation `id` as `Kernel::read` served it to `task`, behind the facts that the read owes.
fn told(kernel: &Kernel, task: TaskId, id: OperationId) -> Result<Operation, Refused> {
    match verb(kernel.read(task, &Key::Operation(id)))? {
        Record::Operation(operation) => Ok(operation),
        _ => verb(Err(KernelError::Unavailable)),
    }
}

const fn stepped_end(then: StepEnd) -> Option<EndCause> {
    match then {
        StepEnd::Continue => None,
        StepEnd::Park => Some(EndCause::Parked),
        StepEnd::Finish => Some(EndCause::Finished),
    }
}

const fn kind_of(request: &RunRequest) -> RequestKind {
    match request {
        RunRequest::WakeContext => RequestKind::WakeContext,
        RunRequest::Read(_) => RequestKind::Read,
        RunRequest::CommitStep(_) => RequestKind::CommitStep,
        RunRequest::RegisterWait(_) => RequestKind::RegisterWait,
        RunRequest::RequestEffect(_) => RequestKind::RequestEffect,
        RunRequest::RunTool(_) => RequestKind::RunTool,
        RunRequest::AskPerson(_) => RequestKind::AskPerson,
        RunRequest::ModelCall(_) => RequestKind::ModelCall,
        RunRequest::JobRead { .. } => RequestKind::JobRead,
        RunRequest::RowKeys { .. } => RequestKind::RowKeys,
        RunRequest::ProviderCall(_) => RequestKind::ProviderCall,
    }
}

fn owned(
    kernel: &Kernel,
    task: TaskId,
    waits: impl IntoIterator<Item = CorrelationId>,
    failed: RunRefusal,
    rule: &mut Rule,
    joins: bool,
) -> Result<(), RunRefusal> {
    for id in waits {
        match kernel.load::<Wait>(&Key::Wait(id)) {
            Ok(Some((wait, _))) => {
                rule.observed(&wait, task);
                if wait.task != task {
                    return Err(RunRefusal::WrongTask);
                }
            }
            Ok(None) if joins => rule.join(id),
            Ok(None) => {}
            Err(_) => return Err(failed),
        }
    }
    Ok(())
}

/// `context` returns `RunRefusal::TooLarge` if the wake context's stored rows exceed `MAX_FRAME_BODY_LEN` bytes
/// or the reply exceeds one frame.
fn context(kernel: &Kernel, task: TaskId) -> Result<RunReply, Refused> {
    let wake = verb(kernel.wake_context_within(task, MAX_FRAME_BODY_LEN))?;
    match wake.map(RunReply::WakeContext) {
        Some(reply) if reply.fits_one_frame() => Ok(reply),
        _ => Err(Refused::ByRelay(RunRefusal::TooLarge)),
    }
}

/// `row_keys` treats `after` as an exclusive cursor: the reply starts with the next key.
fn row_keys(kernel: &Kernel, task: TaskId, after: Option<&Key>) -> Result<RunReply, Refused> {
    match verb(kernel.row_keys(task, after, MAX_ROW_KEYS))? {
        Some((keys, more)) => Ok(RunReply::RowKeys { keys, more }),
        None => Err(Refused::ByRelay(RunRefusal::Invalid)),
    }
}

fn model(
    kernel: &Kernel,
    lease: &Lease,
    bytes: &[u8],
    rule: &mut Rule,
    then: &mut Option<EndCause>,
) -> Result<RunReply, Refused> {
    let policy = rule.policy.clone();
    let Some(Policy::Model {
        policy,
        wait_budget,
    }) = policy.as_deref()
    else {
        return Err(Refused::ByRelay(RunRefusal::Invalid));
    };
    let outcome = rule.call(kernel, lease.task, *wait_budget, |kept, limit| {
        kernel.charged_model_call(lease, kept.run(), policy, bytes, limit)
    })?;
    handed(outcome, then)
}

/// A provider call that encounters `ModelFault::Invalid` leaves the run open:
/// `docs/decisions/242-a-fault-of-class-invalid-ends-no-run-under-a-provider-call.md`.
#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn provider(
    kernel: &Kernel,
    lease: &Lease,
    body: &[u8],
    rule: &mut Rule,
    then: &mut Option<EndCause>,
) -> Result<RunReply, Refused> {
    let policy = rule.policy.clone();
    let Some(Policy::Provider {
        policy,
        wait_budget,
    }) = policy.as_deref()
    else {
        return Err(Refused::ByRelay(RunRefusal::Invalid));
    };
    let mut class = None;
    let outcome = rule.call(kernel, lease.task, *wait_budget, |kept, limit| {
        let (classed, charge) = kernel.charged_provider_call(lease, policy, body, limit, kept);
        let outcome = classed.map(|(outcome, fault)| {
            class = fault;
            outcome
        });
        (outcome, charge)
    })?;
    let Some(class) = class else {
        return handed(outcome, then);
    };
    match class {
        ModelFault::Invalid => Err(Refused::ByRelay(RunRefusal::Invalid)),
        ModelFault::Throttled
        | ModelFault::Overloaded
        | ModelFault::TooLong
        | ModelFault::Server
        | ModelFault::Unknown
        | ModelFault::Unauthorized => handed(outcome, then),
    }
}

fn handed(outcome: ModelOutcome, then: &mut Option<EndCause>) -> Result<RunReply, Refused> {
    match outcome {
        ModelOutcome::Answered { output, stop, .. } => {
            let fits = output.len() <= MAX_ANSWER_LEN;
            if stop == StopReason::Refused {
                *then = Some(if fits {
                    EndCause::ModelRefused
                } else {
                    EndCause::AnswerFailed
                });
            }
            Ok(if fits {
                RunReply::Model(output)
            } else {
                RunReply::Refused(RunRefusal::Invalid)
            })
        }
        ModelOutcome::Faulted {
            recovery: ModelRecovery::Stop,
            ..
        } => Err(Refused::Ends(EndCause::ModelStop)),
        ModelOutcome::Faulted { recovery, .. } => {
            Err(Refused::ByRelay(RunRefusal::Recover(recovery)))
        }
        ModelOutcome::OverLimit => Err(Refused::ByRelay(RunRefusal::Quiet)),
    }
}

/// The job's wait is loaded first, as the other ownership loads are. A `max` of 0 asks the job's presence.
fn job_read(
    kernel: &Kernel,
    lease: &Lease,
    (job, from, max): (CorrelationId, u64, u32),
    rule: &mut Rule,
) -> Result<RunReply, Refused> {
    owned(kernel, lease.task, [job], RunRefusal::Busy, rule, false).map_err(Refused::ByRelay)?;
    if max == 0 {
        return verb(kernel.job_presence(lease, job)).map(RunReply::Presence);
    }
    job_log(kernel, lease, job, from, max)
}

fn job_log(
    kernel: &Kernel,
    lease: &Lease,
    job: CorrelationId,
    from: u64,
    max: u32,
) -> Result<RunReply, Refused> {
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    let max = max.min(MAX_RESULT_STORED_LEN);
    verb(kernel.job_log(lease, job, from, max)).map(|output| RunReply::JobLog {
        bytes: render_tool_result(output.job, &output.bytes),
        next: output.next,
    })
}

fn register(
    kernel: &Kernel,
    lease: &Lease,
    wait: WaitRequest,
    rule: &mut Rule,
) -> Result<RunReply, Refused> {
    let id = wait.correlation_id;
    owned(kernel, lease.task, [id], RunRefusal::Busy, rule, true).map_err(Refused::ByRelay)?;
    let state = verb(kernel.register_wait(lease, wait))?;
    let postcheck = RunRefusal::OutcomeUnknown;
    owned(kernel, lease.task, [id], postcheck, rule, false).map_err(Refused::ByRelay)?;
    Ok(RunReply::Wait(state))
}

/// Where the stored operation of the run's compartment names another task, `effect_request` answers by the row that
/// `told` returns: its state once it is settled, and `WrongTask` while it is in flight. Where `dispatch` refuses as
/// `WrongTask` and the row returned names the run's own task or is settled, the call answers `Contended`. A row in
/// another compartment answers `WrongTask` with no read.
fn effect_request(
    kernel: &Kernel,
    lease: &Lease,
    effect: EffectRequest,
    turn: &mut Turn,
) -> Result<RunReply, Refused> {
    use OperationState::{Dispatched, Intended};
    let (task, _) = verb(kernel.leased(lease))?;
    let id = verb(kernel.request_effect(lease, effect))?;
    let Some((mut operation, _)) = verb(kernel.stored_operation(&task, id))? else {
        return Err(Refused::ByRelay(RunRefusal::OutcomeUnknown));
    };
    match operation.state {
        OperationState::Confirmed | OperationState::Failed | OperationState::Unknown => {
            if operation.task != task.id {
                operation = told(kernel, task.id, id)?;
            }
            Ok(RunReply::Effect(id, operation.state))
        }
        OperationState::Intended | OperationState::Dispatched => {
            turn.dispatched = true;
            match kernel.dispatch(lease, id) {
                Ok(state) => Ok(RunReply::Effect(id, state)),
                Err(KernelError::OutcomeUnknown) => {
                    Ok(RunReply::Effect(id, OperationState::Unknown))
                }
                Err(error @ KernelError::PayloadMissing) => {
                    let _ = kernel.raise_unheld(&operation);
                    verb(Err(error))
                }
                Err(error @ KernelError::WrongTask) => {
                    verb(kernel.stored_operation(&task, id))?;
                    let row = told(kernel, task.id, id)?;
                    let fits = row.task != task.id && matches!(row.state, Intended | Dispatched);
                    verb(Err(if fits { error } else { KernelError::Contended }))
                }
                Err(error) => verb(Err(error)),
            }
        }
    }
}

/// The stored row keeps the failure's text.
fn served(record: Record) -> RunReply {
    match record {
        Record::SourceCursor(mut cursor) => {
            cursor.last_failure = cursor.last_failure.map(|failure| {
                let kind = failure.reason().kind();
                IntakeFailure::new(failure.at(), PortError::new(kind, ""))
            });
            RunReply::Record(Record::SourceCursor(cursor))
        }
        other => RunReply::Record(other),
    }
}

/// When `settling` is true, `Unavailable` ends the run as `Unsettled` because the commit may have applied.
#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
const fn map(
    error: &KernelError,
    settling: bool,
    dispatched: bool,
) -> Result<RunRefusal, EndCause> {
    match error {
        KernelError::LeaseLost | KernelError::NotLeased => Err(EndCause::LeaseLost),
        KernelError::TaskCancelled => Err(EndCause::Cancelled),
        KernelError::Unavailable if settling => Err(EndCause::Unsettled),
        KernelError::Denied(_) | KernelError::Paused => Ok(RunRefusal::Denied),
        KernelError::WrongTask => Ok(RunRefusal::WrongTask),
        KernelError::Contended if dispatched => Ok(RunRefusal::OutcomeUnknown),
        KernelError::Contended => Ok(RunRefusal::Busy),
        KernelError::OutcomeUnknown | KernelError::Unavailable => Ok(RunRefusal::OutcomeUnknown),
        KernelError::NotBuilt
        | KernelError::Refused
        | KernelError::LeaseHeld
        | KernelError::RestartBound
        | KernelError::SourceUnreadable
        | KernelError::NotFound(_)
        | KernelError::NotDue
        | KernelError::IllegalTransition
        | KernelError::NotCorrelated
        | KernelError::PayloadMissing
        | KernelError::TooLarge
        | KernelError::OutOfRange
        | KernelError::Unproven(_)
        | KernelError::Trace(_) => Ok(RunRefusal::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use tod_core::run::RunRefusal;

    use super::map;
    use crate::KernelError;

    #[test]
    fn map_sorts_a_pause_as_denied_and_the_restart_bound_with_lease_held() {
        let sorted = [
            (KernelError::LeaseHeld, RunRefusal::Invalid),
            (KernelError::Paused, RunRefusal::Denied),
            (KernelError::RestartBound, RunRefusal::Invalid),
        ];
        for (error, refusal) in sorted {
            for settling in [false, true] {
                for dispatched in [false, true] {
                    assert_eq!(
                        map(&error, settling, dispatched),
                        Ok(refusal),
                        "{error:?}, settling {settling}, dispatched {dispatched}"
                    );
                }
            }
        }
    }
}
