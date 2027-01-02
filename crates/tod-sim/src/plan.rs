//! The workload plan of a run, computed before its first step: the arrivals, the rows, the cancel set and the
//! expected work. This module holds the plan of the `burst` scenario, whose expected work is an empty task list.

use std::ops::RangeInclusive;

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::predicates::ExpectedWork;
use tod_core::records::{Cost, SourceId};

use crate::seed::{below, index};
use crate::world::{Fixture, FixtureSource};

/// The trace kind of the plan's count of pushes, repeats included.
pub const KIND_PUSHES: u16 = 0x0410;
/// The trace kind of the planned repeats: those inside a read in the high 32 bits, across reads in the low.
pub const KIND_REPEATS: u16 = 0x0411;
/// The trace kind of the second source's share: 1 where it receives arrivals, 0 where it stays unread.
pub const KIND_SPLIT: u16 = 0x0412;
/// One record per distinct delivery, in original push order: key in the high 32 bits, source in the low.
pub const KIND_SOURCE: u16 = 0x0413;
/// The repeat's ordinal in the high 32 bits and its original's index among `KIND_SOURCE` records in the low.
pub const KIND_ORIGINAL: u16 = 0x0414;
/// The trace kind of the pumps' batch range: its start in the high 32 bits, its end in the low.
pub const KIND_BATCH: u16 = 0x0415;

/// The fewest and the most pushes of a plan, repeats included. At most 50 keeps the liveness bound of a plan
/// with an empty task list, six port calls for each arrival doubled, at or under 600 port calls.
pub const PUSHES: RangeInclusive<u64> = 20..=50;
/// The most repeats of each of the two kinds, inside a read and across reads.
pub const MAX_REPEATS: u64 = 3;
/// One source draw per distinct delivery at maximum plan capacity.
const SOURCE_DRAWS: usize = *PUSHES.end() as usize;
/// The original draws of a plan, one for each repeat of the two kinds.
const ORIGINAL_DRAWS: usize = 2 * MAX_REPEATS as usize;
const _: () = {
    assert!(*PUSHES.start() <= *PUSHES.end() && MAX_REPEATS >= 1);
    assert!(SOURCE_DRAWS as u64 == *PUSHES.end() && ORIGINAL_DRAWS as u64 == 2 * MAX_REPEATS);
    assert!(
        *PUSHES.start() >= 2 * MAX_REPEATS + 2,
        "the fewest pushes leave two distinct deliveries, one for each source of a shared plan"
    );
};
/// The staleness bound of the first source, which receives arrivals in every plan.
pub const STALE_AFTER_MS: u64 = 60_000;
/// The staleness bound of the second source. It lies below the first, so while the second source stays unread
/// its fixed bound is the nearest stored instant.
pub const SECOND_STALE_AFTER_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The pumps run from the start. A source's later arrivals wait until it has stored a share of its earlier
    /// ones, so pushes fall inside running verbs. In half the plans both sources receive arrivals, and a source's
    /// first half of keys goes at once; in the other half every arrival goes to the first source and its first
    /// three quarters of keys go at once, so a read of a large plan finds more deliveries than one intake commit
    /// holds.
    Interleaved,
    /// The burst is pushed while the first probe is in flight and the pumps rest; the pumps start after the
    /// burst's last push. The second source receives arrivals in half the plans and stays unread in the other
    /// half.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The push goes at the first chance.
    Free,
    /// A probe is in flight.
    Probe,
    /// The source's stored length is at least this many deliveries.
    Stored(usize),
    /// The store holds an event of the push's own delivery, which its original stored.
    Event,
}

/// One planned push: the fixture ordinal of its source, its key ordinal and its hold. A repeat shares its
/// original's key ordinal and source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned {
    pub source: usize,
    pub key: usize,
    pub hold: Hold,
    pub repeat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurstPlan {
    pub fixture: Fixture,
    /// The pushes in the scenario's order.
    pub arrivals: Vec<Planned>,
    pub batch: RangeInclusive<usize>,
    /// The pumps rest while fewer than this many pushes stand.
    pub rest: usize,
    pub expected: ExpectedWork,
    /// The plan's decisions, each a trace kind and its value.
    pub decisions: Vec<(u16, u64)>,
}

/// `high` in the high 32 bits and `low` in the low.
///
/// # Panics
///
/// Where either value does not fit in 32 bits.
fn packed(high: usize, low: usize) -> u64 {
    let high = u32::try_from(high).expect("a plan value fits in 32 bits");
    let low = u32::try_from(low).expect("a plan value fits in 32 bits");
    (u64::from(high) << 32) | u64::from(low)
}

/// The two sources of every `burst` fixture, `alpha` and `beta`; the destination and subject lists are empty.
#[must_use]
pub fn fixture() -> Fixture {
    let source = |name: &str, stale_after_ms| FixtureSource {
        source: SourceId::new(name).expect("a valid source"),
        stale_after_ms,
        cap: Cost::from_billionths(0),
    };
    Fixture {
        sources: vec![
            source("alpha", STALE_AFTER_MS),
            source("beta", SECOND_STALE_AFTER_MS),
        ],
        destinations: Vec::new(),
        subjects: 0,
        ladders: Vec::new(),
        links: 0,
    }
}

/// All shapes and repeat modes consume the same number of entropy draws. In shared plans the first delivery
/// on each source uses key 0; every other original uses its ordinal as its key.
/// With `duplicate` enabled, inside-read repeats follow their originals with the same hold. The first original
/// has a repeat so a read of at least two can take both. Across-read repeats wait for their original's event.
#[must_use]
pub fn burst(params: &InMemoryEntropy, shape: Shape, repeats: bool) -> BurstPlan {
    let (low, high) = (*PUSHES.start(), *PUSHES.end());
    let pushes = index(low + below(params, high - low + 1));
    let drawn_inside = index(1 + below(params, MAX_REPEATS));
    let drawn_across = index(1 + below(params, MAX_REPEATS));
    let shared = below(params, 2) == 1;
    let (inside, across) = if repeats {
        (drawn_inside, drawn_across)
    } else {
        (0, 0)
    };
    let lump = shape == Shape::Interleaved && !shared;
    let distinct = pushes - inside - across;
    let source_draws: [u64; SOURCE_DRAWS] = std::array::from_fn(|_| below(params, 2));
    let width = u64::try_from(distinct).expect("a count fits in u64");
    let original_draws: [u64; ORIGINAL_DRAWS] = std::array::from_fn(|_| below(params, width));
    let start = 2 + index(below(params, 4));
    let end = COMMIT_BOUND + 1 + index(below(params, 30));
    let sources = assign(&source_draws[..distinct], shared);
    let other_first = sources.iter().position(|&source| source != sources[0]);
    let deliveries: Vec<_> = sources
        .iter()
        .zip(holds(shape, &sources, lump))
        .enumerate()
        .map(|(ordinal, (&source, hold))| Planned {
            source,
            key: if Some(ordinal) == other_first {
                0
            } else {
                ordinal
            },
            hold,
            repeat: false,
        })
        .collect();
    let mut originals: Vec<usize> = original_draws[..inside + across]
        .iter()
        .map(|&drawn| index(drawn))
        .collect();
    if inside > 0 {
        originals[0] = 0;
    }
    let mut decisions = vec![
        (KIND_PUSHES, packed(0, pushes)),
        (KIND_REPEATS, packed(inside, across)),
        (KIND_SPLIT, u64::from(shared)),
    ];
    decisions.extend(
        deliveries
            .iter()
            .map(|a| (KIND_SOURCE, packed(a.key, a.source))),
    );
    decisions.extend(
        originals
            .iter()
            .enumerate()
            .map(|(repeat, &original)| (KIND_ORIGINAL, packed(repeat, original))),
    );
    decisions.push((KIND_BATCH, packed(start, end)));
    let arrivals = arrivals(&deliveries, &originals, inside);
    let rest = arrivals
        .iter()
        .filter(|planned| planned.hold == Hold::Probe)
        .count();
    BurstPlan {
        fixture: fixture(),
        arrivals,
        batch: start..=end,
        rest,
        expected: ExpectedWork::new(Vec::new()),
        decisions,
    }
}

/// Unshared plans use source 0. Shared plans use the draws unless all agree, when the last delivery switches sources.
fn assign(draws: &[u64], shared: bool) -> Vec<usize> {
    let mut sources: Vec<usize> = draws
        .iter()
        .map(|&drawn| if shared { index(drawn) } else { 0 })
        .collect();
    if shared
        && let Some((last, rest)) = sources.split_last_mut()
        && !rest.is_empty()
        && rest.iter().all(|source| source == last)
    {
        *last = 1 - *last;
    }
    sources
}

/// Inside-read repeats follow their original delivery. Across-read repeats follow all originals.
fn arrivals(deliveries: &[Planned], originals: &[usize], inside: usize) -> Vec<Planned> {
    let mut arrivals = Vec::new();
    for (ordinal, &planned) in deliveries.iter().enumerate() {
        arrivals.push(planned);
        let twins = originals[..inside]
            .iter()
            .filter(|&&original| original == ordinal);
        arrivals.extend(twins.map(|_| Planned {
            repeat: true,
            ..planned
        }));
    }
    arrivals.extend(originals[inside..].iter().map(|&original| Planned {
        hold: Hold::Event,
        repeat: true,
        ..deliveries[original]
    }));
    arrivals
}

/// The hold of each distinct key. A stopped burst waits for a probe. Interleaved, a source's first half of keys,
/// by their order among the source's keys and rounded up, go at once, or its first three quarters where `lump`
/// holds; a later key at index `i` among all of its source's keys waits until the source has stored `i / 2`
/// deliveries, which the part that goes at once reaches.
fn holds(shape: Shape, sources: &[usize], lump: bool) -> Vec<Hold> {
    if shape == Shape::Stopped {
        return vec![Hold::Probe; sources.len()];
    }
    let mut counts = [0_usize; 2];
    for &source in sources {
        counts[source] += 1;
    }
    let mut seen = [0_usize; 2];
    let mut holds = Vec::with_capacity(sources.len());
    for &source in sources {
        let at = seen[source];
        seen[source] += 1;
        let free = if lump {
            (3 * counts[source]).div_ceil(4)
        } else {
            counts[source].div_ceil(2)
        };
        holds.push(if at < free {
            Hold::Free
        } else {
            Hold::Stored(at / 2)
        });
    }
    holds
}

#[cfg(test)]
mod tests {
    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::ports::intake::COMMIT_BOUND;

    use super::{
        BurstPlan, Hold, KIND_BATCH, KIND_ORIGINAL, KIND_PUSHES, KIND_REPEATS, KIND_SOURCE,
        KIND_SPLIT, PUSHES, Shape, assign, burst, packed,
    };
    use crate::scenarios::burst::{I1, I5};
    use crate::seed::{Stream, stream};

    fn plans() -> impl Iterator<Item = (u64, Shape, bool, BurstPlan)> {
        let shapes = [Shape::Interleaved, Shape::Stopped];
        (0..64).flat_map(move |seed| {
            shapes.into_iter().flat_map(move |shape| {
                [false, true].map(|repeats| {
                    let plan = burst(&InMemoryEntropy::new(seed), shape, repeats);
                    (seed, shape, repeats, plan)
                })
            })
        })
    }

    #[test]
    fn a_plan_holds_20_to_50_pushes_and_a_batch_range_across_the_commit_bound() {
        for (seed, _, _, plan) in plans() {
            let pushes = u64::try_from(plan.arrivals.len()).expect("a count");
            assert!(PUSHES.contains(&pushes), "seed {seed}: {pushes}");
            assert!(*plan.batch.start() <= 5 && *plan.batch.start() >= 2);
            assert!(*plan.batch.end() > COMMIT_BOUND, "seed {seed}");
            assert!(plan.expected.tasks.is_empty());
            assert_eq!(plan.decisions[0], (KIND_PUSHES, pushes), "seed {seed}");
            assert_eq!(plan.decisions.last().map(|d| d.0), Some(KIND_BATCH));
        }
    }

    #[test]
    fn repeats_enter_where_the_run_enables_duplicate_and_each_stands_where_its_kind_needs() {
        for (seed, shape, repeats, plan) in plans() {
            let twins = plan.arrivals.iter().filter(|a| a.repeat).count();
            assert_eq!(twins > 0, repeats, "seed {seed} {shape:?}");
            let (mut inside, mut across) = (0, 0);
            for (at, arrival) in plan.arrivals.iter().enumerate() {
                if !arrival.repeat {
                    continue;
                }
                assert!(
                    plan.arrivals[..at].iter().any(|a| {
                        !a.repeat && a.source == arrival.source && a.key == arrival.key
                    })
                );
                if arrival.hold == Hold::Event {
                    across += 1;
                    let later = &plan.arrivals[at..];
                    assert!(later.iter().all(|a| a.hold == Hold::Event), "seed {seed}");
                } else {
                    inside += 1;
                    let ahead = &plan.arrivals[at - 1];
                    assert_eq!(
                        (ahead.source, ahead.key, ahead.hold),
                        (arrival.source, arrival.key, arrival.hold)
                    );
                }
            }
            let expected = if repeats { plan.decisions[1].1 } else { 0 };
            assert_eq!(plan.decisions[1].0, KIND_REPEATS);
            assert_eq!(
                ((inside as u64) << 32) | across as u64,
                expected,
                "seed {seed}"
            );
            assert!(!repeats || (inside > 0 && across > 0), "seed {seed}");
        }
    }

    #[test]
    fn a_stopped_burst_waits_for_a_probe_and_the_second_source_stays_unread_in_some_plans() {
        let (mut unread, mut shared) = (0, 0);
        for (seed, shape, _, plan) in plans() {
            let probe = plan
                .arrivals
                .iter()
                .filter(|a| a.hold == Hold::Probe)
                .count();
            let second = plan.arrivals.iter().any(|a| a.source == 1);
            match shape {
                Shape::Stopped => {
                    assert_eq!(plan.rest, probe, "seed {seed}");
                    assert!(
                        plan.arrivals
                            .iter()
                            .all(|a| a.hold == Hold::Probe || a.repeat)
                    );
                    if second { shared += 1 } else { unread += 1 }
                }
                Shape::Interleaved => {
                    assert_eq!((plan.rest, probe), (0, 0), "seed {seed}");
                    assert!(plan.arrivals.iter().any(|a| a.hold == Hold::Free));
                }
            }
        }
        assert!(unread > 0 && shared > 0, "{unread} {shared}");
    }

    /// An interleaved source's held key at index `i` among all of its source's keys waits for `i / 2` stored
    /// deliveries, which the source's keys pushed at once reach.
    #[test]
    fn every_held_push_of_an_interleaved_plan_is_reached_by_its_source_s_first_half() {
        for (seed, _, _, plan) in plans().filter(|p| p.1 == Shape::Interleaved) {
            for source in [0, 1] {
                let pushes = plan.arrivals.iter().filter(|a| a.source == source);
                let free = pushes.clone().filter(|a| a.hold == Hold::Free).count();
                for arrival in pushes {
                    if let Hold::Stored(length) = arrival.hold {
                        assert!(length <= free, "seed {seed} source {source}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_decisions_name_the_source_of_every_key_and_the_original_of_every_repeat() {
        let low = |value: u64| usize::try_from(value & u64::from(u32::MAX)).expect("32 bits fit");
        let high = |value: u64| usize::try_from(value >> 32).expect("32 bits fit");
        for (seed, shape, _, plan) in plans() {
            let of = |kind: u16| {
                let decisions = plan.decisions.iter();
                decisions.filter(move |d| d.0 == kind).map(|d| d.1)
            };
            let pushes = plan.arrivals.iter();
            let sources: Vec<(usize, usize)> = pushes
                .filter(|a| !a.repeat)
                .map(|a| (a.key, a.source))
                .collect();
            let named: Vec<(usize, usize)> = of(KIND_SOURCE).map(|v| (high(v), low(v))).collect();
            assert_eq!(named, sources, "seed {seed} {shape:?}");
            let inside = high(plan.decisions[1].1);
            let mut originals: Vec<_> = of(KIND_ORIGINAL)
                .enumerate()
                .map(|(repeat, v)| {
                    assert_eq!(high(v), repeat);
                    low(v)
                })
                .collect();
            originals[..inside].sort_unstable();
            let traced: Vec<_> = originals.iter().map(|&i| named[i]).collect();
            let repeats: Vec<_> = plan
                .arrivals
                .iter()
                .filter(|a| a.repeat)
                .map(|a| (a.key, a.source))
                .collect();
            assert_eq!(traced, repeats, "seed {seed} {shape:?}");
        }
    }

    #[test]
    fn the_most_pushes_keep_the_liveness_bound_at_or_under_600_port_calls() {
        let most = usize::try_from(*PUSHES.end()).expect("a count");
        let bound = crate::liveness::bound(
            &tod_core::predicates::ExpectedWork::new(Vec::new()),
            most,
            2,
        );
        assert!(bound <= 600, "{bound}");
    }

    #[test]
    fn the_plan_takes_one_sequence_of_draws_whatever_its_shape_and_repeats() {
        for seed in 0..64 {
            let next: Vec<u128> = [(Shape::Interleaved, false), (Shape::Stopped, true)]
                .into_iter()
                .map(|(shape, repeats)| {
                    let params = InMemoryEntropy::new(seed);
                    let _ = burst(&params, shape, repeats);
                    params.next_u128()
                })
                .collect();
            assert_eq!(next[0], next[1], "seed {seed}");
        }
    }
    #[test]
    fn shared_plans_put_the_same_key_on_two_distinct_deliveries() {
        for (seed, shape, repeats, plan) in plans() {
            let mut deliveries = std::collections::BTreeSet::new();
            for a in plan.arrivals.iter().filter(|a| !a.repeat) {
                assert!(deliveries.insert((a.source, a.key)), "seed {seed}: {a:?}");
            }
            let shared_key = deliveries
                .iter()
                .any(|&(source, key)| source == 0 && deliveries.contains(&(1, key)));
            assert_eq!(
                shared_key,
                plan.decisions[2] == (KIND_SPLIT, 1),
                "seed {seed} {shape:?} repeats={repeats}"
            );
        }
    }

    #[test]
    fn a_shared_plan_puts_keys_on_both_sources() {
        for drawn in [0, 1] {
            let sources = assign(&[drawn; 14], true);
            let first = usize::try_from(drawn).expect("an ordinal");
            assert_eq!(sources[..13], [first; 13]);
            assert_eq!(sources[13], 1 - first);
            assert_eq!(assign(&[drawn; 14], false), [0; 14], "an unshared plan");
        }
        assert_eq!(assign(&[0, 1, 0], true), [0, 1, 0], "a mixed draw stands");
        for (seed, shape, _, plan) in plans() {
            let shared = plan.decisions[2] == (KIND_SPLIT, 1);
            let second = plan.arrivals.iter().any(|a| a.source == 1);
            let first = plan.arrivals.iter().any(|a| a.source == 0);
            assert!(first, "seed {seed} {shape:?}");
            assert_eq!(second, shared, "seed {seed} {shape:?}");
            let traced: Vec<usize> = plan
                .decisions
                .iter()
                .filter(|d| d.0 == super::KIND_SOURCE)
                .map(|d| usize::try_from(d.1 & 0xffff_ffff).expect("an ordinal"))
                .collect();
            let originals = plan.arrivals.iter().filter(|a| !a.repeat);
            let pushed: Vec<usize> = originals.map(|a| a.source).collect();
            assert_eq!(
                traced, pushed,
                "seed {seed}: the trace holds the sources pushed"
            );
        }
    }

    /// The first repeat inside a read is a twin of key 0, which with its twins stands first on its source, so a
    /// read from the source's start takes at least the original and one twin.
    #[test]
    fn the_first_repeat_inside_a_read_twins_the_first_push_of_its_source() {
        for (seed, shape, repeats, plan) in plans().filter(|p| p.2) {
            let source = plan.arrivals[0].source;
            let on_source: Vec<_> = plan
                .arrivals
                .iter()
                .filter(|a| a.source == source)
                .collect();
            assert_eq!(on_source[0].key, 0, "seed {seed} {shape:?} {repeats}");
            assert!(
                on_source[1].repeat && on_source[1].key == 0,
                "seed {seed} {shape:?}"
            );
            assert_eq!(on_source[1].hold, on_source[0].hold);
            assert!(*plan.batch.start() >= 2, "the smallest read takes both");
        }
    }

    /// For the sampled seeds 0 to 7, the plan of a seed and the plan of the seed 64 past it, which shares its
    /// cohort and its episode digit, differ.
    #[test]
    fn two_seeds_of_one_cohort_and_episode_digit_draw_different_plans() {
        for case in [I1, I5] {
            let plan = |seed| {
                burst(
                    &stream(case, seed, Stream::Params),
                    Shape::Interleaved,
                    true,
                )
            };
            let differ = (0..8).filter(|&seed| plan(seed).decisions != plan(seed + 64).decisions);
            assert_eq!(differ.count(), 8, "{case}");
        }
    }

    /// Over seeds 0 to 63 of case I1's params stream, some interleaved plan pushes more deliveries at once to one
    /// source than one intake commit holds.
    #[test]
    fn some_plan_of_case_i1_stands_more_than_a_commit_bound_free_at_one_source() {
        let wide = (0..64).filter(|&seed| {
            let plan = burst(&stream(I1, seed, Stream::Params), Shape::Interleaved, false);
            [0, 1].into_iter().any(|source| {
                let free = plan
                    .arrivals
                    .iter()
                    .filter(|a| a.source == source && a.hold == Hold::Free);
                free.count() > COMMIT_BOUND
            })
        });
        assert!(wide.count() > 0);
    }

    #[test]
    fn a_packed_value_holds_two_32_bit_halves() {
        let most = usize::try_from(u32::MAX).expect("fits");
        assert_eq!(packed(most, 0), u64::from(u32::MAX) << 32);
        assert_eq!(packed(0, most), u64::from(u32::MAX));
        assert_eq!(packed(3, 4), (3 << 32) | 4);
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_half_past_32_bits_is_refused() {
        let past = usize::try_from(u64::from(u32::MAX) + 1).expect("fits in a 64-bit usize");
        for (high, low) in [(past, 0), (0, past)] {
            let refused = std::panic::catch_unwind(|| packed(high, low));
            let payload = refused.expect_err("a half past 32 bits panics");
            let text = payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(text.contains("a plan value fits in 32 bits"), "{text}");
        }
    }
}
