pub mod document;
pub mod host;
#[cfg(feature = "sandbox-unit")]
pub mod unit;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::mem;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use tod_core::records::{EventId, TaskId};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};

use crate::link::{
    FrameFault, LinkFrame, ProgramEnd, TurnEnd, names, read_link, read_names, write_answer,
};
use document::{Act, check};

pub trait HostSide {
    fn send(&mut self, request: &RunRequest) -> io::Result<()>;
    /// `Ok(None)` signals EOF before a reply; `Err` signals a wire error.
    fn reply(&mut self) -> io::Result<Option<RunReply>>;
    /// Waits for the host's answer or for anything on `link`, a byte or its end, and returns whether `link` alone is
    /// ready. A host side with no wait returns `Ok(false)`, and the peer then reads the answer. `Err` signals a refused
    /// wait, and the peer ends the run as at a wire error.
    fn link_alone(&self, _link: BorrowedFd<'_>) -> io::Result<bool> {
        Ok(false)
    }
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
    /// The descriptor that `output` reads with no buffer between. With `None` the peer reads the host's answer alone.
    fn watched(_output: &Self::Output) -> Option<BorrowedFd<'_>> {
        None
    }
    /// `end` waits for the child's exit and returns whether the child ended with success. The caller drops `Input` and
    /// `Output` first.
    fn end(child: Self::Child) -> io::Result<bool>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Stepped,
    NoStep,
    NoResult(TaskId, Cause),
    OutsideTest,
    UnitInTest,
    NoRunner,
}

impl Ended {
    #[must_use]
    pub fn line(self) -> Option<String> {
        match self {
            Self::Stepped | Self::NoStep => None,
            Self::NoResult(task, cause) => {
                let program = match cause {
                    Cause::Program(ProgramEnd::Exit(status)) => format!(" program=exit-{status}"),
                    Cause::Program(ProgramEnd::Signal(signal)) => {
                        format!(" program=signal-{signal}")
                    }
                    Cause::Program(ProgramEnd::Killed) => " program=killed".to_owned(),
                    _ => String::new(),
                };
                let word = cause.word();
                Some(format!(
                    "tod peer: task {task} ended with no result: {word}{program}"
                ))
            }
            Self::OutsideTest => Some("tod peer: no session runs outside a test".to_owned()),
            Self::UnitInTest => {
                Some("tod peer: no session with unit settings runs inside a test".to_owned())
            }
            Self::NoRunner => Some("tod peer: this build holds no child-process runner".to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Turn(TurnEnd),
    /// A failed turn whose link says how its program ended.
    Program(ProgramEnd),
    Frame,
    Link,
    Call(RunRefusal),
    Unit,
    Host,
    Cut,
}

impl Cause {
    const fn word(self) -> &'static str {
        match self {
            Self::Turn(TurnEnd::Failed) | Self::Program(_) => "failed",
            Self::Turn(TurnEnd::MaxTokens) => "max_tokens",
            Self::Turn(TurnEnd::MaxTurnRequests) => "max_turn_requests",
            Self::Turn(TurnEnd::Refusal) => "refusal",
            Self::Turn(TurnEnd::Cancelled) => "cancelled",
            Self::Turn(TurnEnd::EndTurn) => "document",
            Self::Frame => "frame",
            Self::Link => "link",
            Self::Call(RunRefusal::Busy) => "call-busy",
            Self::Call(RunRefusal::Invalid) => "call-invalid",
            Self::Call(RunRefusal::Denied) => "call-denied",
            Self::Call(RunRefusal::Quiet) => "call-quiet",
            Self::Call(RunRefusal::OutcomeUnknown) => "call-unknown",
            Self::Call(RunRefusal::WrongTask) => "call-wrong-task",
            Self::Call(RunRefusal::TooLarge) => "call-too-large",
            Self::Call(RunRefusal::Recover(_)) => "call-recover",
            Self::Unit => "unit",
            Self::Host => "host",
            Self::Cut => "cut",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Context(WakeContext),
    Reply(RunReply),
    Ended(TurnEnd, Vec<u8>),
    Refused(RunRefusal),
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Move {
    Ask(RunRequest),
    /// If `run_course` receives `None` as `hosting`, the first call to `Shell::start` returns
    /// `State::Exit(Ended::OutsideTest)`. If it receives `Some(hosting)`, the first call to `Shell::start` calls
    /// `hosting.start()`, and a second call returns `State::Exit(Ended::NoStep)`.
    Session,
    /// For `Move::Exit`, `Shell::hand` returns its argument `exit`. `Shell::settle` passes
    /// `State::Exit(Ended::Stepped)` as `exit` if the reply is `RunReply::Stepped`.
    Exit,
}

pub(crate) fn finish(pending: Vec<EventId>) -> Move {
    let step = Step::new(pending, Vec::new(), Vec::new(), StepEnd::Finish);
    Move::Ask(RunRequest::CommitStep(step))
}

pub trait Course {
    fn next(&mut self, event: Event) -> Move;

    fn call_cap(&self) -> Option<u32>;
}

enum State<H: Hosting> {
    AwaitContext,
    AwaitNames(Session<H>, io::Result<Vec<u8>>),
    Serving(Session<H>),
    InCall(Session<H>, Asked),
    EndTaken(Session<H>, TurnEnd, Vec<u8>),
    FailedTaken(Session<H>, ProgramEnd, Vec<u8>),
    Broken(Cause),
    Cut,
    AwaitReply(RunRequest),
    NoResult(Cause),
    Exit(Ended),
}

struct Asked {
    request: RunRequest,
    repeated: bool,
    /// The document of a whole turn that ended ahead of the answer.
    document: Option<Vec<u8>>,
}

impl Asked {
    const fn first(request: RunRequest) -> Self {
        Self {
            request,
            repeated: false,
            document: None,
        }
    }

    const fn again(mut self) -> Self {
        self.repeated = true;
        self
    }
}

pub fn run<H: Hosting>(host: impl HostSide, hosting: Option<H>) -> Ended {
    run_course(host, hosting, &mut Plain::default()).0
}

/// Returns the run's ending, and the last bytes of the program's error stream where the link's last frame was a whole
/// `LinkFrame::Failed`, the output ended behind it and `Hosting::end` returned success: `Some` of no byte for a program
/// that wrote none, and `None` at every other end. The bytes are a program's text: `run_course` hands them to its caller
/// and not to `course`.
pub fn run_course<H: Hosting>(
    mut host: impl HostSide,
    hosting: Option<H>,
    course: &mut dyn Course,
) -> (Ended, Option<Vec<u8>>) {
    let hosting = hosting.map_or(Slot::Absent, Slot::Ready);
    let mut shell = Shell {
        course,
        hosting,
        task: None,
        words: None,
        unanswered: false,
    };
    let mut state = Shell::open(&mut host);
    loop {
        state = match state {
            State::AwaitContext => shell.take_context(&mut host),
            State::AwaitNames(session, own) => session.admit(own),
            State::Serving(session) => session.serve(&mut host),
            State::InCall(mut session, mut call) => {
                let last = session.last_frame(&host, &mut call);
                shell.unanswered = !matches!(last, Ok(None));
                match last {
                    Ok(Some(frame)) => session.ended(frame),
                    Err(_) => session.close(Cause::Host),
                    Ok(None) => session.answer(&mut host, call).unwrap_or_else(|refusal| {
                        let exit = State::NoResult(Cause::Call(refusal));
                        shell.hand(&mut host, Event::Refused(refusal), exit)
                    }),
                }
            }
            State::EndTaken(session, end, document) => match session.end_behind_frame() {
                Ok(_) => {
                    let exit = State::NoResult(Cause::Turn(end));
                    shell.hand(&mut host, Event::Ended(end, document), exit)
                }
                Err(cause) => State::Broken(cause),
            },
            State::FailedTaken(session, ended, words) => match session.end_behind_frame() {
                Ok(true) => {
                    shell.words = Some(words);
                    State::Broken(Cause::Program(ended))
                }
                Ok(false) | Err(_) => State::Broken(Cause::Frame),
            },
            State::Broken(cause) => {
                let failed = Event::Ended(TurnEnd::Failed, Vec::new());
                shell.hand(&mut host, failed, State::NoResult(cause))
            }
            State::Cut => shell.hand(&mut host, Event::Cut, State::NoResult(Cause::Cut)),
            State::AwaitReply(asked) => shell.settle(&mut host, &asked),
            State::NoResult(cause) => {
                let task = shell.task.expect("a task behind the context");
                return (Ended::NoResult(task, cause), shell.words);
            }
            State::Exit(ended) => return (ended, shell.words),
        };
    }
}

struct Session<H: Hosting> {
    input: H::Input,
    output: H::Output,
    child: H::Child,
    calls_left: Option<u32>,
}

impl<H: Hosting> Session<H> {
    fn admit(mut self, own: io::Result<Vec<u8>>) -> State<H> {
        let differ = own.is_ok_and(|own| {
            read_names(&mut self.output).is_ok_and(|link| names::all_differ(&own, &link))
        });
        if differ && write_answer(&mut self.input, &[]).is_ok() {
            State::Serving(self)
        } else {
            self.close(Cause::Unit)
        }
    }

    fn serve(mut self, host: &mut impl HostSide) -> State<H> {
        match read_link(&mut self.output) {
            Ok(LinkFrame::Call(body)) => {
                self.call(host, Asked::first(RunRequest::ProviderCall(body)))
            }
            frame => self.ended(frame),
        }
    }

    /// Ends the session by the link's last frame. A call in its place is a fault, since a link makes one call at a time.
    fn ended(self, frame: Result<LinkFrame, FrameFault>) -> State<H> {
        match frame {
            Ok(LinkFrame::End(end, document)) => State::EndTaken(self, end, document),
            Ok(LinkFrame::Failed { ended, words }) => State::FailedTaken(self, ended, words),
            Err(FrameFault::Cut) => self.close(Cause::Link),
            Ok(LinkFrame::Call(_))
            | Err(FrameFault::Kind | FrameFault::Bound | FrameFault::End | FrameFault::FailedCut) => {
                self.close(Cause::Frame)
            }
        }
    }

    /// Returns what the link wrote ahead of the answer to `call`, where it ends the run, or the refusal of the wait. The
    /// document of a whole turn stays with `call`, since that turn can bring a report, and the answer is read next.
    fn last_frame(
        &mut self,
        host: &impl HostSide,
        call: &mut Asked,
    ) -> io::Result<Option<Result<LinkFrame, FrameFault>>> {
        let Some(link) = H::watched(&self.output).filter(|_| call.document.is_none()) else {
            return Ok(None);
        };
        if !host.link_alone(link)? {
            return Ok(None);
        }
        Ok(match read_link(&mut self.output) {
            Ok(LinkFrame::End(TurnEnd::EndTurn, document)) => {
                call.document = Some(document);
                None
            }
            frame => Some(frame),
        })
    }

    fn call(mut self, host: &mut impl HostSide, call: Asked) -> State<H> {
        if self.calls_left == Some(0) {
            self.end();
            return State::Cut;
        }
        self.calls_left = self.calls_left.map(|left| left - 1);
        match host.send(&call.request) {
            Ok(()) => State::InCall(self, call),
            Err(_) => self.close(Cause::Host),
        }
    }

    fn answer(mut self, host: &mut impl HostSide, call: Asked) -> Result<State<H>, RunRefusal> {
        match host.reply() {
            Ok(Some(RunReply::Model(answer))) => {
                drop(call.request);
                // The link can exit before `write_answer`, causing a broken pipe.
                let _ = write_answer(&mut self.input, &answer);
                Ok(match call.document {
                    Some(document) => State::EndTaken(self, TurnEnd::EndTurn, document),
                    None => State::Serving(self),
                })
            }
            Ok(Some(RunReply::Refused(RunRefusal::Busy))) if !call.repeated => {
                Ok(self.call(host, call.again()))
            }
            Ok(Some(RunReply::Refused(refusal))) => {
                self.end();
                Err(refusal)
            }
            _ => Ok(self.close(Cause::Host)),
        }
    }

    fn close(self, cause: Cause) -> State<H> {
        self.end();
        State::Broken(cause)
    }

    fn end(self) {
        drop(self.input);
        // Closing the output pipe's last reader unblocks a pending write before `H::end` waits for the child.
        drop(self.output);
        let _ = H::end(self.child);
    }

    fn end_behind_frame(mut self) -> Result<bool, Cause> {
        drop(self.input);
        // A failed read of the kind `UnexpectedEof` is no end, so the count tells the two apart.
        let rest = io::copy(&mut self.output.by_ref().take(1), &mut io::sink());
        drop(self.output);
        let ended = H::end(self.child).map_err(|_| Cause::Link);
        match rest {
            Ok(0) => ended,
            Ok(_) => Err(Cause::Frame),
            Err(_) => Err(Cause::Link),
        }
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
                (self.pending, self.repeated) = (context.pending_events, false);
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

    fn call_cap(&self) -> Option<u32> {
        None
    }
}

enum Slot<H> {
    Absent,
    Ready(H),
    Taken,
}

struct Shell<'a, H> {
    course: &'a mut dyn Course,
    hosting: Slot<H>,
    task: Option<TaskId>,
    words: Option<Vec<u8>>,
    /// The run ends with a request that the host has not answered, and the host takes one request at a time.
    unanswered: bool,
}

impl<H: Hosting> Shell<'_, H> {
    fn open(host: &mut impl HostSide) -> State<H> {
        match host.send(&RunRequest::WakeContext) {
            Ok(()) => State::AwaitContext,
            Err(_) => State::Exit(Ended::NoStep),
        }
    }

    fn ask(host: &mut impl HostSide, request: RunRequest) -> State<H> {
        match host.send(&request) {
            Ok(()) => State::AwaitReply(request),
            Err(_) => State::NoResult(Cause::Host),
        }
    }

    fn take_context(&mut self, host: &mut impl HostSide) -> State<H> {
        let Ok(Some(RunReply::WakeContext(context))) = host.reply() else {
            return State::Exit(Ended::NoStep);
        };
        self.task = Some(context.task.id);
        self.hand(host, Event::Context(context), State::Exit(Ended::NoStep))
    }

    /// With `unanswered` the course hears nothing more, and the host gets no further request.
    fn hand(&mut self, host: &mut impl HostSide, event: Event, exit: State<H>) -> State<H> {
        if self.unanswered {
            return exit;
        }
        match self.course.next(event) {
            Move::Ask(request) => Self::ask(host, request),
            Move::Session => self.start(),
            Move::Exit => exit,
        }
    }

    fn start(&mut self) -> State<H> {
        let hosting = match mem::replace(&mut self.hosting, Slot::Taken) {
            Slot::Ready(hosting) => hosting,
            Slot::Absent => return State::Exit(Ended::OutsideTest),
            Slot::Taken => return State::Exit(Ended::NoStep),
        };
        let own = hosting.own_names();
        match hosting.start() {
            Ok((input, output, child)) => {
                let session = Session {
                    input,
                    output,
                    child,
                    calls_left: self.course.call_cap(),
                };
                match own {
                    Some(own) => State::AwaitNames(session, own),
                    None => State::Serving(session),
                }
            }
            Err(_) => State::NoResult(Cause::Unit),
        }
    }

    fn settle(&mut self, host: &mut impl HostSide, asked: &RunRequest) -> State<H> {
        let Ok(Some(reply)) = host.reply() else {
            return State::NoResult(Cause::Host);
        };
        let exit = match (asked, &reply) {
            (_, RunReply::Stepped) => State::Exit(Ended::Stepped),
            (RunRequest::Read(_), RunReply::Record(_))
            | (RunRequest::RequestEffect(_), RunReply::Effect(..)) => State::Exit(Ended::NoStep),
            _ => State::NoResult(Cause::Host),
        };
        self.hand(host, Event::Reply(reply), exit)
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
        #[cfg(feature = "test-no-unit")]
        link.env("TOD_SESSION_TEST_NO_UNIT", "1");
        piped(&mut link)
    }

    fn watched(output: &ChildStdout) -> Option<BorrowedFd<'_>> {
        Some(output.as_fd())
    }

    fn end(mut link: Child) -> io::Result<bool> {
        link.wait().map(|status| status.success())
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{self, Cursor, ErrorKind, Read, Sink};
    use std::rc::Rc;
    use std::sync::mpsc::channel;
    use std::thread;
    use std::time::Duration;

    use tod_core::ports::record_store::Record;
    use tod_core::records::{
        CompartmentId, DestinationId, EffectKind, Key, OperationId, OperationState, ScopeId,
        Serves, Task, TaskId, Timestamp,
    };
    use tod_core::run::{RunRefusal, RunReply, RunRequest};
    use tod_core::verbs::{EffectRequest, WakeContext};

    use super::{
        Cause, Course, Ended, Event, HostSide, Hosting, LinkProcess, Move, finish, run_course,
    };
    use crate::link::{ProgramEnd, TurnEnd, write_call, write_end};

    fn context() -> WakeContext {
        let at = Timestamp::from_millis(5);
        let (scope, task) = (ScopeId::STORE, TaskId::mint(at, 1).unwrap());
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
        WakeContext::new(row, vec![], vec![], vec![], vec![])
    }

    fn guarded<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, ended) = channel();
        thread::spawn(move || done.send(run()));
        let ended = ended.recv_timeout(Duration::from_secs(60));
        ended.unwrap_or_else(|error| {
            panic!("the peer's loop returns inside the hang guard: {error}")
        })
    }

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

        fn call_cap(&self) -> Option<u32> {
            None
        }
    }

    #[test]
    fn a_run_reads_stepped_only_where_the_course_exits_behind_that_reply() {
        let asked = [Move::Ask(RunRequest::WakeContext)];
        let ended = |replies: &[RunReply], moves: &[Move]| {
            let replies = [replies, &[RunReply::WakeContext(context())]].concat();
            let none: Option<LinkProcess> = None;
            let mut course = Moves(moves.to_vec());
            guarded(move || run_course(Answers(replies), none, &mut course)).0
        };
        assert_eq!(ended(&[], &[]), Ended::NoStep);
        let host = Ended::NoResult(context().task.id, Cause::Host);
        assert_eq!(ended(&[RunReply::Model(vec![])], &asked), host);
        assert_eq!(ended(&[RunReply::Stepped], &asked), Ended::Stepped);
        let (twice, last) = ([asked.clone(), asked].concat(), RunReply::Model(vec![]));
        assert_eq!(ended(&[last, RunReply::Stepped], &twice), host);
        assert_eq!(ended(&[], &[Move::Session]), Ended::OutsideTest);
    }

    #[test]
    fn a_course_that_exits_behind_the_kind_of_reply_it_asked_for_reads_no_step() {
        let row = context().task;
        let to = DestinationId::new("reports").unwrap();
        let kind = EffectKind::new("report").unwrap();
        let id = OperationId::derive(row.compartment, row.id, row.serves, &kind, &to);
        let read = Move::Ask(RunRequest::Read(Key::Task(row.id)));
        let effect = EffectRequest::new(kind, to, vec![]);
        let effect = Move::Ask(RunRequest::RequestEffect(effect));
        let host = Ended::NoResult(row.id, Cause::Host);
        let record = RunReply::Record(Record::Task(row));
        let unknown = RunReply::Effect(id, OperationState::Unknown);
        let denied = RunReply::Refused(RunRefusal::Denied);
        for (asked, reply, expected) in [
            (&read, &record, Ended::NoStep),
            (&effect, &unknown, Ended::NoStep),
            (&read, &unknown, host),
            (&effect, &record, host),
            (&read, &denied, host),
            (&effect, &denied, host),
            (&finish(vec![]), &record, host),
            (&finish(vec![]), &unknown, host),
        ] {
            let replies = vec![reply.clone(), RunReply::WakeContext(context())];
            let mut course = Moves(vec![asked.clone()]);
            let none: Option<LinkProcess> = None;
            let ended = guarded(move || run_course(Answers(replies), none, &mut course)).0;
            assert_eq!(ended, expected, "{asked:?} {reply:?}");
        }
    }

    struct Scripted {
        written: Vec<u8>,
        behind: Option<ErrorKind>,
        waited: Option<ErrorKind>,
        ended: Rc<Cell<bool>>,
    }

    struct Output(Cursor<Vec<u8>>, Option<ErrorKind>);

    impl Read for Output {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            match (self.0.read(into)?, self.1) {
                (0, Some(kind)) => Err(kind.into()),
                (read, _) => Ok(read),
            }
        }
    }

    impl Hosting for Scripted {
        type Input = Sink;
        type Output = Output;
        type Child = (Option<ErrorKind>, Rc<Cell<bool>>);

        fn start(self) -> io::Result<(Sink, Output, Self::Child)> {
            let output = Output(Cursor::new(self.written), self.behind);
            Ok((io::sink(), output, (self.waited, self.ended)))
        }

        fn end((waited, ended): Self::Child) -> io::Result<bool> {
            ended.set(true);
            waited.map_or(Ok(true), |kind| Err(kind.into()))
        }
    }

    struct Seen(Rc<Cell<bool>>, Vec<Event>);

    impl Course for Seen {
        fn next(&mut self, event: Event) -> Move {
            let first = matches!(event, Event::Context(_));
            assert_ne!(first, self.0.get(), "{event:?}");
            self.1.push(event);
            if first { Move::Session } else { Move::Exit }
        }

        fn call_cap(&self) -> Option<u32> {
            None
        }
    }

    #[test]
    fn every_end_of_a_session_reaches_the_course_behind_the_wait_for_the_child() {
        let seen = |written: &[u8], behind, waited, reply: Option<RunReply>, cause| {
            let written = written.to_vec();
            let (run, mut events) = guarded(move || {
                let ended = Rc::new(Cell::new(false));
                let program = matches!(cause, Cause::Program(_));
                let hosting = Scripted {
                    written,
                    behind,
                    waited,
                    ended: ended.clone(),
                };
                let mut replies: Vec<_> = reply.into_iter().collect();
                replies.push(RunReply::WakeContext(context()));
                let mut course = Seen(ended, vec![]);
                let (run, kept) = run_course(Answers(replies), Some(hosting), &mut course);
                assert_eq!(kept.is_some(), program, "the words of {cause:?}");
                (run, course.1)
            });
            assert_eq!(run, Ended::NoResult(context().task.id, cause));
            events.split_off(1)
        };
        let (mut end, mut call) = (vec![], vec![]);
        write_end(&mut end, TurnEnd::EndTurn, b"{}").unwrap();
        write_call(&mut call, b"x").unwrap();
        let (longer, broken) = ([&*end, b"x"].concat(), Some(ErrorKind::ConnectionReset));
        let framed = [Event::Ended(TurnEnd::EndTurn, b"{}".to_vec())];
        let failed = [Event::Ended(TurnEnd::Failed, vec![])];
        let refused = [Event::Refused(RunRefusal::Denied)];
        let denied = Some(RunReply::Refused(RunRefusal::Denied));
        let turn = Cause::Turn(TurnEnd::EndTurn);
        let call_denied = Cause::Call(RunRefusal::Denied);
        assert_eq!(seen(&end, None, None, None, turn), framed);
        let words = b"\x05\x06\0\0\0\0\x03\0\0\0w";
        let program = Cause::Program(ProgramEnd::Exit(3));
        assert_eq!(seen(words, None, None, None, program), failed);
        for (frame, behind, waited) in [
            (&words[..8], broken, None),
            (words, broken, None),
            (words, None, broken),
            (words, Some(ErrorKind::UnexpectedEof), None),
        ] {
            assert_eq!(seen(frame, behind, waited, None, Cause::Frame), failed);
        }
        assert_eq!(seen(&[], None, None, None, Cause::Link), failed);
        assert_eq!(seen(&longer, None, None, None, Cause::Frame), failed);
        for behind in [broken, Some(ErrorKind::UnexpectedEof)] {
            assert_eq!(seen(&end, behind, None, None, Cause::Link), failed);
        }
        assert_eq!(seen(&end, None, broken, None, Cause::Link), failed);
        assert_eq!(seen(&call, None, None, None, Cause::Host), failed);
        assert_eq!(seen(&call, None, None, denied, call_denied), refused);
    }

    struct Frames(Vec<u8>);

    impl Hosting for Frames {
        type Input = io::Sink;
        type Output = io::Cursor<Vec<u8>>;
        type Child = ();

        fn start(self) -> io::Result<(io::Sink, io::Cursor<Vec<u8>>, ())> {
            Ok((io::sink(), io::Cursor::new(self.0), ()))
        }

        fn end((): ()) -> io::Result<bool> {
            Ok(true)
        }
    }

    #[test]
    fn a_refused_call_and_a_session_that_broke_reach_the_course() {
        let at = Timestamp::from_millis(5);
        let (scope, task) = (ScopeId::STORE, TaskId::mint(at, 1).unwrap());
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
        let context = WakeContext::new(row, vec![], vec![], vec![], vec![]);
        let mut call = Vec::new();
        write_call(&mut call, b"one").unwrap();
        let denied = RunReply::Refused(RunRefusal::Denied);
        for (frames, replies) in [
            (call, vec![RunReply::Stepped, denied]),
            (Vec::new(), vec![RunReply::Stepped]),
        ] {
            let replies = [replies, vec![RunReply::WakeContext(context.clone())]].concat();
            let mut course = Moves(vec![Move::Ask(RunRequest::WakeContext), Move::Session]);
            let ended =
                guarded(move || run_course(Answers(replies), Some(Frames(frames)), &mut course)).0;
            assert_eq!(ended, Ended::Stepped);
        }
    }

    struct Capped(Seen);

    impl Course for Capped {
        fn next(&mut self, event: Event) -> Move {
            self.0.next(event)
        }

        fn call_cap(&self) -> Option<u32> {
            Some(1)
        }
    }

    #[test]
    fn a_cut_reaches_the_course_behind_the_wait_for_the_child() {
        let mut call = vec![];
        write_call(&mut call, b"x").unwrap();
        for (written, reply) in [
            (call.repeat(2), RunReply::Model(vec![])),
            (call.clone(), RunReply::Refused(RunRefusal::Busy)),
        ] {
            let (run, events) = guarded(move || {
                let ended = Rc::new(Cell::new(false));
                let hosting = Scripted {
                    written,
                    behind: None,
                    waited: None,
                    ended: ended.clone(),
                };
                let replies = vec![reply, RunReply::WakeContext(context())];
                let mut course = Capped(Seen(ended, vec![]));
                let run = run_course(Answers(replies), Some(hosting), &mut course).0;
                (run, course.0.1)
            });
            assert_eq!(run, Ended::NoResult(context().task.id, Cause::Cut));
            assert_eq!(events, [Event::Context(context()), Event::Cut]);
        }
    }

    #[test]
    fn a_second_session_of_one_run_ends_with_no_step() {
        let replies = vec![RunReply::WakeContext(context())];
        let mut course = Moves(vec![Move::Session, Move::Session]);
        let hosting = Some(Frames(vec![]));
        let ended = guarded(move || run_course(Answers(replies), hosting, &mut course)).0;
        assert_eq!(ended, Ended::NoStep);
    }
}
