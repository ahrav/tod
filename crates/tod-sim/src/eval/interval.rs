//! The module computes pass-rate intervals with exact integer arithmetic and provides paired counts.
//!
//! Bounds are parts per million, with the lower end rounded down and the upper end rounded up. `wilson` gives one
//! case over its runs the uncorrected Wilson score interval at z = 49/25.

use tod_core::ports::entropy::InMemoryEntropy;

use crate::seed::{below, index};

/// The count of resamples of a suite's bootstrap.
pub const RESAMPLES: usize = 999;

/// A pass rate of 100% in parts per million.
pub const MILLION: u32 = 1_000_000;

/// The most runs in all that an interval admits.
pub const MOST_RUNS: u64 = 1_000_000;

/// `C / D` is z squared, (49/25)^2.
const C: u128 = 2401;
const D: u128 = 625;

/// The places of the sorted resample counts that give the lower and the upper end of the bootstrap.
const PLACES: (usize, usize) = (24, 974);

/// `Interval` holds a rate's two ends in parts per million, `lower <= upper`.
///
/// ```compile_fail,E0451
/// use tod_sim::eval::interval::Interval;
/// let _ = Interval { lower: 700_000, upper: 300_000 };
/// ```
///
/// External callers have read-only access to the bounds through `lower()` and `upper()`.
///
/// ```
/// use tod_sim::eval::interval::Interval;
/// let interval = Interval::new(300_000, 700_000).expect("ordered bounds in parts per million");
/// assert_eq!((interval.lower(), interval.upper()), (300_000, 700_000));
/// ```
///
/// ```compile_fail,E0616
/// use tod_sim::eval::interval::Interval;
/// let interval = Interval::new(300_000, 700_000).expect("ordered bounds in parts per million");
/// let _ = interval.lower;
/// ```
///
/// ```compile_fail,E0616
/// use tod_sim::eval::interval::Interval;
/// let interval = Interval::new(300_000, 700_000).expect("ordered bounds in parts per million");
/// let _ = interval.upper;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    lower: u32,
    upper: u32,
}

impl Interval {
    /// Returns an interval for ordered bounds within zero to one million parts per million.
    #[must_use]
    pub fn new(lower: u32, upper: u32) -> Option<Self> {
        (lower <= upper && upper <= MILLION).then_some(Self { lower, upper })
    }

    /// The inclusive lower bound in parts per million.
    #[must_use]
    pub const fn lower(self) -> u32 {
        self.lower
    }

    /// The inclusive upper bound in parts per million.
    #[must_use]
    pub const fn upper(self) -> u32 {
        self.upper
    }
}

/// `wilson` returns the Wilson interval of `passes` of `runs` runs of one case, or none where `runs` is 0, is
/// below `passes` or exceeds `MOST_RUNS`.
#[must_use]
pub fn wilson(passes: u64, runs: u64) -> Option<Interval> {
    over_cases(passes, runs, 1)
}

/// `over_cases` computes the Wilson interval using pass rate `passes / (sample * runs)` and sample size `sample`.
/// It returns `Some` exactly when `1 <= sample * runs <= MOST_RUNS` and `passes <= sample * runs`.
fn over_cases(passes: u64, sample: u64, runs: u64) -> Option<Interval> {
    let all = sample
        .checked_mul(runs)
        .filter(|all| (1..=MOST_RUNS).contains(all) && passes <= *all)?;
    let k = u128::from(passes);
    let r = u128::from(runs);
    let n = u128::from(all);
    let sample = u128::from(sample);
    let scale = u128::from(MILLION);
    let centre = sample * (2 * k * D + C * r) * scale;
    let square = C * sample * (4 * k * (n - k) * D + C * n * r) * scale * scale;
    let whole = 2 * n * (sample * D + C);
    let floor = square.isqrt();
    let root = floor + u128::from(floor * floor < square);
    Some(Interval {
        lower: part((centre - root) / whole),
        upper: part((centre + root).div_ceil(whole)),
    })
}

/// `part` narrows a bound of at most `MILLION` parts, and it panics if `value` exceeds `u32::MAX`.
fn part(value: u128) -> u32 {
    u32::try_from(value).expect("a bound is at most one million parts")
}

/// `shape` returns `(case_count, runs_per_case)` for a nonempty suite of equal-length, nonempty cases with at
/// most `MOST_RUNS` total runs. Otherwise it returns `None`.
fn shape<R: AsRef<[bool]>>(cases: &[R]) -> Option<(u64, u64)> {
    let runs = cases.first()?.as_ref().len();
    let all = wide(cases.len().checked_mul(runs)?);
    let admitted =
        runs > 0 && all <= MOST_RUNS && cases.iter().all(|case| case.as_ref().len() == runs);
    admitted.then_some((wide(cases.len()), wide(runs)))
}

fn wide(value: usize) -> u64 {
    u64::try_from(value).expect("a count fits in 64 bits")
}

/// `bootstrap` returns the percentile interval of `RESAMPLES` resamples of `cases` drawn from one generator
/// built from `seed`. `bootstrap` propagates `None` from `shape`. Each case draw consumes one `below` call,
/// followed by one `below` call per run drawn from that case.
fn bootstrap<R: AsRef<[bool]>>(cases: &[R], seed: u64) -> Option<Interval> {
    let (count, runs) = shape(cases)?;
    let stream = InMemoryEntropy::new(seed);
    let mut counts = [0_u64; RESAMPLES];
    for resample in &mut counts {
        for _ in 0..count {
            let case = cases[index(below(&stream, count))].as_ref();
            for _ in 0..runs {
                *resample += u64::from(case[index(below(&stream, runs))]);
            }
        }
    }
    counts.sort_unstable();
    let (low, high) = places(&counts);
    let (scale, all) = (u128::from(MILLION), u128::from(count * runs));
    Some(Interval {
        lower: part(u128::from(low) * scale / all),
        upper: part((u128::from(high) * scale).div_ceil(all)),
    })
}

const fn places(sorted: &[u64; RESAMPLES]) -> (u64, u64) {
    (sorted[PLACES.0], sorted[PLACES.1])
}

/// `suite` returns the least interval that holds the bootstrap interval of `cases` at `seed` and the Wilson
/// interval at the suite's rate with its count of cases as the sample size. `suite` propagates `None` from
/// `shape`. The bootstrap takes the cases in the order given. For at most `MOST_RUNS` cases, `suite` calls
/// `as_ref` once on each case and computes the shape check, the pass count and every draw from that view.
///
/// `suite` returns `None` if `cases` is empty, any case is empty, run counts differ between cases, or the total
/// run count exceeds `MOST_RUNS`.
#[must_use]
pub fn suite<R: AsRef<[bool]>>(cases: &[R], seed: u64) -> Option<Interval> {
    if wide(cases.len()) > MOST_RUNS {
        return None;
    }
    let views: Vec<&[bool]> = cases.iter().map(AsRef::as_ref).collect();
    let (count, runs) = shape(&views)?;
    let passes = views
        .iter()
        .map(|case| case.iter().filter(|run| **run).count())
        .sum::<usize>();
    let wilson = over_cases(wide(passes), count, runs)?;
    let drawn = bootstrap(&views, seed)?;
    Some(Interval {
        lower: drawn.lower.min(wilson.lower),
        upper: drawn.upper.max(wilson.upper),
    })
}

/// `meets` returns `true` when the lower bound reaches or exceeds `threshold` (in parts per million). An absent
/// interval meets no threshold.
#[must_use]
pub fn meets(interval: Option<Interval>, threshold: u32) -> bool {
    interval.is_some_and(|interval| interval.lower >= threshold)
}

/// `differ` returns `true` when both intervals exist and share no point; touching ends share one.
#[must_use]
pub fn differ(first: Option<Interval>, second: Option<Interval>) -> bool {
    first
        .zip(second)
        .is_some_and(|(first, second)| first.upper < second.lower || second.upper < first.lower)
}

/// `inside` uses exact cross products to test `passes`/`runs` against inclusive bounds. An absent interval
/// accepts every rate.
#[must_use]
pub fn inside(interval: Option<Interval>, passes: u64, runs: u64) -> bool {
    passes > runs
        || interval.is_none_or(|interval| {
            let (rate, runs) = (u128::from(passes) * u128::from(MILLION), u128::from(runs));
            u128::from(interval.lower) * runs <= rate && rate <= u128::from(interval.upper) * runs
        })
}

/// `Pairs` holds the paired outcomes of two versions, where a pair is one case and one run index under both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pairs {
    /// The pairs that fail under the current version and pass under the candidate.
    pub wins: u64,
    /// The pairs that pass under the current version and fail under the candidate.
    pub losses: u64,
    /// The sample size includes pairs whose outcomes agree.
    pub pairs: u64,
    /// The ascending indexes of the cases that hold a win, each once.
    pub recovered: Vec<usize>,
    /// The ascending indexes of the cases that hold a loss, each once.
    pub regressed: Vec<usize>,
}

/// `pairs` pairs each run of `current` with the run of the same case and index of `candidate`. It returns
/// `None` when the two suites hold unequal counts of cases, or of one case's runs.
///
/// The caller must supply `current` and `candidate` in the same case order.
#[must_use]
pub fn pairs<A, B>(current: &[A], candidate: &[B]) -> Option<Pairs>
where
    A: AsRef<[bool]>,
    B: AsRef<[bool]>,
{
    if current.len() != candidate.len() {
        return None;
    }
    let mut paired = Pairs::default();
    for (case, (before, after)) in current.iter().zip(candidate).enumerate() {
        let (before, after) = (before.as_ref(), after.as_ref());
        if before.len() != after.len() {
            return None;
        }
        let runs = before.iter().zip(after);
        let wins = wide(runs.clone().filter(|(was, is)| !**was && **is).count());
        let losses = wide(runs.filter(|(was, is)| **was && !**is).count());
        if wins > 0 {
            paired.recovered.push(case);
        }
        if losses > 0 {
            paired.regressed.push(case);
        }
        paired.wins += wins;
        paired.losses += losses;
        paired.pairs += wide(before.len());
    }
    Some(paired)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{
        Interval, Pairs, RESAMPLES, bootstrap, differ, inside, meets, over_cases, pairs, places,
        shape, suite, wilson,
    };

    const T: bool = true;
    const F: bool = false;

    fn at(lower: u32, upper: u32) -> Option<Interval> {
        Some(Interval { lower, upper })
    }

    #[test]
    fn interval_construction_checks_order_and_scale() {
        assert_eq!(Interval::new(700000, 300000), None);
        assert_eq!(Interval::new(0, 1000001), None);
        for (lo, hi) in [(0, 0), (0, 1000000), (300000, 700000), (1000000, 1000000)] {
            let interval = Interval::new(lo, hi).expect("ordered bounds in parts per million");
            assert_eq!((interval.lower(), interval.upper()), (lo, hi));
            assert!(!differ(Some(interval), Some(interval)));
        }
    }

    fn flat(passes: u64, cases: u64) -> Vec<[bool; 1]> {
        (0..cases).map(|case| [case < passes]).collect()
    }

    const NESTED: [[bool; 3]; 6] = [
        [T, T, T],
        [T, T, F],
        [T, F, T],
        [F, F, T],
        [F, F, F],
        [T, T, T],
    ];

    struct Counted {
        runs: Vec<bool>,
        calls: Cell<usize>,
    }

    impl AsRef<[bool]> for Counted {
        fn as_ref(&self) -> &[bool] {
            let earlier = self.calls.replace(self.calls.get() + 1);
            &self.runs[..self.runs.len().saturating_sub(earlier.min(1))]
        }
    }

    fn counted(runs: &[bool]) -> Counted {
        let (runs, calls) = (runs.to_vec(), Cell::new(0));
        Counted { runs, calls }
    }

    #[test]
    fn wilson_gives_the_pinned_vectors() {
        let rows = [
            (0, 1, 0, 793457),
            (1, 1, 206543, 1000000),
            (0, 3, 0, 561507),
            (1, 3, 61490, 792346),
            (2, 3, 207654, 938510),
            (3, 3, 438493, 1000000),
            (5, 10, 236589, 763411),
            (9, 10, 595843, 982125),
            (28, 40, 545696, 819254),
            (40, 40, 912375, 1000000),
            (500000, 1000000, 499020, 500980),
            (0, 1000000, 0, 4),
            (1000000, 1000000, 999996, 1000000),
        ];
        for (passes, runs, lower, upper) in rows {
            assert_eq!(wilson(passes, runs), at(lower, upper), "({passes}, {runs})");
        }
    }

    #[test]
    fn wilson_refuses_no_run_more_passes_than_runs_and_too_many_runs() {
        for (passes, runs) in [(0, 0), (2, 1), (1, 1000001)] {
            assert_eq!(wilson(passes, runs), None, "({passes}, {runs})");
        }
    }

    #[test]
    fn wilson_over_every_pair_up_to_300_runs_sums_mirrors_and_has_width() {
        let (mut count, mut lowers, mut uppers) = (0_u64, 0_u64, 0_u64);
        for runs in 1..=300 {
            for passes in 0..=runs {
                let interval = wilson(passes, runs).expect("an admitted pair");
                let mirror = wilson(runs - passes, runs).expect("an admitted pair");
                assert_eq!(interval.lower, 1000000 - mirror.upper, "({passes}, {runs})");
                assert!(interval.lower < interval.upper, "({passes}, {runs})");
                count += 1;
                lowers += u64::from(interval.lower);
                uppers += u64::from(interval.upper);
            }
        }
        assert_eq!((count, lowers, uppers), (45450, 20054544319, 25395455681));
    }

    #[test]
    fn the_bootstrap_gives_the_pinned_vectors_at_seeds_0_and_7() {
        let rows = [
            (28, 40, 0, 550000, 825000),
            (28, 40, 7, 550000, 825000),
            (20, 40, 0, 325000, 650000),
            (20, 40, 7, 350000, 650000),
            (6, 12, 0, 250000, 750000),
            (30, 40, 0, 600000, 875000),
            (36, 40, 0, 800000, 975000),
        ];
        for (passes, cases, seed, lower, upper) in rows {
            let interval = bootstrap(&flat(passes, cases), seed);
            assert_eq!(
                interval,
                at(lower, upper),
                "flat-{passes}-of-{cases}, {seed}"
            );
        }
        assert_eq!(bootstrap(&NESTED, 0), at(277777, 944445));
        assert_eq!(bootstrap(&NESTED, 7), at(277777, 888889));
        let flipped: Vec<[bool; 1]> = flat(28, 40).iter().map(|[run]| [!run]).collect();
        assert_eq!(bootstrap(&flipped, 0), at(175000, 450000));
    }

    #[test]
    fn the_bootstrap_of_one_case_draws_the_case_and_reads_each_drawn_run() {
        let one_case = [[T, T, T, T, T, T, F, F, F, F, F, F]];
        assert_eq!(bootstrap(&one_case, 0), at(250000, 833334));
        assert_eq!(bootstrap(&one_case, 7), at(250000, 750000));
    }

    #[test]
    fn the_bootstrap_s_ends_stand_at_the_two_places_where_a_neighbouring_place_differs() {
        assert_eq!(bootstrap(&flat(26, 40), 7), at(500000, 800000));
        assert_eq!(bootstrap(&flat(26, 40), 0), at(475000, 800000));
        assert_eq!(bootstrap(&flat(15, 40), 0), at(225000, 550000));
        assert_eq!(bootstrap(&flat(28, 40), 7), at(550000, 825000));
    }

    #[test]
    fn the_bootstrap_moves_with_a_seed_above_32_bits() {
        assert_eq!(bootstrap(&NESTED, 1 << 32), at(277777, 888889));
        assert_eq!(bootstrap(&flat(20, 40), 1 << 63), at(350000, 650000));
    }

    #[test]
    fn the_bootstrap_s_ends_read_the_last_and_the_first_resample_s_own_tallies() {
        let last = "the 998th resample tallies 9 and the 999th tallies 25";
        assert_eq!(bootstrap(&flat(15, 40), 3), at(225000, 550000), "{last}");
        let first =
            "the first resample tallies 40, and 37 with its case draws ahead of its run draws";
        assert_eq!(bootstrap(&flat(36, 40), 70), at(775000, 1000000), "{first}");
    }

    #[test]
    fn the_bootstrap_of_an_all_pass_or_all_fail_suite_has_no_width() {
        for cases in 1..=12 {
            for runs in 1..=4 {
                for seed in [0, 7] {
                    let name = format!("{cases} cases of {runs} runs at {seed}");
                    let passing = vec![vec![T; runs]; cases];
                    let failing = vec![vec![F; runs]; cases];
                    assert_eq!(bootstrap(&passing, seed), at(1000000, 1000000), "{name}");
                    assert_eq!(bootstrap(&failing, seed), at(0, 0), "{name}");
                }
            }
        }
    }

    #[test]
    fn the_pick_over_the_sorted_values_0_to_998_is_24_and_974() {
        let sorted: [u64; 999] = std::array::from_fn(|place| u64::try_from(place).unwrap());
        assert_eq!(RESAMPLES, 999);
        assert_eq!(places(&sorted), (24, 974));
    }

    #[test]
    fn two_calls_agree_and_a_suite_computed_after_another_keeps_its_interval() {
        assert_eq!(bootstrap(&flat(28, 40), 0), at(550000, 825000));
        assert_eq!(bootstrap(&flat(20, 40), 0), at(325000, 650000));
        assert_eq!(bootstrap(&NESTED, 7), bootstrap(&NESTED, 7));
        assert_eq!(bootstrap(&flat(20, 40), 0), bootstrap(&flat(20, 40), 0));
    }

    #[test]
    fn the_union_gives_the_pinned_vectors_at_seed_0() {
        let rows = [
            (28, 40, 545696, 825000),
            (30, 40, 598057, 875000),
            (36, 40, 769479, 975000),
            (39, 40, 871183, 1000000),
            (40, 40, 912375, 1000000),
            (20, 40, 325000, 650000),
            (12, 12, 757499, 1000000),
            (6, 12, 250000, 750000),
            (0, 40, 0, 87625),
            (0, 12, 0, 242501),
            (1, 1, 206543, 1000000),
        ];
        for (passes, cases, lower, upper) in rows {
            let interval = suite(&flat(passes, cases), 0);
            assert_eq!(interval, at(lower, upper), "flat-{passes}-of-{cases}");
        }
        assert_eq!(suite(&NESTED, 0), at(260090, 944445));
    }

    #[test]
    fn the_union_moves_with_the_seed_where_the_bootstrap_gives_an_end() {
        assert_eq!(suite(&NESTED, 7), at(260090, 888889));
        assert_eq!(suite(&flat(20, 40), 7), at(350000, 650000));
        let flipped = NESTED.map(|case| case.map(|run| !run));
        assert_eq!(suite(&flipped, 0), at(55555, 739910));
        assert_eq!(suite(&flipped, 7), at(111111, 739910));
    }

    #[test]
    fn the_union_reads_one_view_of_each_case_and_none_above_the_bound_on_cases() {
        let cases = NESTED.map(|runs| counted(&runs));
        assert_eq!(suite(&cases, 0), at(260090, 944445));
        assert_eq!(cases.map(|case| case.calls.get()), [1; 6]);
        let most: Vec<Counted> = (0..1000000).map(|_| counted(&[])).collect();
        assert_eq!(suite(&most, 0), None);
        assert!(most.iter().all(|case| case.calls.get() == 1));
        let over: Vec<Counted> = (0..1000001).map(|_| counted(&[])).collect();
        assert_eq!(suite(&over, 0), None);
        assert!(over.iter().all(|case| case.calls.get() == 0));
    }

    #[test]
    fn the_wilson_interval_over_cases_gives_the_pinned_vectors() {
        assert_eq!(over_cases(11, 6, 3), at(260090, 875389));
        assert_eq!(over_cases(500000, 4000, 250), at(484512, 515488));
        assert_eq!(over_cases(500000, 1, 1000000), at(54619, 945381));
    }

    #[test]
    fn the_wilson_interval_over_cases_takes_the_least_root_of_f3() {
        assert_eq!(over_cases(1126, 1, 2743), at(37609, 925420));
        assert_eq!(over_cases(1617, 1, 2743), at(74580, 962391));
    }

    #[test]
    fn the_union_refuses_too_many_runs_no_case_no_run_and_unequal_runs() {
        assert_eq!(shape(&vec![[F]; 1000001]), None);
        assert_eq!(suite(&vec![[F]; 1000001], 0), None);
        assert_eq!(suite::<[bool; 1]>(&[], 0), None);
        assert_eq!(suite(&[[F; 0]], 0), None);
        assert_eq!(suite(&[vec![T], vec![T, F]], 0), None);
        assert_eq!(suite(&[vec![T, F], vec![T]], 0), None);
        assert_eq!(suite(&[vec![T, F], vec![T, F], vec![T]], 0), None);
        assert_eq!(suite(&[vec![T], vec![F], vec![T, F]], 0), None);
        assert_eq!(bootstrap(&vec![[F]; 1000001], 0), None);
        assert_eq!(bootstrap::<[bool; 1]>(&[], 0), None);
        assert_eq!(bootstrap(&[[F; 0]], 0), None);
        assert_eq!(bootstrap(&[vec![T], vec![T, F]], 0), None);
        assert_eq!(shape(&[[F; 0]]), None);
        assert_eq!(over_cases(0, 1000001, 1), None);
        assert_eq!(over_cases(0, 0, 1), None);
        assert_eq!(over_cases(0, 1, 0), None);
        assert_eq!(over_cases(4, 1, 3), None);
        assert_eq!(over_cases(0, (1 << 63) + 1, 2), None);
        assert_eq!(over_cases(0, u64::MAX, u64::MAX), None);
        assert_eq!(shape(&vec![[F]; 1000000]), Some((1000000, 1)));
        let (thousand, longer) = ([F; 1000], [F; 1001]);
        assert_eq!(shape(&vec![&thousand[..]; 1000]), Some((1000, 1000)));
        assert_eq!(shape(&vec![&longer[..]; 1000]), None);
        assert_eq!(shape(&vec![&thousand[..]; 1001]), None);
        assert_eq!(over_cases(0, 1000, 1001), None);
        assert_eq!(over_cases(0, 1001, 1000), None);
    }

    #[test]
    fn every_flat_suite_up_to_12_cases_holds_its_rate_and_has_width() {
        for cases in 1..=12 {
            for passes in 0..=cases {
                for seed in [0, 7] {
                    let name = format!("flat-{passes}-of-{cases} at {seed}");
                    let interval = suite(&flat(passes, cases), seed).expect("an admitted suite");
                    let (lower, upper) = (u64::from(interval.lower), u64::from(interval.upper));
                    assert!(lower * cases <= passes * 1000000, "{name}");
                    assert!(passes * 1000000 <= upper * cases, "{name}");
                    assert!(lower < upper, "{name}");
                }
            }
        }
    }

    #[test]
    fn a_threshold_is_met_where_the_lower_end_reaches_it() {
        let interval = suite(&flat(28, 40), 0);
        assert_eq!(interval, at(545696, 825000));
        assert!(meets(interval, 545695));
        assert!(meets(interval, 545696));
        assert!(!meets(interval, 545697));
        assert!(!meets(interval, 700000));
        assert!(meets(at(0, 0), 0));
    }

    #[test]
    fn a_rate_is_inside_by_a_comparison_closed_at_both_ends() {
        let interval = suite(&flat(28, 40), 0);
        assert_eq!(interval, at(545696, 825000));
        let rows = [
            (21, 40, false),
            (34, 40, false),
            (22, 40, true),
            (33, 40, true),
            (615, 1127, true),
            (412, 755, false),
            (82519, 100023, false),
            (40, 40, false),
            (0, 40, false),
        ];
        for (passes, runs, expected) in rows {
            assert_eq!(inside(interval, passes, runs), expected, "{passes}/{runs}");
        }
        assert!(inside(at(912375, 1000000), 40, 40));
        assert!(inside(at(0, 87625), 0, 40));
        assert!(!inside(at(0, 0), 1, 1));
        let interval = suite(&flat(6, 12), 0);
        assert_eq!(interval, at(250000, 750000));
        let rows = [
            (3, true),
            (9, true),
            (2, false),
            (10, false),
            (12, false),
            (0, false),
        ];
        for (passes, expected) in rows {
            assert_eq!(inside(interval, passes, 12), expected, "{passes} of 12");
        }
        let rows = [
            (4611686018427387903, false),
            (4611686018427387904, true),
            (13835058055282163711, true),
            (13835058055282163712, false),
        ];
        for (passes, expected) in rows {
            let name = format!("{passes} of {}", u64::MAX);
            assert_eq!(inside(interval, passes, u64::MAX), expected, "{name}");
        }
    }

    #[test]
    fn counts_with_more_passes_than_runs_or_no_run_read_inside() {
        for interval in [at(250000, 750000), at(0, 0), at(1000000, 1000000)] {
            for (passes, runs) in [(0, 0), (1, 0), (5, 0), (2, 1), (41, 40)] {
                assert!(inside(interval, passes, runs), "{passes}/{runs}");
            }
        }
    }

    #[test]
    fn two_intervals_differ_where_they_share_no_point() {
        let (flat_28, flat_30) = (suite(&flat(28, 40), 0), suite(&flat(30, 40), 0));
        let (flat_36, flat_20) = (suite(&flat(36, 40), 0), suite(&flat(20, 40), 0));
        assert_eq!((flat_28, flat_30), (at(545696, 825000), at(598057, 875000)));
        assert_eq!((flat_36, flat_20), (at(769479, 975000), at(325000, 650000)));
        assert!(!differ(flat_28, flat_30));
        assert!(differ(flat_36, flat_20));
        assert!(!differ(at(200000, 500000), at(500000, 800000)));
        assert!(!differ(at(500000, 800000), at(200000, 500000)));
        assert!(differ(at(200000, 499999), at(500000, 800000)));
        assert!(differ(at(500000, 800000), at(200000, 499999)));
        assert!(!differ(flat_20, at(250000, 750000)));
        assert!(!differ(at(250000, 750000), flat_20));
        assert!(differ(at(0, 0), at(1000000, 1000000)));
    }

    #[test]
    fn an_absent_interval_reads_not_met_not_different_and_inside() {
        assert!(!meets(None, 0));
        assert!(!differ(None, at(0, 0)));
        assert!(!differ(at(1000000, 1000000), None));
        assert!(!differ(None, None));
        assert!(inside(None, 0, 1));
        assert!(inside(None, 1, 1));
    }

    fn counts(paired: Pairs) -> (u64, u64, u64, Vec<usize>, Vec<usize>) {
        let (wins, losses, sample) = (paired.wins, paired.losses, paired.pairs);
        (wins, losses, sample, paired.recovered, paired.regressed)
    }

    #[test]
    fn pairs_give_the_pinned_counts_and_lists() {
        let suite = flat(28, 40);
        let same = pairs(&suite, &suite).map(counts);
        assert_eq!(same, Some((0, 0, 40, vec![], vec![])));
        let mut swapped = suite.clone();
        swapped[3] = [F];
        swapped[30] = [T];
        let swap = pairs(&suite, &swapped).map(counts);
        assert_eq!(swap, Some((1, 1, 40, vec![30], vec![3])));
        let two_runs = pairs(&[[T, F], [T, T], [F, F]], &[[F, T], [T, T], [F, T]]).map(counts);
        assert_eq!(two_runs, Some((2, 1, 6, vec![0, 2], vec![0])));
        let vectors = [vec![F, T], vec![T, T], vec![F, T]];
        let mixed = pairs(&[[T, F], [T, T], [F, F]], &vectors).map(counts);
        assert_eq!(mixed, Some((2, 1, 6, vec![0, 2], vec![0])));
        let ragged = [vec![T, F, T], vec![T], vec![F, F]];
        let uneven = pairs(&ragged, &[vec![F, T, T], vec![T], vec![F, T]]).map(counts);
        assert_eq!(uneven, Some((2, 1, 6, vec![0, 2], vec![0])));
        let doubled = pairs(&[[F, F], [T, T], [T, F]], &[[T, T], [F, F], [F, F]]).map(counts);
        assert_eq!(doubled, Some((2, 3, 6, vec![0], vec![1, 2])));
        let none: [[bool; 1]; 0] = [];
        let empty = pairs(&none, &none).map(counts);
        assert_eq!(empty, Some((0, 0, 0, vec![], vec![])));
        let hollow = [vec![T, F], vec![], vec![F]];
        let beside = pairs(&hollow, &[vec![F, F], vec![], vec![T]]).map(counts);
        assert_eq!(beside, Some((1, 1, 3, vec![2], vec![0])));
    }

    #[test]
    fn pairs_refuse_unequal_counts_of_cases_or_of_one_case_s_runs() {
        assert_eq!(pairs(&flat(2, 3), &flat(2, 4)), None);
        assert_eq!(pairs(&flat(2, 4), &flat(2, 3)), None);
        assert_eq!(pairs(&[vec![T, F]], &[vec![T]]), None);
        assert_eq!(
            pairs(&[vec![T, F], vec![T]], &[vec![T, F], vec![T, T]]),
            None
        );
        assert_eq!(pairs(&[vec![T, F], vec![T]], &[vec![T], vec![T, F]]), None);
    }

    #[test]
    fn wins_less_losses_is_the_candidate_s_passes_less_the_current_s() {
        let suites: Vec<[[bool; 2]; 2]> = (0..16_u8)
            .map(|bits| {
                [
                    [bits & 1 != 0, bits & 2 != 0],
                    [bits & 4 != 0, bits & 8 != 0],
                ]
            })
            .collect();
        let passes = |suite: &[[bool; 2]; 2]| {
            suite
                .iter()
                .flatten()
                .map(|run| u64::from(*run))
                .sum::<u64>()
        };
        for current in &suites {
            for candidate in &suites {
                let paired = pairs(current, candidate).expect("equal shapes");
                let (gained, lost) = (
                    paired.wins + passes(current),
                    paired.losses + passes(candidate),
                );
                assert_eq!(gained, lost, "{current:?} then {candidate:?}");
                assert_eq!(paired.pairs, 4);
            }
        }
    }
}
