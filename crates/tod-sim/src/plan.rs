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
    /// ones, so pushes fall inside running verbs. Both sources receive arrivals.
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
    /// The store holds an event of this key ordinal's delivery.
    Event(usize),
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
    /// The fixture ordinals of the sources the probe checks.
    pub probed: Vec<usize>,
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
    let inside = index(1 + below(params, MAX_REPEATS));
    let across = index(1 + below(params, MAX_REPEATS));
    let shared = below(params, 2) == 1;
    let (inside, across) = if repeats { (inside, across) } else { (0, 0) };
    let split = shape == Shape::Interleaved || shared;
    let distinct = pushes - inside - across;
    let mut decisions = vec![
        (KIND_PUSHES, packed(0, pushes)),
        (KIND_REPEATS, packed(inside, across)),
        (KIND_SPLIT, u64::from(split)),
    ];
    let mut sources = Vec::with_capacity(distinct);
    for key in 0..index(high) {
        let drawn = index(below(params, 2));
        if key < distinct {
            let source = if split { drawn } else { 0 };
            decisions.push((KIND_SOURCE, packed(key, source)));
            sources.push(source);
        }
    }
    let width = u64::try_from(distinct).expect("a count fits in u64");
    let mut originals = Vec::with_capacity(inside + across);
    for repeat in 0..index(2 * MAX_REPEATS) {
        let drawn = index(below(params, width));
        if repeat < inside + across {
            decisions.push((KIND_ORIGINAL, packed(repeat, drawn)));
            originals.push(drawn);
        }
    }
    let start = 2 + index(below(params, 4));
    let end = COMMIT_BOUND + 1 + index(below(params, 10));
    decisions.push((KIND_BATCH, packed(start, end)));
    let holds = holds(shape, &sources);
    let mut arrivals = Vec::with_capacity(pushes);
    for (key, (&source, &hold)) in sources.iter().zip(&holds).enumerate() {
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
        hold: Hold::Event(key),
        repeat: true,
    }));
    let rest = match shape {
        Shape::Interleaved => 0,
        Shape::Stopped => distinct + inside,
    };
    BurstPlan {
        fixture: fixture(),
        arrivals,
        batch: start..=end,
        rest,
        probed: vec![0, 1],
        expected: ExpectedWork::new(Vec::new()),
        decisions,
    }
}

/// The hold of each distinct key: `Probe` for a stopped burst. Interleaved, a source's first half of keys, by
/// their order among the source's keys and rounded up, go at once, and its key at index `i` of the later half
/// waits until the source has stored `i / 2` deliveries, which the first half reaches.
fn holds(shape: Shape, sources: &[usize]) -> Vec<Hold> {
    let mut counts = [0_usize; 2];
    for &source in sources {
        counts[source] += 1;
    }
    let mut seen = [0_usize; 2];
    let mut holds = Vec::with_capacity(sources.len());
    for &source in sources {
        let at = seen[source];
        seen[source] += 1;
        holds.push(match shape {
            Shape::Stopped => Hold::Probe,
            Shape::Interleaved if at < counts[source].div_ceil(2) => Hold::Free,
            Shape::Interleaved => Hold::Stored(at / 2),
        });
    }
    holds
}
