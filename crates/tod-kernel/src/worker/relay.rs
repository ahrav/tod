//! The relay acts on behalf of `lease.task`.

use tod_core::port_error::PortError;
use tod_core::ports::record_store::Record;
use tod_core::records::{CorrelationId, IntakeFailure, Key, OperationState, TaskId, Wait};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Lease, StepEnd, WaitRequest};

use super::{EndCause, RequestKind, Turn};
use crate::{Kernel, KernelError};

#[expect(
    clippy::large_enum_variant,
    reason = "a relayed answer lives for one pass on the stack and is matched at once"
)]
pub(super) enum Relayed {
    /// A successful `Park` or `Finish` commit ends the run after the reply.
    Answer {
        reply: RunReply,
        turn: Turn,
        then: Option<EndCause>,
    },
    /// The run ends unanswered.
    End(EndCause),
}

/// `ByRelay` identifies a refusal the relay issues before dispatching a verb.
enum Refused {
    ByRelay(RunRefusal),
    ByVerb(KernelError),
}

enum Mapped {
    End(EndCause),
    Refuse(RunRefusal),
}

pub(super) fn relay(kernel: &Kernel, lease: &Lease, request: RunRequest) -> Relayed {
    let task = lease.task;
    let mut turn = Turn {
        request: kind_of(&request),
        refused: None,
        dispatched: false,
    };
    let mut then = None;
    let mut settling = false;
    let answered = match request {
        RunRequest::WakeContext => verb(kernel.wake_context(task).map(RunReply::WakeContext)),
        RunRequest::Read(key) => verb(kernel.read(task, &key).map(served)),
        RunRequest::CommitStep(step) => {
            let ends = stepped_end(step.then);
            settling = ends.is_some();
            match owned(
                kernel,
                task,
                step.waits.iter().map(|wait| wait.correlation_id),
            ) {
                Err(refusal) => Err(Refused::ByRelay(refusal)),
                Ok(()) => verb(kernel.commit_step(lease, step)).map(|()| {
                    then = ends;
                    RunReply::Stepped
                }),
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
        RunRequest::ModelCall(_) | RunRequest::JobRead { .. } => {
            Err(Refused::ByRelay(RunRefusal::Invalid))
        }
    };
    match answered {
        Ok(reply) => Relayed::Answer { reply, turn, then },
        Err(Refused::ByRelay(refusal)) => refused(refusal, turn),
        Err(Refused::ByVerb(error)) => match map(&error, settling) {
            Mapped::End(cause) => Relayed::End(cause),
            Mapped::Refuse(refusal) => {
                turn.refused = Some(error);
                refused(refusal, turn)
            }
        },
    }
}

const fn refused(refusal: RunRefusal, turn: Turn) -> Relayed {
    Relayed::Answer {
        reply: RunReply::Refused(refusal),
        turn,
        then: None,
    }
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
) -> Result<(), RunRefusal> {
    for id in waits {
        match kernel.load::<Wait>(&Key::Wait(id)) {
            Ok(Some((wait, _))) if wait.task != task => return Err(RunRefusal::WrongTask),
            Ok(_) => {}
            Err(_) => return Err(RunRefusal::Busy),
        }
    }
    Ok(())
}

fn register(kernel: &Kernel, lease: &Lease, wait: WaitRequest) -> Result<RunReply, Refused> {
    let id = wait.correlation_id;
    owned(kernel, lease.task, [id]).map_err(Refused::ByRelay)?;
    let state = verb(kernel.register_wait(lease, wait))?;
    match kernel.load::<Wait>(&Key::Wait(id)) {
        Ok(Some((stored, _))) if stored.task != lease.task => {
            Err(Refused::ByRelay(RunRefusal::WrongTask))
        }
        Ok(_) => Ok(RunReply::Wait(state)),
        Err(_) => Err(Refused::ByRelay(RunRefusal::OutcomeUnknown)),
    }
}

fn effect_request(
    kernel: &Kernel,
    lease: &Lease,
    effect: EffectRequest,
    turn: &mut Turn,
) -> Result<RunReply, Refused> {
    let id = verb(kernel.request_effect(lease, effect))?;
    let Some((operation, _)) = verb(kernel.stored_operation(id))? else {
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
const fn map(error: &KernelError, settling: bool) -> Mapped {
    match error {
        KernelError::LeaseLost | KernelError::NotLeased => Mapped::End(EndCause::LeaseLost),
        KernelError::TaskCancelled => Mapped::End(EndCause::Cancelled),
        KernelError::Unavailable if settling => Mapped::End(EndCause::Unsettled),
        KernelError::Denied(_) => Mapped::Refuse(RunRefusal::Denied),
        KernelError::WrongTask => Mapped::Refuse(RunRefusal::WrongTask),
        KernelError::Contended => Mapped::Refuse(RunRefusal::Busy),
        KernelError::OutcomeUnknown | KernelError::Unavailable => {
            Mapped::Refuse(RunRefusal::OutcomeUnknown)
        }
        KernelError::NotBuilt
        | KernelError::LeaseHeld
        | KernelError::SourceUnreadable
        | KernelError::NotFound(_)
        | KernelError::NotDue
        | KernelError::IllegalTransition
        | KernelError::NotCorrelated
        | KernelError::PayloadMissing
        | KernelError::TooLarge
        | KernelError::OutOfRange
        | KernelError::Unproven(_)
        | KernelError::Trace(_) => Mapped::Refuse(RunRefusal::Invalid),
    }
}
