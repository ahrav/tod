use std::io::{self, Chain, Cursor, Read, Sink, Write};
use std::process::{Command, Stdio};

use tod::link::TurnEnd;
use tod::peer::{Ended, Hosting};
use tod_core::ports::model_access::ModelRecovery;
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_runner_child::wire;

use super::{
    Behind, BrokenLink, Entry, Log, QUIET, Sessions, VARIABLE, call, context, end_with, faulty,
    looped, played, refused,
};
use crate::agent::Act;
use crate::peer::{guarded, task};

const CANARY: &str = "canary-7f3a";

struct Unwaited(Vec<u8>);

impl Hosting for Unwaited {
    type Input = Sink;
    type Output = Cursor<Vec<u8>>;
    type Child = ();

    fn start(self) -> io::Result<(Sink, Cursor<Vec<u8>>, ())> {
        Ok((io::sink(), Cursor::new(self.0), ()))
    }

    fn end((): ()) -> io::Result<bool> {
        Err(io::ErrorKind::Other.into())
    }
}

fn expected(word: &str) -> String {
    let id = u128::from_be_bytes(task().to_bytes());
    format!("tod peer: task {id:032x} ended with no result: {word}")
}

fn hosted<H: Hosting + Send + 'static>(hosting: impl FnOnce(&Log) -> H) -> Ended {
    let log = Log::default();
    looped(&log, faulty(&log, None, &[context()]), hosting(&log)).0
}

#[test]
fn each_ending_with_no_step_names_its_task_and_its_word() {
    use RunRefusal::{Busy, Denied, Invalid, OutcomeUnknown, Quiet, Recover, TooLarge, WrongTask};

    let turn = |end| (end_with(end, QUIET), vec![]);
    let refusal = |refusal| (call(b"body"), vec![refused(refusal)]);
    let behind = [end_with(TurnEnd::EndTurn, QUIET), vec![0]].concat();
    let of_kind_9 = [&[9][..], &call(b"body")[1..]].concat();
    let short = end_with(TurnEnd::Failed, "{}")[..7].to_vec();
    for ((frames, replies), word) in [
        (turn(TurnEnd::Failed), "failed"),
        (turn(TurnEnd::MaxTokens), "max_tokens"),
        (turn(TurnEnd::MaxTurnRequests), "max_turn_requests"),
        (turn(TurnEnd::Refusal), "refusal"),
        (turn(TurnEnd::Cancelled), "cancelled"),
        ((end_with(TurnEnd::EndTurn, "{}"), vec![]), "document"),
        (refusal(Invalid), "call-invalid"),
        (refusal(Denied), "call-denied"),
        (refusal(Quiet), "call-quiet"),
        (refusal(OutcomeUnknown), "call-unknown"),
        (refusal(WrongTask), "call-wrong-task"),
        (refusal(TooLarge), "call-too-large"),
        (refusal(Recover(ModelRecovery::Compact)), "call-recover"),
        ((call(b"body"), vec![refused(Busy); 2]), "call-busy"),
        ((call(b"body"), vec![]), "host"),
        ((of_kind_9, vec![]), "frame"),
        ((vec![2, 1, 0, 0, 0, 6], vec![]), "frame"),
        (
            (vec![5, 5, 0, 0, 0, 0, 3, 0, 0, 0], vec![]),
            "failed program=exit-3",
        ),
        (
            (vec![5, 5, 0, 0, 0, 1, 9, 0, 0, 0], vec![]),
            "failed program=signal-9",
        ),
        (
            (vec![5, 5, 0, 0, 0, 2, 0, 0, 0, 0], vec![]),
            "failed program=killed",
        ),
        ((vec![], vec![]), "link"),
        ((call(b"body")[..3].to_vec(), vec![]), "link"),
        ((call(b"body")[..7].to_vec(), vec![]), "link"),
        ((short, vec![]), "link"),
        ((vec![9], vec![]), "link"),
    ] {
        let replies = [vec![context()], replies].concat();
        let (ended, _) = played(
            &replies,
            std::slice::from_ref(&frames),
            Behind::OutputClosed,
        );
        let found = ended.line();
        assert_eq!(found, Some(expected(word)), "{frames:?} {replies:?}");
    }
    let unstarted = hosted(|log| BrokenLink {
        log: log.clone(),
        starts: false,
    });
    assert_eq!(unstarted.line(), Some(expected("unit")));
    let unwaited = hosted(|_| Unwaited(behind));
    assert_eq!(unwaited.line(), Some(expected("frame")), "both faults");
}

/// The peer uses nothing of a failed frame whose link the system refuses to wait for.
#[test]
fn a_failed_frame_ahead_of_a_refused_wait_reads_frame() {
    let ended = hosted(|_| Unwaited(vec![5, 5, 0, 0, 0, 0, 3, 0, 0, 0]));
    assert_eq!(ended.line(), Some(expected("frame")));
}

struct Unread;

impl Read for Unread {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::Other.into())
    }
}

struct UnreadBehindTheEnd(Log);

impl Hosting for UnreadBehindTheEnd {
    type Input = Sink;
    type Output = Chain<Cursor<Vec<u8>>, Unread>;
    type Child = Log;

    fn start(self) -> io::Result<(Sink, Self::Output, Log)> {
        self.0.push(Entry::Started);
        let frame = Cursor::new(end_with(TurnEnd::EndTurn, QUIET));
        Ok((io::sink(), frame.chain(Unread), self.0))
    }

    fn end(log: Log) -> io::Result<bool> {
        log.push(Entry::Ended);
        Ok(true)
    }
}

#[test]
fn a_read_that_fails_behind_the_end_frame_reads_link_and_commits_no_step() {
    let log = Log::default();
    let host = faulty(&log, None, &[context(), RunReply::Stepped]);
    let (ended, entries) = looped(&log, host, UnreadBehindTheEnd(log.clone()));
    assert_eq!(ended.line(), Some(expected("link")));
    assert_eq!(entries, super::hosted(&[Entry::Ended]));
}

#[test]
fn an_ending_ahead_of_the_context_has_no_line() {
    let (ended, _) = played(&[], &[], Behind::OutputClosed);
    assert_eq!((ended, ended.line()), (Ended::NoStep, None));
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_built_peer_hands_the_limit_on_and_writes_the_one_line_with_no_byte_of_its_program() {
    guarded("the built peer", || {
        let body = format!(r#"{{"model":"m","system":"{CANARY}"}}"#);
        let acts = [
            Act::Post {
                body,
                answer: CANARY.into(),
            },
            Act::Result(format!(r#"{{"act":"{CANARY}"}}"#)),
            Act::End("end_turn".into()),
        ];
        let mut sessions = Sessions::new("peer-line", &acts);
        let written = format!("echo {CANARY} >&2; echo {CANARY} >wrote; ");
        sessions.settings.program[2].insert_str(0, &written);
        let mut words = sessions.words(task());
        let place = std::path::PathBuf::from(&words[2]);
        words.splice(3..3, ["--output-limit", "2000"].map(Into::into));
        let mut child = Command::new(env!("CARGO_BIN_EXE_tod"))
            .args(words)
            .env_clear()
            .env(VARIABLE, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the built peer starts");
        let mut input = child.stdin.take().expect("a piped input");
        let mut output = child.stdout.take().expect("a piped output");
        let mut reply = |reply: &RunReply| {
            let frame = wire::reply_frame(reply).expect("the reply encodes");
            input.write_all(&frame).expect("the peer reads its reply");
        };
        let first = wire::read_request(&mut output);
        assert_eq!(first, Ok(Some(RunRequest::WakeContext)));
        reply(&context());
        let shaped = format!(
            r#"{{"system":"{CANARY}","max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}}"#
        );
        let call = wire::read_request(&mut output);
        assert_eq!(call, Ok(Some(RunRequest::ProviderCall(shaped.into()))));
        reply(&RunReply::Model(CANARY.into()));
        assert_eq!(wire::read_request(&mut output), Ok(None), "no step");
        let ran = child.wait_with_output().expect("the peer's exit");
        let wrote = std::fs::read_to_string(place.join("wrote"));
        assert_eq!(wrote.expect("the program's words"), format!("{CANARY}\n"));
        let line = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(line, expected("document") + "\n");
        assert_eq!(ran.status.code(), Some(1));
        sessions.finish();
    });
}

#[test]
fn a_task_whose_id_holds_letters_is_named_in_lower_case_hex() {
    let hex = "0123456789abcdef0123456789abcdef";
    let id: tod_core::records::TaskId = hex.parse().expect("an id of 32 hex digits");
    let line = Ended::NoResult(id, tod::peer::Cause::Link).line();
    let expected = format!("tod peer: task {hex} ended with no result: link");
    assert_eq!(line, Some(expected));
}

#[test]
fn the_line_names_the_tasks_id_and_no_other_id_of_the_context() {
    use tod_core::records::{CompartmentId, ScopeId, Serves, Task, Timestamp};

    let at = Timestamp::from_millis(5);
    let id = crate::peer::task_of(7);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let row = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
    let context = tod_core::verbs::WakeContext::new(row, vec![], vec![], vec![], super::events());
    let replies = [RunReply::WakeContext(context)];
    let (ended, _) = played(&replies, &[vec![]], Behind::OutputClosed);
    let hex = format!("{:032x}", u128::from_be_bytes(id.to_bytes()));
    let expected = format!("tod peer: task {hex} ended with no result: link");
    assert_eq!(ended.line(), Some(expected));
}
