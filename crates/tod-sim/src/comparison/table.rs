//! `Run::lines` writes the lines of a run, and `gate` gives the first condition that keeps its reading back.

use std::collections::{BTreeMap, BTreeSet};
use std::iter;
use std::ops::Not;

use serde::{Deserialize, Serialize};

use super::arm::{Decision, Record, Rule};
use super::labels::{Made, Severity};
use super::marks::Marks;
use super::paired::{Cell, LEAST_UNITS, Paired, is_rare, ratio_holds};
use super::reports::Root;
use super::scores::{Outcome, Row, Score, Scores, scores};
use super::set::{Part, PartWord, Refusal, digest, rule, shape};

const INPUTS: &str = "inputs";
const NOT_CONCLUSIVE: &str = "not conclusive";
const NOT_RUN: &str = "not-run";
const WORDS: &str = "two passes of the agent arm, on planted defects of one simulation, through a host wrapper, \
    under the release prompt, which names neither added member, with labels and marks by model seats and review \
    minutes as a stand-in for a person's time; the reading admits a later ticket alone";
const ARMS: [&str; 6] = ["A", "B", "C", "C", "D", "D"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    v: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub ruling: Option<String>,
    pub critical: Vec<Severity>,
    pub deadline_ms: u64,
    pub budget_billionths: u64,
    pub rule: Rule,
    pub minutes: Minutes,
    pub bar: Bar,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Minutes {
    pub useful: u16,
    pub supported: u16,
    pub unsupported: u16,
    pub redundant: u16,
    pub r#false: u16,
    pub missed: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bar {
    pub ratio_per_mille: u16,
    pub on_miss: OnMiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnMiss {
    RuleWins,
    NotConclusive,
}

impl Inputs {
    pub fn read(part: &Part, text: &[u8]) -> Result<Self, Refusal> {
        let freeze = part.freeze.as_ref();
        let frozen = freeze.is_none_or(|freeze| freeze.inputs == digest(text));
        rule(frozen, "frozen", INPUTS)?;
        let inputs: Self = shape(INPUTS, text)?;
        let bytes = inputs.ruling.as_ref().map_or(1, String::len);
        let each = &inputs.minutes;
        let most = u32::from(each.unsupported) + 7 * u32::from(each.redundant);
        for (holds, word) in [
            (inputs.v == 1, "version"),
            ((1..=512).contains(&bytes), "ruling"),
            (inputs.critical.contains(&Severity::S1), "critical"),
            ((1..=1_000).contains(&inputs.bar.ratio_per_mille), "ratio"),
            (u32::from(each.missed) >= most, "missed"),
            (each.supported <= each.useful, "supported"),
            (each.useful <= each.unsupported, "useful"),
        ] {
            rule(holds, word, INPUTS)?;
        }
        Ok(inputs)
    }
}

pub type Units<'a> = BTreeMap<&'a str, i64>;

#[must_use]
pub fn review_minutes<'a>(scores: &Scores<'a>, marks: Option<&Marks>, each: &Minutes) -> Units<'a> {
    let rows = scores.rows.iter().map(|(row, _)| row);
    let reports = rows.filter(|row| row.is_report());
    let of_flake = |row: &&Row<'_>| row.label.made == Some(Made::Flake);
    let flakes = reports.clone().filter(of_flake);
    let flakes = flakes.map(|_| i64::from(each.r#false)).sum();
    let mut units = BTreeMap::from([("flake", flakes)]);
    let minutes = |(earlier, row): (usize, &Row<'_>)| match row.record.cause {
        _ if earlier > 0 => each.redundant,
        None => each.useful,
        Some(_) if marks.is_some_and(|marks| marks.supported(row)) => each.supported,
        Some(_) => each.unsupported,
    };
    for one in &scores.defects {
        let own = reports.clone().filter(|row| row.label.names(one.defect));
        let own = own.enumerate().map(minutes).map(i64::from);
        *units.entry(&one.defect.family).or_default() += match one.outcome {
            Outcome::Found => own.sum(),
            Outcome::Late | Outcome::Missed => i64::from(each.missed),
        };
    }
    units
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub is_d: bool,
    pub capped: bool,
    pub critical_miss: bool,
    pub lower_recall: bool,
    pub on_miss: OnMiss,
    pub paired: Paired,
    pub ratio_holds: bool,
}

/// The reading's words and its reason's word.
pub type Reading = (&'static str, &'static str);

#[must_use]
pub fn pass_reading(facts: &Facts) -> Reading {
    let rule_wins = facts.on_miss == OnMiss::RuleWins;
    let missed = if rule_wins { "B wins" } else { NOT_CONCLUSIVE };
    let paired = &facts.paired;
    let is_rare = |count| is_rare(count, paired.n);
    match paired.k {
        _ if facts.capped => (NOT_CONCLUSIVE, "cap"),
        _ if facts.critical_miss => (missed, "critical-miss"),
        _ if facts.lower_recall => (missed, "recall"),
        ..LEAST_UNITS => (NOT_CONCLUSIVE, "few-units"),
        _ if is_rare(paired.high) => ("B wins", "interval"),
        _ if !is_rare(paired.low) => (NOT_CONCLUSIVE, "no-side"),
        _ if !facts.ratio_holds => (NOT_CONCLUSIVE, "bar-missed"),
        _ if facts.is_d => ("D wins", "bar"),
        _ => (NOT_CONCLUSIVE, NOT_RUN),
    }
}

#[must_use]
pub fn run_reading(passes: [Option<Reading>; 2]) -> Reading {
    match passes {
        [Some(one), Some(two)] if one == two && one.0 == NOT_CONCLUSIVE => one,
        [Some(one), Some(two)] if one.0 == two.0 && one.0 != NOT_CONCLUSIVE => (one.0, "both"),
        [Some(_), Some(_)] => (NOT_CONCLUSIVE, "passes-differ"),
        _ => (NOT_CONCLUSIVE, NOT_RUN),
    }
}

#[must_use]
pub fn nearest_rank(mut times: Vec<u64>) -> Cell<u64> {
    times.sort_unstable();
    let ahead = (95 * times.len()).div_ceil(100).checked_sub(1);
    Cell::or(ahead.map(|ahead| times[ahead]), "none")
}

#[must_use]
pub fn gate(part: &Part, inputs: Option<&Inputs>, rule: Rule, ran: bool) -> Option<&'static str> {
    match inputs.filter(|inputs| inputs.ruling.is_some()) {
        _ if part.manifest.part == PartWord::Dev => Some("dev-part"),
        None => Some("no-ruling"),
        Some(inputs) if inputs.rule != rule => Some("rule"),
        Some(_) if !ran => Some("no-arm"),
        Some(_) => None,
    }
}

#[derive(Serialize)]
struct PartLine<'a> {
    part: PartWord,
    digest: &'a str,
    events: usize,
    defects: usize,
    families: usize,
    units: usize,
}

#[derive(Serialize)]
struct RowLine<'a, T> {
    arm: &'a str,
    pass: Option<usize>,
    figures: Cell<&'a T>,
}

#[derive(Serialize)]
struct Figures {
    defects: usize,
    found: usize,
    late: usize,
    missed: usize,
    accepted: Cell<usize>,
    critical_misses: usize,
    useful: usize,
    redundant: usize,
    r#false: usize,
    supported: usize,
    unsupported: usize,
    minutes: i64,
    times: usize,
    p95_ms: Cell<u64>,
    right_ahead: usize,
    right_behind: usize,
    wrong_ahead: usize,
    wrong_behind: usize,
    none: usize,
}

#[derive(Serialize)]
struct Cost {
    spend_billionths: u64,
    budget_billionths: u64,
    #[serde(skip_serializing_if = "Not::not")]
    over: bool,
    accepted: usize,
    quotient_billionths: Cell<u64>,
}

#[derive(Serialize)]
struct PairLine {
    arm: &'static str,
    pass: usize,
    rule: Rule,
    #[serde(flatten)]
    paired: Paired,
    ratio_holds: bool,
}

#[derive(Serialize)]
struct ReadingLine<'a> {
    rule: Rule,
    passes: [Cell<Reading>; 2],
    run: Reading,
    part: &'a str,
    rubric: &'a str,
    inputs: &'a str,
    marks: &'a str,
    words: &'a str,
}

fn line(held: &impl Serialize) -> String {
    serde_json::to_string(held).expect("a line has a JSON form") + "\n"
}

#[must_use]
pub fn part_line(part: &Part) -> String {
    let defects = &part.labels.defects;
    let families: BTreeSet<_> = defects.iter().map(|defect| &defect.family).collect();
    line(&PartLine {
        part: part.manifest.part,
        digest: &part.digest,
        events: part.manifest.events.len(),
        defects: defects.len(),
        families: families.len(),
        units: families.len() + 1,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub records: Vec<Record>,
    pub root: Root,
}

struct Judged<'a> {
    root: &'a Root,
    scores: Scores<'a>,
    units: Units<'a>,
    figures: Figures,
    cost: Cost,
}

pub struct Run<'a> {
    pub part: &'a Part,
    pub rule: Rule,
    pub inputs: &'a Inputs,
    pub arms: &'a [Option<Pass>; 6],
    pub marks: Option<(&'a Marks, &'a [u8])>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    pub public: String,
    pub private: String,
}

impl Run<'_> {
    fn judged<'a>(&'a self, Pass { records, root }: &'a Pass) -> Result<Judged<'a>, Refusal> {
        let Self { part, inputs, .. } = self;
        let marks = self.marks.map(|(marks, _)| marks);
        let scores = scores(part, records, inputs.deadline_ms)?;
        let units = review_minutes(&scores, marks, &inputs.minutes);
        let Scores { rows, defects } = &scores;
        let outcome = |word| defects.iter().filter(|one| one.outcome == word).count();
        let score = |word| rows.iter().filter(move |(_, score)| *score == Some(word));
        let shift_ms = part.manifest.shift_ms.unwrap_or(u64::MAX);
        let is_ahead = |row: &Row<'_>| row.event.at_ms < shift_ms;
        let ahead = |word| score(word).filter(|(row, _)| is_ahead(row)).count();
        let causes = rows.iter().filter(|(row, _)| row.record.cause.is_some());
        let causes = causes.map(|(row, _)| marks.is_some_and(|marks| marks.supported(row)));
        let unanswered = |row: &Row<'_>| row.record.decision == Decision::None;
        let times: Vec<u64> = defects.iter().filter_map(|one| one.time_ms).collect();
        let accepted = marks.map(|marks| marks.accepted(&scores));
        let (spend, counted) = (root.cost_billionths, accepted.unwrap_or_default());
        let quotient = (counted > 0).then(|| spend.div_ceil(counted as u64));
        Ok(Judged {
            root,
            figures: Figures {
                defects: defects.len(),
                found: outcome(Outcome::Found),
                late: outcome(Outcome::Late),
                missed: outcome(Outcome::Missed),
                accepted: Cell::or(accepted, "none"),
                critical_misses: scores.critical_misses(&inputs.critical).len(),
                useful: score(Score::Useful).count(),
                redundant: score(Score::Redundant).count(),
                r#false: score(Score::False).count(),
                supported: causes.clone().filter(|supported| *supported).count(),
                unsupported: causes.filter(|supported| !supported).count(),
                minutes: units.values().sum(),
                times: times.len(),
                p95_ms: nearest_rank(times),
                right_ahead: ahead(Score::Right),
                right_behind: score(Score::Right).count() - ahead(Score::Right),
                wrong_ahead: ahead(Score::Wrong),
                wrong_behind: score(Score::Wrong).count() - ahead(Score::Wrong),
                none: rows.iter().filter(|(row, _)| unanswered(row)).count(),
            },
            cost: Cost {
                spend_billionths: spend,
                budget_billionths: inputs.budget_billionths,
                over: spend > inputs.budget_billionths,
                accepted: counted,
                quotient_billionths: Cell::or(quotient, "undefined"),
            },
            scores,
            units,
        })
    }

    fn facts(&self, rule: &Judged<'_>, own: &Judged<'_>, is_d: bool) -> Result<Facts, Refusal> {
        let (critical, bar) = (&self.inputs.critical, &self.inputs.bar);
        let units = iter::zip(rule.units.values(), own.units.values());
        let differences: Vec<i64> = units.map(|(rule, own)| rule - own).collect();
        let critical_misses = own.scores.new_critical_misses(critical, &rule.scores);
        let minutes = [own, rule].map(|judged| judged.figures.minutes);
        Ok(Facts {
            is_d,
            capped: own.root.capped,
            critical_miss: !critical_misses.is_empty(),
            lower_recall: own.figures.found < rule.figures.found,
            on_miss: bar.on_miss,
            paired: Paired::new(&differences)?,
            ratio_holds: ratio_holds(bar.ratio_per_mille, minutes),
        })
    }

    pub fn lines(&self) -> Result<Lines, Refusal> {
        let ran = |from: usize| self.arms[from..].iter().any(Option::is_some);
        let word = gate(self.part, Some(self.inputs), self.rule, ran(2));
        let mut lines = Lines::default();
        lines.public += &part_line(self.part);
        let shown = if self.marks.is_some() { 6 } else { 2 };
        let mut judged = Vec::new();
        for (nth, (arm, own)) in iter::zip(ARMS, self.arms).enumerate().take(shown) {
            let pass = (nth >= 2).then_some(nth % 2 + 1);
            let own = own.as_ref().map(|own| self.judged(own)).transpose()?;
            let figures = Cell::or(own.as_ref().map(|own| &own.figures), NOT_RUN);
            lines.public += &line(&RowLine { arm, pass, figures });
            if pass.is_some() {
                let figures = Cell::or(own.as_ref().map(|own| &own.cost), NOT_RUN);
                lines.private += &line(&RowLine { arm, pass, figures });
            }
            judged.push(own);
        }

        let mut readings = [None; 2];
        let first = if ran(4) { 4 } else { 2 };
        for (nth, own) in judged.iter().enumerate().skip(first).take(2) {
            if let (Some(rule), Some(own)) = (&judged[self.rule as usize], own) {
                let facts = self.facts(rule, own, first == 4)?;
                lines.public += &line(&PairLine {
                    arm: ARMS[nth],
                    pass: nth % 2 + 1,
                    rule: self.rule,
                    paired: facts.paired,
                    ratio_holds: facts.ratio_holds,
                });
                readings[nth % 2] = Some(pass_reading(&facts));
            }
        }
        if let Some(word) = word {
            lines.public += &format!("none {word}\n");
        } else if let (Some(freeze), Some((_, marks))) = (&self.part.freeze, self.marks) {
            lines.public += &line(&ReadingLine {
                rule: self.rule,
                passes: readings.map(|reading| Cell::or(reading, NOT_RUN)),
                run: run_reading(readings),
                part: &freeze.part,
                rubric: &freeze.rubric,
                inputs: &freeze.inputs,
                marks: &digest(marks),
                words: WORDS,
            });
        }
        Ok(lines)
    }
}
