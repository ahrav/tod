//! Rig tests search a seed range for the first run that reaches the premise.

use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::ThreadId;

use tod_sim::report::Word;

const MISS: &str = "Read the change that brought this miss against the premise, in this order. First: \
    the change broke what a condition of the premise rests on; then the change is wrong, and the pinned \
    test beside this search, where one stands, fails with its own message. Second: the schedule moved out \
    of the range; then the range is widened by doubling its bound. Third: the change made a condition of \
    the premise unreachable in the rig; then the premise is restated, and the change that restates it \
    names the condition and why the old one cannot hold. No seed is pinned in the search's place, and no \
    premise is narrowed to pass over a failing run.";

fn host() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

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
    first_seed_on(host(), seeds, premise, reach)
}

fn first_seed_on<T: Send>(
    threads: usize,
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    reach: impl Fn(u64) -> Option<T> + Sync,
) -> (u64, T) {
    first_seed_with(
        threads,
        seeds,
        premise,
        reach,
        &mut std::io::stderr(),
        &|_| (),
    )
}

/// On success, `first_seed_with` writes the found seed's line to `line`. On a seed panic, `first_seed_with`
/// attempts the write before resuming the panic. On a miss, `first_seed_with` panics before writing to `line`.
/// The calling thread calls `spawned` once for each thread it asks of the host, with the id of the thread
/// that started or with `None`, and then walks `seeds` itself.
fn first_seed_with<T: Send>(
    threads: usize,
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    reach: impl Fn(u64) -> Option<T> + Sync,
    line: &mut dyn Write,
    spawned: &dyn Fn(Option<ThreadId>),
) -> (u64, T) {
    let seeds: Vec<u64> = seeds.into_iter().collect();
    let next = AtomicUsize::new(0);
    let earliest = AtomicUsize::new(usize::MAX);
    let found: Mutex<Option<(usize, std::thread::Result<T>)>> = Mutex::new(None);
    let walk = || {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            if at >= seeds.len() || at > earliest.load(Ordering::Relaxed) {
                break;
            }
            let called = std::panic::catch_unwind(AssertUnwindSafe(|| reach(seeds[at])));
            let Some(ended) = called.transpose() else {
                continue;
            };
            record_result(&found, &earliest, at, ended);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            let worker = std::thread::Builder::new().spawn_scoped(scope, walk).ok();
            spawned(worker.as_ref().map(|worker| worker.thread().id()));
            if worker.is_none() {
                break;
            }
        }
        walk();
    });
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let Some((at, ended)) = found else {
        panic!(
            "no seed of the {} tried, {}, reaches the premise: {premise}. {MISS}",
            seeds.len(),
            range_line(&seeds)
        );
    };
    let text = found_line(&seeds, at, ended.is_ok(), premise);
    match ended {
        Ok(reached) => {
            writeln!(line, "{text}").expect("the found seed's line");
            (seeds[at], reached)
        }
        Err(payload) => {
            let _ = writeln!(line, "{text}");
            std::panic::resume_unwind(payload)
        }
    }
}

/// `range_line` returns `"an empty range"` for empty `seeds`. Otherwise, it formats the first and last seeds
/// in iterator order, followed by the shared filter list. The list holds each fault word that the cohort of
/// every seed enables, then the cohort when every seed has the same one, then the episode digit when every
/// seed has the same one.
fn range_line(seeds: &[u64]) -> String {
    let (Some(first), Some(last)) = (seeds.first(), seeds.last()) else {
        return "an empty range".to_owned();
    };
    let enabled = |seed: &u64| tod_sim::faults::COHORTS[usize::from(tod_sim::seed::cohort(*seed))];
    let every = |of: fn(u64) -> u8| seeds.iter().all(|seed| of(*seed) == of(*first));
    let words = enabled(first).iter();
    let words = words.filter(|word| seeds.iter().all(|seed| enabled(seed).contains(word)));
    let mut shared: Vec<String> = words.map(|word| word.name().to_owned()).collect();
    if every(tod_sim::seed::cohort) {
        shared.push(format!("cohort {}", tod_sim::seed::cohort(*first)));
    }
    if every(tod_sim::seed::episode_digit) {
        let digit = tod_sim::seed::episode_digit(*first);
        shared.push(format!("episode digit {digit}"));
    }
    format!(
        "from seed {first} to seed {last}, filter [{}]",
        shared.join(", ")
    )
}

fn found_line(seeds: &[u64], at: usize, reached: bool, premise: &str) -> String {
    let ended = if reached { "reaches" } else { "panicked under" };
    format!(
        "first_seed: seed {}, position {} of the range's {}, {ended} the premise: {premise}",
        seeds[at],
        at + 1,
        seeds.len()
    )
}

fn record<T>(found: &mut Option<(usize, T)>, at: usize, ended: T) -> Option<T> {
    match found {
        Some((held, _)) if *held <= at => Some(ended),
        _ => found.replace((at, ended)).map(|(_, lost)| lost),
    }
}

fn record_result<T>(
    found: &Mutex<Option<(usize, std::thread::Result<T>)>>,
    earliest: &AtomicUsize,
    at: usize,
    ended: std::thread::Result<T>,
) {
    let lost = record(
        &mut found.lock().unwrap_or_else(PoisonError::into_inner),
        at,
        ended,
    );
    earliest.fetch_min(at, Ordering::Relaxed);
    match lost {
        Some(Ok(value)) if std::mem::needs_drop::<T>() => {
            if let Err(payload) = std::panic::catch_unwind(AssertUnwindSafe(|| drop(value))) {
                // The payload's own destructor can panic too.
                std::mem::forget(payload);
            }
        }
        Some(Err(payload)) => std::mem::forget(payload),
        _ => {}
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
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex, PoisonError};
    use std::thread::ThreadId;

    use tod_sim::report::Word;
    use tod_sim::seed::{cohort, episode_digit};

    use super::{
        first_seed, first_seed_on, first_seed_with, found_line, host, record, record_result,
        with_words,
    };

    fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
        let text = payload.downcast_ref::<String>().map(String::as_str);
        text.or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or_default()
    }

    fn tried(calls: Mutex<Vec<u64>>) -> Vec<u64> {
        let mut calls = calls.into_inner().unwrap_or_else(PoisonError::into_inner);
        calls.sort_unstable();
        calls
    }

    #[test]
    fn discarded_success_cannot_replace_the_earliest_winner_with_a_drop_panic() {
        struct Value<'a>(Option<&'a AtomicUsize>);

        impl Drop for Value<'_> {
            fn drop(&mut self) {
                if let Some(drops) = self.0 {
                    drops.fetch_add(1, Ordering::Relaxed);
                    panic!("discarded success");
                }
            }
        }

        let drops = AtomicUsize::new(0);
        let found = Mutex::new(None);
        let earliest = AtomicUsize::new(usize::MAX);
        for at in [7, 3, 5] {
            record_result(
                &found,
                &earliest,
                at,
                Ok(Value((at != 3).then_some(&drops))),
            );
        }
        assert_eq!(drops.load(Ordering::Relaxed), 2);
        assert!(matches!(
            found.into_inner().unwrap(),
            Some((3, Ok(Value(None))))
        ));
    }

    #[test]
    fn the_earliest_seed_that_reaches_the_premise_is_returned_with_every_seed_ahead_of_it_tried() {
        let mut found = None;
        let order = [(7, Err("a later panic")), (3, Ok('a')), (5, Ok('b'))];
        let lost: Vec<_> = order
            .into_iter()
            .filter_map(|(at, ended)| record(&mut found, at, ended))
            .collect();
        assert_eq!(
            found,
            Some((3, Ok('a'))),
            "record: a later entry recorded first"
        );
        assert_eq!(
            lost,
            [Err("a later panic"), Ok('b')],
            "record: the losing entries"
        );
        let mut found = None;
        let order = [(3, Err("an earlier panic")), (7, Ok('a'))];
        let lost: Vec<_> = order
            .into_iter()
            .filter_map(|(at, ended)| record(&mut found, at, ended))
            .collect();
        assert_eq!(
            found,
            Some((3, Err("an earlier panic"))),
            "record: an earlier entry recorded first"
        );
        assert_eq!(lost, [Ok('a')], "record: the losing entry");
        let seeds = [40, 30, 20];
        assert_eq!(
            found_line(&seeds, 1, true, "p"),
            "first_seed: seed 30, position 2 of the range's 3, reaches the premise: p",
            "found_line: a reached seed"
        );
        assert_eq!(
            found_line(&seeds, 2, false, "p"),
            "first_seed: seed 20, position 3 of the range's 3, panicked under the premise: p",
            "found_line: a panic"
        );
        let reaches = |seed: u64| seed >= 1000 && seed % 7 == 3;
        let reaching = (0..4096).filter(|seed| reaches(*seed)).count();
        for threads in [1, 2, 8, host()] {
            let calls = Mutex::new(Vec::new());
            let reach = |seed: u64| {
                calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(seed);
                reaches(seed).then_some(seed * 2)
            };
            let premise = "a seed from 1000 that leaves 3 by 7";
            let found = first_seed_on(threads, 0..4096, premise, reach);
            assert_eq!(found, (1004, 2008), "{threads} threads");
            let tried = tried(calls);
            assert!(
                (0..=1004).all(|seed| tried.binary_search(&seed).is_ok()),
                "{threads} threads: every seed ahead of the found one"
            );
            if threads < reaching {
                assert!(
                    tried.len() < 4096,
                    "{threads} threads, fewer than the {reaching} reaching seeds: a thread that records a \
                     reached seed takes no seed behind it, so the search stops ahead of the range's end"
                );
            }
            let last = |seed: u64| (seed == 4095).then_some(seed);
            let found = first_seed_on(threads, 0..4096, "the range's last seed", last);
            assert_eq!(found, (4095, 4095), "{threads} threads: the last seed");
            let calls = Mutex::new(Vec::new());
            let tens = |seed: u64| {
                calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(seed);
                (seed.is_multiple_of(10) && seed < 35).then_some(seed + 1)
            };
            let seeds = [40, 30, 20, 10, 25, 15];
            let found = first_seed_on(threads, seeds, "a multiple of ten below 35", tens);
            assert_eq!(
                found,
                (30, 31),
                "{threads} threads: the first in iterator order"
            );
            if threads == 1 {
                let calls = calls.into_inner().unwrap_or_else(PoisonError::into_inner);
                assert_eq!(calls, [40, 30], "one thread: the calls in iterator order");
            }
        }
        let words = |words: &[Word], bound| with_words(words, bound).collect::<Vec<_>>();
        assert_eq!(words(&[], 12), Vec::from_iter(0..12), "with_words: no word");
        let reorder = [Word::Reorder];
        assert_eq!(
            words(&reorder, 12),
            [1, 3, 6, 7, 9, 11],
            "with_words: reorder"
        );
        let both = [Word::Reorder, Word::Delay];
        assert_eq!(
            words(&both, 12),
            [3, 7, 11],
            "with_words: reorder and delay"
        );
        assert_eq!(words(&both, 11), [3, 7], "with_words: below a bound of 11");
    }

    #[test]
    fn a_range_with_no_seed_that_reaches_the_premise_fails_with_the_count_and_the_premise() {
        let readings = [
            "First: the change broke",
            "Second: the schedule moved",
            "Third: the change made",
        ];
        for threads in [1, 2, host()] {
            let calls = Mutex::new(Vec::new());
            let reach = |seed: u64| {
                calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(seed);
                (seed > 100).then_some(())
            };
            let premise = "a seed above 100";
            let missed = std::panic::catch_unwind(|| first_seed_on(threads, 0..64, premise, reach));
            let payload = missed.expect_err("a range with no reaching seed panics");
            let text = panic_text(&*payload);
            let head = "no seed of the 64 tried, from seed 0 to seed 63, filter [], reaches the premise: a \
                        seed above 100. ";
            assert!(text.starts_with(head), "{threads} threads: {text}");
            let at = readings.map(|reading| text.find(reading));
            assert!(
                at.iter().all(Option::is_some) && at.is_sorted(),
                "{threads} threads: the three readings in their order: {text}"
            );
            let every = Vec::from_iter(0..64);
            assert_eq!(tried(calls), every, "{threads} threads: each seed once");
        }
        let delayed = with_words(&[Word::Delay], 64).filter(|seed| *seed > 10);
        let aimed = (0..4096).filter(|seed| cohort(*seed) == 1 && episode_digit(*seed) == 2);
        let ranges: [(Vec<u64>, &str); 3] = [
            (
                delayed.collect(),
                "no seed of the 27 tried, from seed 11 to seed 63, filter [delay], reaches the premise: p. ",
            ),
            (
                aimed.collect(),
                "no seed of the 64 tried, from seed 17 to seed 4049, filter [crash, reorder, cohort 1, \
                 episode digit 2], reaches the premise: p. ",
            ),
            (
                Vec::new(),
                "no seed of the 0 tried, an empty range, reaches the premise: p. ",
            ),
        ];
        for (seeds, head) in ranges {
            let missed = std::panic::catch_unwind(|| first_seed_on(1, seeds, "p", |_| None::<()>));
            let payload = missed.expect_err("a range with no reaching seed panics");
            let text = panic_text(&*payload);
            assert!(text.starts_with(head), "the range of a miss: {text}");
        }
        let panicked = std::panic::catch_unwind(|| {
            first_seed(0..64, "a seed from 20", |seed| {
                assert_ne!(seed, 10, "the call for seed 10");
                (seed >= 20).then_some(seed)
            })
        });
        let payload = panicked.expect_err("a panic ahead of the first reaching seed");
        let text = panic_text(&*payload);
        assert!(
            text.contains("the call for seed 10"),
            "the panic resumed: {text}"
        );
    }

    #[test]
    fn a_found_seed_or_a_panic_writes_its_line_once_and_a_miss_writes_none() {
        let seeds = [40, 30, 20];
        let premise = "a seed below 35";
        let written = |line: Vec<u8>| String::from_utf8(line).expect("a line of text");
        for threads in [1, 2] {
            let mut line = Vec::new();
            let below = |seed: u64| (seed < 35).then_some(seed);
            let found = first_seed_with(threads, seeds, premise, below, &mut line, &|_| ());
            assert_eq!(found, (30, 30), "{threads} threads");
            assert_eq!(
                written(line),
                found_line(&seeds, 1, true, premise) + "\n",
                "{threads} threads: the found seed's line, once"
            );
            let mut line = Vec::new();
            let panics = |seed: u64| {
                assert_ne!(seed, 30, "the call for seed 30");
                None::<u64>
            };
            let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| {
                first_seed_with(threads, seeds, premise, panics, &mut line, &|_| ())
            }));
            panicked.expect_err("a panic at seed 30");
            assert_eq!(
                written(line),
                found_line(&seeds, 1, false, premise) + "\n",
                "{threads} threads: the panic's line, once"
            );
            let mut line = Vec::new();
            let missed = std::panic::catch_unwind(AssertUnwindSafe(|| {
                first_seed_with(threads, seeds, premise, |_| None::<u64>, &mut line, &|_| ())
            }));
            missed.expect_err("a range with no reaching seed panics");
            assert_eq!(
                written(line),
                "",
                "{threads} threads: a miss writes no line"
            );
        }
    }

    #[test]
    fn two_threads_asked_for_two_seeds_enter_reach_on_two_threads() {
        let caller = std::thread::current().id();
        let spawns: Mutex<Vec<Option<ThreadId>>> = Mutex::new(Vec::new());
        let entered = Mutex::new(Vec::new());
        let second = Condvar::new();
        let reach = |seed: u64| {
            let me = std::thread::current().id();
            let mut entered = entered.lock().unwrap_or_else(PoisonError::into_inner);
            if !entered.contains(&me) {
                entered.push(me);
                second.notify_all();
            }
            let spawns = spawns.lock().unwrap_or_else(PoisonError::into_inner);
            // `first_seed_with` calls `reach` on the calling thread after its spawn attempts, so a spawned
            // thread waits for the caller, and the caller waits when `spawned` named a started thread.
            let waits = me != caller || spawns.iter().flatten().any(|worker| *worker != caller);
            drop(spawns);
            while waits && entered.len() < 2 {
                entered = second.wait(entered).unwrap_or_else(PoisonError::into_inner);
            }
            (seed == 1).then_some(())
        };
        let spawned = |worker: Option<ThreadId>| {
            spawns
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(worker);
        };
        let line = &mut std::io::sink();
        let found = first_seed_with(2, 0..2, "seed 1", reach, line, &spawned);
        assert_eq!(found, (1, ()));
        let spawns = spawns.into_inner().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            spawns.len(),
            1,
            "two threads asked for: the search asks the host for one beside the calling thread"
        );
        let entered = entered.into_inner().unwrap_or_else(PoisonError::into_inner);
        if let [Some(worker)] = spawns[..] {
            assert!(
                entered.len() == 2 && entered.contains(&worker) && entered.contains(&caller),
                "the started thread {worker:?} and the calling thread {caller:?} each enter `reach`: \
                 {entered:?}"
            );
        }
    }
}
