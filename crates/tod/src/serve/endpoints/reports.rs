use std::collections::HashMap;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::Key;
use tod_listener_https::{Answer, Code};

use super::unavailable;

/// `admitted` identifies the sink by its device, inode, and owner UID at setup.
pub struct Sink {
    path: PathBuf,
    admitted: (u64, u64, u32),
}

impl Sink {
    #[must_use]
    pub fn new(
        layout: &crate::serve::layout::Layout,
        opened: &crate::serve::setup::Opened,
    ) -> Self {
        Self {
            path: layout.data().join(crate::serve::layout::SINK),
            admitted: opened.sink_identity,
        }
    }
}

fn private(found: &Metadata, uid: u32) -> bool {
    found.is_file() && found.nlink() == 1 && found.uid() == uid && found.mode() & 0o077 == 0
}

/// `answer` lists newline-terminated sink lines in file order and preserves the bytes preceding each newline.
#[must_use]
pub(crate) fn answer(sink: &Sink, store: &dyn RecordStore) -> Answer {
    let body = sink_bytes(sink).and_then(|bytes| listed(&bytes, &facts(&bytes, store)?));
    let Some(body) = body else {
        return unavailable();
    };
    Answer {
        code: Code::Ok,
        body,
    }
}

/// `ENTRY` bounds the byte length of an entry that `render` writes for a `key` of 64 digits, plus a comma: `at_ms`
/// and `cost_billionths` contribute up to 20 decimal digits each.
const ENTRY: usize = r#"{"key":"","at_ms":,"cost_billionths":},"#.len() + 64 + 20 + 20;

const FRAME: [&[u8]; 3] = [br#"{"v":1,"reports":["#, br#"],"facts":"#, b"}"];

fn complete(sink: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = sink.split_inclusive(|byte| *byte == b'\n');
    lines.filter_map(|line| line.strip_suffix(b"\n"))
}

fn facts(sink: &[u8], store: &dyn RecordStore) -> Option<Vec<u8>> {
    let lines = complete(sink).count();
    let mut list = Vec::new();
    let most = lines.checked_mul(ENTRY)?.checked_add(b"[]".len())?;
    list.try_reserve_exact(most).ok()?;
    list.push(b'[');
    let mut costs = HashMap::new();
    if lines > 0 {
        for row in store.scan(RecordKind::TraceEntry).ok()? {
            if let Record::TraceEntry(entry) = row.into_record() {
                let sum = if costs.len() == costs.capacity()
                    && let Some(sum) = costs.get_mut(&entry.task)
                {
                    sum
                } else {
                    costs.try_reserve(1).ok()?;
                    costs.entry(entry.task).or_insert(0_u64)
                };
                *sum = sum.saturating_add(entry.cost.billionths());
            }
        }
    }
    for (at, line) in complete(sink).enumerate() {
        if at > 0 {
            list.push(b',');
        }
        let found = key(line);
        let mut figures = None;
        if let Some((_, id)) = &found {
            let row = store.get(id).ok()?.map(Versioned::into_record);
            if let Some(Record::Operation(row)) = row {
                let cost = costs.get(&row.task).copied().unwrap_or(0);
                figures = Some((row.created_at.as_millis(), cost));
            }
        }
        render(&mut list, found.map(|(key, _)| key), figures).ok()?;
    }
    list.push(b']');
    Some(list)
}

fn render(list: &mut Vec<u8>, key: Option<&str>, figures: Option<(u64, u64)>) -> io::Result<()> {
    match (key, figures) {
        (Some(key), Some((at_ms, cost))) => write!(
            list,
            r#"{{"key":"{key}","at_ms":{at_ms},"cost_billionths":{cost}}}"#
        ),
        (Some(key), None) => write!(
            list,
            r#"{{"key":"{key}","at_ms":null,"cost_billionths":null}}"#
        ),
        (None, _) => list.write_all(br#"{"key":null,"at_ms":null,"cost_billionths":null}"#),
    }
}

fn key(line: &[u8]) -> Option<(&str, Key)> {
    let (text, rest) = line.strip_prefix(br#"{"key":""#)?.split_at_checked(64)?;
    let digits = text
        .iter()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !digits || !rest.starts_with(b"\",") {
        return None;
    }
    let text = std::str::from_utf8(text).ok()?;
    let mut id = [0; 32];
    for (at, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    let key = Key::from_bytes(RecordKind::Operation, &id).ok()?;
    Some((text, key))
}

/// `sink_bytes` reads only when the path at lookup and the descriptor after open identify the admitted file.
fn sink_bytes(sink: &Sink) -> Option<Vec<u8>> {
    let (dev, ino, uid) = sink.admitted;
    let admitted =
        |found: &Metadata| private(found, uid) && (found.dev(), found.ino()) == (dev, ino);
    let named = fs::symlink_metadata(&sink.path).ok()?;
    if !admitted(&named) {
        return None;
    }
    let mut options = OpenOptions::new();
    let mut file = options
        .read(true)
        .custom_flags(crate::serve::setup::SINK_FLAGS?)
        .open(&sink.path)
        .ok()?;
    if !admitted(&file.metadata().ok()?) {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `listed` includes only newline-terminated lines, and returns `None` where its body cannot be reserved.
#[must_use]
pub(crate) fn listed(sink: &[u8], facts: &[u8]) -> Option<Vec<u8>> {
    let end = sink.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
    let [opens, between, closes] = FRAME;
    let frame = opens.len() + between.len() + closes.len();
    let length = end.checked_add(facts.len())?.checked_add(frame)?;
    let mut body = Vec::new();
    body.try_reserve_exact(length).ok()?;
    body.extend_from_slice(opens);
    for (at, line) in complete(sink).enumerate() {
        if at > 0 {
            body.push(b',');
        }
        body.extend_from_slice(line);
    }
    body.extend_from_slice(between);
    body.extend_from_slice(facts);
    body.extend_from_slice(closes);
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::{ENTRY, listed, render};

    #[test]
    fn the_list_holds_the_complete_lines_alone() {
        let listed = |sink: &[u8]| listed(sink, b"[7]");
        let empty = br#"{"v":1,"reports":[],"facts":[7]}"#.to_vec();
        assert_eq!(listed(b""), Some(empty.clone()));
        assert_eq!(
            listed(br#"{"key":"a"}"#),
            Some(empty),
            "one line with no newline"
        );
        assert_eq!(
            listed(b"{}\n"),
            Some(br#"{"v":1,"reports":[{}],"facts":[7]}"#.to_vec())
        );
        let body = listed(b"{\"a\":1}\n{ \"b\" : 2 }\n{\"torn\"");
        assert_eq!(
            body,
            Some(br#"{"v":1,"reports":[{"a":1},{ "b" : 2 }],"facts":[7]}"#.to_vec())
        );
    }

    #[test]
    fn the_body_reserves_the_complete_lines_and_its_frame_alone() {
        let complete = b"{\"a\":1}\n{\"b\":2}\n".to_vec();
        let facts = b"[7]";
        let short = listed(&complete, facts).expect("a body");
        let torn = listed(&[&complete[..], &[b'x'; 4096][..]].concat(), facts).expect("a body");
        assert_eq!(short, torn, "the torn tail is left out");
        assert_eq!(torn.capacity(), torn.len(), "no room for the tail");
    }

    #[test]
    fn the_longest_fact_fills_its_share_of_the_reservation() {
        let digits = "f".repeat(64);
        let mut text = Vec::new();
        render(&mut text, Some(&digits), Some((u64::MAX, u64::MAX))).expect("the text");
        assert_eq!(text.len() + b",".len(), ENTRY);
    }
}
