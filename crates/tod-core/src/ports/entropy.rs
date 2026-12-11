//! `Entropy` gives a worker its random draws, with its in-memory adapter and its conformance suite.
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A worker's source of random draws: the random bits of the ids the worker mints.
pub trait Entropy: Send + Sync {
    /// Each call returns a new draw and advances the source past it.
    #[must_use = "a draw advances the source, so a discarded draw is lost"]
    fn next_u128(&self) -> u128;
}

/// A SplitMix64 generator seeded by [`InMemoryEntropy::new`]: equal seeds give equal streams of draws.
#[derive(Debug)]
pub struct InMemoryEntropy {
    state: Mutex<u64>,
}

impl InMemoryEntropy {
    /// The stream of `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            state: Mutex::new(seed),
        }
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// SplitMix64 adds its golden-ratio increment modulo 2^64 before mixing the state.
const fn split_mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Entropy for InMemoryEntropy {
    fn next_u128(&self) -> u128 {
        let mut state = self.lock();
        let high = split_mix(&mut state);
        let low = split_mix(&mut state);
        (u128::from(high) << 64) | u128::from(low)
    }
}

/// With `same_seed`, an adapter built from the seed of `entropy`, `conformance` also asserts that both give one
/// sequence; callers pass `None` for unseeded adapters.
pub fn conformance(entropy: &dyn Entropy, same_seed: Option<&dyn Entropy>) {
    let draws: Vec<u128> = (0..64).map(|_| entropy.next_u128()).collect();
    let mut distinct = draws.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 64, "the draws of one sequence differ");
    if let Some(second) = same_seed {
        let again: Vec<u128> = (0..64).map(|_| second.next_u128()).collect();
        assert_eq!(draws, again, "one seed gives one sequence");
    }
}
