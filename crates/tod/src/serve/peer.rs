use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FixedPeer;

impl ScriptedPeer for FixedPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

#[must_use]
pub fn runner() -> InMemoryRunner {
    let runner = InMemoryRunner::dropping_ended_logs();
    runner.on_submit(Box::new(|_| Box::new(FixedPeer)));
    runner
}
