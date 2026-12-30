//! `scores` judges each record of one arm by the part's labels, and each defect by the arm's reports on its events.
//! For `Decision::New`, an earlier report of the same defect makes the score `Score::Redundant` unless the event's label
//! has `repeat_ok`.

use std::iter;

use super::arm::{Decision, Record};
use super::labels::{Defect, Labelled, Severity};
use super::set::{Event, Part, Refusal, refusal, rule};

words!(Score: False, Useful, Redundant, Right, Wrong);

words!(Outcome: Found, Late, Missed);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    pub event: &'a Event,
    pub label: &'a Labelled,
    pub defect: Option<&'a Defect>,
    pub record: &'a Record,
}

impl Row<'_> {
    pub(super) fn is_report(&self) -> bool {
        self.record.decision == Decision::New
    }

    fn score(&self, reported: bool) -> Option<Score> {
        let bare = self.defect.is_none();
        match self.record.decision {
            Decision::New if bare => Some(Score::False),
            Decision::New if !reported || self.label.repeat_ok => Some(Score::Useful),
            Decision::New => Some(Score::Redundant),
            Decision::Repeat | Decision::Quiet if bare || reported => Some(Score::Right),
            Decision::Repeat | Decision::Quiet => Some(Score::Wrong),
            Decision::None | Decision::Refused => None,
        }
    }
}

pub(super) fn rows<'a>(part: &'a Part, records: &'a [Record]) -> Result<Vec<Row<'a>>, Refusal> {
    let (events, labels) = (&part.manifest.events, &part.labels);
    let answered = records.iter().map(|record| &record.event);
    let whole = answered.eq(events.iter().map(|event| &event.case));
    rule(whole, "records", "records")?;
    let labelled = iter::zip(events, &labels.events);
    let rows = iter::zip(labelled, records).map(|((event, label), record)| Row {
        event,
        label,
        defect: labels.defects.iter().find(|defect| label.names(defect)),
        record,
    });
    Ok(rows.collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged<'a> {
    pub defect: &'a Defect,
    pub outcome: Outcome,
    pub time_ms: Option<u64>,
    pub first_report: Option<Row<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scores<'a> {
    pub rows: Vec<(Row<'a>, Option<Score>)>,
    pub defects: Vec<Judged<'a>>,
}

pub fn scores<'a>(
    part: &'a Part,
    records: &'a [Record],
    deadline_ms: u64,
) -> Result<Scores<'a>, Refusal> {
    let rows = rows(part, records)?;
    let mut defects = Vec::new();
    for defect in &part.labels.defects {
        let own = rows.iter().copied().filter(|row| row.label.names(defect));
        let own: Vec<_> = own.collect();
        let reports: Vec<_> = own.iter().copied().filter(Row::is_report).collect();
        let mut times = Vec::new();
        for row in &reports {
            let settled = row.event.at_ms.checked_add(row.record.elapsed_ms);
            let time_ms = settled.and_then(|at_ms| at_ms.checked_sub(own[0].event.at_ms));
            times.push(time_ms.ok_or_else(|| refusal("overflow", &row.event.case))?);
        }
        let time_ms = times.into_iter().min();
        let outcome = match time_ms {
            Some(time_ms) if time_ms <= deadline_ms => Outcome::Found,
            Some(_) => Outcome::Late,
            None => Outcome::Missed,
        };
        defects.push(Judged {
            defect,
            outcome,
            time_ms,
            first_report: reports.first().copied(),
        });
    }
    let scored = rows.iter().enumerate().map(|(index, row)| {
        let mut earlier = rows[..index].iter().filter(|one| one.is_report());
        let reported = earlier.any(|one| one.defect == row.defect);
        (*row, row.score(reported))
    });
    let rows = scored.collect();
    Ok(Scores { rows, defects })
}

impl<'a> Scores<'a> {
    pub(super) fn found(&self) -> impl Iterator<Item = &Judged<'a>> {
        let defects = self.defects.iter();
        defects.filter(|one| one.outcome == Outcome::Found)
    }

    #[must_use]
    pub fn recall(&self) -> usize {
        self.found().count()
    }

    #[must_use]
    pub fn critical_misses(&self, critical: &[Severity]) -> Vec<&'a Defect> {
        let unfound = |one: &&Judged<'_>| one.outcome != Outcome::Found;
        let missed = self.defects.iter().filter(unfound).map(|one| one.defect);
        let missed = missed.filter(|defect| critical.contains(&defect.severity));
        missed.collect()
    }

    #[must_use]
    pub fn new_critical_misses(&self, critical: &[Severity], rule: &Scores<'_>) -> Vec<&'a Defect> {
        let mut misses = self.critical_misses(critical);
        misses.retain(|defect| rule.found().any(|one| one.defect == *defect));
        misses
    }
}
