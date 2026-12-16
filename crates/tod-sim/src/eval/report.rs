//! [`report`] checks every pin of the set, replays each replayable case once under `Reset` through the current,
//! the candidate and the do-nothing version, reads the reference and the replay baseline from the case itself,
//! and hands the outcomes of the five arms to [`assemble`]. [`assemble`] is pure: it scores each outcome by
//! [`passes`] and computes every state of the report from the set, the design and the outcomes.
//! `docs/decisions/231-the-report-s-states-and-what-each-withholds.md` defines what each report state withholds.

use std::collections::BTreeSet;

use tod_core::records::ContentHash;

use super::case::{Case, CaseId, CaseSet, Label, Pin, Split, Verdict, pin};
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

const _: () = {
    let mut slot = 0;
    while slot < ARMS.len() {
        assert!(
            ARMS[slot] as usize == slot,
            "each arm stands at its own slot"
        );
        slot += 1;
    }
};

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

/// Each row uses the split's replayable case count (`cases - unreplayable`) as its denominator and stands only
/// where its interval exists. `reading` is `Some` in a valid set, and `paired` is `Some` in a valid set with one
/// changed field. The tally of an invalid set holds rows of the baselines alone.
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lists {
    pub recovered: Vec<Listed>,
    pub regressed: Vec<Listed>,
}

/// Only the `dev` split names individual cases in the report. `lists` is `Some` exactly where `tally.paired` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dev {
    pub tally: Tally,
    pub lists: Option<Lists>,
}

/// A split's part is `Some` where the set holds a case of that split. `holdout` and `probe` are tallies alone,
/// so the report's text and its debug form hold ids of `dev` cases alone. [`report`] and [`assemble`] make a
/// report. Callers outside the rig have read-only access to its parts: `holdouts` returns its value by copy,
/// and the other accessors borrow their data.
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.holdout = None;
/// }
/// ```
///
/// ```compile_fail,E0451
/// use tod_sim::eval::report::Report;
///
/// fn copy(made: &Report) -> Report {
///     Report { holdout: None, ..made.clone() }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub(super) validity: Validity,
    pub(super) design: Design,
    pub(super) change: Change,
    pub(super) holdouts: Holdouts,
    pub(super) dev: Option<Dev>,
    pub(super) holdout: Option<Tally>,
    pub(super) probe: Option<Tally>,
}

impl Report {
    #[must_use]
    pub const fn validity(&self) -> &Validity {
        &self.validity
    }

    #[must_use]
    pub const fn design(&self) -> &Design {
        &self.design
    }

    #[must_use]
    pub const fn change(&self) -> &Change {
        &self.change
    }

    #[must_use]
    pub const fn holdouts(&self) -> Holdouts {
        self.holdouts
    }

    #[must_use]
    pub const fn dev(&self) -> Option<&Dev> {
        self.dev.as_ref()
    }

    #[must_use]
    pub const fn holdout(&self) -> Option<&Tally> {
        self.holdout.as_ref()
    }

    #[must_use]
    pub const fn probe(&self) -> Option<&Tally> {
        self.probe.as_ref()
    }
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

fn change(current: &mut version::Design, candidate: &mut version::Design) -> Change {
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
    let mut fields = [
        ("prompt", prompt, prompt_to),
        ("rule", rule, rule_to),
        ("model", model, model_to),
    ];
    for (_, from, to) in &mut fields {
        from.take_if(|text| text.is_empty());
        to.take_if(|text| text.is_empty());
    }
    let mut changed = fields.into_iter().filter(|(_, from, to)| from != to);
    match (changed.next(), changed.next()) {
        (None, _) => Change::None,
        (Some((name, from, to)), None) => Change::One(name, value(from), value(to)),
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
                Outcome::Unreplayable(_) => {
                    replayable = false;
                    break;
                }
            }
        }
        outcomes.push(replayable.then_some(said));
    }
    Ok(scored(set, design, &outcomes))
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

/// `outcomes` contains one entry per case in `set` order: `Some` for each replayable case and `None` for each
/// unreplayable case. For rows with intervals, `interval::suite` computes each over the arm's results on the
/// split's replayable cases using `design.seed`.
///
/// # Panics
///
/// `assemble` panics when the number of `outcomes` entries differs from the number of cases in `set`, when the
/// design's `cases` differs from the set's digest or its `scorer`, `attempts` or `resamples` from [`SCORER`],
/// [`ATTEMPTS`] and [`RESAMPLES`], when the set holds a changed input, and when an entry is `Some` for an
/// unreplayable case or `None` for a replayable one.
#[must_use]
pub fn assemble(set: &CaseSet, design: Design, outcomes: &[Option<Outcomes>]) -> Report {
    assert_eq!(outcomes.len(), set.cases().len(), "one outcome a case");
    let constants = (design.scorer, design.attempts, design.resamples);
    assert_eq!(design.cases, set.digest(), "the set's digest");
    assert_eq!(constants, (SCORER, ATTEMPTS, RESAMPLES), "the constants");
    if let Err(Changed { address, .. }) = replay::check(set) {
        panic!("the changed input {address}");
    }
    for (case, said) in set.cases().iter().zip(outcomes) {
        let replayable = matches!(pin(case), Pin::Replayable(_));
        assert_eq!(said.is_some(), replayable, "outcomes follow the pins");
    }
    scored(set, design, outcomes)
}

fn scored(set: &CaseSet, mut design: Design, outcomes: &[Option<Outcomes>]) -> Report {
    let change = change(&mut design.current, &mut design.candidate);
    let controlled = matches!(change, Change::One(..));
    let cases: Vec<_> = set.cases().iter().zip(outcomes).collect();
    let breaches = breaches(&cases);
    let valid = breaches.is_empty();
    let mut usable = true;
    let (mut dev, mut holdout, mut probe) = (None, None, None);
    for (split, least) in SPLITS.into_iter().zip(design.thresholds) {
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
        let suites: [Vec<[bool; ATTEMPTS as usize]>; 5] = std::array::from_fn(|slot| {
            replayed
                .iter()
                .map(|(case, said)| [passes(case.label(), said[slot])])
                .collect()
        });
        let count = |arm: Arm| suites[arm as usize].iter().filter(|[pass]| *pass).count();
        let of_version = |arm: Arm| matches!(arm, Arm::Current | Arm::Candidate);
        let intervals: [Option<Interval>; 5] = std::array::from_fn(|slot| {
            let shown = valid || !of_version(ARMS[slot]);
            shown
                .then(|| interval::suite(&suites[slot], design.seed))
                .flatten()
        });
        let [current, candidate, ..] = intervals;
        let (runs, replays) = (replayed.len() as u64, count(Arm::Replay) as u64);
        let marked = replayed.is_empty()
            || interval::inside(current, replays, runs)
            || interval::inside(candidate, replays, runs);
        usable &= !marked;
        let rows: Vec<Row> = ARMS
            .into_iter()
            .zip(intervals)
            .filter_map(|(arm, interval)| {
                let read = least.filter(|_| !marked && of_version(arm));
                let threshold = read.map(|parts| interval::meets(interval, parts));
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
        let pairs = (valid && controlled)
            .then(|| interval::pairs(before, after))
            .flatten();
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

    use super::{
        ATTEMPTS, Arm, Breach, Breached, Design, Outcomes, Paired, SCORER, Validity, assemble,
    };
    use crate::eval::case::{Case, CaseId, CaseSet, Label, Split, Verdict, hex};
    use crate::eval::interval::RESAMPLES;
    use crate::eval::render::text;
    use crate::eval::version;

    const FINDING: &[u8] = b"quartz finding 01";
    const NEW: Option<Verdict> = Some(Verdict::New);
    const ONE_LOSS: [Option<Outcomes>; 2] = [
        Some([NEW, Some(Verdict::Quiet), None, NEW, None]),
        Some([NEW, NEW, None, NEW, None]),
    ];

    fn case(id: &str, bytes: Option<&[u8]>) -> Case {
        let address = hex(ContentHash::of(FINDING).as_bytes());
        let id = CaseId::new(id).expect("a valid id");
        let inputs = vec![(address, bytes.map(<[u8]>::to_vec))];
        let case = Case::new(id, Split::Probe, Label::Distinct, "quartz", inputs, None);
        case.expect("a case")
    }

    fn quartz(first: Option<&[u8]>, second: Option<&[u8]>) -> CaseSet {
        let cases = vec![case("quartz-01", first), case("quartz-02", second)];
        CaseSet::new(cases).expect("a set")
    }

    fn design(set: &CaseSet) -> Design {
        let rule = |rule: &str| version::Design {
            rule: Some(rule.to_owned()),
            ..version::Design::default()
        };
        Design {
            cases: set.digest(),
            scorer: SCORER,
            attempts: ATTEMPTS,
            seed: 0,
            resamples: RESAMPLES,
            thresholds: [None; 3],
            current: rule("rule-1"),
            candidate: rule("rule-2"),
        }
    }

    #[test]
    fn a_probe_split_with_one_loss_holds_its_counts_and_no_name() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let made = assemble(&set, design(&set), &ONE_LOSS);
        assert!(matches!(made.validity, Validity::Valid { .. }));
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
        let address = hex(ContentHash::of(FINDING).as_bytes());
        for form in [format!("{probe:?}"), format!("{made:?}"), rendered] {
            assert!(!form.contains("quartz"), "{form}");
            assert!(!form.contains(&address), "{form}");
        }
    }

    #[test]
    fn a_baseline_breach_on_a_probe_case_makes_the_set_invalid() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let edits = [
            (Arm::DoNothing, NEW, Breached::DoNothingPassed),
            (
                Arm::Reference,
                Some(Verdict::Quiet),
                Breached::ReferenceFailed,
            ),
        ];
        for (arm, said, kind) in edits {
            let mut outcomes = ONE_LOSS;
            if let Some(stated) = outcomes[0].as_mut() {
                stated[arm as usize] = said;
            }
            let made = assemble(&set, design(&set), &outcomes);
            let split = Split::Probe;
            let breach = Breach {
                kind,
                split,
                count: 1,
            };
            assert_eq!(made.validity, Validity::Invalid(vec![breach]));
            let probe = made.probe.as_ref().expect("the probe split");
            let arms: Vec<Arm> = probe.rows.iter().map(|row| row.arm).collect();
            assert_eq!(arms, [Arm::DoNothing, Arm::Reference, Arm::Replay]);
            assert_eq!((probe.reading, probe.paired), (None, None));
        }
    }

    #[test]
    fn an_absent_version_field_and_an_empty_one_give_one_report() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let reports = [None, Some(String::new())].map(|prompt| {
            let mut design = design(&set);
            design.candidate.prompt = prompt;
            assemble(&set, design, &ONE_LOSS)
        });
        assert_eq!(reports[0], reports[1]);
        assert_eq!(reports[1].design.candidate.prompt, None);
    }

    #[test]
    #[should_panic(expected = "one outcome a case")]
    fn assemble_refuses_fewer_outcomes_than_cases() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let _ = assemble(&set, design(&set), &ONE_LOSS[..1]);
    }

    #[test]
    #[should_panic(expected = "one outcome a case")]
    fn assemble_refuses_more_outcomes_than_cases() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let outcomes = [ONE_LOSS[0], ONE_LOSS[1], ONE_LOSS[1]];
        let _ = assemble(&set, design(&set), &outcomes);
    }

    #[test]
    #[should_panic(expected = "the set's digest")]
    fn assemble_refuses_the_digest_of_another_set_of_the_same_size() {
        let (set, other) = (
            quartz(Some(FINDING), Some(FINDING)),
            quartz(Some(FINDING), None),
        );
        let _ = assemble(&set, design(&other), &ONE_LOSS);
    }

    fn edited(edit: impl FnOnce(&mut Design)) {
        let set = quartz(Some(FINDING), Some(FINDING));
        let mut design = design(&set);
        edit(&mut design);
        let _ = assemble(&set, design, &ONE_LOSS);
    }

    #[test]
    #[should_panic(expected = "the constants")]
    fn assemble_refuses_another_scorer() {
        edited(|design| design.scorer = "label-map/2");
    }

    #[test]
    #[should_panic(expected = "the constants")]
    fn assemble_refuses_another_count_of_attempts() {
        edited(|design| design.attempts = 2);
    }

    #[test]
    #[should_panic(expected = "the constants")]
    fn assemble_refuses_another_count_of_resamples() {
        edited(|design| design.resamples = 1_000);
    }

    #[test]
    #[should_panic(expected = "the changed input")]
    fn assemble_refuses_a_changed_input_behind_an_expired_one() {
        let set = quartz(None, Some(b"quartz finding 02"));
        let _ = assemble(&set, design(&set), &[None, ONE_LOSS[1]]);
    }

    #[test]
    #[should_panic(expected = "outcomes follow the pins")]
    fn assemble_refuses_an_outcome_for_an_expired_case() {
        let set = quartz(Some(FINDING), None);
        let _ = assemble(&set, design(&set), &ONE_LOSS);
    }

    #[test]
    #[should_panic(expected = "outcomes follow the pins")]
    fn assemble_refuses_no_outcome_for_a_replayable_case() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let _ = assemble(&set, design(&set), &[ONE_LOSS[0], None]);
    }
}
