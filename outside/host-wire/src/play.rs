use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::records::{
    CorrelationId, DestinationId, EffectKind, EventId, OperationState, WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Step, StepEnd, ToolRequest};

pub const COMMAND: &[u8] = b"\x01make check";
pub const TEXT: &[u8] = b"Answer in one line.\n";
pub const REPORT: &[u8] = b"{\"report\":\"the check passed\"}";
pub const OUTPUT: usize = 5_000;

pub type Heard = Arc<Mutex<Vec<String>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub model: bool,
    pub tool: bool,
    pub effect: bool,
    pub from: u64,
}

impl Parts {
    pub const ALL: Self = Self {
        model: true,
        tool: true,
        effect: true,
        from: 0,
    };
    pub const NO_MODEL: Self = Self {
        model: false,
        ..Self::ALL
    };
    pub const NO_TOOL: Self = Self {
        tool: false,
        ..Self::ALL
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Context,
    Plan,
    Tool,
    Read,
    Presence,
    Summary,
    Effect,
    Step,
}

pub struct Script {
    parts: Parts,
    sink: DestinationId,
    heard: Heard,
    asked: Asked,
    pending: Vec<EventId>,
    job: Option<CorrelationId>,
    from: u64,
    reads: u8,
    completed: bool,
}

impl Script {
    #[must_use]
    pub fn new(parts: Parts, sink: DestinationId, heard: Heard) -> Self {
        Self {
            parts,
            sink,
            heard,
            asked: Asked::Context,
            pending: Vec::new(),
            job: None,
            from: parts.from,
            reads: 0,
            completed: false,
        }
    }

    fn say(&self, text: &str) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.push(text.to_owned());
    }

    fn ask(&mut self, asked: Asked, request: RunRequest) -> PeerMove {
        self.asked = asked;
        PeerMove::Ask(request)
    }

    fn read(&mut self, max: u32) -> PeerMove {
        let job = self.job.expect("a job to read");
        let from = self.from;
        let asked = if max == 0 {
            Asked::Presence
        } else {
            Asked::Read
        };
        self.ask(asked, RunRequest::JobRead { job, from, max })
    }

    fn step(&mut self, then: StepEnd) -> PeerMove {
        let step = Step::new(self.pending.clone(), vec![], vec![], then);
        self.ask(Asked::Step, RunRequest::CommitStep(step))
    }

    fn plan(&mut self) -> PeerMove {
        if self.parts.model {
            let text = b"Plan the check.".to_vec();
            return self.ask(Asked::Plan, RunRequest::ModelCall(text));
        }
        self.work()
    }

    fn work(&mut self) -> PeerMove {
        if self.parts.tool {
            let tool = ToolRequest::new(COMMAND.to_vec());
            return self.ask(Asked::Tool, RunRequest::RunTool(tool));
        }
        self.summary()
    }

    fn summary(&mut self) -> PeerMove {
        if self.parts.model {
            let text = b"Summarize the check.".to_vec();
            return self.ask(Asked::Summary, RunRequest::ModelCall(text));
        }
        self.send()
    }

    fn send(&mut self) -> PeerMove {
        if self.parts.effect {
            let kind = EffectKind::new("report").expect("a valid label");
            let effect = EffectRequest::new(kind, self.sink.clone(), REPORT.to_vec());
            return self.ask(Asked::Effect, RunRequest::RequestEffect(effect));
        }
        self.step(StepEnd::Finish)
    }

    fn refused(&mut self, refusal: RunRefusal) -> PeerMove {
        self.say(&format!("{:?} is refused as {refusal:?}", self.asked));
        match self.asked {
            Asked::Plan => self.work(),
            Asked::Tool => self.summary(),
            Asked::Summary => self.send(),
            Asked::Effect => self.step(StepEnd::Finish),
            Asked::Read | Asked::Presence if !self.completed => self.step(StepEnd::Park),
            Asked::Read | Asked::Presence => self.summary(),
            Asked::Context | Asked::Step => PeerMove::Exit,
        }
    }
}

impl ScriptedPeer for Script {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            self.say("a peer starts");
            return self.ask(Asked::Context, RunRequest::WakeContext);
        };
        match reply {
            RunReply::WakeContext(context) => {
                self.pending.clone_from(&context.pending_events);
                let of = |state| context.waits.iter().rev().find(|wait| wait.state == state);
                let (open, done) = (of(WaitState::Open), of(WaitState::Completed));
                self.say(&format!(
                    "context: {} pending, {} waits, open {}, completed {}",
                    context.pending_events.len(),
                    context.waits.len(),
                    open.is_some(),
                    done.is_some()
                ));
                if let Some(wait) = open {
                    self.job = Some(wait.correlation_id);
                    return self.read(0);
                }
                if let Some(wait) = done {
                    self.job = Some(wait.correlation_id);
                    self.completed = true;
                    return self.read(2_048);
                }
                if !context.waits.is_empty() {
                    self.say("a wait neither open nor completed");
                    return self.summary();
                }
                self.plan()
            }
            RunReply::Model(bytes) if self.asked == Asked::Plan => {
                self.say(&format!("Plan: {} bytes of the model", bytes.len()));
                self.work()
            }
            RunReply::Model(bytes) => {
                self.say(&format!("Summary: {} bytes of the model", bytes.len()));
                self.send()
            }
            RunReply::Correlation(job) => {
                self.job = Some(*job);
                self.say("the call returns an id");
                self.read(64)
            }
            RunReply::JobLog { bytes, next } => {
                self.say(&format!("a read renders {} bytes to {next}", bytes.len()));
                self.reads += 1;
                if !self.completed {
                    return self.step(StepEnd::Park);
                }
                if *next > self.from && self.reads < 8 {
                    self.from = *next;
                    return self.read(2_048);
                }
                self.summary()
            }
            RunReply::Presence(presence) => {
                self.say(&format!("the job reads {presence:?}"));
                self.step(StepEnd::Park)
            }
            RunReply::Effect(_, state) => {
                self.say(&format!("the effect stands {state:?}"));
                if *state == OperationState::Unknown {
                    return PeerMove::Exit;
                }
                self.step(StepEnd::Finish)
            }
            RunReply::Stepped => {
                self.say("Stepped");
                PeerMove::Exit
            }
            RunReply::Refused(refusal) => self.refused(*refusal),
            _ => PeerMove::Exit,
        }
    }
}
