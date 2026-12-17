//! Rig tests search a seed range for the first run that reaches the premise.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use tod_sim::report::Word;

const MISS: &str = "Read the change that brought this miss against the premise, in this order. First: \
    the change broke what a condition of the premise rests on; then the change is wrong, and the pinned \
    test beside this search, where one stands, fails with its own message. Second: the schedule moved out \
    of the range; then the range is widened by doubling its bound. Third: the change made a condition of \
    the premise unreachable in the rig; then the premise is restated, and the change that restates it \
    names the condition and why the old one cannot hold. No seed is pinned in the search's place, and no \
    premise is narrowed to pass over a failing run.";

/// Returns the first seed of `seeds`, in iterator order, whose `reach` returns `Some`, with its value.
/// Calls to `reach` can complete out of iterator order. Before `first_seed` returns, `reach` has returned
/// `None` for every earlier iterator entry. On success, `first_seed` writes one line to standard error with
/// the seed, its one-based position, the seed count, and `premise`.
///
/// # Panics
///
/// `first_seed` panics if every call to `reach` returns `None`, including when `seeds` is empty. The message
/// includes the seed count, `premise` and [`MISS`].
pub(crate) fn first_seed<T: Send>(
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    reach: impl Fn(u64) -> Option<T> + Sync,
) -> (u64, T) {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    first_seed_on(threads, seeds, premise, reach)
}

fn first_seed_on<T: Send>(
    threads: usize,
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    reach: impl Fn(u64) -> Option<T> + Sync,
) -> (u64, T) {
    let seeds: Vec<u64> = seeds.into_iter().collect();
    let next = AtomicUsize::new(0);
    let earliest = AtomicUsize::new(usize::MAX);
    let found: Mutex<Option<(usize, T)>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= seeds.len() || at > earliest.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(reached) = reach(seeds[at]) {
                        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                        if found.as_ref().is_none_or(|(held, _)| at < *held) {
                            *found = Some((at, reached));
                        }
                        earliest.fetch_min(at, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let Some((at, reached)) = found else {
        panic!(
            "no seed of the {} tried reaches the premise: {premise}. {MISS}",
            seeds.len()
        );
    };
    let seed = seeds[at];
    eprintln!(
        "first_seed: seed {seed}, position {} of the range's {}, reaches the premise: {premise}",
        at + 1,
        seeds.len()
    );
    (seed, reached)
}

/// An empty `words` slice selects every seed in `0..bound`.
pub(crate) fn with_words(words: &[Word], bound: u64) -> impl Iterator<Item = u64> + '_ {
    (0..bound).filter(move |seed| {
        let enabled = tod_sim::faults::COHORTS[usize::from(tod_sim::seed::cohort(*seed))];
        words.iter().all(|word| enabled.contains(word))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, PoisonError};

    use super::{first_seed, first_seed_on};

    #[test]
    fn the_earliest_seed_that_reaches_the_premise_is_returned_with_every_seed_ahead_of_it_tried() {
        let host = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        for threads in [1, 2, 8, host] {
            let tried = Mutex::new(BTreeSet::new());
            let later = AtomicBool::new(false);
            let reach = |seed: u64| {
                tried
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(seed);
                if threads > 1 && seed == 1004 {
                    while !later.load(Ordering::Acquire) {
                        std::hint::spin_loop();
                    }
                }
                let reached = (seed >= 1000 && seed % 7 == 3).then_some(seed * 2);
                later.fetch_or(seed == 1011, Ordering::Release);
                reached
            };
            let premise = "a seed from 1000 that leaves 3 by 7";
            let found = first_seed_on(threads, 0..4096, premise, reach);
            assert_eq!(found, (1004, 2008), "{threads} threads");
            let tried = tried.into_inner().unwrap_or_else(PoisonError::into_inner);
            assert!(
                (0..=1004).all(|seed| tried.contains(&seed)),
                "{threads} threads"
            );
            assert!(tried.len() < 4096, "{threads} threads: the search stops");
        }
    }

    #[test]
    #[should_panic(expected = "no seed of the 64 tried reaches the premise: a seed above 100")]
    fn a_range_with_no_seed_that_reaches_the_premise_fails_with_the_count_and_the_premise() {
        first_seed(0..64, "a seed above 100", |seed| (seed > 100).then_some(()));
    }
}
