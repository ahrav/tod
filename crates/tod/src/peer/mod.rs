pub mod document;
pub mod host;
#[cfg(feature = "sandbox-unit")]
pub mod unit;

use std::ffi::OsString;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use tod_core::records::EventId;
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

use crate::link::{LinkFrame, TurnEnd, names, read_link, read_names, write_answer};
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

    /// Returns the read of the peer's namespace names when the link opens with a `names` frame. `None` selects direct
    /// entry into `State::Serving`.
    fn own_names(&self) -> Option<io::Result<Vec<u8>>> {
        None
    }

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
    AwaitNames(Session<H>, io::Result<Vec<u8>>),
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

    const fn again(mut self) -> Self {
        self.repeated = true;
        self
    }
}

pub fn run<H: Hosting>(mut host: impl HostSide, hosting: Option<H>) -> Ended {
    let mut course = Course::default();
    let mut state = Course::open(&mut host, hosting);
    loop {
        state = match state {
            State::AwaitContext(hosting) => course.take_context(&mut host, hosting),
            State::AwaitNames(session, own) => session.admit(own),
            State::Serving(session) => session.serve(&mut host),
            State::InCall(session, call) => session
                .answer(&mut host, call)
                .unwrap_or_else(Course::refused),
            State::EndTaken(session, end, document) => {
                if session.end_behind_frame() {
                    course.judge(&mut host, end, &document)
                } else {
                    State::Exit(Ended::NoStep)
                }
            }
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
    fn admit(mut self, own: io::Result<Vec<u8>>) -> State<H> {
        let differ = own.is_ok_and(|own| {
            read_names(&mut self.output).is_ok_and(|link| names::all_differ(&own, &link))
        });
        if differ && write_answer(&mut self.input, &[]).is_ok() {
            State::Serving(self)
        } else {
            self.close()
        }
    }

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
                self.end();
                Err(refusal)
            }
            _ => Ok(self.close()),
        }
    }

    fn close(self) -> State<H> {
        self.end();
        State::Exit(Ended::NoStep)
    }

    fn end(self) {
        drop(self.input);
        // Closing the output pipe's last reader unblocks a pending write before `H::end` waits for the child.
        drop(self.output);
        let _ = H::end(self.child);
    }

    fn end_behind_frame(mut self) -> bool {
        drop(self.input);
        let rest = self.output.read_exact(&mut [0]);
        drop(self.output);
        H::end(self.child).is_ok()
            && rest.is_err_and(|error| error.kind() == ErrorKind::UnexpectedEof)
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
        let own = hosting.own_names();
        match hosting.start() {
            Ok((input, output, child)) => {
                let session = Session {
                    input,
                    output,
                    child,
                };
                match own {
                    Some(own) => State::AwaitNames(session, own),
                    None => State::Serving(session),
                }
            }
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
        let mut link = Command::new(self.image);
        link.arg("link").args(self.words).env_clear();
        piped(link.env("TOD_SESSION_TEST_NO_UNIT", "1"))
    }

    fn end(mut link: Child) -> io::Result<()> {
        link.wait().map(drop)
    }
}

fn piped(command: &mut Command) -> io::Result<(ChildStdin, ChildStdout, Child)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let input = child.stdin.take().expect("a piped input");
    let output = child.stdout.take().expect("a piped output");
    Ok((input, output, child))
}
