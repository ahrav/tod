//! `records` returns one `Record` per event in `part.manifest.events`, in manifest order, or the first `Refusal`.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::IgnoredAny;
use tod_core::ports::record_store::{Record as Row, RecordKind, RecordStore};
use tod_core::records::{AlertKind, ContentHash};

use super::arm::{Decision, Record};
use super::set::{Part, Refusal, digest, refusal, rule, shape};
use crate::eval::case::hex;

#[derive(Deserialize)]
struct Document {
    v: u64,
    reports: Vec<Line>,
    facts: Vec<Fact>,
    cutoff: Option<Cutoff>,
    next: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct Cutoff {
    lines: usize,
}

#[derive(Deserialize)]
struct Line {
    key: String,
    payload: String,
    payload_hash: Option<String>,
}

#[derive(Deserialize)]
struct Fact {
    key: String,
    at_ms: u64,
    cost_billionths: u64,
}

#[derive(Deserialize)]
struct Judgment {
    v: u64,
    delivery: Delivery,
    #[serde(flatten)]
    verdict: Verdict,
}

#[derive(Deserialize)]
struct Delivery {
    key: String,
    event: String,
    payload: String,
}

#[derive(Deserialize)]
#[serde(tag = "verdict", rename_all = "lowercase")]
enum Verdict {
    New {
        #[serde(deserialize_with = "Option::deserialize")]
        suspected_cause: Option<String>,
    },
    Repeat {
        repeats: Repeats,
    },
    Quiet,
}

#[derive(Deserialize)]
struct Repeats {
    operation: String,
}

pub(super) struct Answer {
    pub(super) index: usize,
    pub(super) record: Record,
    delivery: Delivery,
    at_ms: u64,
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let pairs = text.as_bytes().chunks(2);
    let byte = |pair| u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok();
    let bytes: Option<Vec<u8>> = pairs.map(byte).collect();
    bytes.filter(|bytes| hex(bytes) == text)
}

fn judgments(document: &Document) -> Result<Vec<(Judgment, &Fact)>, Refusal> {
    let facts = document.facts.iter().map(|fact| (&fact.key, fact));
    let mut facts: BTreeMap<_, _> = facts.collect();
    let paired = document.facts.len() == document.reports.len();
    rule(paired, "facts", "facts")?;
    let mut judged = Vec::new();
    for line in &document.reports {
        let (key, hash) = (&line.key, line.payload_hash.as_ref());
        let bytes = unhex(&line.payload).filter(|bytes| hash == Some(&digest(bytes)));
        let judgment = bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let judgment: Judgment = judgment.ok_or_else(|| refusal("judgment", key))?;
        rule(judgment.v == 1, "version", key)?;
        let fact = facts.remove(key).ok_or_else(|| refusal("facts", key))?;
        judged.push((judgment, fact));
    }
    Ok(judged)
}

pub(super) fn answers(part: &Part, text: &[u8]) -> Result<Vec<Answer>, Refusal> {
    let document: Document = shape("document", text)?;
    rule(document.v == 1, "version", "document")?;
    rule(document.next.is_none(), "page", "next")?;
    let lines = document.cutoff.as_ref().map(|cutoff| cutoff.lines);
    rule(lines == Some(document.reports.len()), "page", "cutoff")?;
    let judged = judgments(&document)?;
    let mut new = BTreeMap::new();
    for (judgment, fact) in &judged {
        if let Verdict::New { .. } = judgment.verdict {
            new.insert(&fact.key, judgment.delivery.key.clone());
        }
    }
    let mut answers: Vec<Answer> = Vec::new();
    for (judgment, fact) in judged {
        let Judgment {
            delivery, verdict, ..
        } = judgment;
        let case = &delivery.key;
        let mut events = part.manifest.events.iter();
        let index = events.position(|event| event.case == *case);
        let index = index.ok_or_else(|| refusal("unknown", case))?;
        let event = &part.manifest.events[index];
        rule(event.malformed.is_none(), "malformed", case)?;
        let frozen = event.envelope().map(|text| digest(text.as_bytes()));
        rule(frozen.as_ref() == Some(&delivery.payload), "envelope", case)?;
        let first = answers.iter().all(|answer| answer.index != index);
        rule(first, "twice", case)?;
        let mut record = Record::unanswered(event);
        record.cost_billionths = fact.cost_billionths;
        record.decision = match verdict {
            Verdict::New { suspected_cause } => {
                record.cause = suspected_cause;
                Decision::New
            }
            Verdict::Repeat { repeats } => {
                record.with = new.get(&repeats.operation).cloned();
                rule(record.with.is_some(), "repeats", case)?;
                Decision::Repeat
            }
            Verdict::Quiet => Decision::Quiet,
        };
        answers.push(Answer {
            index,
            record,
            delivery,
            at_ms: fact.at_ms,
        });
    }
    Ok(answers)
}

pub fn records(part: &Part, document: &[u8], root: &Root) -> Result<Vec<Record>, Refusal> {
    let events = part.manifest.events.iter();
    let mut records: Vec<_> = events.map(Record::unanswered).collect();
    for mut answer in answers(part, document)? {
        let case = &answer.record.event;
        let row = root.arrivals.get(&answer.delivery.event);
        let row = row.filter(|(_, payload)| *payload == answer.delivery.payload);
        let (taken_in, _) = row.ok_or_else(|| refusal("no-row", case))?;
        let elapsed = answer.at_ms.checked_sub(*taken_in);
        answer.record.elapsed_ms = elapsed.ok_or_else(|| refusal("early", case))?;
        records[answer.index] = answer.record;
    }
    Ok(records)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Root {
    pub cost_billionths: u64,
    pub capped: bool,
    pub arrivals: BTreeMap<String, (u64, String)>,
}

impl Root {
    pub fn read(store: &dyn RecordStore) -> Result<Self, Refusal> {
        let budget = ContentHash::of(AlertKind::Budget.text().as_bytes());
        let mut root = Self::default();
        for kind in [RecordKind::TraceEntry, RecordKind::Note, RecordKind::Event] {
            let rows = store.scan(kind).map_err(|error| refusal("root", error))?;
            for row in rows {
                match row.into_record() {
                    Row::TraceEntry(entry) => {
                        let sum = root.cost_billionths.checked_add(entry.cost.billionths());
                        root.cost_billionths = sum.ok_or_else(|| refusal("cost", entry.id))?;
                    }
                    Row::Note(note) => root.capped |= note.body == budget,
                    Row::Event(event) => {
                        let at_ms = event.created_at.as_millis();
                        let payload = hex(event.payload_hash.as_bytes());
                        root.arrivals.insert(event.id.to_string(), (at_ms, payload));
                    }
                    _ => {}
                }
            }
        }
        Ok(root)
    }
}
