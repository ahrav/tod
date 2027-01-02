use std::collections::BTreeMap;

use serde_json::Value;
use tod::serve::layout::{AGENT, Layout, SANDBOX};
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{ContentHash, DeliveryId, DeliveryKey, EventStatus};
use tod_core::trace::TraceLabel;

/// The build, the seed and the invariant of a bundle.
pub type Of = (&'static str, u64, &'static str);

/// The second, the third and the fourth key differ from the first in one part each.
pub const KEYS: [Of; 5] = [
    ("b;ls", 1, "i"),
    ("b;ls", u64::MAX, "i"),
    ("$(x) {build}", 1, "i"),
    ("b;ls", 1, "{seed}"),
    ("b", 5, "j"),
];

pub fn bundle(id: &str, (build, seed, invariant): Of) -> String {
    let of = format!(r#""build":"{build}","seed":{seed},"invariant":"{invariant}""#);
    format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":{{{of},"artifacts":[]}}}}"#)
}

/// Deliveries 0 to 4 hold `KEYS` on the two paths in turn and 5 to 9 hold them again, 10 holds the first key on the
/// second path, and the last is empty.
pub fn twelve(paths: [&'static str; 2]) -> Vec<(&'static str, String)> {
    let path = |at: usize| paths[(at % 5 + at / 10) % 2];
    let sent = |at: usize| (path(at), bundle(&at.to_string(), KEYS[at % 5]));
    let empty = r#"{"v":1,"feed":"dst","id":"empty","body":null}"#;
    let empty = (paths[0], empty.to_owned());
    (0..11).map(sent).chain([empty]).collect()
}

/// A delivery that no task takes.
pub const HELD: &str = r#"{"v":1,"feed":"tracker","id":"item","body":{"item":7}}"#;

/// The event of `HELD` is pending on `intake` under `key` with no task. Each other one is handled and its task done.
pub fn held(records: &dyn RecordStore, key: &str) {
    let events = super::events(records).into_iter();
    let (held, bound): (Vec<_>, Vec<_>) = events.partition(|event| event.task.is_none());
    let id = DeliveryId::new(super::source(), DeliveryKey::new(key).expect("a key"));
    let own = (EventStatus::Pending, id, ContentHash::of(HELD.as_bytes()));
    let held = (held.into_iter()).map(|one| (one.status, one.delivery_id, one.payload_hash));
    assert_eq!(held.collect::<Vec<_>>(), [own]);
    super::ended_of(records, &bound, bound.len());
}

/// Each judgment of the sink by its delivery's key. `judgments` checks the delivery's event against `records` and leaves
/// it empty, and it writes the cited delivery's key in the place of a cited operation, which has to be one of the sink.
pub fn judgments(records: &dyn RecordStore, layout: &Layout) -> BTreeMap<String, String> {
    let (mut events, lines) = (super::events(records), super::lines(layout));
    events.retain(|event| event.task.is_some());
    let value = |line: &str| serde_json::from_str::<Value>(line).expect("a judgment");
    let key = |line: &Value| line["delivery"]["key"].as_str().expect("a key").to_owned();
    let read = |(_, line): &(String, String)| {
        let (read, mut events) = (value(line), events.iter());
        let own = key(&read);
        let event = events.find(|event| event.delivery_id.key().as_str() == own);
        let event = format!(r#""event":"{}""#, event.expect("an event").id);
        assert!(line.contains(&event), "{line}");
        let line = line.replace(&event, r#""event":"""#);
        let Some(cited) = read["repeats"]["operation"].as_str() else {
            return (own, line);
        };
        let first = lines.iter().find(|(id, _)| id == cited);
        let (id, first) = first.expect("a cited operation of the sink");
        (own, line.replace(id, &key(&value(first))))
    };
    let read: BTreeMap<_, _> = lines.iter().map(read).collect();
    assert_eq!([read.len(), lines.len()], [events.len(); 2], "{lines:?}");
    read
}

/// The verdicts of `twelve`: five `new` by the rule, six `repeat` that cite the first delivery of their key, one `quiet`.
pub fn stands(judged: &BTreeMap<String, String>) {
    assert_eq!(judged.len(), 12);
    for (key, text) in judged {
        let (verdict, holds) = match key.parse::<usize>() {
            Ok(0..5) => ("new", r#","by":"rule""#.to_owned()),
            Ok(at) => ("repeat", format!(r#""operation":"{}"}}"#, at % 5)),
            Err(_) => ("quiet", r#""ground":"empty""#.to_owned()),
        };
        assert!(text.starts_with(&format!(r#"{{"verdict":"{verdict}""#)) && text.contains(&holds));
        assert_eq!(text.contains(r#""by":"#), verdict == "new", "{text}");
    }
}

/// No directory of the agent or of its jobs, no row of spend and no provider call.
pub fn unstarted(records: &dyn RecordStore, layout: &Layout) {
    let own = [layout.tod().join(AGENT), layout.data().join(SANDBOX)];
    assert!(!own.iter().any(|dir| dir.exists()), "{own:?}");
    assert_eq!(super::rows(records, RecordKind::Spend), []);
    let asks = |row: &Record| matches!(row, Record::TraceEntry(one) if one.kind == TraceLabel::Request.kind());
    let trace = super::rows(records, RecordKind::TraceEntry);
    assert!(!trace.iter().any(asks), "a provider call");
}
