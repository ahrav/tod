use serde_json::Value;

use super::shape::{elements, members, object, repeats, value};

const REBUILT: [&str; 4] = ["content", "stop_reason", "stop_sequence", "usage"];

#[must_use]
pub fn events(answer: &[u8]) -> Option<String> {
    let message = members(std::str::from_utf8(answer).ok()?)?;
    let usage = members(value(&message, "usage")?)?;
    if repeats(&message, &REBUILT) || repeats(&usage, &["output_tokens"]) {
        return None;
    }
    let tokens = value(&usage, "output_tokens")?;
    let blocks = elements(value(&message, "content")?)?;
    let blocks: Vec<_> = blocks.into_iter().map(block).collect::<Option<_>>()?;
    let answered = |name| value(&message, name).unwrap_or("null");
    let (reason, sequence) = (answered("stop_reason"), answered("stop_sequence"));
    let usage = object(&usage, &[("output_tokens", "1")]);
    let start = object(
        &message,
        &[
            ("content", "[]"),
            ("stop_reason", "null"),
            ("stop_sequence", "null"),
            ("usage", &usage),
        ],
    );
    let mut stream = event("message_start", &format!(r#","message":{start}"#));
    for (at, (start, delta)) in blocks.iter().enumerate() {
        let start = format!(r#","index":{at},"content_block":{start}"#);
        stream += &event("content_block_start", &start);
        if let Some(delta) = delta {
            let delta = format!(r#","index":{at},"delta":{delta}"#);
            stream += &event("content_block_delta", &delta);
        }
        stream += &event("content_block_stop", &format!(r#","index":{at}"#));
    }
    let delta = format!(r#"{{"stop_reason":{reason},"stop_sequence":{sequence}}}"#);
    let end = format!(r#","delta":{delta},"usage":{{"output_tokens":{tokens}}}"#);
    stream += &event("message_delta", &end);
    stream += &event("message_stop", "");
    Some(stream)
}

fn event(name: &str, rest: &str) -> String {
    // Spaces preserve the JSON value when replacing raw CR or LF, keeping each SSE payload on one data line.
    let rest = rest.replace(['\n', '\r'], " ");
    format!("event: {name}\ndata: {{\"type\":\"{name}\"{rest}}}\n\n")
}

fn block(text: &str) -> Option<(String, Option<String>)> {
    let members = members(text)?;
    if repeats(&members, &["type", "text", "input"]) {
        return None;
    }
    let kind: String = serde_json::from_str(value(&members, "type")?).ok()?;
    let (name, empty, delta) = match (&*kind, value(&members, "text"), value(&members, "input")) {
        ("text", Some(said), _) if said.starts_with('"') => {
            let delta = format!(r#"{{"type":"text_delta","text":{said}}}"#);
            ("text", r#""""#, delta)
        }
        ("tool_use", _, Some(input)) => {
            let input = Value::from(input);
            let delta = format!(r#"{{"type":"input_json_delta","partial_json":{input}}}"#);
            ("input", "{}", delta)
        }
        _ => return Some((text.to_owned(), None)),
    };
    Some((object(&members, &[(name, empty)]), Some(delta)))
}
