use serde_json::Value;

use super::members::{elements, members, object, repeats, value};

const REBUILT: [&str; 4] = ["content", "stop_reason", "stop_sequence", "usage"];
const READ: [&str; 5] = ["type", "text", "input", "thinking", "signature"];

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
    let usage = object(&usage, &[("output_tokens", "1")]);
    let mut fields = Vec::with_capacity(REBUILT.len());
    fields.extend([("content", "[]"), ("usage", usage.as_str())]);
    let mut delta = String::new();
    for name in ["stop_reason", "stop_sequence"] {
        if let Some(answered) = value(&message, name) {
            if !delta.is_empty() {
                delta.push(',');
            }
            delta.extend(["\"", name, "\":", answered]);
            fields.push((name, "null"));
        }
    }
    let start = object(&message, &fields);
    let mut stream = event("message_start", &format!(r#","message":{start}"#));
    for (at, (start, deltas)) in blocks.iter().enumerate() {
        let start = format!(r#","index":{at},"content_block":{start}"#);
        stream += &event("content_block_start", &start);
        for delta in deltas {
            let delta = format!(r#","index":{at},"delta":{delta}"#);
            stream += &event("content_block_delta", &delta);
        }
        stream += &event("content_block_stop", &format!(r#","index":{at}"#));
    }
    let end = format!(r#","delta":{{{delta}}},"usage":{{"output_tokens":{tokens}}}"#);
    stream += &event("message_delta", &end);
    stream += &event("message_stop", "");
    Some(stream)
}

fn event(name: &str, rest: &str) -> String {
    // Spaces preserve the JSON value when replacing raw CR or LF, keeping each SSE payload on one data line.
    let rest = rest.replace(['\n', '\r'], " ");
    format!("event: {name}\ndata: {{\"type\":\"{name}\"{rest}}}\n\n")
}

fn block(text: &str) -> Option<(String, Vec<String>)> {
    let members = members(text)?;
    if repeats(&members, &READ) {
        return None;
    }
    let kind: String = serde_json::from_str(value(&members, "type")?).ok()?;
    let said = |name| value(&members, name).filter(|value| value.starts_with('"'));
    let signed = said("thinking").zip(said("signature"));
    let (empty, deltas) = match (&*kind, said("text"), value(&members, "input"), signed) {
        ("text", Some(said), ..) => {
            let delta = format!(r#"{{"type":"text_delta","text":{said}}}"#);
            (vec![("text", r#""""#)], vec![delta])
        }
        ("tool_use", _, Some(input), _) => {
            let input = Value::from(input);
            let delta = format!(r#"{{"type":"input_json_delta","partial_json":{input}}}"#);
            (vec![("input", "{}")], vec![delta])
        }
        ("thinking", .., Some((thinking, signature))) => (
            vec![("thinking", r#""""#), ("signature", r#""""#)],
            vec![
                format!(r#"{{"type":"thinking_delta","thinking":{thinking}}}"#),
                format!(r#"{{"type":"signature_delta","signature":{signature}}}"#),
            ],
        ),
        _ => return Some((text.to_owned(), Vec::new())),
    };
    Some((object(&members, &empty), deltas))
}
