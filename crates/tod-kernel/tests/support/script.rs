#![allow(
    dead_code,
    reason = "each test binary that includes the script uses a part of its roles"
)]
//! Given the same `Role`, seed and sequence of replies, the peer makes the same moves.

use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::records::{
    CancelRule, CorrelationId, DestinationId, EffectKind, EventId, Timestamp, Trigger,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Step as CommittedStep, StepEnd, WaitRequest};

#[derive(Debug, Clone)]
pub enum Step {
    Ask(RunRequest),
    AskAfterRefusal(RunRefusal, RunRequest),
    /// The seed and the number of replies received determine the payload.
    Effect {
        kind: EffectKind,
        destination: DestinationId,
    },
    Wait {
        deadline: Timestamp,
        in_step: bool,
    },
    Handle(StepEnd),
    Exit,
    Hang,
}

/// Where `repeat` is true the role starts its steps again after the last one; otherwise the peer exits after
/// the last one.
#[derive(Debug, Clone)]
pub struct Role {
    pub steps: Vec<Step>,
    pub repeat: bool,
}

impl Role {
    pub fn once(steps: Vec<Step>) -> Self {
        Self {
            steps,
            repeat: false,
        }
    }

    pub fn looping(steps: Vec<Step>) -> Self {
        Self {
            steps,
            repeat: true,
        }
    }
}

pub fn peer(role: Role, seed: u64) -> Box<dyn ScriptedPeer> {
    Box::new(Script {
        role,
        seed,
        replies: Vec::new(),
        at: 0,
    })
}

struct Script {
    role: Role,
    seed: u64,
    replies: Vec<RunReply>,
    at: usize,
}

impl ScriptedPeer for Script {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        self.replies.extend(reply.cloned());
        let place = self.at;
        self.at += 1;
        let steps = &self.role.steps;
        let step = match (self.role.repeat, steps.len()) {
            (_, 0) => None,
            (true, len) => steps.get(place % len),
            (false, _) => steps.get(place),
        };
        let Some(step) = step else {
            return PeerMove::Exit;
        };
        match step {
            Step::Ask(request) => PeerMove::Ask(request.clone()),
            Step::AskAfterRefusal(expected, request) => match reply {
                Some(RunReply::Refused(actual)) if actual == expected => {
                    PeerMove::Ask(request.clone())
                }
                _ => PeerMove::Exit,
            },
            Step::Effect { kind, destination } => {
                let payload = payload(self.seed, self.replies.len());
                let effect = EffectRequest::new(kind.clone(), destination.clone(), payload);
                PeerMove::Ask(RunRequest::RequestEffect(effect))
            }
            Step::Wait { deadline, in_step } => {
                let wait = wait_at(self.seed, place as u64, *deadline);
                PeerMove::Ask(if *in_step {
                    let step = CommittedStep::new(vec![], vec![wait], vec![], StepEnd::Continue);
                    RunRequest::CommitStep(step)
                } else {
                    RunRequest::RegisterWait(wait)
                })
            }
            Step::Handle(then) => {
                let step = CommittedStep::new(pending(&self.replies), vec![], vec![], *then);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Step::Exit => PeerMove::Exit,
            Step::Hang => PeerMove::Hang,
        }
    }
}

fn pending(replies: &[RunReply]) -> Vec<EventId> {
    let latest = replies.iter().rev().find_map(|reply| match reply {
        RunReply::WakeContext(context) => Some(context.pending_events.clone()),
        _ => None,
    });
    latest.unwrap_or_default()
}

/// Calls with the same `seed` and `place` produce the same wait id across deadlines.
pub fn wait_at(seed: u64, place: u64, deadline: Timestamp) -> WaitRequest {
    let draw = (u128::from(mix(seed, place)) << 16) | u128::from(place & 0xffff);
    let id =
        CorrelationId::mint(Timestamp::from_millis(1), draw).expect("1 ms lies in the id range");
    WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask)
}

pub fn payload(seed: u64, replies: usize) -> Vec<u8> {
    mix(seed, replies as u64).to_le_bytes().to_vec()
}

fn mix(seed: u64, salt: u64) -> u64 {
    let mut z = seed ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
