use std::collections::BTreeMap;
use std::time::Instant;

use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::runner::{InMemoryRunner, RunEvent};
use tod_core::ports::wiring::Ports;
use tod_core::records::{ContentHash, Key, ScopeId, TaskId};

use crate::Trace;
use crate::shelf::Shelf;
use crate::watch::Ledger;

#[must_use]
pub fn records(store: &dyn RecordStore, kind: RecordKind) -> Vec<Record> {
    let rows = store.scan(kind).expect("the store scans a kind");
    rows.into_iter().map(|row| row.into_record()).collect()
}

pub fn counted(
    store: &dyn RecordStore,
    kind: RecordKind,
    name: impl Fn(&Record) -> Option<String>,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for record in records(store, kind) {
        if let Some(name) = name(&record) {
            *counts.entry(name).or_default() += 1;
        }
    }
    counts
}

#[must_use]
pub fn payload(place: usize) -> Vec<u8> {
    format!("event {place}").into_bytes()
}

#[must_use]
pub fn place_of(store: &dyn RecordStore, task: TaskId, arrivals: usize) -> Option<usize> {
    let hashes: Vec<ContentHash> = (0..arrivals)
        .map(|place| ContentHash::of(&payload(place)))
        .collect();
    let events = records(store, RecordKind::Event).into_iter();
    let mut places = events.filter_map(|record| match record {
        Record::Event(event) if event.task == Some(task) => {
            hashes.iter().position(|hash| *hash == event.payload_hash)
        }
        _ => None,
    });
    places.next()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spent {
    pub settled: u64,
    pub holds: usize,
    pub held: u64,
}

#[must_use]
pub fn spent(store: &dyn RecordStore, scope: ScopeId) -> Spent {
    let row = store.get(&Key::Spend(scope)).expect("a read");
    match row.map(|row| row.into_record()) {
        Some(Record::Spend(spend)) => Spent {
            settled: spend.settled.billionths(),
            holds: spend.holds.len(),
            held: spend
                .holds
                .iter()
                .map(|hold| hold.amount.billionths())
                .sum(),
        },
        _ => Spent::default(),
    }
}

#[must_use]
pub fn note_texts(ports: &Ports) -> Vec<String> {
    let mut texts = Vec::new();
    for record in records(&*ports.record_store, RecordKind::Note) {
        let Record::Note(note) = record else { continue };
        let bytes = ports.blob_store.get(note.compartment, &note.body);
        let text = bytes
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        texts.push(match text {
            Some(text) if text.starts_with("tod alert") => text,
            _ => format!("a note that cites {} rows", note.sources.len()),
        });
    }
    texts.sort();
    texts
}

#[must_use]
pub fn runner_rows(runner: &InMemoryRunner, ledger: &Ledger) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut add = |name: String, more: usize| *counts.entry(name).or_default() += more;
    add("peers started".to_owned(), ledger.started.len());
    add(
        "runs with calls of two workers".to_owned(),
        ledger.shared_runs().len(),
    );
    for run in runner.runs() {
        for event in runner.log(run) {
            let name = match event {
                RunEvent::Asked(_) => "requests handed over".to_owned(),
                RunEvent::Answered(..) => "answers accepted".to_owned(),
                RunEvent::Stopped => "stop calls logged".to_owned(),
                RunEvent::Ended(cause) => format!("ended {cause:?}"),
            };
            add(name, 1);
        }
    }
    counts
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub handles: usize,
    pub faults: Vec<String>,
    pub log_len: u64,
    pub unavailable: usize,
    pub wall_ms: u64,
    pub busy_opens: u64,
    pub open_ms: u64,
    pub by_worker: Vec<usize>,
    pub commits: u64,
    pub conflicts: u64,
    pub streaks: Vec<u64>,
    pub spend_conflicts: u64,
    pub spend_streaks: Vec<u64>,
}

#[must_use]
pub fn kept(shelf: &Shelf, trace: &Trace, started: Instant) -> Kept {
    let (handles, faults) = shelf.faults();
    let (busy_opens, open_ms) = shelf.opens();
    Kept {
        handles,
        faults,
        log_len: shelf.log_len(),
        unavailable: trace.unavailable,
        wall_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        busy_opens,
        open_ms,
        by_worker: trace.by_worker.clone(),
        commits: shelf.tally().commits(),
        conflicts: shelf.tally().conflicts(),
        streaks: shelf.tally().streaks(),
        spend_conflicts: shelf.tally().spend_conflicts(),
        spend_streaks: shelf.tally().spend_streaks(),
    }
}
