//! `lines` writes each `Record` as JSON followed by a newline.

use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use serde::Serialize;

use super::extract::key;
use super::labels::Labels;
use super::reports::answers;
use super::set::{Event, Part, Refusal, refusal};

const REPORTED: usize = 32_768;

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
        let refused = event.malformed.is_some();
        Self {
            event: event.case.clone(),
            decision: if refused {
                Decision::Refused
            } else {
                Decision::None
            },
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
pub fn grouped(part: &Part) -> Vec<Record> {
    answered(&part.manifest.events, |event| {
        key(&part.extract(event).unwrap_or_default()).to_owned()
    })
}

fn answered(events: &[Event], group: impl Fn(&Event) -> String) -> Vec<Record> {
    let (mut firsts, mut reported) = (BTreeMap::new(), BTreeMap::new());
    let mut records = Vec::new();
    for event in events {
        let mut record = Record::unanswered(event);
        if event.malformed.is_none() {
            let group = group(event);
            let earlier = firsts.get(&event.body).or_else(|| reported.get(&group));
            record.with = earlier.cloned();
            record.decision = Decision::Repeat;
            firsts.entry(&event.body).or_insert(event.case.clone());
            if record.with.is_none() {
                record.decision = Decision::New;
                reported.insert(group, event.case.clone());
            }
        }
        records.push(record);
    }
    records
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    A,
    B,
}

#[must_use]
pub fn stronger(labels: &Labels, a: &[Record], b: &[Record]) -> Rule {
    let reported = |records: &[Record]| -> BTreeSet<_> {
        let new = iter::zip(&labels.events, records)
            .filter(|(_, record)| record.decision == Decision::New);
        new.filter_map(|(label, _)| label.defect.clone()).collect()
    };
    if reported(a).is_subset(&reported(b)) {
        Rule::B
    } else {
        Rule::A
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
    let no_file = || refusal("no-file", &event.case);
    let mut left = REPORTED;
    let mut reported = Vec::new();
    for answer in answers(part, document)?.iter().rev() {
        if answer.record.decision != Decision::New {
            continue;
        }
        let extract = part.extract(&part.manifest.events[answer.index]);
        let extract = extract.unwrap_or_default();
        if reported.contains(&extract) {
            continue;
        }
        let Some(rest) = left.checked_sub(extract.len()) else {
            break;
        };
        left = rest;
        reported.push(extract);
    }
    let named = event.sim_case.as_ref().zip(event.failure.as_ref());
    let (sim_case, failure) = named.ok_or_else(no_file)?;
    let handed = Handed {
        build: &event.build,
        seed: &event.seed,
        invariant: format!("{sim_case} {failure}"),
        extract: part.extract(event).ok_or_else(no_file)?,
        reported,
    };
    Ok(serde_json::to_string(&handed).expect("five texts have a JSON form"))
}
