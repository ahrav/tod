//! The workload plan of a run, computed before its first step: the arrivals, the rows, the cancel set and the
//! expected work. This module holds the plan of the `burst` scenario, whose expected work is an empty task list.

use std::ops::RangeInclusive;

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::predicates::ExpectedWork;
use tod_core::records::SourceId;

use crate::seed::below;
use crate::world::{Fixture, FixtureSource};

/// The trace kind of the plan's count of pushes, repeats included.
pub const KIND_PUSHES: u16 = 0x0410;
/// The trace kind of the planned repeats: those inside a read in the high 32 bits, across reads in the low.
pub const KIND_REPEATS: u16 = 0x0411;
/// The trace kind of the second source's share: 1 where it receives arrivals, 0 where it stays unread.
pub const KIND_SPLIT: u16 = 0x0412;
/// The trace kind of one distinct delivery's source: the key ordinal in the high 32 bits, the source's fixture
/// ordinal in the low.
pub const KIND_SOURCE: u16 = 0x0413;
/// The trace kind of one repeat's original: the repeat's ordinal in the high 32 bits, the key ordinal in the low.
pub const KIND_ORIGINAL: u16 = 0x0414;
/// The trace kind of the pumps' batch range: its start in the high 32 bits, its end in the low.
pub const KIND_BATCH: u16 = 0x0415;

/// The fewest and the most pushes of a plan, repeats included. At most 50 keeps the liveness bound of a plan
/// with an empty task list, six port calls for each arrival doubled, at or under 600 port calls.
pub const PUSHES: RangeInclusive<u64> = 20..=50;
/// The most repeats of each of the two kinds, inside a read and across reads.
pub const MAX_REPEATS: u64 = 3;
/// The staleness bound of the first source, which receives arrivals in every plan.
pub const STALE_AFTER_MS: u64 = 60_000;
/// The staleness bound of the second source. It lies below the first, so while the second source stays unread
/// its fixed bound is the nearest stored instant.
pub const SECOND_STALE_AFTER_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The pumps run from the start. A source's later arrivals wait until it has stored a share of its earlier
    /// ones, so pushes fall inside running verbs. In half the plans both sources receive arrivals, and a source's
    /// first half goes at once; in the other half every arrival goes to the first source and its first three
    /// quarters go at once, so a read of a large plan finds more deliveries than one intake commit holds.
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

fn packed(high: usize, low: usize) -> u64 {
    let high = u64::try_from(high).expect("a plan value fits in 32 bits");
    let low = u64::try_from(low).expect("a plan value fits in 32 bits");
    (high << 32) | low
}

fn index(draw: u64) -> usize {
    usize::try_from(draw).expect("a draw below a small bound fits in usize")
}

/// The two sources of every `burst` fixture, `alpha` and `beta`; the destination and subject lists are empty.
#[must_use]
pub fn fixture() -> Fixture {
    let source = |name: &str, stale_after_ms| FixtureSource {
        source: SourceId::new(name).expect("a valid source"),
        stale_after_ms,
    };
    Fixture {
        sources: vec![
            source("alpha", STALE_AFTER_MS),
            source("beta", SECOND_STALE_AFTER_MS),
        ],
        destinations: Vec::new(),
        subjects: 0,
    }
}

/// Draws the plan of one `burst` run from `params`. The draws are the same whatever the shape and whether
/// `repeats` holds, so the params stream takes one sequence: the count of pushes, the two counts of repeats, the
/// second source's share, a source for each of the 50 key ordinals a plan can hold, an original for each of the
/// six repeats a plan can hold, and the two ends of the batch range. Repeats enter where `repeats` holds, which
/// the case sets where the run enables `duplicate`: a repeat inside a read stands right behind its original
/// with the original's hold, so both go in one push, and a repeat across reads waits for its original's event.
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
    let split = shared;
    let lump = shape == Shape::Interleaved && !shared;
    let distinct = pushes - inside - across;
    let source_draws: [u64; 50] = std::array::from_fn(|_| below(params, 2));
    let width = u64::try_from(distinct).expect("a count fits in u64");
    let original_draws: [u64; 6] = std::array::from_fn(|_| below(params, width));
    let start = 2 + index(below(params, 4));
    let end = COMMIT_BOUND + 1 + index(below(params, 30));
    let sources: Vec<usize> = source_draws[..distinct]
        .iter()
        .map(|&drawn| if split { index(drawn) } else { 0 })
        .collect();
    let originals: Vec<usize> = original_draws[..inside + across]
        .iter()
        .map(|&drawn| index(drawn))
        .collect();
    let mut decisions = vec![
        (KIND_PUSHES, packed(0, pushes)),
        (KIND_REPEATS, packed(inside, across)),
        (KIND_SPLIT, u64::from(split)),
    ];
    decisions.extend(
        sources
            .iter()
            .enumerate()
            .map(|(key, &source)| (KIND_SOURCE, packed(key, source))),
    );
    decisions.extend(
        originals
            .iter()
            .enumerate()
            .map(|(repeat, &key)| (KIND_ORIGINAL, packed(repeat, key))),
    );
    decisions.push((KIND_BATCH, packed(start, end)));
    let arrivals = arrivals(&sources, &holds(shape, &sources, lump), &originals, inside);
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

/// The pushes in the scenario's order: each distinct key with its hold, and right behind it each repeat inside
/// a read whose original it is, the first `inside` of `originals`; then each repeat across reads.
fn arrivals(sources: &[usize], holds: &[Hold], originals: &[usize], inside: usize) -> Vec<Planned> {
    let mut arrivals = Vec::new();
    for (key, (&source, &hold)) in sources.iter().zip(holds).enumerate() {
        let planned = Planned {
            source,
            key,
            hold,
            repeat: false,
        };
        arrivals.push(planned);
        let twins = originals[..inside]
            .iter()
            .filter(|&&original| original == key);
        arrivals.extend(twins.map(|_| Planned {
            repeat: true,
            ..planned
        }));
    }
    arrivals.extend(originals[inside..].iter().map(|&key| Planned {
        source: sources[key],
        key,
        hold: Hold::Event,
        repeat: true,
    }));
    arrivals
}

/// The hold of each distinct key. A stopped burst waits for a probe. Interleaved, a source's first half of keys,
/// by their order among the source's keys and rounded up, go at once, or its first three quarters where `lump`
/// holds; its key at index `i` of the later part waits until the source has stored `i / 2` deliveries, which
/// the part that goes at once reaches.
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

    use super::{BurstPlan, Hold, KIND_BATCH, KIND_PUSHES, KIND_REPEATS, PUSHES, Shape, burst};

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
                let original = plan.arrivals.iter().position(|a| a.key == arrival.key);
                let original = &plan.arrivals[original.expect("an original")];
                assert!(!original.repeat && original.source == arrival.source);
                if arrival.hold == Hold::Event {
                    across += 1;
                    let later = &plan.arrivals[at..];
                    assert!(later.iter().all(|a| a.hold == Hold::Event), "seed {seed}");
                } else {
                    inside += 1;
                    let ahead = &plan.arrivals[at - 1];
                    assert!(ahead.key == arrival.key && ahead.hold == arrival.hold);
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

    /// An interleaved source's key at index `i` of its later half waits for `i / 2` stored deliveries, which
    /// the source's first half, pushed at once, reaches.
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
}
