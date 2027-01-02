use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use tod::link::{BODY_MAX, TurnEnd, write_answer, write_call, write_end};
use tod::peer::{Cause, Ended, HostSide, Hosting, LinkProcess, run};
use tod::session::{self, Settings};
use tod::stores::Scratch;
use tod_core::ports::model_access::ModelRecovery;
use tod_core::records::{CompartmentId, EventId, ScopeId, Serves, Task, TaskId, Timestamp};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};
use tod_runner_child::wire;

use crate::PART;
use crate::agent::{self, Act};
use crate::peer::identity::Identity;
use crate::peer::{guarded, task};

#[path = "crossed_end.rs"]
mod crossed_end;
#[path = "no_result.rs"]
mod no_result;

pub const VARIABLE: &str = "TOD_SESSION_TEST_NO_UNIT";
pub const QUIET: &str = r#"{"act":"quiet"}"#;
pub const NO_FIFO: &str = "/dev/null";

pub struct Sessions {
    scratch: Scratch,
    pub settings: Settings,
}

impl Sessions {
    pub fn new(name: &str, acts: &[Act]) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let scratch = Scratch::new(root, name).expect("a scratch directory");
        let root = |name: &str| {
            let root = scratch.path().join(name);
            fs::create_dir(&root).expect("a root");
            root
        };
        let pair = |pair: String| {
            let (name, value) = pair.split_once('=').expect("a pair");
            (name.to_owned(), value.to_owned())
        };
        let words = agent::words(PART, Path::new(NO_FIFO), acts).into_iter();
        let settings = Settings {
            sessions: root("sessions"),
            working: root("working"),
            pairs: agent::pairs().map(pair).into(),
            program: words
                .map(|word| word.into_string().expect("a UTF-8 word"))
                .collect(),
        };
        Self { scratch, settings }
    }

    pub fn words(&self, task: TaskId) -> Vec<OsString> {
        session::launch(&self.settings, task, b"Say what failed.").expect("a launch")
    }

    pub fn finish(self) {
        fs::remove_dir_all(self.scratch.path()).expect("the scratch directory is removed");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Sent(RunRequest),
    Context,
    Started,
    Wrote(Vec<u8>),
    Ended,
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<Entry>>>);

impl Log {
    fn push(&self, entry: Entry) {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match (log.last_mut(), entry) {
            (Some(Entry::Wrote(written)), Entry::Wrote(more)) => written.extend(more),
            (_, entry) => log.push(entry),
        }
    }
}

struct ScriptedHost {
    log: Log,
    replies: VecDeque<RunReply>,
}

impl HostSide for ScriptedHost {
    fn send(&mut self, request: &RunRequest) -> io::Result<()> {
        self.log.push(Entry::Sent(request.clone()));
        Ok(())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        let reply = self.replies.pop_front();
        if matches!(reply, Some(RunReply::WakeContext(_))) {
            self.log.push(Entry::Context);
        }
        Ok(reply)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    OutputClosed,
    OutputHeld,
    BothClosed,
}

struct ScriptedLink {
    log: Log,
    written: Vec<u8>,
    behind: Behind,
}

struct Answers {
    log: Log,
    pipe: PipeWriter,
}

impl Write for Answers {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.pipe.write(bytes)?;
        self.log.push(Entry::Wrote(bytes[..count].to_vec()));
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Playing {
    log: Log,
    writes: JoinHandle<Option<PipeWriter>>,
    answers: Option<PipeReader>,
}

impl Hosting for ScriptedLink {
    type Input = Answers;
    type Output = PipeReader;
    type Child = Playing;

    fn start(self) -> io::Result<(Answers, PipeReader, Playing)> {
        self.log.push(Entry::Started);
        let (answers, pipe) = io::pipe()?;
        let (output, mut frames) = io::pipe()?;
        let input = Answers {
            log: self.log.clone(),
            pipe,
        };
        let playing = Playing {
            log: self.log,
            writes: thread::spawn(move || {
                let _ = frames.write_all(&self.written);
                (self.behind == Behind::OutputHeld).then_some(frames)
            }),
            answers: (self.behind != Behind::BothClosed).then_some(answers),
        };
        Ok((input, output, playing))
    }

    fn end(playing: Playing) -> io::Result<bool> {
        if let Some(mut answers) = playing.answers {
            io::copy(&mut answers, &mut io::sink())?;
        }
        let written = playing.writes.join();
        drop(written.expect("the link's writes return"));
        playing.log.push(Entry::Ended);
        Ok(true)
    }
}

fn played(replies: &[RunReply], frames: &[Vec<u8>], behind: Behind) -> (Ended, Vec<Entry>) {
    let log = Log::default();
    let link = ScriptedLink {
        log: log.clone(),
        written: frames.concat(),
        behind,
    };
    looped(&log, faulty(&log, None, replies), link)
}

fn events() -> Vec<EventId> {
    let at = Timestamp::from_millis(5);
    let event = |draw| EventId::mint(at, draw).expect("a time inside the id range");
    vec![event(1), event(2)]
}

fn context() -> RunReply {
    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let row = Task::new(task(), Serves::Goal, scope, CompartmentId::of(scope), at);
    RunReply::WakeContext(WakeContext::new(row, vec![], vec![], vec![], events()))
}

fn refused(refusal: RunRefusal) -> RunReply {
    RunReply::Refused(refusal)
}

fn unfinished(cause: Cause) -> Ended {
    Ended::NoResult(task(), cause)
}

fn model(answer: &[u8]) -> RunReply {
    RunReply::Model(answer.to_vec())
}

fn call(body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    write_call(&mut frame, body).expect("a call frame");
    frame
}

fn end(end: TurnEnd) -> Vec<u8> {
    end_with(end, QUIET)
}

fn end_with(end: TurnEnd, document: &str) -> Vec<u8> {
    let mut frame = Vec::new();
    write_end(&mut frame, end, document.as_bytes()).expect("an end frame");
    frame
}

fn asked(body: &[u8]) -> Entry {
    Entry::Sent(RunRequest::ProviderCall(body.to_vec()))
}

fn answered(answer: &[u8]) -> Entry {
    let mut frame = Vec::new();
    write_answer(&mut frame, answer).expect("an answer frame");
    Entry::Wrote(frame)
}

fn stepped() -> Entry {
    let step = Step::new(events(), vec![], vec![], StepEnd::Finish);
    Entry::Sent(RunRequest::CommitStep(step))
}

fn hosted(rest: &[Entry]) -> Vec<Entry> {
    let opened = [
        Entry::Sent(RunRequest::WakeContext),
        Entry::Context,
        Entry::Started,
    ];
    [&opened[..], rest].concat()
}

#[test]
fn a_session_of_three_calls_ends_the_link_and_then_commits_one_finishing_step() {
    let replies = [
        context(),
        model(b"Answer 1"),
        model(b"answer 22"),
        model(b"answer 333"),
        RunReply::Stepped,
    ];
    let frames = [call(b"1"), call(b"22"), call(b"333"), end(TurnEnd::EndTurn)];
    let expected = hosted(&[
        asked(b"1"),
        answered(b"Answer 1"),
        asked(b"22"),
        answered(b"answer 22"),
        asked(b"333"),
        answered(b"answer 333"),
        Entry::Ended,
        stepped(),
    ]);
    let found = played(&replies, &frames, Behind::OutputClosed);
    assert_eq!(found, (Ended::Stepped, expected));
}

#[test]
fn a_busy_call_is_asked_once_more_and_every_other_refusal_ends_the_session() {
    let (first, next) = (b"the first body", b"the next body");
    let waiting = [call(first), call(next)];
    let finished = [call(first), end(TurnEnd::EndTurn)];
    let busy = refused(RunRefusal::Busy);
    let repeated = [
        asked(first),
        asked(first),
        answered(b"answer"),
        asked(next),
        Entry::Ended,
    ];
    let each = [
        asked(first),
        asked(first),
        answered(b"answer"),
        asked(next),
        asked(next),
        answered(b"next"),
        Entry::Ended,
    ];
    let recover = |recovery| refused(RunRefusal::Recover(recovery));
    let once = [asked(first), Entry::Ended];
    for (replies, frames, expected) in [
        (
            vec![busy.clone(), model(b"answer")],
            &waiting,
            &repeated[..],
        ),
        (
            vec![busy.clone(), model(b"answer"), busy.clone(), model(b"next")],
            &waiting,
            &each,
        ),
        (
            vec![busy.clone(), busy],
            &waiting,
            &[asked(first), asked(first), Entry::Ended],
        ),
        (vec![recover(ModelRecovery::Compact)], &waiting, &once),
        (vec![recover(ModelRecovery::BackOff)], &waiting, &once),
        (vec![recover(ModelRecovery::Retry)], &waiting, &once),
        (vec![recover(ModelRecovery::Stop)], &waiting, &once),
        (vec![refused(RunRefusal::WrongTask)], &waiting, &once),
        (vec![refused(RunRefusal::Quiet)], &waiting, &once),
        (vec![refused(RunRefusal::TooLarge)], &waiting, &once),
        (vec![refused(RunRefusal::Denied)], &finished, &once),
        (vec![refused(RunRefusal::Invalid)], &waiting, &once),
        (vec![refused(RunRefusal::OutcomeUnknown)], &waiting, &once),
        (vec![], &waiting, &once),
    ] {
        let given = [&[context()][..], &replies].concat();
        let found = played(&given, frames, Behind::OutputClosed);
        let cause = match replies[..] {
            [] | [_, RunReply::Model(_)] => Cause::Host,
            [.., RunReply::Refused(refusal)] => Cause::Call(refusal),
            _ => Cause::Link,
        };
        let expected = (unfinished(cause), hosted(expected));
        assert_eq!(found, expected, "{replies:?}");
    }
}

#[test]
fn a_failed_turn_and_an_output_that_ends_with_no_end_frame_commit_no_step() {
    let failed = played(&[context()], &[end(TurnEnd::Failed)], Behind::OutputClosed);
    let end = unfinished(Cause::Turn(TurnEnd::Failed));
    assert_eq!(failed, (end, hosted(&[Entry::Ended])));
    let gone = played(
        &[context(), model(b"1")],
        &[call(b"one")],
        Behind::OutputClosed,
    );
    let expected = hosted(&[asked(b"one"), answered(b"1"), Entry::Ended]);
    assert_eq!(gone, (unfinished(Cause::Link), expected));
}

#[test]
fn a_turn_or_a_document_that_the_check_refuses_commits_no_step() {
    for (turn, document) in [
        (TurnEnd::EndTurn, ""),
        (TurnEnd::EndTurn, r#"{"act":"quiet","v":1}"#),
        (TurnEnd::EndTurn, r#"{"act":"unknown"}"#),
        (TurnEnd::MaxTokens, QUIET),
        (TurnEnd::MaxTurnRequests, QUIET),
        (TurnEnd::Refusal, QUIET),
        (TurnEnd::Cancelled, QUIET),
        (TurnEnd::Failed, QUIET),
    ] {
        let replies = [context(), RunReply::Stepped];
        let frames = [end_with(turn, document)];
        let found = played(&replies, &frames, Behind::OutputClosed);
        let expected = (unfinished(Cause::Turn(turn)), hosted(&[Entry::Ended]));
        assert_eq!(found, expected, "{turn:?} {document:?}");
    }
}

#[test]
fn a_refused_context_starts_no_link_and_a_busy_step_is_asked_once_more() {
    let frames = [end(TurnEnd::EndTurn)];
    let too_large = [refused(RunRefusal::TooLarge)];
    let unstarted = played(&too_large, &frames, Behind::OutputClosed);
    let context_alone = vec![Entry::Sent(RunRequest::WakeContext)];
    assert_eq!(unstarted, (Ended::NoStep, context_alone));
    let busy = [context(), refused(RunRefusal::Busy), RunReply::Stepped];
    let repeated = hosted(&[Entry::Ended, stepped(), stepped()]);
    let found = played(&busy, &frames, Behind::OutputClosed);
    assert_eq!(found, (Ended::Stepped, repeated));
}

#[test]
fn every_refusal_but_busy_ends_the_peer_at_its_context_and_at_its_step() {
    let recover = [
        ModelRecovery::BackOff,
        ModelRecovery::Compact,
        ModelRecovery::Retry,
        ModelRecovery::Stop,
    ];
    let others = [
        RunRefusal::Denied,
        RunRefusal::WrongTask,
        RunRefusal::OutcomeUnknown,
        RunRefusal::Quiet,
        RunRefusal::TooLarge,
        RunRefusal::Invalid,
    ];
    let frames = [end(TurnEnd::EndTurn)];
    let shut = vec![Entry::Sent(RunRequest::WakeContext)];
    let one = hosted(&[Entry::Ended, stepped()]);
    for refusal in others.into_iter().chain(recover.map(RunRefusal::Recover)) {
        let name = format!("{refusal:?}");
        let refusal = refused(refusal);
        let at_context = [refusal.clone(), context(), RunReply::Stepped];
        let found = played(&at_context, &frames, Behind::OutputClosed);
        assert_eq!(found, (Ended::NoStep, shut.clone()), "context: {name}");
        let at_step = [context(), refusal, RunReply::Stepped];
        let found = played(&at_step, &frames, Behind::OutputClosed);
        let end = unfinished(Cause::Host);
        assert_eq!(found, (end, one.clone()), "step: {name}");
    }
}

#[test]
fn a_peer_with_no_hosting_reads_the_contexts_reply_ahead_of_its_refusal() {
    let sent = Entry::Sent(RunRequest::WakeContext);
    for (reply, ended, expected) in [
        (
            context(),
            Ended::OutsideTest,
            vec![sent.clone(), Entry::Context],
        ),
        (
            refused(RunRefusal::TooLarge),
            Ended::NoStep,
            vec![sent.clone()],
        ),
    ] {
        let log = Log::default();
        let host = faulty(&log, None, &[reply]);
        let found = guarded("the peer's loop", move || run(host, None::<ScriptedLink>));
        assert_eq!(found, ended);
        let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(*log, expected, "{ended:?}");
    }
}

#[test]
fn the_links_wait_collects_it_and_says_whether_it_ended_with_success() {
    for script in ["exit 0", "exit 1", "kill -9 $$"] {
        let link = Command::new("/bin/sh").args(["-c", script]).spawn();
        let link = link.expect("a shell starts");
        let identity = Identity::of(link.id());
        let waited = guarded("the wait for the link", move || LinkProcess::end(link));
        assert!(identity.gone(), "{script}: the link is collected");
        assert_eq!(waited.ok(), Some(script == "exit 0"), "{script}");
    }
}

#[test]
fn a_frame_out_of_its_bound_and_bytes_behind_the_end_frame_end_the_session() {
    let over = u32::try_from(BODY_MAX + 1).expect("a length of 32 bits");
    let header = [&call(b"x")[..1], &over.to_le_bytes()].concat();
    let full = call(&vec![b'g'; BODY_MAX]);
    for (name, frames) in [
        ("a length over the bound", [header.clone(), call(b"good")]),
        ("the same and a full pipe", [header, full]),
        ("one byte", [end(TurnEnd::EndTurn), vec![0]]),
        ("a full pipe", [end(TurnEnd::EndTurn), vec![0; BODY_MAX]]),
    ] {
        let found = played(&[context()], &frames, Behind::OutputHeld);
        let expected = (unfinished(Cause::Frame), hosted(&[Entry::Ended]));
        assert_eq!(found, expected, "{name}");
    }
}

#[test]
fn an_answer_to_a_link_that_left_changes_nothing_and_its_end_frame_decides() {
    let replies = [context(), model(&[b'a'; 70_000]), RunReply::Stepped];
    let frames = [call(&[b'b'; 10]), end(TurnEnd::EndTurn)];
    let expected = hosted(&[asked(&[b'b'; 10]), Entry::Ended, stepped()]);
    let found = played(&replies, &frames, Behind::BothClosed);
    assert_eq!(found, (Ended::Stepped, expected));
}

#[test]
fn a_body_and_an_answer_at_the_links_bound_cross_the_runners_wire_and_one_byte_more_does_not() {
    let bound = vec![b'x'; BODY_MAX];
    let request = RunRequest::ProviderCall(bound.clone());
    let frame = wire::request_frame(&request).expect("a call at the bound");
    assert!(wire::read_request(&mut &frame[..]) == Ok(Some(request)));
    let frame = wire::reply_frame(&model(&bound)).expect("an answer at the bound");
    assert!(wire::read_reply(&mut &frame[..]) == Ok(Some(model(&bound))));
    let over = [&bound[..], b"x"].concat();
    let request = wire::request_frame(&RunRequest::ProviderCall(over.clone()));
    assert_eq!(request, Err(wire::Fault::Encode));
    let reply = wire::reply_frame(&model(&over));
    assert_eq!(reply, Err(wire::Fault::Encode));
}

#[test]
fn the_built_peer_hosts_nothing_where_the_test_variable_does_not_hold_1() {
    for value in [None, Some(""), Some("01"), Some("10"), Some("true")] {
        guarded("the built peer", move || {
            let acts = [Act::Result(QUIET.into()), Act::End("end_turn".into())];
            let sessions = Sessions::new("peer-refused", &acts);
            let mut child = Command::new(env!("CARGO_BIN_EXE_tod"))
                .args(sessions.words(task()))
                .env_clear()
                .envs(value.map(|value| (VARIABLE, value)))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the built peer starts");
            let mut input = child.stdin.take().expect("a piped input");
            let mut output = child.stdout.take().expect("a piped output");
            let first = wire::read_request(&mut output);
            assert_eq!(first, Ok(Some(RunRequest::WakeContext)), "{value:?}");
            let reply = wire::reply_frame(&context()).expect("the context encodes");
            input.write_all(&reply).expect("the peer reads its reply");
            assert_eq!(wire::read_request(&mut output), Ok(None), "{value:?}");
            let ran = child.wait_with_output().expect("the peer's exit");
            let line = String::from_utf8(ran.stderr).expect("a text");
            assert_eq!(line, "tod peer: no session runs outside a test\n");
            assert_eq!(ran.status.code(), Some(1), "{value:?}");
            sessions.finish();
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Send(usize),
    Reply(usize),
}

struct FaultyHost {
    host: ScriptedHost,
    fault: Option<Fault>,
    sends: usize,
    replies: usize,
}

impl HostSide for FaultyHost {
    fn send(&mut self, request: &RunRequest) -> io::Result<()> {
        self.sends += 1;
        self.host.send(request)?;
        match self.fault {
            Some(Fault::Send(at)) if at == self.sends => Err(io::ErrorKind::BrokenPipe.into()),
            _ => Ok(()),
        }
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        self.replies += 1;
        match self.fault {
            Some(Fault::Reply(at)) if at == self.replies => Err(io::ErrorKind::InvalidData.into()),
            _ => self.host.reply(),
        }
    }
}

fn faulty(log: &Log, fault: Option<Fault>, replies: &[RunReply]) -> FaultyHost {
    let host = ScriptedHost {
        log: log.clone(),
        replies: replies.iter().cloned().collect(),
    };
    FaultyHost {
        host,
        fault,
        sends: 0,
        replies: 0,
    }
}

fn looped<H>(log: &Log, host: FaultyHost, hosting: H) -> (Ended, Vec<Entry>)
where
    H: Hosting + Send + 'static,
{
    let ended = guarded("the peer's loop", move || run(host, Some(hosting)));
    let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
    (ended, log.clone())
}

#[test]
fn an_input_that_ends_in_place_of_the_steps_reply_ends_the_peer_with_one_step_sent() {
    let frames = [end(TurnEnd::EndTurn)];
    let found = played(&[context()], &frames, Behind::OutputClosed);
    let expected = (unfinished(Cause::Host), hosted(&[Entry::Ended, stepped()]));
    assert_eq!(found, expected);
}

fn closes(
    name: &str,
    fault: Option<Fault>,
    replies: &[RunReply],
    frames: &[Vec<u8>],
    expected: &[Entry],
) {
    let log = Log::default();
    let link = ScriptedLink {
        log: log.clone(),
        written: frames.concat(),
        behind: Behind::OutputClosed,
    };
    let found = looped(&log, faulty(&log, fault, replies), link);
    let end = unfinished(Cause::Host);
    let read = expected.contains(&Entry::Context);
    let ended = if read { end } else { Ended::NoStep };
    assert_eq!(found, (ended, expected.to_vec()), "{name}");
}

#[test]
fn every_other_reply_and_every_fault_of_the_wire_ends_the_peer_with_no_repeat() {
    let (busy, stepped_reply) = (refused(RunRefusal::Busy), RunReply::Stepped);
    let (send, reply) = (|at| Some(Fault::Send(at)), |at| Some(Fault::Reply(at)));
    let ends = [end(TurnEnd::EndTurn)];
    let calls = [call(b"x"), end(TurnEnd::EndTurn)];
    let shut = [Entry::Sent(RunRequest::WakeContext)];
    let cut = hosted(&[asked(b"x"), Entry::Ended]);
    let one = hosted(&[Entry::Ended, stepped()]);
    let two = hosted(&[Entry::Ended, stepped(), stepped()]);
    let late = [busy.clone(), context()];
    let open = [context()];
    let fine = [context(), model(b"a")];
    let done = [context(), stepped_reply.clone()];
    let both = [context(), busy.clone(), busy, stepped_reply.clone()];
    let lost = refused(RunRefusal::OutcomeUnknown);
    let lost = [context(), lost, stepped_reply.clone()];
    let early = [model(b"a"), context()];
    let odd = [context(), stepped_reply.clone(), model(b"a")];
    let mixed = [context(), model(b"a"), stepped_reply];
    closes("context: Busy", None, &late, &ends, &shut);
    closes("context: a fault", reply(1), &open, &ends, &shut);
    closes("context: a failed send", send(1), &open, &ends, &shut);
    closes("context: the input's end", None, &[], &ends, &shut);
    closes("context: another reply", None, &early, &ends, &shut);
    closes("call: a failed send", send(2), &fine, &calls, &cut);
    closes("call: a fault", reply(2), &fine, &calls, &cut);
    closes("call: another reply", None, &odd, &calls, &cut);
    closes("step: a second Busy", None, &both, &ends, &two);
    closes("step: OutcomeUnknown", None, &lost, &ends, &one);
    closes("step: a fault", reply(2), &done, &ends, &one);
    closes("step: a failed send", send(2), &done, &ends, &one);
    closes("step: another reply", None, &mixed, &ends, &one);
}

struct BrokenLink {
    log: Log,
    starts: bool,
}

impl Hosting for BrokenLink {
    type Input = io::Sink;
    type Output = io::Cursor<Vec<u8>>;
    type Child = Log;

    fn start(self) -> io::Result<(io::Sink, io::Cursor<Vec<u8>>, Log)> {
        self.log.push(Entry::Started);
        if !self.starts {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok((io::sink(), io::Cursor::new(end(TurnEnd::EndTurn)), self.log))
    }

    fn end(log: Log) -> io::Result<bool> {
        log.push(Entry::Ended);
        Err(io::ErrorKind::Other.into())
    }
}

#[test]
fn a_link_that_does_not_start_and_a_wait_that_fails_send_no_step() {
    for (starts, expected) in [(false, vec![]), (true, vec![Entry::Ended])] {
        let log = Log::default();
        let host = faulty(&log, None, &[context(), RunReply::Stepped]);
        let link = BrokenLink {
            log: log.clone(),
            starts,
        };
        let found = looped(&log, host, link);
        let cause = if starts { Cause::Link } else { Cause::Unit };
        assert_eq!(found, (unfinished(cause), hosted(&expected)), "{starts}");
    }
}

struct TurnLink {
    log: Log,
    bodies: Vec<Vec<u8>>,
}

impl Hosting for TurnLink {
    type Input = Answers;
    type Output = PipeReader;
    type Child = Playing;

    fn start(self) -> io::Result<(Answers, PipeReader, Playing)> {
        self.log.push(Entry::Started);
        let (mut answers, pipe) = io::pipe()?;
        let (output, mut frames) = io::pipe()?;
        let input = Answers {
            log: self.log.clone(),
            pipe,
        };
        let bodies = self.bodies;
        let writes = thread::spawn(move || {
            for body in bodies {
                let written = frames.write_all(&call(&body));
                written.expect("the peer reads a call frame");
                tod::link::read_answer(&mut answers).expect("the call's answer");
            }
            let written = frames.write_all(&end(TurnEnd::EndTurn));
            written.expect("the peer reads the end frame");
            let _ = io::copy(&mut answers, &mut io::sink());
            None
        });
        let playing = Playing {
            log: self.log,
            writes,
            answers: None,
        };
        Ok((input, output, playing))
    }

    fn end(playing: Playing) -> io::Result<bool> {
        ScriptedLink::end(playing)
    }
}

#[test]
fn a_link_that_waits_for_each_answer_is_served_in_turn_and_every_byte_crosses_as_written() {
    let every: Vec<u8> = (0..=u8::MAX).collect();
    let bodies = [&b" \xff\x00 a body \n"[..], b"{}", &every];
    let answers = [&b"\n\xfe an answer \x00"[..], &every, b" "];
    let log = Log::default();
    let replies = answers.iter().map(|answer| model(answer));
    let replies: Vec<RunReply> = [context()]
        .into_iter()
        .chain(replies)
        .chain([RunReply::Stepped])
        .collect();
    let link = TurnLink {
        log: log.clone(),
        bodies: bodies.iter().map(|body| body.to_vec()).collect(),
    };
    let turns = bodies.iter().zip(answers);
    let mut expected: Vec<Entry> = turns
        .flat_map(|(body, answer)| [asked(body), answered(answer)])
        .collect();
    expected.extend([Entry::Ended, stepped()]);
    let found = looped(&log, faulty(&log, None, &replies), link);
    assert_eq!(found, (Ended::Stepped, hosted(&expected)));
}

type Seen = Arc<Mutex<Vec<(Vec<u8>, std::path::PathBuf)>>>;

struct Watching {
    context: Option<RunReply>,
    place: std::path::PathBuf,
    seen: Seen,
}

impl HostSide for Watching {
    fn send(&mut self, _: &RunRequest) -> io::Result<()> {
        Ok(())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        if let Some(context) = self.context.take() {
            return Ok(Some(context));
        }
        let (link, _) = agent::read_report(&self.place).parent;
        let environment = fs::read(format!("/proc/{link}/environ"))?;
        let errors = fs::read_link(format!("/proc/{link}/fd/2"))?;
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push((environment, errors));
        Ok(None)
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_link_of_a_session_holds_the_test_variable_alone_and_the_null_device_as_its_error_stream() {
    let post = Act::Post {
        body: "one".into(),
        answer: String::new(),
    };
    let sessions = Sessions::new("peer-link", &[post]);
    let mut words = sessions.words(task());
    let place = std::path::PathBuf::from(&words[2]);
    let link = tod::peer::LinkProcess {
        image: env!("CARGO_BIN_EXE_tod").into(),
        words: words.split_off(1),
    };
    let seen = Seen::default();
    let host = Watching {
        context: Some(context()),
        place,
        seen: Arc::clone(&seen),
    };
    let ended = guarded("the peer's loop", move || run(host, Some(link)));
    assert_eq!(ended, unfinished(Cause::Host));
    let found = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let variable = format!("{VARIABLE}=1\0").into_bytes();
    assert_eq!(found, [(variable, std::path::PathBuf::from("/dev/null"))]);
    sessions.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_built_peer_exits_0_behind_stepped_and_failed_where_its_input_ends_in_place_of_that_reply() {
    for (reply, status) in [(None, 1), (Some(RunReply::Stepped), 0)] {
        guarded("the built peer", move || {
            let text = "first line\nsecond line: \\é";
            let acts = [
                Act::Post {
                    body: "body".into(),
                    answer: text.into(),
                },
                Act::Result(QUIET.into()),
                Act::End("end_turn".into()),
            ];
            let sessions = Sessions::new("peer-step", &acts);
            let mut child = Command::new(env!("CARGO_BIN_EXE_tod"))
                .args(sessions.words(task()))
                .env_clear()
                .env(VARIABLE, "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the built peer starts");
            let mut input = child.stdin.take().expect("a piped input");
            let mut output = child.stdout.take().expect("a piped output");
            let first = wire::read_request(&mut output);
            assert_eq!(first, Ok(Some(RunRequest::WakeContext)), "{status}");
            let context = wire::reply_frame(&context()).expect("the context encodes");
            input
                .write_all(&context)
                .expect("the peer reads its context");
            let call = Ok(Some(RunRequest::ProviderCall(b"body".to_vec())));
            assert_eq!(wire::read_request(&mut output), call);
            let answer = wire::reply_frame(&model(text.as_bytes())).expect("the text encodes");
            input.write_all(&answer).expect("the peer reads the answer");
            let step = Step::new(events(), vec![], vec![], StepEnd::Finish);
            let step = Ok(Some(RunRequest::CommitStep(step)));
            assert_eq!(wire::read_request(&mut output), step, "{status}");
            if let Some(reply) = &reply {
                let reply = wire::reply_frame(reply).expect("the reply encodes");
                input.write_all(&reply).expect("the peer reads its reply");
            }
            drop(input);
            assert_eq!(wire::read_request(&mut output), Ok(None), "{status}");
            let ran = child.wait_with_output().expect("the peer's exit");
            let line = format!("tod peer: task {} ended with no result: host\n", task());
            let line = if reply.is_none() { &line } else { "" };
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line, "{status}");
            assert_eq!(ran.status.code(), Some(status));
            sessions.finish();
        });
    }
}

#[test]
fn a_triage_course_reads_the_report_ahead_of_its_session_and_judges_behind_the_sessions_end() {
    use tod::triage::course::Triage;
    use tod::triage::inputs::{Bundle, Delivered};
    use tod::triage::judgment::{Delivery, Observed};
    use tod_core::ports::failure_bundles::finding;
    use tod_core::records::{
        ContentHash, DeliveryKey, DestinationId, EffectKind, Key, OperationId, OperationState,
        SubjectId,
    };
    use tod_core::verbs::EffectRequest;

    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let finding: SubjectId = finding("b", 7, "i").expect("a bundle inside its bounds");
    let (home, serves) = (CompartmentId::of(scope), Serves::Finding(finding));
    let pending = vec![events()[0]];
    let row = Task::new(task(), serves, scope, home, at);
    let context = WakeContext::new(row, vec![], vec![], vec![], pending.clone());
    let to = DestinationId::new("reports").expect("a text");
    let kind = |kind: &str| EffectKind::new(kind).expect("a label");
    let derived = |kind| OperationId::derive(home, task(), serves, &kind, &to);
    let verdict = format!("verdict.{}", task());
    let payload = format!(
        r#"{{"verdict":"quiet","v":1,"delivery":{{"key":"k","event":"{}","payload":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"}},"ground":"judged"}}"#,
        pending[0]
    );
    let effect = EffectRequest::new(kind(&verdict), to.clone(), payload.into_bytes());
    let step = Step::new(pending.clone(), vec![], vec![], StepEnd::Finish);
    let expected = vec![
        Entry::Sent(RunRequest::WakeContext),
        Entry::Context,
        Entry::Sent(RunRequest::Read(Key::Operation(derived(kind("report"))))),
        Entry::Started,
        asked(b"one"),
        answered(b"1"),
        Entry::Ended,
        Entry::Sent(RunRequest::RequestEffect(effect)),
        Entry::Sent(RunRequest::CommitStep(step)),
    ];
    let inputs = Delivered {
        delivery: Delivery {
            key: DeliveryKey::new("k").expect("a text"),
            event: pending[0],
            payload: ContentHash::of(b""),
        },
        bundle: Some(Bundle {
            finding,
            observed: Observed {
                build: "b".into(),
                seed: 7,
                invariant: "i".into(),
            },
        }),
    };
    let replies = [
        RunReply::WakeContext(context),
        refused(RunRefusal::Denied),
        model(b"1"),
        RunReply::Effect(derived(kind(&verdict)), OperationState::Confirmed),
        RunReply::Stepped,
    ];
    let log = Log::default();
    let host = faulty(&log, None, &replies);
    let link = ScriptedLink {
        log: log.clone(),
        written: [call(b"one"), end(TurnEnd::EndTurn)].concat(),
        behind: Behind::OutputClosed,
    };
    let mut course = Triage::new(to.clone(), Some(inputs));
    let ended = guarded("the peer's loop", move || {
        tod::peer::run_course(host, Some(link), &mut course).0
    });
    let found = log.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!((ended, found), (Ended::Stepped, expected));
}

#[test]
fn a_session_of_33_calls_is_cut_behind_answer_32_and_plain_relays_every_call() {
    use tod::peer::{Course, Event, Move, Plain, run_course};
    use tod::triage::course::Triage;
    use tod_core::records::DestinationId;

    struct Hosted<C> {
        course: C,
        hosting: bool,
        behind: Vec<Event>,
        log: Log,
    }

    impl<C: Course> Course for Hosted<C> {
        fn next(&mut self, event: Event) -> Move {
            if !std::mem::replace(&mut self.hosting, true) {
                return Move::Session;
            }
            let log = self.log.0.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(log.last(), Some(&Entry::Ended), "ahead of {event:?}");
            drop(log);
            self.behind.push(event.clone());
            self.course.next(event)
        }

        fn call_cap(&self) -> Option<u32> {
            self.course.call_cap()
        }
    }

    #[track_caller]
    fn hosts(
        course: impl Course + Send + 'static,
        frames: Vec<u8>,
        answers: &[RunReply],
        expected: Ended,
    ) -> (Vec<Event>, Vec<Entry>) {
        let log = Log::default();
        let replies = [&[context()], answers].concat();
        let host = faulty(&log, None, &replies);
        let link = ScriptedLink {
            log: log.clone(),
            written: frames,
            behind: Behind::OutputClosed,
        };
        let mut course = Hosted {
            course,
            hosting: false,
            behind: vec![],
            log: log.clone(),
        };
        let (ended, behind) = guarded("the peer's loop", move || {
            (run_course(host, Some(link), &mut course).0, course.behind)
        });
        assert_eq!(ended, expected, "{} answers", answers.len());
        let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
        (behind, log.clone())
    }

    let triage = || Triage::new(DestinationId::new("reports").expect("a text"), None);
    let calls = |count| call(b"x").repeat(count);
    let turns = |count| {
        let turns = (0..count).flat_map(|_| [asked(b"x"), answered(b"a")]);
        hosted(&turns.chain([Entry::Ended]).collect::<Vec<_>>())
    };
    let failed = [calls(32), end(TurnEnd::Failed)].concat();
    let ended = Event::Ended(TurnEnd::Failed, QUIET.into());
    let answers = vec![model(b"a"); 33];
    let over = unfinished(Cause::Cut);
    let cut = hosts(triage(), calls(33), &answers, over);
    assert_eq!(cut, (vec![Event::Cut], turns(32)));
    let end = unfinished(Cause::Turn(TurnEnd::Failed));
    let judged = hosts(triage(), failed, &answers, end);
    assert_eq!(judged, (vec![ended], turns(32)));
    for ahead in [0, 31] {
        let busy = [&answers[..ahead], &[refused(RunRefusal::Busy)], &answers].concat();
        let (behind, log) = hosts(triage(), calls(32), &busy, over);
        assert_eq!(behind, [Event::Cut], "Busy behind {ahead} answers");
        let sends = log.iter().filter(|entry| **entry == asked(b"x"));
        assert_eq!(sends.count(), 32, "Busy behind {ahead} answers");
        let last = log.last();
        assert_eq!(last, Some(&Entry::Ended), "Busy behind {ahead} answers");
    }
    let broken = Event::Ended(TurnEnd::Failed, vec![]);
    let end = unfinished(Cause::Link);
    let relayed = hosts(Plain::default(), calls(33), &answers, end);
    assert_eq!(relayed, (vec![broken], turns(33)));
}

#[test]
fn the_triage_launch_reads_each_blob_ahead_of_the_session_directory() {
    use std::path::PathBuf;

    use tod::triage::inputs::Outcome;
    use tod::triage::judgment::Replay;
    use tod::triage::session::launch;
    use tod_core::port_error::PortError;
    use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
    use tod_core::ports::record_store::{
        Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
    };
    use tod_core::records::{
        CancelRule, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId, EffectKind,
        Event, EventKind, EventStatus, Operation, OperationId, SourceId, Trigger, Wait, WaitState,
    };

    struct Noted {
        blobs: InMemoryBlobStore,
        session: PathBuf,
        behind: Mutex<Vec<bool>>,
    }

    impl BlobStore for Noted {
        fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.blobs.put(home, bytes)
        }

        fn get(
            &self,
            home: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            let mut behind = self.behind.lock().unwrap_or_else(PoisonError::into_inner);
            behind.push(self.session.exists());
            self.blobs.get(home, hash)
        }
    }

    let sessions = Sessions::new("triage-launch-reads", &[]);
    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let blobs = Noted {
        blobs: InMemoryBlobStore::new(),
        session: sessions.settings.sessions.join(task().to_string()),
        behind: Mutex::default(),
    };
    let stored = |bytes: &[u8]| blobs.put(home, bytes).expect("a stored blob");
    let event = |draw: usize, key: &str, payload: &[u8]| {
        let source = SourceId::new("triage").expect("a text");
        let id = DeliveryId::new(source, DeliveryKey::new(key).expect("a text"));
        let kind = EventKind::new("feed.dst").expect("a label");
        let mut event = Event::new(events()[draw], id, kind, stored(payload), scope, home, at);
        event.task = Some(task());
        event
    };
    let job = CorrelationId::mint(at, 1).expect("a time inside the id range");
    let mut completion = event(1, "job", b"exited 1");
    (completion.correlation_id, completion.status) = (Some(job), EventStatus::Handled);
    let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut wait = Wait::new(job, task(), on, at, rule, scope, home, at);
    wait.state = WaitState::Completed;
    let to = DestinationId::new("reports").expect("a text");
    let report = EffectKind::new("report").expect("a label");
    let id = OperationId::derive(home, task(), Serves::Goal, &report, &to);
    let intent = Operation::new(id, task(), stored(b"stored"), to, scope, home, at);
    let row = Task::new(task(), Serves::Goal, scope, home, at);
    let rows = Transaction::new()
        .put(Record::Task(row), Expect::Absent)
        .put(Record::Event(event(0, "bundle", b"{}")), Expect::Absent)
        .put(Record::Event(completion.clone()), Expect::Absent)
        .put(Record::Wait(wait), Expect::Absent)
        .put(Record::Operation(intent), Expect::Absent);
    let records = InMemoryRecordStore::new();
    records.commit(rows).expect("the rows");

    let (_, read) = launch(&sessions.settings, &records, &blobs, task()).expect("a launch");
    assert!(
        blobs.session.exists(),
        "the launch made no session directory"
    );
    assert_eq!(read.intended(), Some(&(id, b"stored".to_vec())));
    let (event, exit) = (completion.id, 1);
    let exited = Outcome::Exited(Replay { job, event, exit });
    assert_eq!(read.replay(), Some(&exited));
    let behind = blobs.behind.into_inner();
    let behind = behind.unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        behind, [false; 3],
        "a blob read behind the session directory"
    );
    sessions.finish();
}
