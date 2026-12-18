use std::path::Path;

use tod_listener_https::{Answer, Code};

use super::unavailable;

/// `answer` lists newline-terminated sink lines in file order and preserves the bytes preceding each newline.
#[must_use]
pub fn answer(sink: &Path) -> Answer {
    let Ok(bytes) = std::fs::read(sink) else {
        return unavailable();
    };
    Answer {
        code: Code::Ok,
        body: listed(&bytes),
    }
}

/// `listed` includes only newline-terminated lines.
#[must_use]
pub fn listed(sink: &[u8]) -> Vec<u8> {
    let complete = sink.len() - sink.iter().rev().take_while(|byte| **byte != b'\n').count();
    let lines = sink[..complete].split_inclusive(|byte| *byte == b'\n');
    let mut body = br#"{"v":1,"reports":["#.to_vec();
    for (at, line) in lines.enumerate() {
        if at > 0 {
            body.push(b',');
        }
        body.extend_from_slice(&line[..line.len() - 1]);
    }
    body.extend_from_slice(b"]}");
    body
}
