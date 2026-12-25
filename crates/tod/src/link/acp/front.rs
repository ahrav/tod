use std::io::Write;

use serde_json::{Map, Value};

use super::line;
use crate::link::TurnEnd;

pub(super) struct Failed;

/// `Open` names the request that awaits its response. The discriminant is the request's id.
#[derive(Clone, Copy)]
enum Open {
    Initialize = 0,
    Session = 1,
    Prompt = 2,
}

pub(super) struct Front<'a> {
    open: Open,
    cwd: &'a str,
    prompt: &'a str,
}

impl<'a> Front<'a> {
    pub(super) fn start(
        cwd: &'a str,
        prompt: &'a str,
        output: &mut impl Write,
    ) -> Result<Self, Failed> {
        let params = concat!(
            r#"{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"#,
            r#""terminal":false,"auth":{"terminal":false}},"clientInfo":{"name":"tod","version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""}}"#,
        );
        let open = request(Open::Initialize, "initialize", params, output)?;
        Ok(Self { open, cwd, prompt })
    }

    /// `Ok(Some(end))` signals that the prompt's response ended the turn; `Ok(None)` signals that the turn continues.
    /// `step` treats a `null` id as absent. For requests with a non-null id, `step` accepts an `i64` or a string and
    /// returns `Err(Failed)` for other values.
    pub(super) fn step(
        &mut self,
        mut line: Vec<u8>,
        output: &mut impl Write,
    ) -> Result<Option<TurnEnd>, Failed> {
        unsign_zeros(&mut line);
        let Ok(Value::Object(message)) = serde_json::from_slice(&line) else {
            return Err(Failed);
        };
        let id = message.get("id").filter(|id| !id.is_null());
        match (message.get("method"), id) {
            (Some(Value::String(_)), None) => Ok(None),
            (Some(Value::String(method)), Some(id)) if id.is_i64() || id.is_string() => {
                let answer = answer(method, message.get("params"));
                send(
                    output,
                    &format!(r#"{{"jsonrpc":"2.0","id":{id},{answer}}}"#),
                )?;
                Ok(None)
            }
            (None, Some(id)) if id.as_i64() == Some(self.open as i64) => {
                self.response(&message, output)
            }
            (None, Some(_)) => Ok(None),
            _ => Err(Failed),
        }
    }

    fn response(
        &mut self,
        message: &Map<String, Value>,
        output: &mut impl Write,
    ) -> Result<Option<TurnEnd>, Failed> {
        if message.contains_key("error") {
            return Err(Failed);
        }
        let result = message.get("result").ok_or(Failed)?;
        let text = |member: &str| result.get(member).and_then(Value::as_str).ok_or(Failed);
        match self.open {
            Open::Initialize => {
                if result.get("protocolVersion").and_then(Value::as_i64) != Some(1) {
                    return Err(Failed);
                }
                let params = format!(r#"{{"cwd":{},"mcpServers":[]}}"#, quoted(self.cwd));
                self.open = request(Open::Session, "session/new", &params, output)?;
            }
            Open::Session => {
                let params = format!(
                    r#"{{"sessionId":{},"prompt":[{{"type":"text","text":{}}}]}}"#,
                    quoted(text("sessionId")?),
                    quoted(self.prompt),
                );
                self.open = request(Open::Prompt, "session/prompt", &params, output)?;
            }
            Open::Prompt => {
                let end = match text("stopReason")? {
                    "end_turn" => TurnEnd::EndTurn,
                    "max_tokens" => TurnEnd::MaxTokens,
                    "max_turn_requests" => TurnEnd::MaxTurnRequests,
                    "refusal" => TurnEnd::Refusal,
                    "cancelled" => TurnEnd::Cancelled,
                    _ => return Err(Failed),
                };
                return Ok(Some(end));
            }
        }
        Ok(None)
    }
}

/// `unsign_zeros` replaces the minus sign in integer `-0` tokens with a space when another byte follows, so
/// `serde_json` parses them as integer zero rather than floating-point zero.
fn unsign_zeros(line: &mut [u8]) {
    let (mut in_string, mut escaped, mut last) = (false, false, b' ');
    for at in 0..line.len() {
        let byte = line[at];
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = in_string,
            b'"' => in_string = !in_string,
            b'-' if !in_string && !matches!(last, b'e' | b'E') => {
                if let [b'0', behind, ..] = line[at + 1..]
                    && !matches!(behind, b'0'..=b'9' | b'.' | b'e' | b'E')
                {
                    line[at] = b' ';
                }
            }
            _ => {}
        }
        last = byte;
    }
}

fn request(
    open: Open,
    method: &str,
    params: &str,
    output: &mut impl Write,
) -> Result<Open, Failed> {
    let id = open as u8;
    let line = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#);
    send(output, &line)?;
    Ok(open)
}

fn send(output: &mut impl Write, line: &str) -> Result<(), Failed> {
    line::write(output, line).map_err(|_| Failed)
}

fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// `answer` returns the JSON-RPC reply's `result` or `error` member.
fn answer(method: &str, params: Option<&Value>) -> String {
    if method != "session/request_permission" {
        return r#""error":{"code":-32601,"message":"Method not found"}"#.to_owned();
    }
    let Some(options) = params.and_then(options) else {
        return r#""error":{"code":-32602,"message":"Invalid params"}"#.to_owned();
    };
    let first = |wanted: &str| options.iter().find(|(_, kind)| *kind == wanted);
    match first("reject_once").or_else(|| first("reject_always")) {
        Some((id, _)) => format!(
            r#""result":{{"outcome":{{"outcome":"selected","optionId":{}}}}}"#,
            quoted(id)
        ),
        None => r#""result":{"outcome":{"outcome":"cancelled"}}"#.to_owned(),
    }
}

fn options(params: &Value) -> Option<Vec<(&str, &str)>> {
    let entries = params.get("options")?.as_array()?.iter();
    entries
        .map(|entry| {
            let (id, kind) = (entry.get("optionId")?, entry.get("kind")?);
            Some((id.as_str()?, kind.as_str()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::unsign_zeros;

    #[test]
    fn a_minus_ahead_of_an_integer_zero_alone_becomes_a_space() {
        for (written, expected) in [
            (r#"{"id":-0}"#, r#"{"id": 0}"#),
            ("[-0,-0]\n", "[ 0, 0]\n"),
            ("[-0.5,-0e1,-0E1,-00,-10]", "[-0.5,-0e1,-0E1,-00,-10]"),
            ("[1e-0,1E-0]", "[1e-0,1E-0]"),
            (r#"["-0","\"-0","\\",-0]"#, r#"["-0","\"-0","\\", 0]"#),
        ] {
            let mut line = written.as_bytes().to_vec();
            unsign_zeros(&mut line);
            assert_eq!(line, expected.as_bytes(), "{written}");
        }
    }
}
