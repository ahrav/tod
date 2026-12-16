//! [`report`] checks every pin of the set, replays each replayable case once under `Reset` through the current,
//! the candidate and the do-nothing version, reads the reference and the replay baseline from the case itself,
//! and hands the outcomes of the five arms to [`assemble`]. [`assemble`] is pure: it scores each outcome by
//! [`passes`] and computes every state of the report from the set, the design and the outcomes.
//! `docs/decisions/231-the-report-s-states-and-what-each-withholds.md` defines what each report state withholds.

use std::collections::BTreeSet;

use tod_core::records::ContentHash;

use super::case::{Case, CaseId, CaseSet, Label, Split, Verdict};
use super::interval::{self, Interval, RESAMPLES};
use super::replay::{self, Changed, Outcome};
use super::version::{self, Condition, DoNothing, Version};

/// The scorer of every report, the pass rule of [`passes`].
pub const SCORER: &str = "label-map/1";

/// The attempts of each version on each replayable case.
pub const ATTEMPTS: u32 = 1;

/// The splits in the order of a report's lines.
pub const SPLITS: [Split; 3] = [Split::Dev, Split::Holdout, Split::Probe];

/// The arms in the order of a split's rows and of [`Outcomes`].
pub const ARMS: [Arm; 5] = [
    Arm::Current,
    Arm::Candidate,
    Arm::DoNothing,
    Arm::Reference,
    Arm::Replay,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    Current = 0,
    Candidate = 1,
    DoNothing = 2,
    Reference = 3,
    Replay = 4,
}

/// The verdicts that the five arms stated on one replayable case, in the order of [`ARMS`], `None` where an
/// arm stated none.
pub type Outcomes = [Option<Verdict>; 5];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    /// The digest of the set, by [`CaseSet::digest`].
    pub cases: ContentHash,
    pub scorer: &'static str,
    pub attempts: u32,
    /// The seed of every interval of the report, fixed before the report is computed.
    pub seed: u64,
    pub resamples: usize,
    /// At most one threshold a split, in whole parts per million, in the order of [`SPLITS`].
    pub thresholds: [Option<u32>; 3],
    pub current: version::Design,
    pub candidate: version::Design,
}

/// An absent design field and an empty one are one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    None,
    /// The field's name, its current value and its candidate value.
    One(&'static str, String, String),
    Several,
}

/// A project with a `holdout` case and no `dev` case is held out whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Holdouts {
    pub projects: usize,
    /// The `holdout` cases of the projects held out whole.
    pub held_out: usize,
    /// The `holdout` cases of the projects that hold a `dev` case.
    pub in_dev: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breached {
    DoNothingPassed,
    ReferenceFailed,
}

/// `count` counts the replayable cases with this breach on `split` and is at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breach {
    pub kind: Breached,
    pub split: Split,
    pub count: usize,
}

/// `Invalid` holds the breaches in the order of the kinds and then of the splits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Validity {
    Valid { usable: bool },
    Invalid(Vec<Breach>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    NoControlledComparison,
    NotUsable,
    Differs,
    NotDifferent,
}

/// `threshold` is `Some` on a version's row where the design holds a threshold for the split and the split is
/// unmarked, and `Some(true)` where the row's lower end meets the threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub arm: Arm,
    pub passes: usize,
    pub interval: Interval,
    pub threshold: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Paired {
    pub wins: u64,
    pub losses: u64,
    pub pairs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tally {
    pub cases: usize,
    pub unreplayable: usize,
    pub rows: Vec<Row>,
    pub reading: Option<Reading>,
    pub paired: Option<Paired>,
}

/// `expected` is the contract's word for the case's label; `current` and `candidate` are the verdicts the two
/// versions stated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub case: CaseId,
    pub expected: Verdict,
    pub current: Option<Verdict>,
    pub candidate: Option<Verdict>,
}

/// The cases of `dev` with a win (`recovered`) and with a loss (`regressed`), each list in id order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lists {
    pub recovered: Vec<Listed>,
    pub regressed: Vec<Listed>,
}

/// Only the `dev` split names individual cases in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dev {
    pub tally: Tally,
    pub lists: Option<Lists>,
}

/// A split's part is `Some` where the set holds a case of that split. `holdout` and `probe` are tallies alone,
/// so the report's text and its debug form hold ids of `dev` cases alone.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Report {
    pub validity: Validity,
    pub design: Design,
    pub change: Change,
    pub holdouts: Holdouts,
    pub dev: Option<Dev>,
    pub holdout: Option<Tally>,
    pub probe: Option<Tally>,
}

/// The refusal of a set with a changed input holds that input's address alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub address: String,
}

/// The contract's word for a label: `distinct` gives `new`, `duplicate` gives `repeat` and `quiet` gives `quiet`.
#[must_use]
pub const fn expected(label: Label) -> Verdict {
    match label {
        Label::Distinct => Verdict::New,
        Label::Duplicate => Verdict::Repeat,
        Label::Quiet => Verdict::Quiet,
    }
}

/// A stated verdict passes when it equals [`expected`] for the label. An absent verdict fails every label.
#[must_use]
pub fn passes(label: Label, verdict: Option<Verdict>) -> bool {
    verdict == Some(expected(label))
}

fn change(current: &version::Design, candidate: &version::Design) -> Change {
    let version::Design {
        prompt,
        rule,
        model,
    } = current;
    let version::Design {
        prompt: prompt_to,
        rule: rule_to,
        model: model_to,
    } = candidate;
    let value = |field: &Option<String>| field.clone().unwrap_or_default();
    let fields = [
        ("prompt", prompt, prompt_to),
        ("rule", rule, rule_to),
        ("model", model, model_to),
    ];
    let mut changed = fields
        .into_iter()
        .map(|(name, from, to)| (name, value(from), value(to)))
        .filter(|(_, from, to)| from != to);
    match (changed.next(), changed.next()) {
        (None, _) => Change::None,
        (Some((name, from, to)), None) => Change::One(name, from, to),
        (Some(_), Some(_)) => Change::Several,
    }
}

fn holdouts(set: &CaseSet) -> Holdouts {
    let of = |split: Split| set.cases().iter().filter(move |case| case.split() == split);
    let in_dev: BTreeSet<&str> = of(Split::Dev).map(Case::project).collect();
    let mut held = BTreeSet::new();
    let mut counts = Holdouts::default();
    for case in of(Split::Holdout) {
        if in_dev.contains(case.project()) {
            counts.in_dev += 1;
        } else {
            held.insert(case.project());
            counts.held_out += 1;
        }
    }
    counts.projects = held.len();
    counts
}

pub fn report(
    set: &CaseSet,
    seed: u64,
    thresholds: [Option<u32>; 3],
    current: &dyn Version,
    candidate: &dyn Version,
) -> Result<Report, Refused> {
    replay::check(set).map_err(|Changed { address, .. }| Refused { address })?;
    let design = Design {
        cases: set.digest(),
        scorer: SCORER,
        attempts: ATTEMPTS,
        seed,
        resamples: RESAMPLES,
        thresholds,
        current: current.design(),
        candidate: candidate.design(),
    };
    let mut outcomes = Vec::with_capacity(set.cases().len());
    for case in set.cases() {
        let mut said = [
            None,
            None,
            None,
            Some(expected(case.label())),
            case.verdict(),
        ];
        let mut replayable = true;
        let versions: [&dyn Version; 3] = [current, candidate, &DoNothing];
        for (slot, version) in said.iter_mut().zip(versions) {
            match replay::replay(case, version, &Condition::Reset) {
                Outcome::Attempted(verdict) => *slot = verdict,
                Outcome::Refused(_) => {
                    unreachable!("the check of every pin refuses a changed input")
                }
                Outcome::Unreplayable(_) => replayable = false,
            }
        }
        outcomes.push(replayable.then_some(said));
    }
    Ok(assemble(set, design, &outcomes))
}

fn breaches(cases: &[(&Case, &Option<Outcomes>)]) -> Vec<Breach> {
    let kinds = [
        (Breached::DoNothingPassed, Arm::DoNothing, true),
        (Breached::ReferenceFailed, Arm::Reference, false),
    ];
    let mut breaches = Vec::new();
    for (kind, arm, pass) in kinds {
        for split in SPLITS {
            let breached = |(case, said): &&(&Case, &Option<Outcomes>)| {
                let scored = said.map(|said| passes(case.label(), said[arm as usize]));
                case.split() == split && scored == Some(pass)
            };
            let count = cases.iter().filter(breached).count();
            if count > 0 {
                breaches.push(Breach { kind, split, count });
            }
        }
    }
    breaches
}

fn listed(replayed: &[(&Case, &Outcomes)], positions: &[usize]) -> Vec<Listed> {
    let list = |at: &usize| {
        let (case, said) = replayed[*at];
        Listed {
            case: case.id().clone(),
            expected: expected(case.label()),
            current: said[Arm::Current as usize],
            candidate: said[Arm::Candidate as usize],
        }
    };
    positions.iter().map(list).collect()
}

/// `outcomes` contains one entry per case in `set` order, with `None` for each unreplayable case. Each row's
/// interval is the suite interval of its arm over the split's replayable cases in id order at the design's seed.
///
/// # Panics
///
/// `assemble` panics when the number of `outcomes` entries differs from the number of cases in `set`.
#[must_use]
pub fn assemble(set: &CaseSet, design: Design, outcomes: &[Option<Outcomes>]) -> Report {
    assert_eq!(outcomes.len(), set.cases().len(), "one outcome a case");
    let change = change(&design.current, &design.candidate);
    let controlled = matches!(change, Change::One(..));
    let cases: Vec<_> = set.cases().iter().zip(outcomes).collect();
    let breaches = breaches(&cases);
    let valid = breaches.is_empty();
    let mut usable = true;
    let (mut dev, mut holdout, mut probe) = (None, None, None);
    for (split, threshold) in SPLITS.into_iter().zip(design.thresholds) {
        let all: Vec<_> = cases
            .iter()
            .filter(|(case, _)| case.split() == split)
            .collect();
        if all.is_empty() {
            continue;
        }
        let replayed: Vec<(&Case, &Outcomes)> = all
            .iter()
            .filter_map(|(case, said)| said.as_ref().map(|said| (*case, said)))
            .collect();
        let suites: [Vec<[bool; ATTEMPTS as usize]>; 5] = std::array::from_fn(|arm| {
            replayed
                .iter()
                .map(|(case, said)| [passes(case.label(), said[arm])])
                .collect()
        });
        let count = |arm: Arm| suites[arm as usize].iter().filter(|[pass]| *pass).count();
        let intervals = suites
            .each_ref()
            .map(|suite| interval::suite(suite, design.seed));
        let [current, candidate, ..] = intervals;
        let (runs, replays) = (replayed.len() as u64, count(Arm::Replay) as u64);
        let marked = replayed.is_empty()
            || interval::inside(current, replays, runs)
            || interval::inside(candidate, replays, runs);
        usable &= !marked;
        let of_version = |arm: Arm| matches!(arm, Arm::Current | Arm::Candidate);
        let rows: Vec<Row> = ARMS
            .into_iter()
            .zip(intervals)
            .filter(|(arm, _)| valid || !of_version(*arm))
            .filter_map(|(arm, interval)| {
                let read = threshold.filter(|_| !marked && of_version(arm));
                let threshold = read.map(|least| interval::meets(interval, least));
                let passes = count(arm);
                interval.map(|interval| Row {
                    arm,
                    passes,
                    interval,
                    threshold,
                })
            })
            .collect();
        let reading = valid.then_some(if !controlled {
            Reading::NoControlledComparison
        } else if marked {
            Reading::NotUsable
        } else if interval::differ(current, candidate) {
            Reading::Differs
        } else {
            Reading::NotDifferent
        });
        let [before, after, ..] = &suites;
        let pairs = interval::pairs(before, after).filter(|_| valid && controlled);
        let paired = pairs.as_ref().map(|pairs| Paired {
            wins: pairs.wins,
            losses: pairs.losses,
            pairs: pairs.pairs,
        });
        let unreplayable = all.len() - replayed.len();
        let tally = Tally {
            cases: all.len(),
            unreplayable,
            rows,
            reading,
            paired,
        };
        match split {
            Split::Dev => {
                let lists = pairs.map(|pairs| Lists {
                    recovered: listed(&replayed, &pairs.recovered),
                    regressed: listed(&replayed, &pairs.regressed),
                });
                dev = Some(Dev { tally, lists });
            }
            Split::Holdout => holdout = Some(tally),
            Split::Probe => probe = Some(tally),
        }
    }
    let validity = if valid {
        Validity::Valid { usable }
    } else {
        Validity::Invalid(breaches)
    };
    let holdouts = holdouts(set);
    Report {
        validity,
        design,
        change,
        holdouts,
        dev,
        holdout,
        probe,
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::ContentHash;

    use super::{ATTEMPTS, Design, Paired, SCORER, assemble};
    use crate::eval::case::{Case, CaseId, CaseSet, Label, Split, Verdict, hex};
    use crate::eval::interval::RESAMPLES;
    use crate::eval::render::text;
    use crate::eval::version;

    #[test]
    fn a_probe_split_with_one_loss_holds_its_counts_and_no_name() {
        let bytes = b"quartz finding 01".to_vec();
        let address = hex(ContentHash::of(&bytes).as_bytes());
        let case = |id: &str| {
            let id = CaseId::new(id).expect("a valid id");
            let inputs = vec![(address.clone(), Some(bytes.clone()))];
            let case = Case::new(id, Split::Probe, Label::Distinct, "quartz", inputs, None);
            case.expect("a case")
        };
        let set = CaseSet::new(vec![case("quartz-01"), case("quartz-02")]).expect("a set");
        let new = Some(Verdict::New);
        let outcomes = [
            Some([new, Some(Verdict::Quiet), None, new, None]),
            Some([new, new, None, new, None]),
        ];
        let rule = |rule: &str| version::Design {
            rule: Some(rule.to_owned()),
            ..version::Design::default()
        };
        let design = Design {
            cases: set.digest(),
            scorer: SCORER,
            attempts: ATTEMPTS,
            seed: 0,
            resamples: RESAMPLES,
            thresholds: [None; 3],
            current: rule("rule-1"),
            candidate: rule("rule-2"),
        };
        let made = assemble(&set, design, &outcomes);
        let probe = made.probe.as_ref().expect("the probe split");
        let paired = Paired {
            wins: 0,
            losses: 1,
            pairs: 2,
        };
        assert_eq!(
            (probe.cases, probe.unreplayable, probe.paired),
            (2, 0, Some(paired))
        );
        assert_eq!((made.dev.as_ref(), made.holdout.as_ref()), (None, None));
        let rendered = text(&made);
        assert!(rendered.contains("paired split=probe wins=0 losses=1 pairs=2\n"));
        for form in [format!("{probe:?}"), format!("{made:?}"), rendered] {
            assert!(!form.contains("quartz"), "{form}");
            assert!(!form.contains(&address), "{form}");
        }
    }
}
