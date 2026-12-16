//! The relay acts on behalf of `lease.task`.

use tod_core::port_error::PortError;
use tod_core::ports::record_store::Record;
use tod_core::records::{CorrelationId, IntakeFailure, Key, OperationState, TaskId, Wait};
use tod_core::run::{MAX_RESULT_STORED_LEN, RunRefusal, RunReply, RunRequest, render_tool_result};
use tod_core::verbs::{EffectRequest, Lease, StepEnd, WaitRequest};

use super::{EndCause, RequestKind, Turn};
use crate::{Kernel, KernelError};

pub(super) struct Answer {
    pub reply: RunReply,
    pub turn: Turn,
    pub then: Option<EndCause>,
}

enum Refused {
    ByRelay(RunRefusal),
    ByVerb(KernelError),
}

pub(super) fn relay(
    kernel: &Kernel,
    lease: &Lease,
    request: RunRequest,
) -> Result<Answer, EndCause> {
    let task = lease.task;
    let mut turn = Turn {
        request: kind_of(&request),
        refused: None,
        dispatched: false,
    };
    let then = match &request {
        RunRequest::CommitStep(step) => stepped_end(step.then),
        _ => None,
    };
    let answered = match request {
        RunRequest::WakeContext => verb(kernel.wake_context(task).map(RunReply::WakeContext)),
        RunRequest::Read(key) => verb(kernel.read(task, &key).map(served)),
        RunRequest::CommitStep(step) => {
            let waits = step.waits.iter().map(|wait| wait.correlation_id);
            match owned(kernel, task, waits, RunRefusal::Busy) {
                Err(refusal) => Err(Refused::ByRelay(refusal)),
                Ok(()) => verb(kernel.commit_own_step(lease, step)).map(|()| RunReply::Stepped),
            }
        }
        RunRequest::RegisterWait(wait) => register(kernel, lease, wait),
        RunRequest::RequestEffect(effect) => effect_request(kernel, lease, effect, &mut turn),
        RunRequest::RunTool(tool) => verb(kernel.run_tool(lease, tool).map(RunReply::Correlation)),
        RunRequest::AskPerson(question) => verb(
            kernel
                .ask_person(lease, question)
                .map(RunReply::Correlation),
        ),
        RunRequest::JobRead { job, from, max } => {
            let max = usize::try_from(max).unwrap_or(usize::MAX);
            let max = max.min(MAX_RESULT_STORED_LEN);
            verb(kernel.job_log(lease, job, from, max)).map(|output| RunReply::JobLog {
                bytes: render_tool_result(output.job, &output.bytes),
                next: output.next,
            })
        }
        RunRequest::ModelCall(_) => Err(Refused::ByRelay(RunRefusal::Invalid)),
    };
    let refusal = match answered {
        Ok(reply) => return Ok(Answer { reply, turn, then }),
        Err(Refused::ByRelay(refusal)) => refusal,
        Err(Refused::ByVerb(error)) => {
            let refusal = map(&error, then.is_some(), turn.dispatched)?;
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
    }
}

fn owned(
    kernel: &Kernel,
    task: TaskId,
    waits: impl IntoIterator<Item = CorrelationId>,
    failed: RunRefusal,
) -> Result<(), RunRefusal> {
    for id in waits {
        match kernel.load::<Wait>(&Key::Wait(id)) {
            Ok(Some((wait, _))) if wait.task != task => return Err(RunRefusal::WrongTask),
            Ok(_) => {}
            Err(_) => return Err(failed),
        }
    }
    Ok(())
}

fn register(kernel: &Kernel, lease: &Lease, wait: WaitRequest) -> Result<RunReply, Refused> {
    let id = wait.correlation_id;
    owned(kernel, lease.task, [id], RunRefusal::Busy).map_err(Refused::ByRelay)?;
    let state = verb(kernel.register_wait(lease, wait))?;
    owned(kernel, lease.task, [id], RunRefusal::OutcomeUnknown).map_err(Refused::ByRelay)?;
    Ok(RunReply::Wait(state))
}

fn effect_request(
    kernel: &Kernel,
    lease: &Lease,
    effect: EffectRequest,
    turn: &mut Turn,
) -> Result<RunReply, Refused> {
    let (task, _) = verb(kernel.leased(lease))?;
    let id = verb(kernel.request_effect(lease, effect))?;
    let Some((operation, _)) = verb(kernel.stored_operation(&task, id))? else {
        return Err(Refused::ByRelay(RunRefusal::OutcomeUnknown));
    };
    match operation.state {
        OperationState::Confirmed | OperationState::Failed | OperationState::Unknown => {
            Ok(RunReply::Effect(id, operation.state))
        }
        OperationState::Intended | OperationState::Dispatched => {
            turn.dispatched = true;
            match kernel.dispatch(lease, id) {
                Ok(state) => Ok(RunReply::Effect(id, state)),
                Err(KernelError::OutcomeUnknown) => {
                    Ok(RunReply::Effect(id, OperationState::Unknown))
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
        KernelError::Denied(_) => Ok(RunRefusal::Denied),
        KernelError::WrongTask => Ok(RunRefusal::WrongTask),
        KernelError::Contended if dispatched => Ok(RunRefusal::OutcomeUnknown),
        KernelError::Contended => Ok(RunRefusal::Busy),
        KernelError::OutcomeUnknown | KernelError::Unavailable => Ok(RunRefusal::OutcomeUnknown),
        KernelError::NotBuilt
        | KernelError::Refused
        | KernelError::LeaseHeld
        | KernelError::Paused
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

    /// `Paused` and `RestartBound` are answers of `claim`, which no relayed verb calls. `map` sorts both with
    /// `LeaseHeld`, as `RunRefusal::Invalid`, whatever the turn settles or dispatched.
    #[test]
    fn map_sorts_the_two_refusals_of_claim_with_lease_held() {
        let claims = [
            KernelError::LeaseHeld,
            KernelError::Paused,
            KernelError::RestartBound,
        ];
        for error in claims {
            for settling in [false, true] {
                for dispatched in [false, true] {
                    assert_eq!(
                        map(&error, settling, dispatched),
                        Ok(RunRefusal::Invalid),
                        "{error:?}, settling {settling}, dispatched {dispatched}"
                    );
                }
            }
        }
    }
}
