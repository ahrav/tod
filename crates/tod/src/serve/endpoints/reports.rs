use std::collections::BTreeMap;
use std::fs::{self, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

use serde::Serialize;
use tod_core::port_error::PortError;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{Key, Operation};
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
    let body = sink_bytes(sink).and_then(|bytes| {
        let facts = serde_json::to_vec(&facts(&bytes, store).ok()?).ok()?;
        listed(&bytes, &facts)
    });
    let Some(body) = body else {
        return unavailable();
    };
    Answer {
        code: Code::Ok,
        body,
    }
}

#[derive(Serialize)]
struct Fact<'a> {
    key: Option<&'a str>,
    at_ms: Option<u64>,
    cost_billionths: Option<u64>,
}

fn facts<'a>(sink: &'a [u8], store: &dyn RecordStore) -> Result<Vec<Fact<'a>>, PortError> {
    let ended = sink.split_inclusive(|byte| *byte == b'\n');
    let mut lines = Vec::new();
    let mut costs = BTreeMap::new();
    for line in ended.filter_map(|line| line.strip_suffix(b"\n")) {
        let read = key(line);
        let operation = match &read {
            Some((_, key)) => operation(store, key)?,
            None => None,
        };
        if let Some(operation) = &operation {
            costs.insert(operation.task, 0_u64);
        }
        lines.push((read.map(|(text, _)| text), operation));
    }
    for row in store.scan(RecordKind::TraceEntry)? {
        if let Record::TraceEntry(entry) = row.into_record()
            && let Some(sum) = costs.get_mut(&entry.task)
        {
            *sum = sum.saturating_add(entry.cost.billionths());
        }
    }
    let fact = |(key, operation): (Option<&'a str>, Option<Operation>)| Fact {
        key,
        at_ms: operation.as_ref().map(|row| row.created_at.as_millis()),
        cost_billionths: operation.and_then(|row| costs.get(&row.task).copied()),
    };
    Ok(lines.into_iter().map(fact).collect())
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

fn operation(store: &dyn RecordStore, key: &Key) -> Result<Option<Operation>, PortError> {
    let row = store.get(key)?;
    Ok(row.and_then(|row| match row.into_record() {
        Record::Operation(operation) => Some(operation),
        _ => None,
    }))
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
    let end = sink.iter().rposition(|byte| *byte == b'\n');
    let complete = end.map_or(&sink[..0], |end| &sink[..end]);
    let mut body = Vec::new();
    body.try_reserve_exact(complete.len() + facts.len() + 29)
        .ok()?;
    body.extend_from_slice(br#"{"v":1,"reports":["#);
    if end.is_some() {
        for (at, line) in complete.split(|byte| *byte == b'\n').enumerate() {
            if at > 0 {
                body.push(b',');
            }
            body.extend_from_slice(line);
        }
    }
    body.extend_from_slice(br#"],"facts":"#);
    body.extend_from_slice(facts);
    body.push(b'}');
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::listed;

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
        assert_eq!(
            torn.capacity(),
            complete.len() - 1 + facts.len() + 29,
            "no room for the tail"
        );
    }
}
