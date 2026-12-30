//! `lines` writes each `Record` as JSON followed by a newline.

use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use serde::{Deserialize, Serialize};

use super::extract::{extract, key};
use super::reports::answers;
use super::set::{Event, Part, Refusal, refusal};

const REPORTED_BYTES: usize = 32_768;

words!(Decision: New, Repeat, Quiet, None, Refused);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    pub event: String,
    pub decision: Decision,
    pub with: Option<String>,
    pub cause: Option<String>,
    pub elapsed_ms: u64,
    pub cost_billionths: u64,
}

impl Record {
    pub(super) fn unanswered(event: &Event) -> Self {
        let malformed = event.malformed;
        Self {
            event: event.case.clone(),
            decision: malformed.map_or(Decision::None, |_| Decision::Refused),
            with: None,
            cause: None,
            elapsed_ms: 0,
            cost_billionths: 0,
        }
    }
}

#[must_use]
pub fn lines(records: &[Record]) -> String {
    let text = |record| serde_json::to_string(record).expect("a record has a JSON form") + "\n";
    records.iter().map(text).collect()
}

#[must_use]
pub fn exact(events: &[Event]) -> Vec<Record> {
    answered(events, |event| event.body.clone())
}

#[must_use]
pub fn grouped(events: &[Event], evidence: &BTreeMap<String, Vec<u8>>) -> Vec<Record> {
    let group = |event: &Event| key(&extract(&event.build, &evidence[&event.case])).to_owned();
    answered(events, group)
}

fn answered(events: &[Event], group: impl Fn(&Event) -> String) -> Vec<Record> {
    let (mut by_body, mut by_group) = (BTreeMap::new(), BTreeMap::new());
    let mut records = Vec::new();
    for event in events {
        let mut record = Record::unanswered(event);
        if event.malformed.is_none() {
            let group = group(event);
            let earlier = by_body.get(&event.body).or_else(|| by_group.get(&group));
            record.with = earlier.cloned();
            record.decision = Decision::Repeat;
            by_body.entry(&event.body).or_insert(event.case.clone());
            if record.with.is_none() {
                record.decision = Decision::New;
                by_group.insert(group, event.case.clone());
            }
        }
        records.push(record);
    }
    records
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    A,
    B,
}

#[must_use]
pub fn stronger(development: &Part) -> Rule {
    let reported = |records: Vec<Record>| -> BTreeSet<_> {
        let labelled = iter::zip(&development.labels.events, records);
        let new = labelled.filter(|(_, record)| record.decision == Decision::New);
        new.filter_map(|(label, _)| label.defect.clone()).collect()
    };
    let events = &development.manifest.events;
    let by_b = reported(grouped(events, &development.evidence));
    if reported(exact(events)).is_subset(&by_b) {
        Rule::B
    } else {
        Rule::A
    }
}

impl Event {
    #[must_use]
    pub fn invariant(&self) -> Option<String> {
        let (case, failure) = (self.sim_case.as_ref()?, self.failure.as_ref()?);
        Some(format!("{case} {failure}"))
    }
}

#[derive(Serialize)]
struct Handed<'a> {
    build: &'a str,
    seed: &'a str,
    invariant: String,
    extract: String,
    reported: Vec<String>,
}

pub fn handed(part: &Part, event: &Event, document: &[u8]) -> Result<String, Refusal> {
    let mut left = REPORTED_BYTES;
    let mut reported = Vec::new();
    for answer in answers(part, document)?.iter().rev() {
        if answer.record.decision != Decision::New {
            continue;
        }
        let earlier = &part.manifest.events[answer.index];
        let extract = extract(&earlier.build, &part.evidence[&earlier.case]);
        if reported.contains(&extract) {
            continue;
        }
        let Some(rest) = left.checked_sub(extract.len()) else {
            break;
        };
        left = rest;
        reported.push(extract);
    }
    let own = event.invariant().zip(part.evidence.get(&event.case));
    let (invariant, text) = own.ok_or_else(|| refusal("no-file", &event.case))?;
    let handed = Handed {
        build: &event.build,
        seed: &event.seed,
        invariant,
        extract: extract(&event.build, text),
        reported,
    };
    Ok(serde_json::to_string(&handed).expect("five texts have a JSON form"))
}
