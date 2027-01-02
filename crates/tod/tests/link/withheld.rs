use super::*;

const WITHHELD: &str = "422 Unprocessable Entity";

const SOUND: &str =
    r#"{"type":"tool_use","id":"sound-id","name":"sound-name","input":{"a":"sound-canary"}}"#;

const CALLS: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"sound-id","name":"sound-name","input":{}}}
{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"a\":\"sound-canary\"}"}}
{"type":"content_block_stop","index":0}
{"type":"content_block_start","index":1,"content_block":{ "type" : "tool_use", "id" : "t", "name" : "n", "input" : {} }}
{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{ }"}}
{"type":"content_block_stop","index":1}
{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;
const TEXT_LAST: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"sound-id","name":"sound-name","input":{}}}
{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"a\":\"sound-canary\"}"}}
{"type":"content_block_stop","index":0}
{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}
{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"{\"type\":\"tool_use\",\"id\":\"\"}"}}
{"type":"content_block_stop","index":1}
{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;
const TEXT: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}
{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"{\"type\":\"tool_use\",\"id\":\"\"}"}}
{"type":"content_block_stop","index":0}
{"type":"message_delta","delta":{"stop_reason":"model_context_window_exceeded"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;
const SERVER: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{ "type" : "tool_use", "id" : "t", "name" : "n", "input" : {} }}
{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{ }"}}
{"type":"content_block_stop","index":0}
{"type":"content_block_start","index":1,"content_block":{"type":"server_tool_use","id":"t","name":"n"}}
{"type":"content_block_stop","index":1}
{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;
const CALL: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"sound-id","name":"sound-name","input":{}}}
{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"a\":\"sound-canary\"}"}}
{"type":"content_block_stop","index":0}
{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;
const SIGNED: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}
{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"so"}}
{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"x"}}
{"type":"content_block_stop","index":0}
{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":9}}
{"type":"message_stop"}"#;

fn answered(listening: &mut Listening, streamed: bool, answer: &str) -> TcpStream {
    let body = format!(r#"{{"stream":{streamed},"max_tokens":7}}"#);
    let stream = listening.sent((post(body.len()) + &body).into());
    listening.call(br#"{"max_tokens":7,"anthropic_version":"bedrock-2023-05-31"}"#);
    write_answer(&mut listening.answers, answer.as_bytes()).expect("the answer frame");
    stream
}

fn message(content: &str, stop: &str) -> String {
    format!(r#"{{"content":[{content}],"stop_reason":"{stop}","usage":{{"output_tokens":9}}}}"#)
}

fn error(reason: &str) -> String {
    let message = format!("The answer is withheld: {reason}.");
    format!(r#"{{"type":"error","error":{{"type":"api_error","message":"{message}"}}}}"#)
}

/// Each row is the reason's word, the stop reason and the members of the block behind a sound call.
#[test]
fn an_answer_with_an_incomplete_a_repeated_or_a_cut_call_gives_its_reason_and_no_call() {
    within(|| {
        let mut listening = Listening::limited(NonZeroU32::new(7));
        for row in [
            r#"incomplete tool_use "name":"bad-name","input":{"a":"bad-canary"}"#,
            r#"incomplete tool_use "id":"","name":"bad-name","input":{"a":"bad-canary"}"#,
            r#"incomplete tool_use "id":7,"name":"bad-name","input":{"a":"bad-canary"}"#,
            r#"incomplete tool_use "id":"bad-id","input":{"a":"bad-canary"}"#,
            r#"incomplete tool_use "id":"bad-id","name":"","input":{"a":"bad-canary"}"#,
            r#"incomplete tool_use "id":"bad-id","name":7,"input":{}"#,
            r#"incomplete tool_use "id":"\ud83d","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"\ud83d","input":{}"#,
            r#"incomplete max_tokens "id":"sound-id","name":"bad-name""#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":["bad-canary"]"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":"{}""#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":7"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":null"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":true"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name"},7,{"type":"text""#,
            r#"incomplete tool_use "id":"","id":"bad-id","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","id":"","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","id":"","id":"bad-id","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","name":"","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","name":"","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":{},"input":null"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":null,"input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":{},"input":null,"input":{}"#,
            r#"incomplete tool_use "\ud83d":1,"id":"bad-id","name":"bad-name""#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name"},{"type":"tool_use","id":"t","name":"n","input":{}"#,
            r#"incomplete tool_use "id":"t","name":"n","input":{}},{"typ\u0065":"tool_use","id":"bad-id","name":"bad-name""#,
            r#"incomplete tool_use "id":"mid-id","name":"n","input":{}},7,{"type":"tool_use","id":"bad-id""#,
            r#"incomplete tool_use "id":"sound-id","name":"n","input":{}},{"type":"tool_use","id":"bad-id""#,
            r#"incomplete tool_use "id":"sound-id","name":"n","input":{}}],"content":[{"type":"tool_use","id":"bad-id""#,
            r#"incomplete max_tokens "id":"bad-id"}],"content":[{"type":"tool_use","id":"t","name":"n","input":{}"#,
            r#"incomplete tool_use "id":"bad-id"}],"type":"message","a":[{"b":1"#,
            r#"incomplete tool_use "id":"bad-id"}],"type":"message","error":{"type":"api_error"},"a":[{"b":1"#,
            r#"incomplete tool_use "id":"bad-id"}],"\ud83d":[{"b":1"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name"}],"content":[{"type":"text""#,
            r#"repeated tool_use "id":"sound\u002did","name":"bad-name","input":{}"#,
            r#"repeated tool_use "id":"mid-id","name":"n","input":{}},{"type":"tool_use","id":"sound\u002did","name":"bad-name","input":{}"#,
            r#"repeated max_tokens "id":"bad-1","id":"bad-2","name":"bad-name","input":{}"#,
            r#"repeated tool_use "id":"bad-id","name":"bad-1","name":"bad-2","input":{}"#,
            r#"repeated tool_use "id":"bad-id","name":"bad-name","input":{"a":1},"input":{}"#,
            r#"repeated tool_use "type":"text","id":"bad-id","name":"bad-name","input":{}"#,
            r#"repeated tool_use "id":"t","name":"n","input":{}},{"type":"text","type":"tool_use","id":"bad-id","name":"n","input":{}"#,
            r#"repeated tool_use "id":"sound-id","name":"bad-name","input":{}}],"\ud83d":[{"b":1"#,
            r#"cut max_tokens "id":"bad-id","name":"bad-name","input":{"a":"bad-canary"}"#,
            r#"cut model_context_window_exceeded "id":"bad-id","name":"bad-name","input":{}"#,
            r#"cut max_tokens "id":"bad-id","name":"n","input":{}}],"type":"message","a":[{"b":1"#,
            r#"cut max_tokens "id":"bad-id","name":"n","input":{}}],"content":[{"type":"text""#,
            r#"cut tool_use "id":"bad-id","name":"n","input":{}}],"stop_reason":"max_tokens","a":[{"b":1"#,
        ] {
            let (reason, row) = row.split_once(' ').expect("a reason");
            let (stop, bad) = row.split_once(' ').expect("a stop reason");
            let answer = message(&format!(r#"{SOUND},{{"type":"tool_use",{bad}}}"#), stop);
            let reason = match reason {
                "cut" => "it ended at its output limit, and its last block is a tool call",
                "repeated" => "a tool call is repeated",
                "incomplete" => "a tool call is incomplete",
                _ => panic!("no reason: {reason}"),
            };
            let error = error(reason);
            for part in ["sound-", "bad-", stop] {
                assert!(answer.contains(part) && !error.contains(part), "{answer}");
            }
            for streamed in [true, false] {
                let stream = answered(&mut listening, streamed, &answer);
                assert_answer(&stream, WITHHELD, error.as_bytes());
            }
        }
        for ahead in [
            r#""type":"message","type":"error""#,
            r#""type":"error","type":"message""#,
            r#""\ud83d":1"#,
        ] {
            let answer = format!(r#"{{{ahead},"content":[{{"type":"tool_use"}}]}}"#);
            let error = error("a tool call is incomplete");
            for streamed in [true, false] {
                let stream = answered(&mut listening, streamed, &answer);
                assert_answer(&stream, WITHHELD, error.as_bytes());
            }
        }
    });
}

#[test]
fn the_scripted_client_takes_the_events_of_a_stream_in_their_order_alone() {
    let whole = agent::pinned(CALLS);
    let empty = r#"{"type":"tool_use","id":"t","name":"n","input":{}}"#;
    let answer = message(&format!("{SOUND},{empty}"), "tool_use");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("the answer is JSON");
    assert_eq!(agent::folded(&whole), answer);
    let events: Vec<_> = whole.split_inclusive("\n\n").collect();
    for at in 0..events.len() {
        let (mut exchanged, mut doubled) = (events.clone(), events.clone());
        exchanged.swap(at, (at + 1) % events.len());
        doubled.insert(at, events[at]);
        for stream in [exchanged.concat(), doubled.concat()] {
            let folded = std::panic::catch_unwind(|| agent::folded(&stream));
            assert!(folded.is_err(), "{stream}");
        }
    }
    let signed = agent::pinned(SIGNED);
    let block = serde_json::json!({"type": "thinking", "thinking": "so", "signature": "x"});
    assert_eq!(agent::folded(&signed)["content"][0], block);
    let mut events: Vec<_> = signed.split_inclusive("\n\n").collect();
    events.swap(2, 3);
    let folded = std::panic::catch_unwind(|| agent::folded(&events.concat()));
    assert!(folded.is_err(), "the signature ahead of its thinking");
}

/// Each row is the answer's content, its stop reason and its stream's data, which is empty for an answer sent whole.
#[test]
fn every_other_answer_goes_on_byte_for_byte() {
    within(|| {
        let bad = message(r#"{"type":"tool_use"}"#, "max_tokens");
        Listening::new().served(b"no limit", bad.as_bytes());
        let mut listening = Listening::limited(NonZeroU32::new(7));
        let empty = r#"{ "type" : "tool_use", "id" : "t", "name" : "n", "input" : { } }"#;
        let text = r#"{"type":"text","text":"{\"type\":\"tool_use\",\"id\":\"\"}"}"#;
        let server = r#"{"type":"server_tool_use","id":"t","name":"n"}"#;
        let types = r#""type":"error","type":"message","type":"error","a":[1]"#;
        let mixed = CALL.replacen(r#""content":[]"#, &format!(r#""content":[],{types}"#), 1);
        let typed = format!("{SOUND}],{}", types.trim_end_matches(']'));
        for (content, stop, data) in [
            (format!("{SOUND},{empty}"), "tool_use", CALLS),
            (format!("{SOUND},{text}"), "max_tokens", TEXT_LAST),
            (text.to_owned(), "model_context_window_exceeded", TEXT),
            (format!("{empty},{server}"), "max_tokens", SERVER),
            (SOUND.to_owned(), "end_turn", CALL),
            (typed, "end_turn", &*mixed),
            (format!("7,{empty}"), "tool_use", ""),
            (format!("{SOUND},7"), "max_tokens", ""),
            (format!("{SOUND}],\"content\":[{SOUND}"), "tool_use", ""),
            (text.replacen('{', r#"{"\ud83d":1,"#, 1), "end_turn", ""),
            (SOUND.replacen('{', r#"{"\ud83d":1,"#, 1), "tool_use", ""),
            (format!(r#"{SOUND}],"\ud83d":[1"#), "tool_use", ""),
        ] {
            let answer = message(&content, stop);
            let stream = answered(&mut listening, false, &answer);
            assert_answer(&stream, "200 OK", answer.as_bytes());
            let stream = answered(&mut listening, true, &answer);
            if data.is_empty() {
                assert_answer(&stream, "200 OK", answer.as_bytes());
                continue;
            }
            let read = io::read_to_string(stream).expect("the response");
            let made = agent::framed("200 OK", "text/event-stream", &agent::pinned(data));
            assert_eq!(read, made);
        }
        let mut wholes = vec![r#"{1:2,"content":[{"type":"tool_use"}]}"#.to_owned()];
        for usage in [
            "",
            r#","usage":null"#,
            r#","usage":{"input_tokens":9}"#,
            r#","usage":{"output_tokens":9}"#,
        ] {
            for ahead in ["", "7,"] {
                let content = format!(r#"[{ahead}{{"type":"tool_use"}}]"#);
                for error in [
                    r#""type":"error","error":{"type":"api_error"}"#,
                    r#""type":"error","typ\u0065":"err\u006fr""#,
                ] {
                    wholes.push(format!(r#"{{{error},"content":{content}{usage}}}"#));
                }
            }
        }
        for whole in wholes {
            for streamed in [true, false] {
                let stream = answered(&mut listening, streamed, &whole);
                assert_answer(&stream, "200 OK", whole.as_bytes());
            }
        }
    });
}
