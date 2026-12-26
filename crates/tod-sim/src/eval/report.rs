//! `docs/decisions/231-the-report-s-states-and-what-each-withholds.md` defines what each report state withholds.
//! `docs/decisions/511-a-report-withholds-a-version-s-field-that-holds-a-reserved-c.md` defines when a report
//! withholds a version's field that contains a reserved case's id.

use std::collections::BTreeSet;

use tod_core::records::ContentHash;

use super::case::{Case, CaseId, CaseSet, Label, MOST_CASES, Pin, Split, Verdict, pin};
use super::interval::{self, Interval, MILLION, RESAMPLES};
use super::replay::{self, Changed, Outcome};
use super::version::{self, Condition, DoNothing, Version};

/// The scorer of every report, the pass rule of [`passes`].
pub const SCORER: &str = "label-map/1";

/// The attempts of each version on each replayable case.
pub const ATTEMPTS: u32 = 1;

const _: () = assert!(
    MOST_CASES * ATTEMPTS as u64 <= interval::MOST_RUNS,
    "the runs of an arm on an admitted set pass the bound of one interval"
);

/// A report holds `WITHHELD` in place of a `prompt`, `rule` or `model` that contains the id of a `holdout` or
/// `probe` case of the set.
pub const WITHHELD: &str = "[withheld]";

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
        assert!(ARMS[slot] as usize == slot, "an arm at its slot");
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
    /// [`report`] and [`assemble`] panic if any threshold exceeds [`MILLION`].
    pub thresholds: [Option<u32>; 3],
    /// In a [`Report`], [`WITHHELD`] replaces a field value that contains the id of a `holdout` or `probe` case of
    /// the set.
    pub current: version::Design,
    /// In a [`Report`], [`WITHHELD`] replaces a field value that contains the id of a `holdout` or `probe` case of
    /// the set.
    pub candidate: version::Design,
}

/// An absent design field and an empty one are one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    None,
    /// The field's name, its current value and its candidate value.
    /// [`WITHHELD`] replaces a value that contains the id of a `holdout` or `probe` case of the set.
    /// The two values differed before that replacement, so both can equal [`WITHHELD`].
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
/// so every case id in the report's text and debug output identifies a `dev` case. A `dev` id can spell an
/// input's address. [`report`] and [`assemble`] make a report. Callers outside the rig have read-only access to
/// its parts: `holdouts` returns its value by copy, and the other accessors borrow their data:
///
/// ```
/// use tod_sim::eval::report::Report;
///
/// fn copy(made: &Report) -> Option<Report> {
///     made.holdout().map(|_| made.clone())
/// }
/// ```
///
/// Direct field assignment requires code within the rig:
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.validity = made.validity().clone();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.design = made.design().clone();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.change = made.change().clone();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.holdouts = made.holdouts();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.dev = made.dev().cloned();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.holdout = made.holdout().cloned();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn edit(made: &mut tod_sim::eval::report::Report) {
///     made.probe = made.probe().cloned();
/// }
/// ```
///
/// A report literal requires code within the rig:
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

    /// Where the current and candidate values of a field differed and both equal [`WITHHELD`] here,
    /// [`Report::change`] still counts that field as changed.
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

fn change(set: &CaseSet, current: &mut version::Design, candidate: &mut version::Design) -> Change {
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
    let cover = |text: &mut String| {
        let mut reserved = set.cases().iter().filter(|case| case.split() != Split::Dev);
        if reserved.any(|case| text.contains(case.id().as_str())) {
            WITHHELD.clone_into(text);
        }
    };
    let changed = fields.map(|(name, from, to)| {
        from.take_if(|text| text.is_empty());
        to.take_if(|text| text.is_empty());
        let differs = from != to;
        from.iter_mut().chain(to.iter_mut()).for_each(cover);
        differs.then_some((name, from, to))
    });
    let mut changed = changed.into_iter().flatten();
    match (changed.next(), changed.next()) {
        (None, _) => Change::None,
        (Some((name, from, to)), None) => Change::One(name, value(from), value(to)),
        (Some(_), Some(_)) => Change::Several,
    }
}

#[track_caller]
fn check_thresholds(thresholds: [Option<u32>; 3]) {
    for (split, least) in SPLITS.into_iter().zip(thresholds) {
        let (split, least) = (split.word(), least.unwrap_or_default());
        assert!(
            least <= MILLION,
            "the threshold of {split} is {least} parts"
        );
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

/// # Errors
///
/// `report` returns [`Refused`] with the address from `replay::check(set)` when that check fails, whatever the
/// `thresholds`.
///
/// # Panics
///
/// After `replay::check(set)` succeeds, `report` panics if any threshold in `thresholds` exceeds [`MILLION`].
#[track_caller]
pub fn report(
    set: &CaseSet,
    seed: u64,
    thresholds: [Option<u32>; 3],
    current: &dyn Version,
    candidate: &dyn Version,
) -> Result<Report, Refused> {
    report_with(set, seed, thresholds, current, candidate, &DoNothing)
}

#[track_caller]
fn report_with(
    set: &CaseSet,
    seed: u64,
    thresholds: [Option<u32>; 3],
    current: &dyn Version,
    candidate: &dyn Version,
    do_nothing: &dyn Version,
) -> Result<Report, Refused> {
    replay::check(set).map_err(|Changed { address, .. }| Refused { address })?;
    check_thresholds(thresholds);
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
    let versions = [current, candidate, do_nothing];
    let attempted = |case: &Case| {
        let mut said = [
            None,
            None,
            None,
            Some(expected(case.label())),
            case.verdict(),
        ];
        for (slot, version) in said.iter_mut().zip(versions) {
            match replay::replay(case, version, &Condition::Reset) {
                Outcome::Attempted(verdict) => *slot = verdict,
                Outcome::Refused(_) => {
                    unreachable!("the check of every pin refuses a changed input")
                }
                Outcome::Unreplayable(_) => return None,
            }
        }
        Some(said)
    };
    let outcomes: Vec<Option<Outcomes>> = set.cases().iter().map(attempted).collect();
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

fn listed(
    replayed: &[(&Case, &Outcomes)],
    positions: &[usize],
    visible: impl Fn(&CaseId) -> bool,
) -> Vec<Listed> {
    let list = |&at: &usize| {
        let (case, said) = replayed[at];
        visible(case.id()).then(|| Listed {
            case: case.id().clone(),
            expected: expected(case.label()),
            current: said[Arm::Current as usize],
            candidate: said[Arm::Candidate as usize],
        })
    };
    positions.iter().filter_map(list).collect()
}

/// `outcomes` contains one entry per case in `set` order: `Some` for each replayable case and `None` for each
/// unreplayable case. For rows with intervals, `interval::suite` computes each over the arm's results on the
/// split's replayable cases using `design.seed`.
///
/// `assemble` compares each field of `design.current` with the same field of `design.candidate` as given. A field
/// that equals [`WITHHELD`] in both counts as unchanged.
///
/// # Panics
///
/// The replay slot of each supplied outcome must match the case's recorded verdict.
/// `assemble` panics when the number of `outcomes` entries differs from the number of cases in `set`, when the
/// design's `cases` differs from the set's digest or its `scorer`, `attempts` or `resamples` from [`SCORER`],
/// [`ATTEMPTS`] and [`RESAMPLES`], when the set holds a changed input, and when an entry is `Some` for an
/// unreplayable case or `None` for a replayable one.
///
/// `assemble` panics when any threshold in `design.thresholds` exceeds [`MILLION`].
#[must_use]
#[track_caller]
pub fn assemble(set: &CaseSet, design: Design, outcomes: &[Option<Outcomes>]) -> Report {
    assert_eq!(outcomes.len(), set.cases().len(), "one outcome a case");
    let mut follow = true;
    for (case, said) in set.cases().iter().zip(outcomes) {
        let replayable = match pin(case) {
            Pin::Replayable(_) => true,
            Pin::Unreplayable(_) => false,
            Pin::Refused(address) => panic!("the changed input {address}"),
        };
        let recorded = said.is_none_or(|said| said[Arm::Replay as usize] == case.verdict());
        follow &= said.is_some() == replayable && recorded;
    }
    assert!(follow, "outcomes follow the pins and the recordings");
    let constants = (design.scorer, design.attempts, design.resamples);
    assert_eq!(constants, (SCORER, ATTEMPTS, RESAMPLES), "the constants");
    assert_eq!(design.cases, set.digest(), "the set's digest");
    check_thresholds(design.thresholds);
    scored(set, design, outcomes)
}

fn scored(set: &CaseSet, mut design: Design, outcomes: &[Option<Outcomes>]) -> Report {
    let change = change(set, &mut design.current, &mut design.candidate);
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
            .filter_map(|(arm, drawn)| {
                let read = least.filter(|_| !marked && of_version(arm));
                let threshold = read.map(|parts| interval::meets(drawn, parts));
                drawn.map(|interval| Row {
                    arm,
                    passes: count(arm),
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
        let found = (valid && controlled)
            .then(|| interval::pairs(before, after))
            .flatten();
        let paired = found.as_ref().map(|found| Paired {
            wins: found.wins,
            losses: found.losses,
            pairs: found.pairs,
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
                let addresses = std::cell::LazyCell::new(|| {
                    set.cases()
                        .iter()
                        .flat_map(Case::addresses)
                        .collect::<BTreeSet<_>>()
                });
                let visible =
                    |id: &CaseId| id.as_str().len() != 64 || !addresses.contains(id.as_str());
                let lists = found.map(|found| Lists {
                    recovered: listed(&replayed, &found.recovered, visible),
                    regressed: listed(&replayed, &found.regressed, visible),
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
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::records::ContentHash;

    use super::{
        ATTEMPTS, Arm, Breach, Breached, Change, Design, Outcomes, Paired, Refused, SCORER,
        Validity, assemble, report, report_with,
    };
    use crate::eval::case::{Case, CaseId, CaseSet, Label, Pinned, Split, Verdict, hex};
    use crate::eval::interval::RESAMPLES;
    use crate::eval::render::text;
    use crate::eval::version::{self, Condition, DoNothing, Version};

    const FINDING: &[u8] = b"quartz finding 01";
    const NEW: Option<Verdict> = Some(Verdict::New);
    const ONE_LOSS: [Option<Outcomes>; 2] = [
        Some([NEW, Some(Verdict::Quiet), None, NEW, None]),
        Some([NEW, NEW, None, NEW, None]),
    ];

    fn address(bytes: &[u8]) -> String {
        hex(ContentHash::of(bytes).as_bytes())
    }

    fn held(id: &str, claimed: &[u8], bytes: Option<&[u8]>, recorded: Option<Verdict>) -> Case {
        let id = CaseId::new(id).expect("a valid id");
        let inputs = vec![(address(claimed), bytes.map(<[u8]>::to_vec))];
        let case = Case::new(
            id,
            Split::Probe,
            Label::Distinct,
            "quartz",
            inputs,
            recorded,
        );
        case.expect("a case")
    }

    fn case(id: &str, bytes: Option<&[u8]>) -> Case {
        held(id, FINDING, bytes, None)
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

    fn panicked(set: &CaseSet, design: Design, outcomes: &[Option<Outcomes>]) -> String {
        let run = catch_unwind(AssertUnwindSafe(|| assemble(set, design, outcomes)));
        let payload = run.expect_err("a panic of the assembler");
        let message = payload.downcast_ref::<String>().cloned();
        message.expect("a formatted panic message")
    }

    #[test]
    fn a_probe_split_with_one_loss_holds_its_counts_and_no_name() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let made = assemble(&set, design(&set), &ONE_LOSS);
        assert_eq!(made.validity, Validity::Valid { usable: false });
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
            assert!(!form.contains(&address(FINDING)), "{form}");
        }
    }

    #[test]
    fn an_expired_case_with_no_outcome_counts_in_its_split_alone() {
        let set = quartz(Some(FINDING), None);
        let made = assemble(&set, design(&set), &[ONE_LOSS[0], None]);
        assert!(matches!(made.validity, Validity::Valid { .. }));
        let probe = made.probe.as_ref().expect("the probe split");
        let paired = Paired {
            wins: 0,
            losses: 1,
            pairs: 1,
        };
        assert_eq!(
            (probe.cases, probe.unreplayable, probe.paired),
            (2, 1, Some(paired))
        );
        let passes: Vec<(Arm, usize)> =
            probe.rows.iter().map(|row| (row.arm, row.passes)).collect();
        let expected = [
            (Arm::Current, 1),
            (Arm::Candidate, 0),
            (Arm::DoNothing, 0),
            (Arm::Reference, 1),
            (Arm::Replay, 0),
        ];
        assert_eq!(passes, expected);
        assert!(text(&made).contains("row split=probe arm=current passes=1/1 "));
    }

    #[test]
    fn a_baseline_breach_on_a_probe_case_makes_the_set_invalid() {
        let first = held("quartz-01", FINDING, Some(FINDING), NEW);
        let set = CaseSet::new(vec![first, case("quartz-02", Some(FINDING))]).expect("a set");
        let mut control = ONE_LOSS;
        if let Some(stated) = control[0].as_mut() {
            stated[Arm::Replay as usize] = NEW;
        }
        let made = assemble(&set, design(&set), &control);
        assert!(matches!(made.validity, Validity::Valid { .. }));
        let edits = [
            (
                Arm::DoNothing,
                NEW,
                Breached::DoNothingPassed,
                [
                    "invalid kind=do-nothing-passed split=probe count=1",
                    "split name=probe cases=2 unreplayable=0",
                    "row split=probe arm=do-nothing passes=1/2 interval=0.000000..1.000000",
                    "row split=probe arm=reference passes=2/2 interval=0.342371..1.000000",
                    "row split=probe arm=replay passes=1/2 interval=0.000000..1.000000",
                ],
            ),
            (
                Arm::Reference,
                Some(Verdict::Quiet),
                Breached::ReferenceFailed,
                [
                    "invalid kind=reference-failed split=probe count=1",
                    "split name=probe cases=2 unreplayable=0",
                    "row split=probe arm=do-nothing passes=0/2 interval=0.000000..0.657629",
                    "row split=probe arm=reference passes=1/2 interval=0.000000..1.000000",
                    "row split=probe arm=replay passes=1/2 interval=0.000000..1.000000",
                ],
            ),
        ];
        for (arm, said, kind, lines) in edits {
            let mut outcomes = control;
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
            let rendered = text(&made);
            let tail: String = rendered
                .split_inclusive('\n')
                .skip_while(|line| !line.starts_with("invalid "))
                .collect();
            assert_eq!(tail, lines.map(|line| format!("{line}\n")).concat());
        }
    }

    fn versions(design: &mut Design, arm: Arm) -> &mut version::Design {
        match arm {
            Arm::Current => &mut design.current,
            _ => &mut design.candidate,
        }
    }

    fn field(version: &mut version::Design, at: usize) -> &mut Option<String> {
        match at {
            0 => &mut version.prompt,
            1 => &mut version.rule,
            _ => &mut version.model,
        }
    }

    #[test]
    fn an_absent_version_field_and_an_empty_one_give_one_report() {
        let set = quartz(Some(FINDING), Some(FINDING));
        for arm in [Arm::Current, Arm::Candidate] {
            for at in 0..3 {
                let mut made = [None, Some(String::new()), Some(" ".to_owned())].map(|value| {
                    let mut design = design(&set);
                    *field(versions(&mut design, arm), at) = value;
                    assemble(&set, design, &ONE_LOSS)
                });
                assert_eq!(made[0], made[1], "{arm:?} {at}");
                assert_ne!(made[0], made[2], "{arm:?} {at}");
                let [_, empty, space] = &mut made;
                assert_eq!(field(versions(&mut empty.design, arm), at), &None);
                let kept = Some(" ".to_owned());
                assert_eq!(field(versions(&mut space.design, arm), at), &kept);
            }
        }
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
    #[should_panic(expected = "one outcome a case")]
    fn assemble_names_the_count_of_outcomes_ahead_of_a_changed_input() {
        let set = quartz(Some(b"quartz finding 02"), Some(FINDING));
        let _ = assemble(&set, design(&set), &ONE_LOSS[..1]);
    }

    #[test]
    #[should_panic(expected = "outcomes follow the pins")]
    fn assemble_names_an_outcome_that_follows_no_pin_ahead_of_another_scorer() {
        let set = quartz(Some(FINDING), None);
        let mut design = design(&set);
        design.scorer = "label-map/2";
        let _ = assemble(&set, design, &ONE_LOSS);
    }

    #[test]
    #[should_panic(expected = "the constants")]
    fn assemble_names_another_scorer_ahead_of_the_digest_of_another_set() {
        let (set, other) = (
            quartz(Some(FINDING), Some(FINDING)),
            quartz(Some(FINDING), None),
        );
        let mut design = design(&other);
        design.scorer = "label-map/2";
        let _ = assemble(&set, design, &ONE_LOSS);
    }

    #[test]
    fn assemble_takes_a_threshold_at_one_million_parts_and_names_the_split_of_one_above() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let messages = [
            "the threshold of dev is 1000001 parts",
            "the threshold of holdout is 1000001 parts",
            "the threshold of probe is 1000001 parts",
        ];
        for (at, message) in messages.into_iter().enumerate() {
            let least = |parts| {
                let mut design = design(&set);
                design.thresholds[at] = Some(parts);
                design
            };
            let made = assemble(&set, least(1_000_000), &ONE_LOSS);
            assert_eq!(made.design.thresholds[at], Some(1_000_000));
            assert_eq!(panicked(&set, least(1_000_001), &ONE_LOSS), message);
        }
    }

    #[test]
    #[should_panic(expected = "the set's digest")]
    fn assemble_names_the_digest_of_another_set_ahead_of_a_threshold_above_one_million_parts() {
        let (set, other) = (
            quartz(Some(FINDING), Some(FINDING)),
            quartz(Some(FINDING), None),
        );
        let mut design = design(&other);
        design.thresholds = [None, None, Some(1_000_001)];
        let _ = assemble(&set, design, &ONE_LOSS);
    }

    const DO_NOTHING_PASSED: Option<Outcomes> = Some([NEW, Some(Verdict::Quiet), NEW, NEW, None]);

    fn one_breach(split: Split) -> Validity {
        let kind = Breached::DoNothingPassed;
        Validity::Invalid(vec![Breach {
            kind,
            split,
            count: 1,
        }])
    }

    #[test]
    fn an_invalid_report_of_several_changes_withholds_a_model_that_is_a_probe_id() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let stated = |model: &str| {
            let mut design = design(&set);
            design.candidate.prompt = Some("candidate prompt".to_owned());
            design.candidate.model = Some(model.to_owned());
            design
        };
        let outcomes = [DO_NOTHING_PASSED, ONE_LOSS[1]];
        let made = assemble(&set, stated("quartz-02"), &outcomes);
        assert_eq!(made.validity, one_breach(Split::Probe));
        assert_eq!(made.change, Change::Several);
        assert_eq!(made.design, stated("[withheld]"));
    }

    #[test]
    fn an_invalid_report_withholds_the_one_changed_rule_that_holds_an_expired_probe_case_s_id() {
        let id = CaseId::new("amber-01").expect("a valid id");
        let inputs = vec![(address(FINDING), Some(FINDING.to_vec()))];
        let dev = Case::new(id, Split::Dev, Label::Distinct, "amber", inputs, None);
        let cases = vec![dev.expect("a case"), case("quartz-02", None)];
        let set = CaseSet::new(cases).expect("a set");
        let stated = |rule: &str| {
            let mut design = design(&set);
            design.current.rule = Some("rule-amber-01".to_owned());
            design.candidate.rule = Some(rule.to_owned());
            design
        };
        let made = assemble(&set, stated("rule-quartz-02-b"), &[DO_NOTHING_PASSED, None]);
        assert_eq!(made.validity, one_breach(Split::Dev));
        let (from, to) = ("rule-amber-01".to_owned(), "[withheld]".to_owned());
        assert_eq!(made.change, Change::One("rule", from, to));
        assert_eq!(made.design, stated("[withheld]"));
    }

    #[derive(Default)]
    struct Recording(RefCell<Vec<Vec<u8>>>);

    impl Version for Recording {
        fn design(&self) -> version::Design {
            version::Design::default()
        }

        fn attempt(&self, pinned: &Pinned, _: &Condition) -> Option<Verdict> {
            let [input] = pinned.inputs() else {
                panic!("expected one input per case");
            };
            let mut seen = self.0.borrow_mut();
            seen.push(input.clone());
            (seen.len() == 1).then_some(Verdict::New)
        }
    }

    #[test]
    fn the_third_version_handed_in_runs_once_on_each_replayable_case() {
        let second = b"quartz finding 02";
        let cases = vec![
            case("quartz-01", Some(FINDING)),
            held("quartz-02", second, Some(second), None),
        ];
        let set = CaseSet::new(cases).expect("a set");
        let third = Recording::default();
        let made = report_with(&set, 0, [None; 3], &DoNothing, &DoNothing, &third);
        let validity = made.map(|made| made.validity);
        assert_eq!(validity, Ok(one_breach(Split::Probe)));
        let mut seen = third.0.into_inner();
        seen.sort_unstable();
        assert_eq!(seen, [FINDING, second]);
    }

    #[test]
    fn report_refuses_a_changed_input_ahead_of_a_threshold_above_one_million_parts() {
        let set = quartz(Some(FINDING), Some(b"quartz finding 02"));
        let version = Recording::default();
        let made = report(&set, 0, [None, None, Some(1_000_001)], &version, &version);
        let address = address(FINDING);
        assert_eq!(made, Err(Refused { address }));
        assert!(version.0.into_inner().is_empty());
    }

    #[test]
    fn a_model_is_withheld_where_an_id_stands_inside_a_longer_word_and_where_it_holds_two_ids() {
        let set = quartz(Some(FINDING), Some(FINDING));
        for model in ["xquartz-021", "quartz-01quartz-02"] {
            let mut stated = design(&set);
            stated.candidate.model = Some(model.to_owned());
            let made = assemble(&set, stated, &ONE_LOSS);
            let shown = made.design.candidate.model.as_deref();
            assert_eq!(shown, Some("[withheld]"), "{model}");
            for form in [text(&made), format!("{made:?}")] {
                assert!(!form.contains("quartz"), "{form}");
            }
        }
    }

    #[test]
    fn report_takes_a_threshold_at_one_million_parts_and_names_the_split_of_one_above() {
        let set = quartz(Some(FINDING), Some(FINDING));
        for (at, split) in ["dev", "holdout", "probe"].into_iter().enumerate() {
            let run = |parts| {
                let mut thresholds = [None; 3];
                thresholds[at] = Some(parts);
                super::report(&set, 0, thresholds, &DoNothing, &DoNothing)
            };
            let made = run(1_000_000).expect("a report");
            assert_eq!(made.design.thresholds[at], Some(1_000_000));
            let above = catch_unwind(AssertUnwindSafe(|| run(1_000_001)));
            let payload = above.expect_err("a panic of the report");
            let message = payload.downcast_ref::<String>().cloned();
            let named = format!("the threshold of {split} is 1000001 parts");
            assert_eq!(message, Some(named));
        }
    }

    #[test]
    fn the_design_line_states_the_largest_seed_in_decimal() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let mut design = design(&set);
        design.seed = u64::MAX;
        let rendered = text(&assemble(&set, design, &ONE_LOSS));
        let line = rendered.lines().nth(1).expect("the design line");
        let tail = " scorer=label-map/1 attempts=1 seed=18446744073709551615 resamples=999";
        assert!(
            line.starts_with("design cases=") && line.ends_with(tail),
            "{line}"
        );
    }

    #[test]
    fn assemble_names_the_changed_input_alone_behind_an_expired_one() {
        let expired = held("quartz-01", b"quartz finding 00", None, None);
        let changed = held("quartz-02", FINDING, Some(b"quartz finding 02"), None);
        let set = CaseSet::new(vec![expired, changed]).expect("a set");
        let expected = format!("the changed input {}", address(FINDING));
        for second in [ONE_LOSS[1], None] {
            assert_eq!(panicked(&set, design(&set), &[None, second]), expected);
        }
    }

    #[test]
    fn a_changed_input_comes_ahead_of_a_stale_digest() {
        let intact = quartz(Some(FINDING), Some(FINDING));
        let changed = quartz(Some(FINDING), Some(b"quartz finding 02"));
        let expected = format!("the changed input {}", address(FINDING));
        assert_eq!(panicked(&changed, design(&intact), &ONE_LOSS), expected);
    }

    #[test]
    fn a_changed_input_comes_ahead_of_an_earlier_outcome_that_follows_no_pin() {
        let set = quartz(None, Some(b"quartz finding 02"));
        let expected = format!("the changed input {}", address(FINDING));
        assert_eq!(panicked(&set, design(&set), &ONE_LOSS), expected);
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

    #[test]
    #[should_panic(expected = "the recordings")]
    fn assemble_refuses_a_replay_verdict_apart_from_the_recording() {
        let set = quartz(Some(FINDING), Some(FINDING));
        let mut outcomes = ONE_LOSS;
        if let Some(stated) = outcomes[1].as_mut() {
            stated[Arm::Replay as usize] = NEW;
        }
        let _ = assemble(&set, design(&set), &outcomes);
    }
}
