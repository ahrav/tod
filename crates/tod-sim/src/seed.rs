//! Draws from the core's seeded generator.

use tod_core::ports::entropy::{Entropy, InMemoryEntropy};

/// `below` consumes one stream value per call, for a bound of 1 too, and returns its remainder modulo `bound`.
/// The stream's position after a decision is then the same however many candidates stood.
///
/// # Panics
///
/// Where `bound` is 0.
#[must_use]
pub fn below(stream: &InMemoryEntropy, bound: u64) -> u64 {
    let draw = stream
        .next_u128()
        .checked_rem(u128::from(bound))
        .expect("a draw's bound is at least 1");
    u64::try_from(draw).expect("a remainder by a 64-bit bound fits in 64 bits")
}
