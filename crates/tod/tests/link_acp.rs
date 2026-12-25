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

fn played(lines: &[&str]) -> (TurnEnd, String) {
    let input: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        let end = turn(
            &mut input.as_bytes(),
            &mut output,
            Path::new("/work"),
            PROMPT,
        );
        sender.send((end, output))
    });
    let ended = receiver.recv_timeout(Duration::from_secs(60));
    let (end, output) = ended.expect("the turn ends under its guard");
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
        let (end, _) = played(&[INITIALIZED, OPENED, &response]);
        assert_eq!(end, expected, "{reason}");
    }
}

#[test]
fn a_notification_in_each_phase_and_a_response_under_another_id_are_dropped() {
    let update = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk"}}}"#;
    let status = r#"{"jsonrpc":"2.0","method":"auth/status_update","params":{}}"#;
    let other = r#"{"jsonrpc":"2.0","id":99,"result":{"stopReason":"max_tokens"}}"#;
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
    ] {
        assert_eq!(played(lines), (TurnEnd::EndTurn, requests()), "{name}");
    }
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

    let neither = r#"{"jsonrpc":"2.0"}"#;
    let error = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Internal error"}}"#;
    let version = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":2}}"#;
    let session = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
    let reason = r#"{"jsonrpc":"2.0","id":2,"result":{}}"#;
    for (name, lines, written) in [
        ("an array", [INITIALIZED, OPENED, "[]", ENDED].as_slice(), 3),
        ("neither member", &[INITIALIZED, OPENED, neither, ENDED], 3),
        ("an error response", &[INITIALIZED, OPENED, error, ENDED], 3),
        ("version 2", &[version, INITIALIZED, OPENED, ENDED], 1),
        ("no session id", &[INITIALIZED, session, OPENED, ENDED], 2),
        ("no stop reason", &[INITIALIZED, OPENED, reason, ENDED], 3),
        ("the stream's end", &[INITIALIZED, OPENED], 3),
    ] {
        let (end, wrote) = played(lines);
        assert_eq!(end, TurnEnd::Failed, "{name}");
        let expected: String = requests().split_inclusive('\n').take(written).collect();
        assert_eq!(wrote, expected, "{name}");
    }
}
