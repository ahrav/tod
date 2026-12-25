use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use tod::link::{BODY_MAX, TurnEnd, write_answer, write_call, write_end};
use tod::peer::{Ended, HostSide, Hosting, run};
use tod::session::{self, Settings};
use tod::stores::Scratch;
use tod_core::ports::model_access::ModelRecovery;
use tod_core::records::{CompartmentId, EventId, ScopeId, Serves, Task, TaskId, Timestamp};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};
use tod_runner_child::wire;

use crate::PART;
use crate::agent::{self, Act};
use crate::peer::{guarded, task};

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

    fn end(playing: Playing) -> io::Result<()> {
        if let Some(mut answers) = playing.answers {
            io::copy(&mut answers, &mut io::sink())?;
        }
        let written = playing.writes.join();
        drop(written.expect("the link's writes return"));
        playing.log.push(Entry::Ended);
        Ok(())
    }
}

fn played(replies: &[RunReply], frames: &[Vec<u8>], behind: Behind) -> (Ended, Vec<Entry>) {
    let log = Log::default();
    let host = ScriptedHost {
        log: log.clone(),
        replies: replies.iter().cloned().collect(),
    };
    let link = ScriptedLink {
        log: log.clone(),
        written: frames.concat(),
        behind,
    };
    let ended = guarded("the peer's loop", move || run(host, Some(link)));
    let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
    (ended, log.clone())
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

fn model(answer: &[u8]) -> RunReply {
    RunReply::Model(answer.to_vec())
}

fn call(body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    write_call(&mut frame, body).expect("a call frame");
    frame
}

fn end(end: TurnEnd) -> Vec<u8> {
    let mut frame = Vec::new();
    write_end(&mut frame, end, QUIET.as_bytes()).expect("an end frame");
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
        model(b"answer 1"),
        model(b"answer 22"),
        model(b"answer 333"),
        RunReply::Stepped,
    ];
    let frames = [call(b"1"), call(b"22"), call(b"333"), end(TurnEnd::EndTurn)];
    let expected = hosted(&[
        asked(b"1"),
        answered(b"answer 1"),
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
        (vec![refused(RunRefusal::Denied)], &finished, &once),
        (vec![refused(RunRefusal::Invalid)], &waiting, &once),
        (vec![refused(RunRefusal::OutcomeUnknown)], &waiting, &once),
        (vec![], &waiting, &once),
    ] {
        let given = [&[context()][..], &replies].concat();
        let found = played(&given, frames, Behind::OutputClosed);
        assert_eq!(found, (Ended::NoStep, hosted(expected)), "{replies:?}");
    }
}

#[test]
fn a_failed_turn_and_an_output_that_ends_with_no_end_frame_commit_no_step() {
    let failed = played(&[context()], &[end(TurnEnd::Failed)], Behind::OutputClosed);
    assert_eq!(failed, (Ended::NoStep, hosted(&[Entry::Ended])));
    let gone = played(
        &[context(), model(b"1")],
        &[call(b"one")],
        Behind::OutputClosed,
    );
    let expected = hosted(&[asked(b"one"), answered(b"1"), Entry::Ended]);
    assert_eq!(gone, (Ended::NoStep, expected));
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
        assert_eq!(found, (Ended::NoStep, hosted(&[Entry::Ended])), "{name}");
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
