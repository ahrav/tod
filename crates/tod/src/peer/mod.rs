pub mod document;
pub mod host;

use std::ffi::OsString;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use tod_core::records::EventId;
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Context(WakeContext),
    Reply(RunReply),
    Ended(TurnEnd, Vec<u8>),
    Refused(RunRefusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Move {
    Ask(RunRequest),
    /// `Shell::start` takes the run's one `Hosting`; a later `Move::Session` returns `Ended::OutsideTest`.
    Session,
    /// For `Move::Exit`, `Shell::hand` returns `State::Exit(Ended::Stepped)` if the event is
    /// `Event::Reply(RunReply::Stepped)`, and `State::Exit(Ended::NoStep)` otherwise.
    Exit,
}

pub(crate) fn finish(pending: Vec<EventId>) -> Move {
    let step = Step::new(pending, Vec::new(), Vec::new(), StepEnd::Finish);
    Move::Ask(RunRequest::CommitStep(step))
}

pub trait Course {
    fn next(&mut self, event: Event) -> Move;
}

enum State<H: Hosting> {
    AwaitContext,
    Serving(Session<H>),
    InCall(Session<H>, Asked),
    EndTaken(Session<H>, TurnEnd, Vec<u8>),
    Broken,
    AwaitReply,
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

pub fn run<H: Hosting>(host: impl HostSide, hosting: Option<H>) -> Ended {
    run_course(host, hosting, &mut Plain::default())
}

pub fn run_course<H: Hosting>(
    mut host: impl HostSide,
    hosting: Option<H>,
    course: &mut dyn Course,
) -> Ended {
    let mut shell = Shell { course, hosting };
    let mut state = Shell::ask(&mut host, &RunRequest::WakeContext, State::AwaitContext);
    loop {
        state = match state {
            State::AwaitContext => shell.take_context(&mut host),
            State::Serving(session) => session.serve(&mut host),
            State::InCall(session, call) => session
                .answer(&mut host, call)
                .unwrap_or_else(|refusal| shell.hand(&mut host, Event::Refused(refusal))),
            State::EndTaken(session, end, document) => {
                if session.end_behind_frame() {
                    shell.hand(&mut host, Event::Ended(end, document))
                } else {
                    State::Broken
                }
            }
            State::Broken => shell.hand(&mut host, Event::Ended(TurnEnd::Failed, Vec::new())),
            State::AwaitReply => shell.settle(&mut host),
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
                self.end();
                Err(refusal)
            }
            _ => Ok(self.close()),
        }
    }

    fn close(self) -> State<H> {
        self.end();
        State::Broken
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
pub struct Plain {
    pending: Vec<EventId>,
    repeated: bool,
}

impl Course for Plain {
    fn next(&mut self, event: Event) -> Move {
        match event {
            Event::Context(context) => {
                self.pending = context.pending_events;
                Move::Session
            }
            Event::Ended(end, document) if check(end, &document) == Ok(Act::Quiet) => {
                finish(self.pending.clone())
            }
            Event::Reply(RunReply::Refused(RunRefusal::Busy)) if !self.repeated => {
                self.repeated = true;
                finish(self.pending.clone())
            }
            _ => Move::Exit,
        }
    }
}

struct Shell<'a, H> {
    course: &'a mut dyn Course,
    hosting: Option<H>,
}

impl<H: Hosting> Shell<'_, H> {
    fn ask(host: &mut impl HostSide, request: &RunRequest, then: State<H>) -> State<H> {
        match host.send(request) {
            Ok(()) => then,
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn take_context(&mut self, host: &mut impl HostSide) -> State<H> {
        let Ok(Some(RunReply::WakeContext(context))) = host.reply() else {
            return State::Exit(Ended::NoStep);
        };
        self.hand(host, Event::Context(context))
    }

    fn hand(&mut self, host: &mut impl HostSide, event: Event) -> State<H> {
        let stepped = event == Event::Reply(RunReply::Stepped);
        match self.course.next(event) {
            Move::Ask(request) => Self::ask(host, &request, State::AwaitReply),
            Move::Session => self.start(),
            Move::Exit if stepped => State::Exit(Ended::Stepped),
            Move::Exit => State::Exit(Ended::NoStep),
        }
    }

    fn start(&mut self) -> State<H> {
        let Some(hosting) = self.hosting.take() else {
            return State::Exit(Ended::OutsideTest);
        };
        match hosting.start() {
            Ok((input, output, child)) => State::Serving(Session {
                input,
                output,
                child,
            }),
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn settle(&mut self, host: &mut impl HostSide) -> State<H> {
        match host.reply() {
            Ok(Some(reply)) => self.hand(host, Event::Reply(reply)),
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

#[cfg(test)]
mod tests {
    use std::io;

    use tod_core::records::{CompartmentId, ScopeId, Serves, Task, TaskId, Timestamp};
    use tod_core::run::{RunReply, RunRequest};
    use tod_core::verbs::WakeContext;

    use super::{Course, Ended, Event, HostSide, LinkProcess, Move, run_course};

    struct Answers(Vec<RunReply>);

    impl HostSide for Answers {
        fn send(&mut self, _: &RunRequest) -> io::Result<()> {
            Ok(())
        }

        fn reply(&mut self) -> io::Result<Option<RunReply>> {
            Ok(self.0.pop())
        }
    }

    struct Moves(Vec<Move>);

    impl Course for Moves {
        fn next(&mut self, _: Event) -> Move {
            self.0.pop().unwrap_or(Move::Exit)
        }
    }

    #[test]
    fn a_run_reads_stepped_only_where_the_course_exits_behind_that_reply() {
        let at = Timestamp::from_millis(5);
        let (scope, task) = (ScopeId::STORE, TaskId::mint(at, 1).unwrap());
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
        let context = WakeContext::new(row, vec![], vec![], vec![], vec![]);
        let asked = [Move::Ask(RunRequest::WakeContext)];
        let ended = |replies: &[RunReply], moves: &[Move]| {
            let replies = [replies, &[RunReply::WakeContext(context.clone())]].concat();
            let none: Option<LinkProcess> = None;
            run_course(Answers(replies), none, &mut Moves(moves.to_vec()))
        };
        assert_eq!(ended(&[], &[]), Ended::NoStep);
        assert_eq!(ended(&[RunReply::Model(vec![])], &asked), Ended::NoStep);
        assert_eq!(ended(&[RunReply::Stepped], &asked), Ended::Stepped);
        assert_eq!(ended(&[], &[Move::Session]), Ended::OutsideTest);
    }
}
