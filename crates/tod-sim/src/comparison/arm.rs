//! `lines` writes each `Record` as JSON followed by a newline.

use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use serde::{Deserialize, Serialize};

use super::extract::{extract, key};
use super::reports::answers;
use super::set::{Event, MANIFEST, Part, PartWord, Refusal, refusal, rule};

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
    answered(events, Event::key)
}

#[must_use]
pub fn grouped(events: &[Event], evidence: &BTreeMap<String, Vec<u8>>) -> Vec<Record> {
    let group = |event: &Event| key(&extract(&event.build, &evidence[&event.case])).to_owned();
    answered(events, group)
}

fn answered<'a, K: Ord>(events: &'a [Event], group: impl Fn(&'a Event) -> K) -> Vec<Record> {
    let (mut by_bundle, mut by_group) = (BTreeMap::new(), BTreeMap::new());
    let mut records = Vec::new();
    for event in events {
        let mut record = Record::unanswered(event);
        if event.malformed.is_none() {
            let (own, group) = (event.key(), group(event));
            let earlier = by_bundle.get(&own).or_else(|| by_group.get(&group));
            record.with = earlier.cloned();
            record.decision = Decision::Repeat;
            by_bundle.entry(own).or_insert(event.case.clone());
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

pub fn stronger(development: &Part) -> Result<Rule, Refusal> {
    rule(development.manifest.part == PartWord::Dev, "part", MANIFEST)?;
    let reported = |records: Vec<Record>| -> BTreeSet<_> {
        let labelled = iter::zip(&development.labels.events, records);
        let new = labelled.filter(|(_, record)| record.decision == Decision::New);
        new.filter_map(|(label, _)| label.defect.clone()).collect()
    };
    let events = &development.manifest.events;
    let by_b = reported(grouped(events, &development.evidence));
    let within = reported(exact(events)).is_subset(&by_b);
    Ok(if within { Rule::B } else { Rule::A })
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
    let no_file = |event: &Event| refusal("no-file", &event.case);
    let extracted = |event: &Event| {
        let text = part.evidence.get(&event.case);
        let text = text.ok_or_else(|| no_file(event))?;
        Ok(extract(&event.build, text))
    };
    let answers = answers(part, document)?;
    let mut ahead = part.manifest.events.iter();
    let own = ahead.position(|one| one.case == event.case);
    let own = own.ok_or_else(|| no_file(event))?;
    for answer in &answers {
        rule(answer.index < own, "ahead", &answer.record.event)?;
    }
    let mut left = REPORTED_BYTES;
    let mut reported = Vec::new();
    for answer in answers.iter().rev() {
        if answer.record.decision != Decision::New {
            continue;
        }
        let extract = extracted(&part.manifest.events[answer.index])?;
        if reported.contains(&extract) {
            continue;
        }
        let Some(rest) = left.checked_sub(extract.len()) else {
            break;
        };
        left = rest;
        reported.push(extract);
    }
    let handed = Handed {
        build: &event.build,
        seed: &event.seed,
        invariant: event.invariant().ok_or_else(|| no_file(event))?,
        extract: extracted(event)?,
        reported,
    };
    Ok(serde_json::to_string(&handed).expect("five texts have a JSON form"))
}
