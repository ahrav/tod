use tod::link::stream::events;

use super::*;

const SOUND: &str =
    r#"{"type":"tool_use","id":"sound-id","name":"sound-name","input":{"a":"sound-canary"}}"#;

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
            r#"incomplete max_tokens "id":"sound-id","name":"bad-name""#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name","input":["bad-canary"]"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name"},7,{"type":"text""#,
            r#"incomplete tool_use "id":"","id":"bad-id","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "\ud83d":1,"id":"bad-id","name":"bad-name","input":{}"#,
            r#"incomplete tool_use "id":"bad-id","name":"bad-name"}],"content":[{"type":"text""#,
            r#"repeated tool_use "id":"sound\u002did","name":"bad-name","input":{}"#,
            r#"repeated max_tokens "id":"bad-1","id":"bad-2","name":"bad-name","input":{}"#,
            r#"repeated tool_use "id":"bad-id","name":"bad-1","name":"bad-2","input":{}"#,
            r#"repeated tool_use "id":"bad-id","name":"bad-name","input":{"a":1},"input":{}"#,
            r#"repeated tool_use "type":"text","id":"bad-id","name":"bad-name","input":{}"#,
            r#"cut max_tokens "id":"bad-id","name":"bad-name","input":{"a":"bad-canary"}"#,
            r#"cut model_context_window_exceeded "id":"bad-id","name":"bad-name","input":{}"#,
            r#"cut tool_use "id":"bad-id","name":"n","input":{}}],"stop_reason":"max_tokens","a":[{"b":1"#,
        ] {
            let (reason, row) = row.split_once(' ').expect("a reason");
            let (stop, bad) = row.split_once(' ').expect("a stop reason");
            let answer = message(&format!(r#"{SOUND},{{"type":"tool_use",{bad}}}"#), stop);
            let reason = match reason {
                "cut" => "it was cut inside a tool call".to_owned(),
                _ => format!("a tool call is {reason}"),
            };
            let error = format!("The answer is withheld: {reason}.");
            let error = REFUSED.replace("The request is refused.", &error);
            for part in ["sound-", "bad-", stop] {
                assert!(answer.contains(part) && !error.contains(part), "{answer}");
            }
            for streamed in [true, false] {
                let stream = answered(&mut listening, streamed, &answer);
                assert_answer(&stream, "400 Bad Request", error.as_bytes());
            }
        }
    });
}

#[test]
fn every_other_answer_goes_on_byte_for_byte() {
    within(|| {
        let bad = message(r#"{"type":"tool_use"}"#, "max_tokens");
        Listening::new().served(b"no limit", bad.as_bytes());
        let mut listening = Listening::limited(NonZeroU32::new(7));
        let empty = r#"{ "type" : "tool_use", "id" : "t", "name" : "n", "input" : { } }"#;
        let text = r#"{"type":"text","text":"{\"type\":\"tool_use\",\"id\":\"\"}"}"#;
        let server = r#"{"type":"server_tool_use","id":"t","name":"n"}"#;
        for (content, stop) in [
            (format!("{SOUND},{empty}"), "tool_use"),
            (format!("{SOUND},{text}"), "max_tokens"),
            (text.to_owned(), "model_context_window_exceeded"),
            (format!("{empty},{server}"), "max_tokens"),
            (format!("7,{empty}"), "tool_use"),
        ] {
            let answer = message(&content, stop);
            let stream = answered(&mut listening, false, &answer);
            assert_answer(&stream, "200 OK", answer.as_bytes());
            let stream = answered(&mut listening, true, &answer);
            let Some(made) = events(answer.as_bytes()) else {
                assert_answer(&stream, "200 OK", answer.as_bytes());
                continue;
            };
            let read = io::read_to_string(stream).expect("the response");
            let (head, body) = read.split_once("\r\n\r\n").expect("a head");
            assert!(head.contains(" 200 OK\r\n") && head.contains("text/event-stream"));
            assert_eq!(body, made);
        }
    });
}
