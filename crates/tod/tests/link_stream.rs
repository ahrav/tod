use serde_json::{Map, Value, json};
use tod::link::stream::events;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};

const ANSWER: &str = r#"{
  "id": "m1",
  "content": [
    {"type": "text", "text": "a \"b\"\né"},
    {"type": "tool_use", "id": "t1", "name": "run", "input": {"command": "echo \"a\"\nls",
      "at": 12345678901234567890123}},
    {"type": "thinking", "thinking": "so", "signature": "x=="},
    {"type": "redacted_thinking", "data": "r=="}
  ],
  "stop_reason": "tool_use", "stop_sequence": null,
  "usage": {"input_tokens": 9,
    "output_tokens": 41}
}"#;

const STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{   "id": "m1",   "content": [],   "stop_reason": null, "stop_sequence": null,   "usage": {"input_tokens": 9,     "output_tokens": 1} }}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type": "text", "text": ""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a \"b\"\né"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type": "tool_use", "id": "t1", "name": "run", "input": {}}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"echo \\\"a\\\"\\nls\",\n      \"at\": 12345678901234567890123}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type": "thinking", "thinking": "", "signature": ""}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"thinking_delta","thinking":"so"}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"signature_delta","signature":"x=="}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: content_block_start
data: {"type":"content_block_start","index":3,"content_block":{"type": "redacted_thinking", "data": "r=="}}

event: content_block_stop
data: {"type":"content_block_stop","index":3}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":41}}

event: message_stop
data: {"type":"message_stop"}

"#;

#[test]
fn an_answer_with_the_three_kinds_of_block_gives_the_stream_byte_for_byte() {
    let stream = events(ANSWER.as_bytes()).expect("a message");
    assert_eq!(stream, STREAM);
}

#[test]
fn an_answer_that_is_no_message_gives_no_stream() {
    let usage = r#""usage":{"output_tokens":1}"#;
    for answer in [
        "[]".to_owned(),
        format!("{{{usage}}}"),
        format!(r#"{{"content":{{}},{usage}}}"#),
        format!(r#"{{"content":["text"],{usage}}}"#),
        format!(r#"{{"content":[{{"text":"a"}}],{usage}}}"#),
        format!(r#"{{"content":[{{"type":1}}],{usage}}}"#),
        r#"{"content":[]}"#.to_owned(),
        r#"{"content":[],"usage":{"input_tokens":1}}"#.to_owned(),
    ] {
        assert_eq!(events(answer.as_bytes()), None, "{answer}");
    }
    let answer = b"{\"content\":[],\"id\":\"\xff\",\"usage\":{\"output_tokens\":1}}";
    assert_eq!(events(answer), None, "no UTF-8");
}

#[test]
fn an_answer_that_repeats_a_member_the_maker_reads_gives_no_stream() {
    let usage = r#""usage":{"output_tokens":1}"#;
    let block = |block| format!(r#"{{"content":[{{{block}}}],{usage}}}"#);
    for answer in [
        format!(r#"{{"content":[],"usage":{{"output_tokens":2}},{usage}}}"#),
        format!(r#"{{"content":[],"us\u0061ge":{{"output_tokens":2}},{usage}}}"#),
        format!(r#"{{"content":[{{"type":"a"}}],"content":[],{usage}}}"#),
        format!(r#"{{"content":[],"stop_reason":"a","stop_reason":"b",{usage}}}"#),
        format!(r#"{{"content":[],"stop_sequence":"a","stop_sequence":null,{usage}}}"#),
        r#"{"content":[],"usage":{"output_tokens":2,"output_tokens":1}}"#.to_owned(),
        block(r#""type":"a","type":"b""#),
        block(r#""type":"text","text":"a","text":"b""#),
        block(r#""type":"tool_use","input":{"a":1},"input":{}"#),
        block(r#""type":"thinking","thinking":"a","thinking":"b","signature":"x""#),
        block(r#""type":"thinking","thinking":"a","signature":"x","signature":"y""#),
    ] {
        assert_eq!(events(answer.as_bytes()), None, "{answer}");
    }
    let named = format!(r#"{{"id":"a","id":"b","content":[],{usage}}}"#);
    let stream = events(named.as_bytes()).expect("a message");
    assert!(
        stream.contains(r#"{"id":"a","id":"b","content""#),
        "{stream}"
    );
}

#[test]
fn a_block_of_any_type_that_repeats_a_member_the_maker_reads_gives_no_stream() {
    for block in [
        r#"{"type":"text","text":"a","input":{},"input":{}}"#,
        r#"{"type":"text","text":"a","thinking":"b","thinking":"c"}"#,
        r#"{"type":"tool_use","input":{},"text":"a","text":"b"}"#,
        r#"{"type":"tool_use","input":{},"signature":"x","signature":"y"}"#,
        r#"{"type":"thinking","thinking":"a","signature":"x","text":"b","text":"c"}"#,
        r#"{"type":"redacted_thinking","data":"r","thinking":"a","thinking":"b"}"#,
        r#"{"type":"server_tool_use","input":{"q":1},"input":{}}"#,
    ] {
        let answer = format!(r#"{{"content":[{block}],"usage":{{"output_tokens":1}}}}"#);
        assert_eq!(events(answer.as_bytes()), None, "{block}");
    }
}

#[test]
fn a_text_that_is_no_text_stays_in_its_block_and_an_input_of_any_kind_is_a_delta() {
    let answer = r#"{"content":[{"type":"text","text":7},{"type":"tool_use","input":[1]}],
        "usage":{"output_tokens":1}}"#;
    let stream = events(answer.as_bytes()).expect("a message");
    let sent = stream.trim_end().split("\n\n").map(data);
    let blocks: Vec<Value> = sent.filter(|event| event.get("index").is_some()).collect();
    let (whole, empty) = (
        json!({"type": "text", "text": 7}),
        json!({"type": "tool_use", "input": {}}),
    );
    let delta = json!({"type": "input_json_delta", "partial_json": "[1]"});
    let expected = [
        json!({"type": "content_block_start", "index": 0, "content_block": whole}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block": empty}),
        json!({"type": "content_block_delta", "index": 1, "delta": delta}),
        json!({"type": "content_block_stop", "index": 1}),
    ];
    assert_eq!(blocks, expected);
}

const STOPS: [&str; 2] = ["stop_reason", "stop_sequence"];

struct Draws(InMemoryEntropy);

impl Draws {
    fn below(&self, bound: u64) -> u64 {
        self.0.next_u128() as u64 % bound
    }

    fn text(&self) -> String {
        const PARTS: [&str; 12] = [
            "a", " ", "\"", "\\", "\n", "\r\n", "\n\n", "data: ", "\u{0}", "é", "\u{2028}", "}],",
        ];
        let count = self.below(9);
        let parts = (0..count).map(|_| PARTS[self.below(PARTS.len() as u64) as usize]);
        parts.collect()
    }

    fn value(&self, depth: u64) -> Value {
        match self.below(4 + 2 * depth.min(1)) {
            0 => Value::Null,
            1 => json!(self.below(2) == 0),
            2 => json!(self.below(1 << 60)),
            3 => json!(self.text()),
            4 => (0..self.below(4)).map(|_| self.value(depth - 1)).collect(),
            _ => self.object(depth - 1),
        }
    }

    fn object(&self, depth: u64) -> Value {
        let count = self.below(4);
        let members = (0..count).map(|_| (self.text(), self.value(depth)));
        Value::Object(members.collect())
    }

    fn block(&self) -> Value {
        match self.below(7) {
            0 => json!({"type": "text", "text": self.text(), "citations": self.value(1)}),
            1 => json!({"type": "tool_use", "id": self.text(), "input": self.object(3)}),
            2 => json!({"type": "thinking", "thinking": self.text(), "signature": self.text()}),
            3 => json!({"type": "text"}),
            4 => json!({"type": "text", "text": null}),
            5 => json!({"type": "tool_use", "id": self.text()}),
            _ => {
                let (free, at) = (self.text(), self.below(3) as usize);
                let kind = ["text", "tool_use", &free][at];
                json!({"type": kind, "text": self.value(1), "input": self.value(1)})
            }
        }
    }

    fn answer(&self) -> Value {
        let content: Vec<Value> = (0..self.below(5)).map(|_| self.block()).collect();
        let mut answer = json!({
            "id": self.text(),
            "content": content,
            "usage": {"output_tokens": self.below(5000), "input_tokens": self.value(2)},
        });
        for name in STOPS {
            match self.below(3) {
                0 => {}
                1 => answer[name] = Value::Null,
                _ => answer[name] = json!(self.text()),
            }
        }
        answer
    }
}

fn data(event: &str) -> Value {
    assert!(
        !event.contains('\r'),
        "a carriage return ends a line: {event:?}"
    );
    let lines: Vec<&str> = event.split('\n').collect();
    let [name, data] = lines[..] else {
        panic!("an event of two lines: {event:?}");
    };
    let data = data.strip_prefix("data: ").expect("a line of data");
    let data: Value = serde_json::from_str(data).expect("the data is JSON");
    let kind = data["type"].as_str().expect("the event's type");
    assert_eq!(name, format!("event: {kind}"));
    data
}

fn object(value: &mut Value) -> &mut Map<String, Value> {
    value.as_object_mut().expect("an object")
}

fn folded(stream: &str) -> Value {
    let stream = stream.strip_suffix("\n\n").expect("the last event's end");
    let (mut message, mut input) = (Value::Null, String::new());
    for event in stream.split("\n\n").map(data) {
        let at = event["index"].as_u64().unwrap_or(0) as usize;
        match event["type"].as_str().expect("a type") {
            "message_start" => {
                message = event["message"].clone();
                for name in STOPS {
                    assert!(
                        message.get(name).is_none_or(Value::is_null),
                        "{name} at the start"
                    );
                }
            }
            "content_block_start" => {
                let content = message["content"].as_array_mut().expect("a list");
                assert_eq!(content.len(), at, "the block's place");
                let block = event["content_block"].clone();
                if block["type"] == "thinking"
                    && block["thinking"].is_string()
                    && block["signature"].is_string()
                {
                    let start = [&block["thinking"], &block["signature"]];
                    assert_eq!(start, ["", ""], "a thinking block's start");
                }
                content.push(block);
                input.clear();
            }
            "content_block_delta" => {
                let (block, delta) = (&mut message["content"][at], &event["delta"]);
                let kind = delta["type"].as_str().expect("the delta's type");
                let name = kind.strip_suffix("_delta").expect("a delta");
                if name == "input_json" {
                    input += delta["partial_json"].as_str().expect("a text");
                    block["input"] = serde_json::from_str(&input).expect("the input is JSON");
                } else {
                    let text = [&block[name], &delta[name]].map(|text| text.as_str());
                    block[name] = json!(text.map(|text| text.expect("a text")).concat());
                }
            }
            "content_block_stop" => {
                assert_eq!(message["content"].as_array().map(Vec::len), Some(at + 1))
            }
            "message_delta" => {
                object(&mut message).extend(event["delta"].as_object().expect("a delta").clone());
                let usage = event["usage"].as_object().expect("a usage").clone();
                object(&mut message["usage"]).extend(usage);
            }
            other => assert_eq!(other, "message_stop"),
        }
    }
    message
}

#[test]
fn folding_a_stream_gives_the_answer() {
    let seed = std::env::var("TOD_SEED").map_or(0, |text| text.parse().expect("a decimal seed"));
    let draws = Draws(InMemoryEntropy::new(seed));
    for round in 0..512 {
        let answer = draws.answer();
        let text = match draws.below(3) {
            0 => answer.to_string(),
            1 => format!("{answer:#}"),
            _ => format!("{answer:#}").replace('\n', "\r\n"),
        };
        let stream = events(text.as_bytes()).expect("a message");
        assert_eq!(folded(&stream), answer, "TOD_SEED={seed}, round {round}");
    }
}

#[test]
fn a_stop_member_is_null_at_the_start_and_answered_in_the_delta_only_where_the_answer_holds_it() {
    let forms = [None, Some("null"), Some(r#""a""#)];
    for reason in forms {
        for sequence in forms {
            let (mut answered, mut reset, mut delta) = (String::new(), String::new(), Vec::new());
            for (name, held) in [("stop_reason", reason), ("stop_sequence", sequence)] {
                let Some(held) = held else { continue };
                answered += &format!(r#""{name}":{held},"#);
                reset += &format!(r#""{name}":null,"#);
                delta.push(format!(r#""{name}":{held}"#));
            }
            let usage = |tokens: u8| format!(r#""usage":{{"output_tokens":{tokens}}}"#);
            let answer = format!(r#"{{{answered}"content":[],{}}}"#, usage(7));
            let start = format!(r#"{{{reset}"content":[],{}}}"#, usage(1));
            let start = format!(r#"{{"type":"message_start","message":{start}}}"#);
            let end = format!(r#""delta":{{{}}},{}"#, delta.join(","), usage(7));
            let end = format!(r#"{{"type":"message_delta",{end}}}"#);
            let event = |name: &str, data: &str| format!("event: {name}\ndata: {data}\n\n");
            let expected = [
                event("message_start", &start),
                event("message_delta", &end),
                event("message_stop", r#"{"type":"message_stop"}"#),
            ];
            let stream = events(answer.as_bytes()).expect("a message");
            assert_eq!(stream, expected.concat(), "{answer}");
        }
    }
}

#[test]
fn a_reader_of_the_deltas_alone_rebuilds_signed_thinking_beside_a_tool_call() {
    let answer = json!({
        "content": [
            {"type": "thinking", "thinking": "a \"b\"\né", "signature": "x+/=="},
            {"type": "thinking", "thinking": "", "signature": "y=="},
            {"type": "tool_use", "id": "t1", "name": "run", "input": {"command": "ls"}},
        ],
        "usage": {"output_tokens": 1},
    });
    let stream = events(answer.to_string().as_bytes()).expect("a message");
    let mut turn: Vec<Value> = Vec::new();
    for event in stream.trim_end().split("\n\n").map(data) {
        let Some(at) = event["index"].as_u64() else {
            continue;
        };
        if event["type"] == "content_block_start" {
            let mut block = event["content_block"].clone();
            for payload in ["thinking", "signature", "input"] {
                object(&mut block).remove(payload);
            }
            turn.push(block);
        }
        let (block, delta) = (&mut turn[at as usize], &event["delta"]);
        match delta["type"].as_str() {
            Some("thinking_delta") => block["thinking"] = delta["thinking"].clone(),
            Some("signature_delta") => block["signature"] = delta["signature"].clone(),
            Some("input_json_delta") => {
                let input = delta["partial_json"].as_str().expect("a text");
                block["input"] = serde_json::from_str(input).expect("the input is JSON");
            }
            other => assert_eq!(other, None),
        }
    }
    assert_eq!(json!(turn), answer["content"]);
}

#[test]
fn a_thinking_block_short_of_a_text_and_a_redacted_one_go_out_whole_with_no_delta() {
    for block in [
        r#"{"type":"thinking","thinking":"so"}"#,
        r#"{"type":"thinking","thinking":"so","signature":7}"#,
        r#"{"type":"thinking","signature":"x=="}"#,
        r#"{"type":"thinking","thinking":null,"signature":"x=="}"#,
        r#"{"type":"redacted_thinking","thinking":"so","signature":"x=="}"#,
    ] {
        let answer = format!(r#"{{"content":[{block}],"usage":{{"output_tokens":7}}}}"#);
        let stream = events(answer.as_bytes()).expect("a message");
        let parts: Vec<&str> = stream.split("\n\n").collect();
        let start =
            format!(r#"{{"type":"content_block_start","index":0,"content_block":{block}}}"#);
        let start = format!("event: content_block_start\ndata: {start}");
        let stop = "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}";
        assert_eq!(parts[1..3], [&*start, stop], "{block}");
        assert_eq!(
            folded(&stream)["content"][0],
            serde_json::from_str::<Value>(block).unwrap()
        );
    }
}

fn assert_folds(answer: &str) {
    let stream = events(answer.as_bytes()).expect("a message");
    let read: Value = serde_json::from_str(answer).expect("the answer is JSON");
    assert_eq!(folded(&stream), read, "{answer}");
}

#[test]
fn a_character_outside_the_basic_plane_folds_back_as_it_was_answered() {
    assert_folds(
        r#"{"content":[{"type":"text","text":"a😀b\ud83d\ude00\u00e9\/"}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"output_tokens":2}}"#,
    );
}

#[test]
fn a_block_of_another_type_that_holds_a_text_and_an_input_goes_out_whole() {
    let block = r#"{"type":"server_tool_use","id":"s","input":{"q":1},"text":"t"}"#;
    let answer = format!(r#"{{"content":[{block}],"usage":{{"output_tokens":7}}}}"#);
    let stream = events(answer.as_bytes()).expect("a message");
    let parts: Vec<&str> = stream.split("\n\n").collect();
    let start = format!(r#"{{"type":"content_block_start","index":0,"content_block":{block}}}"#);
    assert_eq!(
        parts[1],
        format!("event: content_block_start\ndata: {start}")
    );
    let stop = r#"{"type":"content_block_stop","index":0}"#;
    assert_eq!(parts[2], format!("event: content_block_stop\ndata: {stop}"));
}

#[test]
fn a_member_that_the_maker_does_not_read_folds_back_in_the_answer_and_in_its_usage() {
    assert_folds(
        r#"{"id":"m","type":"message","role":"assistant","model":"n","container":{"a":[1]},"content":[{"type":"text","text":"a"}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"input_tokens":3,"cache_read_input_tokens":4,"server_tool_use":{"web":1},"output_tokens":7,"service_tier":"standard"},"later":null}"#,
    );
}

#[test]
fn a_text_with_no_character_and_an_input_with_no_member_each_have_their_one_delta() {
    let answer = r#"{"content":[{"type":"text","text":""},{"type":"tool_use","id":"t","input":{}}],"usage":{"output_tokens":1}}"#;
    let stream = events(answer.as_bytes()).expect("a message");
    let parts: Vec<&str> = stream.split("\n\n").collect();
    let delta = |at: usize, delta: &str| {
        let data = format!(r#"{{"type":"content_block_delta","index":{at},"delta":{delta}}}"#);
        format!("event: content_block_delta\ndata: {data}")
    };
    assert_eq!(parts[2], delta(0, r#"{"type":"text_delta","text":""}"#));
    assert_eq!(
        parts[5],
        delta(1, r#"{"type":"input_json_delta","partial_json":"{}"}"#)
    );
}

#[test]
fn a_thinking_block_with_no_character_in_its_signature_or_in_both_texts_has_its_two_deltas() {
    let answer = r#"{"content":[{"type":"thinking","thinking":"so","signature":""},{"type":"thinking","thinking":"","signature":""}],"usage":{"output_tokens":1}}"#;
    let stream = events(answer.as_bytes()).expect("a message");
    let parts: Vec<&str> = stream.split("\n\n").collect();
    let delta = |at: usize, delta: &str| {
        let data = format!(r#"{{"type":"content_block_delta","index":{at},"delta":{delta}}}"#);
        format!("event: content_block_delta\ndata: {data}")
    };
    let signature = r#"{"type":"signature_delta","signature":""}"#;
    let first = [
        delta(0, r#"{"type":"thinking_delta","thinking":"so"}"#),
        delta(0, signature),
    ];
    let second = [
        delta(1, r#"{"type":"thinking_delta","thinking":""}"#),
        delta(1, signature),
    ];
    assert_eq!(parts[2..4], first);
    assert_eq!(parts[6..8], second);
}
