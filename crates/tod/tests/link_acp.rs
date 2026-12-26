use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use tod::link::TurnEnd;
use tod::link::acp::turn;

const PROMPT: &str = "Read the bundle and say what failed.";
const INITIALIZED: &str = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}"#;
const OPENED: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"sessionId":"s1"}}"#;
const ENDED: &str = r#"{"jsonrpc":"2.0","id":2,"result":{"stopReason":"end_turn"}}"#;

fn guarded<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(run()));
    let ended = receiver.recv_timeout(Duration::from_secs(60));
    ended.expect("the turn ends under its guard")
}

fn sent(lines: &[&str]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn played(lines: &[&str]) -> (TurnEnd, String) {
    played_with(lines, Path::new("/work"), PROMPT)
}

fn played_with(lines: &[&str], cwd: &'static Path, prompt: &'static str) -> (TurnEnd, String) {
    let input = sent(lines);
    let (end, output) = guarded(move || {
        let mut output = Vec::new();
        let end = turn(&mut input.as_bytes(), &mut output, cwd, prompt);
        (end, output)
    });
    (end, String::from_utf8(output).expect("lines of text"))
}

fn requests() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let initialize = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,"auth":{"terminal":false}},"clientInfo":{"name":"tod","version":"VERSION"}}}"#;
    let initialize = initialize.replace("VERSION", version);
    let session = r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/work","mcpServers":[]}}"#;
    let prompt = r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"s1","prompt":[{"type":"text","text":"Read the bundle and say what failed."}]}}"#;
    format!("{initialize}\n{session}\n{prompt}\n")
}

#[test]
fn one_turn_writes_the_three_requests_and_the_five_answers_byte_for_byte() {
    let (end, wrote) = played(&[
        INITIALIZED,
        OPENED,
        r#"{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"sessionId":"s1","options":[{"optionId":"once","name":"Once","kind":"allow_once"},{"optionId":"always","name":"Always","kind":"allow_always"},{"optionId":"reject","name":"Reject","kind":"reject_once"}]}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"session/request_permission","params":{"sessionId":"s1","options":[{"optionId":"once","name":"Once","kind":"allow_once"},{"optionId":"always","name":"Always","kind":"allow_always"}]}}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"fs/read_text_file","params":{"sessionId":"s1","path":"/work/a"}}"#,
        r#"{"jsonrpc":"2.0","id":"t1","method":"terminal/create","params":{"sessionId":"s1","command":"ls"}}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"session/request_permission","params":{"sessionId":"s1"}}"#,
        ENDED,
    ]);
    let answers = concat!(
        r#"{"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":"reject"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":8,"result":{"outcome":{"outcome":"cancelled"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":9,"error":{"code":-32601,"message":"Method not found"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":"t1","error":{"code":-32601,"message":"Method not found"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":10,"error":{"code":-32602,"message":"Invalid params"}}"#,
        "\n",
    );
    assert_eq!(wrote, requests() + answers);
    assert_eq!(end, TurnEnd::EndTurn);
}

#[test]
fn each_stop_reason_is_the_turns_end_and_a_sixth_word_fails() {
    for (reason, expected) in [
        ("end_turn", TurnEnd::EndTurn),
        ("max_tokens", TurnEnd::MaxTokens),
        ("max_turn_requests", TurnEnd::MaxTurnRequests),
        ("refusal", TurnEnd::Refusal),
        ("cancelled", TurnEnd::Cancelled),
        ("finished", TurnEnd::Failed),
    ] {
        let response = ENDED.replace("end_turn", reason);
        let (end, _) = played(&[INITIALIZED, OPENED, &response, ENDED]);
        assert_eq!(end, expected, "{reason}");
    }
}

#[test]
fn a_notification_in_each_phase_and_a_response_under_another_id_are_dropped() {
    let update = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk"}}}"#;
    let status = r#"{"jsonrpc":"2.0","method":"auth/status_update","params":{}}"#;
    let other = r#"{"jsonrpc":"2.0","id":99,"result":{"stopReason":"max_tokens"}}"#;
    let texted = r#"{"jsonrpc":"2.0","id":"2","result":{"stopReason":"max_tokens"}}"#;
    let nulled = r#"{"jsonrpc":"2.0","id":null,"method":"session/update"}"#;
    let unversioned = r#"{"method":"session/update"}"#;
    let nested = nested(126);
    for (name, lines) in [
        (
            "inside the prompt",
            [INITIALIZED, OPENED, update, ENDED].as_slice(),
        ),
        (
            "ahead of the session",
            &[INITIALIZED, update, OPENED, ENDED],
        ),
        ("behind initialize", &[status, INITIALIZED, OPENED, ENDED]),
        ("another id", &[INITIALIZED, OPENED, other, ENDED]),
        ("an id not yet open", &[ENDED, INITIALIZED, OPENED, ENDED]),
        (
            "an id answered already",
            &[INITIALIZED, OPENED, INITIALIZED, ENDED],
        ),
        (
            "a text of the open id's digits",
            &[INITIALIZED, OPENED, texted, ENDED],
        ),
        ("a null id", &[INITIALIZED, OPENED, nulled, ENDED]),
        ("no jsonrpc", &[INITIALIZED, OPENED, unversioned, ENDED]),
        ("127 containers", &[INITIALIZED, OPENED, &nested, ENDED]),
    ] {
        assert_eq!(played(lines), (TurnEnd::EndTurn, requests()), "{name}");
    }
    let refused = ENDED.replace("end_turn", "refusal");
    assert_eq!(
        played(&[INITIALIZED, OPENED, update, &refused]),
        (TurnEnd::Refusal, requests())
    );
}

fn nested(arrays: usize) -> String {
    let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
    format!(r#"{{"jsonrpc":"2.0","method":"session/update","params":{open}{close}}}"#)
}

#[test]
fn a_line_with_a_method_and_a_result_under_the_open_id_is_answered_as_a_request() {
    let both =
        r#"{"jsonrpc":"2.0","id":2,"method":"later/method","result":{"stopReason":"max_tokens"}}"#;
    let answer = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"Method not found"}}"#;
    let expected = format!("{}{answer}\n", requests());
    let played = played(&[INITIALIZED, OPENED, both, ENDED]);
    assert_eq!(played, (TurnEnd::EndTurn, expected));
}

#[test]
fn a_request_id_that_is_no_text_and_no_signed_64_bit_integer_fails_the_turn() {
    for id in ["9223372036854775808", "true", "[]", "{}"] {
        let asked = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"later/method"}}"#);
        let played = played(&[INITIALIZED, OPENED, &asked, ENDED]);
        assert_eq!(played, (TurnEnd::Failed, requests()), "{id}");
    }
}

#[test]
fn a_request_under_the_open_id_is_answered_in_each_phase() {
    let asked = |id: u8| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"later/method"}}"#);
    let (end, wrote) = played(&[&asked(0), INITIALIZED, &asked(1), OPENED, &asked(2), ENDED]);
    let mut expected = String::new();
    for (id, request) in requests().lines().enumerate() {
        expected += &format!(
            "{request}\n{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32601,\"message\":\"Method not found\"}}}}\n"
        );
    }
    assert_eq!((end, wrote), (TurnEnd::EndTurn, expected));
}

#[test]
fn an_id_of_minus_zero_is_the_integer_zero() {
    let refused = r#""error":{"code":-32601,"message":"Method not found"}}"#;
    let initialized = INITIALIZED.replace(r#""id":0"#, r#""id":-0"#);
    let mut lines = vec![initialized, OPENED.to_owned()];
    let mut expected = requests();
    for (id, answered) in [
        ("-0", "0"),
        ("-0 ", "0"),
        ("-10", "-10"),
        (r#""-0""#, r#""-0""#),
        (r#""a\"-0""#, r#""a\"-0""#),
    ] {
        lines.push(format!(
            r#"{{"jsonrpc":"2.0","method":"later/method","id":{id}}}"#
        ));
        expected += &format!("{{\"jsonrpc\":\"2.0\",\"id\":{answered},{refused}\n");
    }
    lines.push(r#"{"jsonrpc":"2.0","method":"later/notice","params":[1e-0,1E-0,-0]}"#.to_owned());
    lines.push(ENDED.to_owned());
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(played(&lines), (TurnEnd::EndTurn, expected));

    for id in ["-0.0", "-0e0", "-0E0", "-00", "9.0"] {
        let asked = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"later/method"}}"#);
        let played = played(&[INITIALIZED, OPENED, &asked, ENDED]);
        assert_eq!(played, (TurnEnd::Failed, requests()), "{id}");
    }
}

#[test]
fn each_variable_text_is_escaped_inside_its_own_line() {
    let opened = r#"{"jsonrpc":"2.0","id":1,"result":{"sessionId":"s\"1\\"}}"#;
    let asked = r#"{"jsonrpc":"2.0","id":"q\"1","method":"session/request_permission","params":{"options":[{"optionId":"no\n\"","kind":"reject_once"}]}}"#;
    let (end, wrote) = played_with(
        &[INITIALIZED, opened, asked, ENDED],
        Path::new("/w \"k\"\\"),
        "one\ntwo \"x\"\\\u{1}",
    );
    let initialize = requests();
    let expected = sent(&[
        initialize.lines().next().expect("the first request"),
        r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/w \"k\"\\","mcpServers":[]}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"s\"1\\","prompt":[{"type":"text","text":"one\ntwo \"x\"\\\u0001"}]}}"#,
        r#"{"jsonrpc":"2.0","id":"q\"1","result":{"outcome":{"outcome":"selected","optionId":"no\n\""}}}"#,
    ]);
    assert_eq!((end, wrote), (TurnEnd::EndTurn, expected));
}

#[cfg(unix)]
#[test]
fn a_working_place_that_is_no_absolute_utf8_path_fails_ahead_of_the_first_line() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    for place in [b"".as_slice(), b"work", b"./work", b"/work/\xff"] {
        let cwd = Path::new(OsStr::from_bytes(place));
        let played = played_with(&[INITIALIZED, OPENED, ENDED], cwd, PROMPT);
        assert_eq!(played, (TurnEnd::Failed, String::new()), "{cwd:?}");
    }
}

struct Sink {
    accepted: usize,
    calls: String,
    wrote: String,
}

impl Sink {
    fn call(&mut self, name: char) -> io::Result<()> {
        self.calls.push(name);
        if self.calls.len() > self.accepted {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.call('w')?;
        self.wrote += std::str::from_utf8(bytes).expect("a line of text");
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.call('f')
    }
}

#[test]
fn each_line_is_one_write_and_one_flush_and_a_refusal_of_either_fails_the_turn() {
    let asked = r#"{"jsonrpc":"2.0","id":9,"method":"later/method"}"#;
    let answer = r#"{"jsonrpc":"2.0","id":9,"error":{"code":-32601,"message":"Method not found"}}"#;
    let whole = requests() + &sent(&[answer]);
    let input = sent(&[INITIALIZED, OPENED, asked, ENDED]);
    for accepted in 0..=8 {
        let mut sink = Sink {
            accepted,
            calls: String::new(),
            wrote: String::new(),
        };
        let source = input.clone();
        let (end, sink, unread) = guarded(move || {
            let mut source = source.as_bytes();
            let end = turn(&mut source, &mut sink, Path::new("/work"), PROMPT);
            (end, sink, source.len())
        });
        let (expected, calls) = match accepted {
            8 => (TurnEnd::EndTurn, 8),
            _ => (TurnEnd::Failed, accepted + 1),
        };
        assert_eq!(end, expected, "{accepted} calls accepted");
        assert_eq!(sink.calls, "wfwfwfwf"[..calls]);
        let lines = whole.split_inclusive('\n').take(accepted.div_ceil(2));
        assert_eq!(sink.wrote, lines.collect::<String>());
        if accepted < 2 {
            assert_eq!(unread, input.len(), "no response is read");
        }
    }
}

struct BrokenOnce(bool);

impl Read for BrokenOnce {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        if std::mem::replace(&mut self.0, true) {
            return Ok(0);
        }
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn a_failed_read_ends_the_turn_as_the_streams_end_does() {
    let (ahead, behind) = (sent(&[INITIALIZED, OPENED]), sent(&[ENDED]));
    let (end, wrote) = guarded(move || {
        let broken = ahead.as_bytes().chain(BrokenOnce(false));
        let mut input = BufReader::new(broken.chain(behind.as_bytes()));
        let mut output = Vec::new();
        let end = turn(&mut input, &mut output, Path::new("/work"), PROMPT);
        (end, output)
    });
    assert_eq!((end, wrote), (TurnEnd::Failed, requests().into_bytes()));
}

#[test]
fn a_permission_request_with_reject_always_alone_selects_that_option() {
    let asked = r#"{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"options":[{"optionId":"once","kind":"allow_once"},{"optionId":"never","kind":"reject_always"}]}}"#;
    let answer = r#"{"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":"never"}}}"#;
    let expected = format!("{}{answer}\n", requests());
    let played = played(&[INITIALIZED, OPENED, asked, ENDED]);
    assert_eq!(played, (TurnEnd::EndTurn, expected));
}

#[test]
fn a_line_that_is_no_message_a_failing_response_and_the_streams_end_fail_the_turn() {
    let later = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1,"agentCapabilities":{"later":[1]},"_meta":null}}"#;
    let (end, wrote) = played(&[later, OPENED, ENDED]);
    assert_eq!(
        (end, wrote),
        (TurnEnd::EndTurn, requests()),
        "members of a later release"
    );

    let malformed = r#"{"jsonrpc":"2.0","method"}"#;
    let neither = r#"{"jsonrpc":"2.0"}"#;
    let error = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Internal error"}}"#;
    let version = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":2}}"#;
    let unversioned = r#"{"jsonrpc":"2.0","id":0,"result":{}}"#;
    let resultless = r#"{"jsonrpc":"2.0","id":2}"#;
    let session = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
    let reason = r#"{"jsonrpc":"2.0","id":2,"result":{}}"#;
    let nulled = r#"{"jsonrpc":"2.0","id":2,"result":{"stopReason":"end_turn"},"error":null}"#;
    let idless = r#"{"jsonrpc":"2.0","id":null,"result":{"stopReason":"end_turn"}}"#;
    let numbered = r#"{"jsonrpc":"2.0","id":2,"method":7,"result":{"stopReason":"end_turn"}}"#;
    let textless = r#"{"jsonrpc":"2.0","id":1,"result":{"sessionId":1}}"#;
    let texted = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"1"}}"#;
    let surrogate = r#"{"jsonrpc":"2.0","method":"session/update","params":"\ud83d"}"#;
    let huge = r#"{"jsonrpc":"2.0","method":"session/update","params":1e999}"#;
    let nested = nested(127);
    for (name, lines, written) in [
        ("an array", [INITIALIZED, OPENED, "[]", ENDED].as_slice(), 3),
        ("an array first", &["[]", INITIALIZED, OPENED, ENDED], 1),
        ("no JSON", &[INITIALIZED, OPENED, malformed, ENDED], 3),
        ("neither member", &[INITIALIZED, OPENED, neither, ENDED], 3),
        ("no result", &[INITIALIZED, OPENED, resultless, ENDED], 3),
        ("an error response", &[INITIALIZED, OPENED, error, ENDED], 3),
        ("version 2", &[version, INITIALIZED, OPENED, ENDED], 1),
        ("no version", &[unversioned, INITIALIZED, OPENED, ENDED], 1),
        ("no session id", &[INITIALIZED, session, OPENED, ENDED], 2),
        ("no stop reason", &[INITIALIZED, OPENED, reason, ENDED], 3),
        ("a null error", &[INITIALIZED, OPENED, nulled, ENDED], 3),
        ("a null id", &[INITIALIZED, OPENED, idless, ENDED], 3),
        ("method 7", &[INITIALIZED, OPENED, numbered, ENDED], 3),
        ("session id 1", &[INITIALIZED, textless, OPENED, ENDED], 2),
        ("version text", &[texted, INITIALIZED, OPENED, ENDED], 1),
        ("a surrogate", &[INITIALIZED, OPENED, surrogate, ENDED], 3),
        ("1e999", &[INITIALIZED, OPENED, huge, ENDED], 3),
        ("128 containers", &[INITIALIZED, OPENED, &nested, ENDED], 3),
        ("the stream's end", &[INITIALIZED, OPENED], 3),
    ] {
        let (end, wrote) = played(lines);
        assert_eq!(end, TurnEnd::Failed, "{name}");
        let expected: String = requests().split_inclusive('\n').take(written).collect();
        assert_eq!(wrote, expected, "{name}");
    }
}
