use std::collections::BTreeSet;

use serde_json::Value;

use super::members::{Member, elements, members, object, readable, repeats, value, values};

const REBUILT: [&str; 4] = ["content", "stop_reason", "stop_sequence", "usage"];
const READ: [&str; 5] = ["type", "text", "input", "thinking", "signature"];
const CALL: [&str; 4] = ["type", "id", "name", "input"];
const LIMITS: [&str; 2] = ["max_tokens", "model_context_window_exceeded"];
const INCOMPLETE: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"The answer is withheld: a tool call is incomplete."}}"#;
const REPEATED: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"The answer is withheld: a tool call is repeated."}}"#;
const CUT: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"The answer is withheld: it ended at its output limit, and its last block is a tool call."}}"#;

/// `withheld` returns the error document for an answer that holds an incomplete, a repeated or a cut tool call. It
/// judges every copy of a repeated member, and each list of `content` for itself, since two readers can take different
/// copies. `None` hands the answer on and vouches for no call: an answer that is no JSON object in UTF-8 goes on
/// unjudged, and so does one that holds a `type`, `error` in each `type` it holds, and no `usage`.
#[must_use]
pub fn withheld(answer: &[u8]) -> Option<&'static str> {
    let message = readable(std::str::from_utf8(answer).ok()?);
    let error = |kind: &str| text(kind).as_deref() == Some("error");
    // `events` reads no `type` of the answer, so an error that holds a `usage` can still go out as a message's stream.
    if each(&message, "type", error) && value(&message, "usage").is_none() {
        return None;
    }
    let limit = |reason| text(reason).is_some_and(|reason| LIMITS.contains(&&*reason));
    let limited = values(&message, "stop_reason").any(limit);
    let lists = values(&message, "content").filter_map(elements);
    let found: Vec<_> = lists.filter_map(|list| fault(&list, limited)).collect();
    let order = [INCOMPLETE, REPEATED, CUT];
    order.into_iter().find(|document| found.contains(document))
}

fn fault(list: &[&str], limited: bool) -> Option<&'static str> {
    let (mut ids, mut repeated, mut last) = (BTreeSet::new(), false, false);
    for block in list.iter().map(|element| readable(element)) {
        last = values(&block, "type").any(|kind| text(kind).as_deref() == Some("tool_use"));
        if !last {
            continue;
        }
        if !complete(&block) {
            return Some(INCOMPLETE);
        }
        repeated |= repeats(&block, &CALL) || !ids.insert(value(&block, "id").and_then(text));
    }
    if repeated {
        return Some(REPEATED);
    }
    (limited && last).then_some(CUT)
}

fn complete(call: &[Member<'_>]) -> bool {
    let named = |value: &str| text(value).is_some_and(|text| !text.is_empty());
    let braced = |value: &str| value.starts_with('{');
    each(call, "id", named) && each(call, "name", named) && each(call, "input", braced)
}

fn each(members: &[Member<'_>], name: &str, fits: fn(&str) -> bool) -> bool {
    values(members, name).map(fits).min() == Some(true)
}

fn text(value: &str) -> Option<String> {
    serde_json::from_str(value).ok()
}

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
