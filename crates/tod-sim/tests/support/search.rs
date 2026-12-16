use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// The count of threads `first_seed` starts: the value of `TOD_SEARCH_THREADS`, or the host's
/// available parallelism where the variable is unset or holds no count above zero.
fn search_threads() -> usize {
    let named = std::env::var("TOD_SEARCH_THREADS").ok();
    let named = named.and_then(|count| count.parse::<usize>().ok());
    let host = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    named.filter(|count| *count > 0).unwrap_or(host)
}

/// `first_seed` returns the first seed of `seeds`, in iterator order, at which `reach` returns a value, with
/// that value. It calls `reach` on `search_threads()` threads. Each thread takes the next untried seed and
/// stops at a seed behind the earliest one that reached a value, so every seed ahead of the returned one was
/// tried and reached none.
///
/// # Panics
///
/// If `seeds` is exhausted, `first_seed` panics with `premise` and the number of seeds tried.
pub(crate) fn first_seed<T: Send>(
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    reach: impl Fn(u64) -> Option<T> + Sync,
) -> (u64, T) {
    let seeds: Vec<u64> = seeds.into_iter().collect();
    let next = AtomicUsize::new(0);
    let earliest = AtomicUsize::new(usize::MAX);
    let found: Mutex<Option<(usize, T)>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..search_threads() {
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
            "no seed of the {} tried reaches the premise: {premise}",
            seeds.len()
        );
    };
    let seed = seeds[at];
    eprintln!(
        "first_seed: seed {seed}, the {}. tried, reaches the premise: {premise}",
        at + 1
    );
    (seed, reached)
}
