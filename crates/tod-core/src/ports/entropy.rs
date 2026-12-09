use std::sync::{Mutex, MutexGuard, PoisonError};

pub trait Entropy: Send + Sync {
    fn next_u128(&self) -> u128;
}

/// A SplitMix64 generator seeded by [`InMemoryEntropy::new`]: equal seeds give equal streams of draws.
#[derive(Debug)]
pub struct InMemoryEntropy {
    state: Mutex<u64>,
}

impl InMemoryEntropy {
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

/// The caller builds both adapters from one seed. `conformance` panics if the adapters' next 64 draws differ at
/// any position or if a value repeats within either sequence.
pub fn conformance(first: &dyn Entropy, second: &dyn Entropy) {
    let draws: Vec<u128> = (0..64).map(|_| first.next_u128()).collect();
    let again: Vec<u128> = (0..64).map(|_| second.next_u128()).collect();
    assert_eq!(draws, again, "one seed gives one sequence");
    let mut sorted = draws;
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 64, "the draws of one sequence differ");
}
