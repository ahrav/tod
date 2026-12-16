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

/// Returns the text as a judge's failure where the condition does not hold.
macro_rules! ensure {
    ($holds:expr, $($text:tt)+) => {
        if !$holds {
            return Err(format!($($text)+));
        }
    };
}
pub(crate) use ensure;

/// What one run of a sweep showed for its seed.
pub(crate) enum Reach<T> {
    /// The run passed and reached no premise.
    Missed,
    /// The run failed, with its failure's text.
    Failed(String),
    /// The run reached the premise.
    Reached(T),
}

impl<T> Reach<T> {
    /// The value of a run that reached the premise.
    pub(crate) fn reached(self) -> Option<T> {
        match self {
            Self::Reached(value) => Some(value),
            Self::Missed | Self::Failed(_) => None,
        }
    }
}

/// The counts of one sweep, each list in rising order of its seeds.
#[derive(Debug, Default)]
pub(crate) struct Sweep {
    /// The seeds the sweep ran.
    pub(crate) tried: usize,
    /// The seeds whose run failed, each with the failure's text.
    pub(crate) failed: Vec<(u64, String)>,
    /// The seeds that reached the premise.
    pub(crate) reached: Vec<u64>,
    /// The seeds that reached the premise and at which the conclusion does not hold, each with the judge's text.
    pub(crate) broken: Vec<(u64, String)>,
}

impl Sweep {
    /// The check of a sweep over a registered case, which passes at every seed.
    ///
    /// # Panics
    ///
    /// If a run failed.
    pub(crate) fn runs_pass(&self) {
        assert!(
            self.failed.is_empty(),
            "{} of the {} runs fail, first at {:?}",
            self.failed.len(),
            self.tried,
            self.failed.first()
        );
    }

    /// # Panics
    ///
    /// If no seed reached the premise, or the conclusion broke at a seed that reached it.
    pub(crate) fn holds(&self) {
        assert!(
            !self.reached.is_empty(),
            "no seed of the {} tried reaches the premise",
            self.tried
        );
        assert!(
            self.broken.is_empty(),
            "the conclusion breaks at {} of the {} seeds that reach the premise, first at {:?}",
            self.broken.len(),
            self.reached.len(),
            self.broken.first()
        );
    }
}

/// The upper bound of a sweep's seeds: the value of `TOD_SWEEP_BOUND`, or `own` where the variable is unset
/// or holds no count above zero.
pub(crate) fn bound(own: u64) -> u64 {
    let named = std::env::var("TOD_SWEEP_BOUND").ok();
    let named = named.and_then(|bound| bound.parse::<u64>().ok());
    named.filter(|bound| *bound > 0).unwrap_or(own)
}

/// The id of a failed run's failure: the text ahead of its detail.
fn id(text: &str) -> &str {
    text.split_once(": ").map_or(text, |(id, _)| id)
}

/// `sweep` runs `see` at every seed of `seeds` on `search_threads()` threads and, at each seed that reaches
/// the premise, `judge` on the value reached. It prints the counts, the failed runs by the id of their
/// failure, one line for each broken conclusion and the first seeds that reach the premise.
pub(crate) fn sweep<T>(
    seeds: impl IntoIterator<Item = u64>,
    premise: &str,
    see: impl Fn(u64) -> Reach<T> + Sync,
    judge: impl Fn(u64, T) -> Result<(), String> + Sync,
) -> Sweep {
    let seeds: Vec<u64> = seeds.into_iter().collect();
    let next = AtomicUsize::new(0);
    let counts: Mutex<Sweep> = Mutex::new(Sweep::default());
    std::thread::scope(|scope| {
        for _ in 0..search_threads() {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&seed) = seeds.get(at) else {
                        break;
                    };
                    let seen = see(seed);
                    let judged = match seen {
                        Reach::Missed => continue,
                        Reach::Failed(text) => Err(text),
                        Reach::Reached(value) => Ok(judge(seed, value)),
                    };
                    let mut counts = counts.lock().unwrap_or_else(PoisonError::into_inner);
                    match judged {
                        Err(text) => counts.failed.push((seed, text)),
                        Ok(verdict) => {
                            counts.reached.push(seed);
                            if let Err(text) = verdict {
                                counts.broken.push((seed, text));
                            }
                        }
                    }
                }
            });
        }
    });
    let mut counts = counts.into_inner().unwrap_or_else(PoisonError::into_inner);
    counts.tried = seeds.len();
    counts.failed.sort();
    counts.reached.sort_unstable();
    counts.broken.sort();
    eprintln!(
        "sweep: {} seeds, {} failed runs, {} reach the premise, {} break the conclusion: {premise}",
        counts.tried,
        counts.failed.len(),
        counts.reached.len(),
        counts.broken.len()
    );
    // The failed runs by the id of their failure, which stands ahead of the detail.
    let mut ids: Vec<&str> = counts.failed.iter().map(|(_, text)| id(text)).collect();
    ids.sort_unstable();
    for runs in ids.chunk_by(|a, b| a == b) {
        let first = counts.failed.iter().find(|(_, text)| id(text) == runs[0]);
        let seed = first.map_or(0, |(seed, _)| *seed);
        eprintln!(
            "sweep: {} failed runs as {}, first at seed {seed}",
            runs.len(),
            runs[0]
        );
    }
    for (seed, text) in &counts.broken {
        eprintln!("sweep: broken at seed {seed}: {text}");
    }
    let first: Vec<u64> = counts.reached.iter().copied().take(8).collect();
    eprintln!("sweep: the first seeds that reach the premise: {first:?}");
    counts
}
