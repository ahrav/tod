//! Rig tests search a seed range for the first run that reaches the premise.

use std::any::Any;
use std::panic::AssertUnwindSafe;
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

type Ended<T> = Result<T, Box<dyn Any + Send>>;

/// Returns the first seed of `seeds`, in iterator order, whose `reach` returns `Some`, with its value.
/// Calls to `reach` can complete out of iterator order, and `reach` can also run for entries behind the
/// returned one. Before `first_seed` returns, `reach` has returned `None` for every earlier iterator entry.
/// On success, `first_seed` writes one line to standard error with the seed, its one-based position, the
/// seed count, and `premise`.
///
/// # Panics
///
/// `first_seed` panics if every call to `reach` returns `None`, including when `seeds` is empty. The message
/// includes the seed count, `premise`, and [`MISS`]. If the first entry in iterator order where `reach`
/// returns `Some` or panics is a panic, `first_seed` writes that seed to standard error and resumes that
/// panic.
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
    let found: Mutex<Option<(usize, Ended<T>)>> = Mutex::new(None);
    let walk = || {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            if at >= seeds.len() || at > earliest.load(Ordering::Relaxed) {
                break;
            }
            let ended = match std::panic::catch_unwind(AssertUnwindSafe(|| reach(seeds[at]))) {
                Ok(None) => continue,
                Ok(Some(reached)) => Ok(reached),
                Err(payload) => Err(payload),
            };
            let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
            record(&mut found, at, ended);
            earliest.fetch_min(at, Ordering::Relaxed);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            if std::thread::Builder::new()
                .spawn_scoped(scope, walk)
                .is_err()
            {
                break;
            }
        }
        walk();
    });
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let Some((at, ended)) = found else {
        panic!(
            "no seed of the {} tried reaches the premise: {premise}. {MISS}",
            seeds.len()
        );
    };
    let seed = seeds[at];
    let position = format!("position {} of the range's {}", at + 1, seeds.len());
    match ended {
        Ok(reached) => {
            eprintln!("first_seed: seed {seed}, {position}, reaches the premise: {premise}");
            (seed, reached)
        }
        Err(payload) => {
            eprintln!("first_seed: seed {seed}, {position}, panicked under the premise: {premise}");
            std::panic::resume_unwind(payload)
        }
    }
}

fn record<T>(found: &mut Option<(usize, T)>, at: usize, ended: T) {
    if found.as_ref().is_none_or(|(held, _)| at < *held) {
        *found = Some((at, ended));
    }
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
    use std::panic::AssertUnwindSafe;
    use std::sync::{Mutex, PoisonError};

    use tod_sim::report::Word;

    use super::{first_seed, first_seed_on, record, with_words};

    fn host() -> usize {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
    }

    fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
        let text = payload.downcast_ref::<String>().map(String::as_str);
        text.or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or_default()
    }

    #[test]
    fn the_earliest_seed_that_reaches_the_premise_is_returned_with_every_seed_ahead_of_it_tried() {
        let mut found = None;
        for (at, ended) in [(7, Err("a later panic")), (3, Ok('a')), (5, Ok('b'))] {
            record(&mut found, at, ended);
        }
        assert_eq!(found, Some((3, Ok('a'))), "a later entry recorded first");
        let mut found = None;
        for (at, ended) in [(3, Err("an earlier panic")), (7, Ok('a'))] {
            record(&mut found, at, ended);
        }
        assert_eq!(
            found,
            Some((3, Err("an earlier panic"))),
            "an earlier entry recorded first"
        );
        let reaches = |seed: u64| seed >= 1000 && seed % 7 == 3;
        let reaching = (0..4096).filter(|seed| reaches(*seed)).count();
        for threads in [1, 2, 8, host()] {
            let tried = Mutex::new(BTreeSet::new());
            let reach = |seed: u64| {
                let mut tried = tried.lock().unwrap_or_else(PoisonError::into_inner);
                tried.insert(seed);
                reaches(seed).then_some(seed * 2)
            };
            let premise = "a seed from 1000 that leaves 3 by 7";
            let found = first_seed_on(threads, 0..4096, premise, reach);
            assert_eq!(found, (1004, 2008), "{threads} threads");
            let tried = tried.into_inner().unwrap_or_else(PoisonError::into_inner);
            assert!(
                (0..=1004).all(|seed| tried.contains(&seed)),
                "{threads} threads"
            );
            if threads < reaching {
                assert!(tried.len() < 4096, "{threads} threads: the search stops");
            }
            let last = |seed: u64| (seed == 4095).then_some(seed);
            let found = first_seed_on(threads, 0..4096, "the range's last seed", last);
            assert_eq!(found, (4095, 4095), "{threads} threads");
        }
        let words = |words: &[Word], bound| with_words(words, bound).collect::<Vec<_>>();
        assert_eq!(words(&[], 12), Vec::from_iter(0..12));
        assert_eq!(words(&[Word::Reorder], 12), [1, 3, 6, 7, 9, 11]);
        assert_eq!(words(&[Word::Reorder, Word::Delay], 12), [3, 7, 11]);
        assert_eq!(words(&[Word::Reorder, Word::Delay], 11), [3, 7]);
    }

    #[test]
    fn a_range_with_no_seed_that_reaches_the_premise_fails_with_the_count_and_the_premise() {
        let readings = [
            "First: the change broke",
            "Second: the schedule moved",
            "Third: the change made",
        ];
        for threads in [1, 2, host()] {
            let tried = Mutex::new(BTreeSet::new());
            let reach = |seed: u64| {
                let mut tried = tried.lock().unwrap_or_else(PoisonError::into_inner);
                tried.insert(seed);
                (seed > 100).then_some(())
            };
            let premise = "a seed above 100";
            let missed = std::panic::catch_unwind(AssertUnwindSafe(|| {
                first_seed_on(threads, 0..64, premise, reach)
            }));
            let payload = missed.expect_err("a range with no reaching seed panics");
            let text = panic_text(&*payload);
            let head = "no seed of the 64 tried reaches the premise: a seed above 100. ";
            assert!(text.starts_with(head), "{threads} threads: {text}");
            let at = readings.map(|reading| text.find(reading));
            assert!(
                at.iter().all(Option::is_some) && at.is_sorted(),
                "{threads} threads: the three readings in their order: {text}"
            );
            let tried = tried.into_inner().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(tried, BTreeSet::from_iter(0..64), "{threads} threads");
        }
        let panicked = std::panic::catch_unwind(|| {
            first_seed(0..64, "a seed from 20", |seed| {
                assert_ne!(seed, 10, "the call for seed 10");
                (seed >= 20).then_some(seed)
            })
        });
        let payload = panicked.expect_err("a panic ahead of the first reaching seed");
        assert!(panic_text(&*payload).contains("the call for seed 10"));
    }
}
