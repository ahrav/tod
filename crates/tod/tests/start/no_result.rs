use std::collections::VecDeque;
use std::io::{self, Cursor, Sink, Write};
use std::process::{Command, Stdio};

use tod::link::{TurnEnd, write_call, write_end};
use tod::peer::{Ended, HostSide, Hosting, run};
use tod_core::ports::model_access::ModelRecovery;
use tod_core::records::{CompartmentId, ScopeId, Serves, Task, Timestamp};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::WakeContext;
use tod_runner_child::wire;

use crate::agent::Act;
use crate::peer::{guarded, task};
use crate::peer_loop::{QUIET, Sessions, VARIABLE};

const CANARY: &str = "canary-7f3a";

struct Host(VecDeque<RunReply>);

impl HostSide for Host {
    fn send(&mut self, _: &RunRequest) -> io::Result<()> {
        Ok(())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        Ok(self.0.pop_front())
    }
}

struct Frames(Option<Vec<u8>>);

impl Hosting for Frames {
    type Input = Sink;
    type Output = Cursor<Vec<u8>>;
    type Child = ();

    fn start(self) -> io::Result<(Sink, Cursor<Vec<u8>>, ())> {
        let frames = self.0.ok_or(io::ErrorKind::NotFound)?;
        Ok((io::sink(), Cursor::new(frames), ()))
    }

    fn end((): ()) -> io::Result<()> {
        Ok(())
    }
}

fn context() -> RunReply {
    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let row = Task::new(task(), Serves::Goal, scope, CompartmentId::of(scope), at);
    RunReply::WakeContext(WakeContext::new(row, vec![], vec![], vec![], vec![]))
}

fn expected(word: &str) -> String {
    let id = u128::from_be_bytes(task().to_bytes());
    format!("tod peer: task {id:032x} ended with no result: {word}")
}

fn called() -> Vec<u8> {
    let mut frame = Vec::new();
    write_call(&mut frame, b"body").expect("a call frame");
    frame
}

fn turn(end: TurnEnd, document: &str) -> Vec<u8> {
    let mut frame = Vec::new();
    write_end(&mut frame, end, document.as_bytes()).expect("an end frame");
    frame
}

fn ended(frames: Option<Vec<u8>>, replies: &[RunReply]) -> Ended {
    let replies = [&[context()], replies].concat();
    guarded("the peer's loop", move || {
        run(Host(replies.into()), Some(Frames(frames)))
    })
}

#[test]
fn each_ending_with_no_step_names_its_task_and_its_word() {
    use ModelRecovery::{BackOff, Compact, Retry, Stop};
    use RunRefusal::{Busy, Denied, Invalid, OutcomeUnknown, Quiet, Recover, TooLarge, WrongTask};

    for (end, document, word) in [
        (TurnEnd::Failed, "", "failed"),
        (TurnEnd::MaxTokens, QUIET, "max_tokens"),
        (TurnEnd::MaxTurnRequests, QUIET, "max_turn_requests"),
        (TurnEnd::Refusal, QUIET, "refusal"),
        (TurnEnd::Cancelled, QUIET, "cancelled"),
        (TurnEnd::EndTurn, "{}", "document"),
        (TurnEnd::EndTurn, QUIET, "host"),
    ] {
        let line = ended(Some(turn(end, document)), &[]).line();
        assert_eq!(line, Some(expected(word)), "{end:?}");
    }
    for (refusal, word) in [
        (Invalid, "call-invalid"),
        (Denied, "call-denied"),
        (Quiet, "call-quiet"),
        (OutcomeUnknown, "call-unknown"),
        (WrongTask, "call-wrong-task"),
        (TooLarge, "call-too-large"),
        (Recover(BackOff), "call-recover"),
        (Recover(Compact), "call-recover"),
        (Recover(Retry), "call-recover"),
        (Recover(Stop), "call-recover"),
    ] {
        let line = ended(Some(called()), &[RunReply::Refused(refusal)]).line();
        assert_eq!(line, Some(expected(word)), "{refusal:?}");
    }
    let busy = [RunReply::Refused(Busy), RunReply::Refused(Busy)];
    let behind = [turn(TurnEnd::EndTurn, QUIET), vec![0]].concat();
    let kind = [&[9][..], &called()[1..]].concat();
    for (name, frames, replies, word) in [
        ("two refusals", Some(called()), &busy[..], "call-busy"),
        ("the input's end in a call", Some(called()), &[], "host"),
        ("a kind outside the table", Some(kind), &[], "frame"),
        ("a byte behind the end frame", Some(behind), &[], "frame"),
        ("no frame", Some(Vec::new()), &[], "link"),
        ("a cut frame", Some(called()[..7].to_vec()), &[], "link"),
        ("no start", None, &[], "unit"),
    ] {
        let line = ended(frames, replies).line();
        assert_eq!(line, Some(expected(word)), "{name}");
    }
}

#[test]
fn an_ending_with_a_step_or_ahead_of_the_context_has_no_line() {
    let frames = turn(TurnEnd::EndTurn, QUIET);
    let stepped = ended(Some(frames.clone()), &[RunReply::Stepped]);
    assert_eq!((stepped, stepped.line()), (Ended::Stepped, None));
    let ahead = run(Host(VecDeque::new()), Some(Frames(Some(frames))));
    assert_eq!((ahead, ahead.line()), (Ended::NoStep, None));
}

#[test]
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
        words.insert(3, "=output-limit=2000".into());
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
