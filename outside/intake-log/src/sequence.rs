//! The draws of a seeded call sequence: the generator and the arrivals, sources, positions and bounds it makes.

use tod_core::ports::intake::Arrival;
use tod_core::records::{
    CorrelationId, DeliveryKey, EventKind, SourceId, SubjectId, TaskId, Timestamp,
};

/// `Rng` is SplitMix64: each draw adds the golden-ratio constant to the state and mixes it.
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A draw below `bound`, which is above 0.
    pub const fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    pub const fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        match from.len() {
            0 => None,
            len => Some(from[self.below(len as u64) as usize]),
        }
    }
}

/// The seed of the sequence `index` of a run under `seed`.
#[must_use]
pub const fn sequence_seed(seed: u64, index: u64) -> u64 {
    Rng::new(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ index).next()
}

/// The five sources of a sequence: two whose names share a prefix, one that differs from the first in the case
/// of a letter, and two of 256 bytes that differ in the last byte.
#[must_use]
pub fn sources() -> Vec<SourceId> {
    let long = |end: &str| format!("{}{end}", "n".repeat(255));
    ["alpha", "alpha-peer", "Alpha", &long("a"), &long("b")]
        .into_iter()
        .map(|name| SourceId::new(name).expect("a valid source"))
        .collect()
}

fn id_draw(rng: &mut Rng) -> u128 {
    u128::from(rng.below(4))
}

/// An arrival under one of eight short keys or one key of 256 bytes, of one of three kinds, with 0 to 20
/// subjects drawn from four ids, with or without a correlation id and a task, and a payload of 0 to 70,000
/// random bytes.
pub fn arrival(rng: &mut Rng) -> Arrival {
    let at = Timestamp::from_millis(rng.below(3));
    let key = if rng.chance(5) {
        "k".repeat(256)
    } else {
        format!("k{}", rng.below(8))
    };
    let kind = match rng.below(3) {
        0 => "a".to_owned(),
        1 => "feed.x".to_owned(),
        _ => "z".repeat(EventKind::MAX_LEN),
    };
    let subjects = match rng.below(10) {
        0..6 => 0,
        6..9 => 1 + rng.below(3),
        _ => 4 + rng.below(17),
    };
    let subjects = (0..subjects)
        .map(|_| SubjectId::mint(at, id_draw(rng)).expect("a time inside the id range"))
        .collect();
    let len = match rng.below(100) {
        0..10 => 0,
        10..70 => 1 + rng.below(32),
        70..90 => 33 + rng.below(268),
        90..98 => 301 + rng.below(4700),
        _ => 60_000 + rng.below(10_001),
    };
    let payload = (0..len).map(|_| rng.next().to_le_bytes()[0]).collect();
    let mut arrival = Arrival::new(
        DeliveryKey::new(&key).expect("a valid key"),
        EventKind::new(&kind).expect("a valid label"),
        subjects,
        payload,
    );
    if rng.chance(30) {
        let id = CorrelationId::mint(at, id_draw(rng)).expect("a time inside the id range");
        arrival = arrival.with_correlation_id(id);
    }
    if rng.chance(30) {
        let id = TaskId::mint(at, id_draw(rng)).expect("a time inside the id range");
        arrival = arrival.with_task(id);
    }
    arrival
}

/// A read's bound: 0, 1 to 5, 6 to 40, 41 to 200, 2^32 or the greatest.
pub fn max(rng: &mut Rng) -> usize {
    let wide = usize::try_from(1_u64 << 32).unwrap_or(usize::MAX);
    match rng.below(100) {
        0..10 => 0,
        10..60 => 1 + rng.below(5) as usize,
        60..80 => 6 + rng.below(35) as usize,
        80..90 => 41 + rng.below(160) as usize,
        90..95 => wide,
        _ => usize::MAX,
    }
}
