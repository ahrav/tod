pub mod document;
pub mod host;

use std::ffi::OsString;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use tod_core::records::EventId;
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

use crate::link::{LinkFrame, TurnEnd, read_link, write_answer};
use document::{Act, check};

pub trait HostSide {
    fn send(&mut self, request: &RunRequest) -> io::Result<()>;
    /// `Ok(None)` signals EOF before a reply; `Err` signals a wire error.
    fn reply(&mut self) -> io::Result<Option<RunReply>>;
}

pub trait Hosting {
    type Input: Write;
    type Output: Read;
    type Child;

    fn start(self) -> io::Result<(Self::Input, Self::Output, Self::Child)>;
    /// `end` waits for the child's exit. The caller drops `Input` and `Output` first.
    fn end(child: Self::Child) -> io::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Stepped,
    NoStep,
    OutsideTest,
    NoRunner,
}

impl Ended {
    #[must_use]
    pub const fn line(self) -> Option<&'static str> {
        match self {
            Self::Stepped | Self::NoStep => None,
            Self::OutsideTest => Some("tod peer: no session runs outside a test"),
            Self::NoRunner => Some("tod peer: this build holds no child-process runner"),
        }
    }
}

enum State<H: Hosting> {
    AwaitContext(Option<H>),
    Serving(Session<H>),
    InCall(Session<H>, Asked),
    EndTaken(Session<H>, TurnEnd, Vec<u8>),
    Finishing(Asked),
    Exit(Ended),
}

struct Asked {
    request: RunRequest,
    repeated: bool,
}

impl Asked {
    const fn first(request: RunRequest) -> Self {
        Self {
            request,
            repeated: false,
        }
    }

    fn again(self) -> Self {
        Self {
            repeated: true,
            ..self
        }
    }
}

pub fn run<H: Hosting>(mut host: impl HostSide, hosting: Option<H>) -> Ended {
    let mut course = Course::default();
    let mut state = Course::open(&mut host, hosting);
    loop {
        state = match state {
            State::AwaitContext(hosting) => course.take_context(&mut host, hosting),
            State::Serving(session) => session.serve(&mut host),
            State::InCall(session, call) => session
                .answer(&mut host, call)
                .unwrap_or_else(Course::refused),
            State::EndTaken(session, end, document) => match session.end_behind_frame() {
                Ok(()) => course.judge(&mut host, end, &document),
                Err(_) => State::Exit(Ended::NoStep),
            },
            State::Finishing(step) => Course::settle(&mut host, step),
            State::Exit(ended) => return ended,
        };
    }
}

struct Session<H: Hosting> {
    input: H::Input,
    output: H::Output,
    child: H::Child,
}

impl<H: Hosting> Session<H> {
    fn serve(mut self, host: &mut impl HostSide) -> State<H> {
        match read_link(&mut self.output) {
            Ok(LinkFrame::Call(body)) => {
                self.call(host, Asked::first(RunRequest::ProviderCall(body)))
            }
            Ok(LinkFrame::End(end, document)) => State::EndTaken(self, end, document),
            Err(_) => self.close(),
        }
    }

    fn call(self, host: &mut impl HostSide, call: Asked) -> State<H> {
        match host.send(&call.request) {
            Ok(()) => State::InCall(self, call),
            Err(_) => self.close(),
        }
    }

    fn answer(mut self, host: &mut impl HostSide, call: Asked) -> Result<State<H>, RunRefusal> {
        match host.reply() {
            Ok(Some(RunReply::Model(answer))) => {
                drop(call);
                // The link can exit before `write_answer`, causing a broken pipe.
                let _ = write_answer(&mut self.input, &answer);
                Ok(State::Serving(self))
            }
            Ok(Some(RunReply::Refused(RunRefusal::Busy))) if !call.repeated => {
                Ok(self.call(host, call.again()))
            }
            Ok(Some(RunReply::Refused(refusal))) => {
                let _ = self.end();
                Err(refusal)
            }
            _ => Ok(self.close()),
        }
    }

    fn close(self) -> State<H> {
        let _ = self.end();
        State::Exit(Ended::NoStep)
    }

    fn end(self) -> io::Result<()> {
        drop(self.input);
        // Closing the output pipe's last reader unblocks a pending write before `H::end` waits for the child.
        drop(self.output);
        H::end(self.child)
    }

    fn end_behind_frame(mut self) -> io::Result<()> {
        drop(self.input);
        let rest = self.output.read_exact(&mut [0]);
        drop(self.output);
        H::end(self.child)?;
        match rest {
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(()),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

#[derive(Default)]
struct Course {
    pending: Vec<EventId>,
}

impl Course {
    fn open<H: Hosting>(host: &mut impl HostSide, hosting: Option<H>) -> State<H> {
        match host.send(&RunRequest::WakeContext) {
            Ok(()) => State::AwaitContext(hosting),
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn take_context<H: Hosting>(
        &mut self,
        host: &mut impl HostSide,
        hosting: Option<H>,
    ) -> State<H> {
        let Ok(Some(RunReply::WakeContext(context))) = host.reply() else {
            return State::Exit(Ended::NoStep);
        };
        let Some(hosting) = hosting else {
            return State::Exit(Ended::OutsideTest);
        };
        self.pending = context.pending_events;
        match hosting.start() {
            Ok((input, output, child)) => State::Serving(Session {
                input,
                output,
                child,
            }),
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn refused<H: Hosting>(_: RunRefusal) -> State<H> {
        State::Exit(Ended::NoStep)
    }

    fn judge<H: Hosting>(
        &mut self,
        host: &mut impl HostSide,
        end: TurnEnd,
        document: &[u8],
    ) -> State<H> {
        match check(end, document) {
            Ok(Act::Quiet) => {
                let pending = std::mem::take(&mut self.pending);
                let step = Step::new(pending, Vec::new(), Vec::new(), StepEnd::Finish);
                Self::step(host, Asked::first(RunRequest::CommitStep(step)))
            }
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn step<H: Hosting>(host: &mut impl HostSide, step: Asked) -> State<H> {
        match host.send(&step.request) {
            Ok(()) => State::Finishing(step),
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn settle<H: Hosting>(host: &mut impl HostSide, step: Asked) -> State<H> {
        match host.reply() {
            Ok(Some(RunReply::Stepped)) => State::Exit(Ended::Stepped),
            Ok(Some(RunReply::Refused(RunRefusal::Busy))) if !step.repeated => {
                Self::step(host, step.again())
            }
            _ => State::Exit(Ended::NoStep),
        }
    }
}

#[derive(Debug)]
pub struct LinkProcess {
    pub image: PathBuf,
    pub words: Vec<OsString>,
}

impl Hosting for LinkProcess {
    type Input = ChildStdin;
    type Output = ChildStdout;
    type Child = Child;

    fn start(self) -> io::Result<(ChildStdin, ChildStdout, Child)> {
        let mut link = Command::new(self.image)
            .arg("link")
            .args(self.words)
            .env_clear()
            .env("TOD_SESSION_TEST_NO_UNIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = link.stdin.take().expect("a piped input");
        let output = link.stdout.take().expect("a piped output");
        Ok((input, output, link))
    }

    fn end(mut link: Child) -> io::Result<()> {
        link.wait().map(drop)
    }
}
