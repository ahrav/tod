//! `Run::lines` writes the lines of a run, and `gate` gives the first condition that keeps its reading back.
//! See `docs/decisions/697-the-comparison-prints-one-table-and-reads-it-behind-a-gate.md` for the decision on the
//! comparison table and its reading gate.

use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use serde::{Deserialize, Serialize};

use super::arm::{Decision, Record, Rule, exact, grouped, stronger};
use super::labels::{Made, Severity};
use super::marks::{Export, Marks, export};
use super::paired::{Cell, LEAST_UNITS, Paired, is_rare, ratio_holds};
use super::reports::Root;
use super::scores::{Outcome, Row, Score, Scores, scores};
use super::set::{Freeze, Part, PartWord, Refusal, digest, refusal, rule, shape};

const INPUTS: &str = "inputs";
const NOT_CONCLUSIVE: &str = "not conclusive";
const NOT_RUN: &str = "not-run";
const WORDS: &str = "two passes of the agent arm, on planted defects of one simulation, through a host wrapper, \
    under the release prompt, which names neither added member, with labels and marks by model seats and review \
    minutes as a stand-in for a person's time; the reading admits a later ticket alone";
const ARMS: [(&str, usize); 6] = [("A", 0), ("B", 0), ("C", 1), ("C", 2), ("D", 1), ("D", 2)];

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
        let frozen = |freeze: &Freeze| freeze.inputs == digest(text);
        rule(part.freeze.as_ref().is_some_and(frozen), "frozen", INPUTS)?;
        let inputs: Self = shape(INPUTS, text)?;
        let sized = |text: &String| (1..=512).contains(&text.len());
        let (each, bar) = (&inputs.minutes, &inputs.bar);
        let most = u32::from(each.unsupported) + 7 * u32::from(each.redundant);
        rule(inputs.v == 1, "version", INPUTS)?;
        rule(inputs.ruling.as_ref().is_none_or(sized), "ruling", INPUTS)?;
        rule(inputs.critical.contains(&Severity::S1), "critical", INPUTS)?;
        rule((1..=1_000).contains(&bar.ratio_per_mille), "ratio", INPUTS)?;
        rule(u32::from(each.missed) >= most, "missed", INPUTS)?;
        rule(each.supported <= each.useful, "supported", INPUTS)?;
        rule(each.useful <= each.unsupported, "useful", INPUTS)?;
        Ok(inputs)
    }
}

pub type Units<'a> = BTreeMap<&'a str, i64>;

/// For each found defect, the second and subsequent reports naming that defect add `each.redundant` apiece to its
/// family total, regardless of `cause`.
pub fn review_minutes<'a>(scores: &Scores<'a>, marks: Option<&Marks>, each: &Minutes) -> Units<'a> {
    let rows = scores.rows.iter().map(|(row, _)| row);
    let reports = rows.filter(|row| row.is_report());
    let of_flake = |row: &&Row<'_>| row.label.made == Some(Made::Flake);
    let flakes = reports.clone().filter(of_flake).count() as i64;
    let mut units = BTreeMap::from([("flake", flakes * i64::from(each.r#false))]);
    let first = |row: &Row<'_>| match marks.and_then(|marks| marks.supported(row)) {
        None => i64::from(each.useful),
        Some(true) => i64::from(each.supported),
        Some(false) => i64::from(each.unsupported),
    };
    for one in &scores.defects {
        let own = reports.clone().filter(|row| row.label.names(one.defect));
        let later = own.skip(1).count() as i64 * i64::from(each.redundant);
        *units.entry(&one.defect.family).or_default() += match one.outcome {
            Outcome::Found => one.first_report.as_ref().map_or(0, first) + later,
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

pub fn pass_reading(facts: &Facts) -> Reading {
    let rule_wins = facts.on_miss == OnMiss::RuleWins;
    let missed = if rule_wins { "B wins" } else { NOT_CONCLUSIVE };
    let paired = &facts.paired;
    match paired.k {
        _ if facts.capped => (NOT_CONCLUSIVE, "cap"),
        _ if facts.critical_miss => (missed, "critical-miss"),
        _ if facts.lower_recall => (missed, "recall"),
        ..LEAST_UNITS => (NOT_CONCLUSIVE, "few-units"),
        _ if is_rare(paired.high, paired.n) => ("B wins", "interval"),
        _ if !is_rare(paired.low, paired.n) => (NOT_CONCLUSIVE, "no-side"),
        _ if !facts.ratio_holds => (NOT_CONCLUSIVE, "bar-missed"),
        _ if facts.is_d => ("D wins", "bar"),
        _ => (NOT_CONCLUSIVE, NOT_RUN),
    }
}

pub fn run_reading(passes: [Option<Reading>; 2]) -> Reading {
    match passes {
        [Some(one), Some(two)] if one == two && one.0 == NOT_CONCLUSIVE => one,
        [Some(one), Some(two)] if one.0 == two.0 && one.0 != NOT_CONCLUSIVE => (one.0, "both"),
        [Some(_), Some(_)] => (NOT_CONCLUSIVE, "passes-differ"),
        _ => (NOT_CONCLUSIVE, NOT_RUN),
    }
}

pub fn nearest_rank(mut times: Vec<u64>) -> Cell<u64> {
    times.sort_unstable();
    let ahead = (95 * times.len()).div_ceil(100).checked_sub(1);
    Cell::or(ahead.map(|ahead| times[ahead]), "none")
}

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
    defects: Cell<usize>,
    found: Cell<usize>,
    late: Cell<usize>,
    missed: Cell<usize>,
    accepted: Cell<usize>,
    critical_misses: Cell<usize>,
    useful: Cell<usize>,
    redundant: Cell<usize>,
    r#false: Cell<usize>,
    supported: Cell<usize>,
    unsupported: Cell<usize>,
    minutes: Cell<i64>,
    times: Cell<usize>,
    p95_ms: Cell<u64>,
    right_ahead: Cell<usize>,
    right_behind: Cell<usize>,
    wrong_ahead: Cell<usize>,
    wrong_behind: Cell<usize>,
    none: Cell<usize>,
}

#[derive(Serialize)]
struct Cost {
    spend_billionths: Cell<u64>,
    budget_billionths: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    over: Option<Cell<bool>>,
    accepted: Cell<usize>,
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

struct Tally<'a> {
    root: &'a Root,
    scores: Scores<'a>,
    units: Units<'a>,
    figures: Figures,
    cost: Cost,
}

pub struct Run<'a> {
    part: &'a Part,
    inputs: Inputs,
    rule: Rule,
    arms: Vec<Option<Pass>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    pub public: String,
    pub private: String,
}

impl<'a> Run<'a> {
    /// `passes` contains C1, C2, D1, and D2 in order. `new` computes the A and B records from `part`.
    pub fn new(
        dev: &Part,
        part: &'a Part,
        inputs: &[u8],
        passes: [Option<Pass>; 4],
    ) -> Result<Self, Refusal> {
        let rule = stronger(dev)?;
        let inputs = Inputs::read(part, inputs)?;
        let events = &part.manifest.events;
        let rules = [exact(events), grouped(events, &part.evidence)];
        let rules = rules.map(|records| (records, Root::default()));
        let rules = rules.map(|(records, root)| Some(Pass { records, root }));
        Ok(Self {
            part,
            inputs,
            rule,
            arms: rules.into_iter().chain(passes).collect(),
        })
    }

    pub fn export(&self) -> Result<Export<'_>, Refusal> {
        let arms = self.arms.iter().flatten().map(|pass| &*pass.records);
        export(self.part, &arms.collect::<Vec<_>>())
    }

    fn tally<'b>(
        &'b self,
        marks: Option<&Marks>,
        pass: &'b Pass,
        is_kept: bool,
    ) -> Result<Tally<'b>, Refusal> {
        let (Self { part, inputs, .. }, Pass { records, root }) = (self, pass);
        let scores = scores(part, records, inputs.deadline_ms)?;
        let units = review_minutes(&scores, marks, &inputs.minutes);
        let Scores { rows, defects } = &scores;
        let outcome = |word| defects.iter().filter(|one| one.outcome == word).count();
        let score = |word| rows.iter().filter(move |(_, score)| *score == Some(word));
        let shift_ms = part.manifest.shift_ms.unwrap_or(u64::MAX);
        let is_ahead = |row: &Row<'_>| row.event.at_ms < shift_ms;
        let ahead = |word| score(word).filter(|(row, _)| is_ahead(row)).count();
        let reports = rows.iter().filter(|(row, _)| row.is_report());
        let causes = reports.filter_map(|(row, _)| marks?.supported(row));
        let unanswered = |row: &Row<'_>| row.record.decision == Decision::None;
        let times: Vec<u64> = defects.iter().filter_map(|one| one.time_ms).collect();
        let accepted = marks.map(|marks| marks.accepted(&scores));
        let (spend, counted) = (root.cost_billionths, accepted.unwrap_or_default());
        let quotient = (counted > 0).then(|| spend.div_ceil(counted as u64));
        let is_over = spend > inputs.budget_billionths;
        let told = |count: usize| Cell::Held(count).unless(is_kept);
        Ok(Tally {
            root,
            figures: Figures {
                defects: told(defects.len()),
                found: told(scores.recall()),
                late: told(outcome(Outcome::Late)),
                missed: told(outcome(Outcome::Missed)),
                accepted: Cell::or(accepted, "none").unless(is_kept),
                critical_misses: told(scores.critical_misses(&inputs.critical).len()),
                useful: told(score(Score::Useful).count()),
                redundant: told(score(Score::Redundant).count()),
                r#false: told(score(Score::False).count()),
                supported: told(causes.clone().filter(|supported| *supported).count()),
                unsupported: told(causes.filter(|supported| !supported).count()),
                minutes: Cell::Held(units.values().sum()).unless(is_kept),
                times: told(times.len()),
                p95_ms: nearest_rank(times).unless(is_kept),
                right_ahead: told(ahead(Score::Right)),
                right_behind: told(score(Score::Right).count() - ahead(Score::Right)),
                wrong_ahead: told(ahead(Score::Wrong)),
                wrong_behind: told(score(Score::Wrong).count() - ahead(Score::Wrong)),
                none: told(rows.iter().filter(|(row, _)| unanswered(row)).count()),
            },
            cost: Cost {
                spend_billionths: Cell::Held(spend).unless(is_kept),
                budget_billionths: inputs.budget_billionths,
                over: (is_kept || is_over).then(|| Cell::Held(true).unless(is_kept)),
                accepted: told(counted),
                quotient_billionths: Cell::or(quotient, "undefined").unless(is_kept),
            },
            scores,
            units,
        })
    }

    fn facts(&self, of_rule: &Tally<'_>, own: &Tally<'_>, is_d: bool) -> Result<Facts, Refusal> {
        let (critical, bar) = (&self.inputs.critical, &self.inputs.bar);
        let units = of_rule.units.iter();
        let differences = units.map(|(unit, rule)| i32::try_from(rule - own.units[unit]));
        let differences: Result<Vec<_>, _> = differences.collect();
        let differences = differences.map_err(|_| refusal("overflow", "minutes"))?;
        let critical_misses = own.scores.new_critical_misses(critical, &of_rule.scores);
        let minutes = [own, of_rule].map(|tally| tally.units.values().sum());
        Ok(Facts {
            is_d,
            capped: own.root.capped,
            critical_miss: !critical_misses.is_empty(),
            lower_recall: own.scores.recall() < of_rule.scores.recall(),
            on_miss: bar.on_miss,
            paired: Paired::new(&differences)?,
            ratio_holds: ratio_holds(bar.ratio_per_mille, minutes),
        })
    }

    pub fn lines(&self, marks: Option<&[u8]>) -> Result<Lines, Refusal> {
        let export = self.export()?;
        let read = marks.map(|text| Marks::read(&export, text)).transpose()?;
        let arms = || iter::zip(ARMS, self.arms.iter().map(Option::as_ref));
        let ran = |x| arms().any(|((arm, _), pass)| arm == x && pass.is_some());
        let x = if ran("D") { "D" } else { "C" };
        let word = gate(self.part, Some(&self.inputs), self.rule, ran(x));
        let is_kept = !matches!(word, None | Some("dev-part" | "no-arm"));
        let (mut lines, mut tallies) = (Lines::default(), Vec::new());
        lines.public += &part_line(self.part);
        let is_told = |((_, nth), _): &((_, usize), _)| marks.is_some() || *nth == 0;
        for ((arm, nth), slot) in arms().take_while(is_told) {
            let own = slot.map(|pass| self.tally(read.as_ref(), pass, is_kept && nth > 0));
            let (own, pass) = (own.transpose()?, (nth > 0).then_some(nth));
            let figures = Cell::or(own.as_ref().map(|own| &own.figures), NOT_RUN);
            lines.public += &line(&RowLine { arm, pass, figures });
            if pass.is_some() {
                let figures = Cell::or(own.as_ref().map(|own| &own.cost), NOT_RUN);
                lines.private += &line(&RowLine { arm, pass, figures });
            }
            tallies.push(own);
        }
        if let Some(word) = word {
            lines.public += &format!("none {word}\n");
            return Ok(lines);
        }

        let mut readings = [None; 2];
        for ((arm, pass), own) in iter::zip(ARMS, &tallies).filter(|((arm, _), _)| *arm == x) {
            if let (Some(of_rule), Some(own)) = (&tallies[usize::from(self.rule == Rule::B)], own) {
                let facts = self.facts(of_rule, own, x == "D")?;
                lines.public += &line(&PairLine {
                    arm,
                    pass,
                    rule: self.rule,
                    paired: facts.paired,
                    ratio_holds: facts.ratio_holds,
                });
                readings[pass - 1] = Some(pass_reading(&facts));
            }
        }
        if let (Some(freeze), Some(marks)) = (&self.part.freeze, marks) {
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
