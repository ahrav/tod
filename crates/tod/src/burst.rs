use std::fmt;
use std::time::Duration;

use tod_core::port_error::PortError;
use tod_core::ports::failure_bundles::{BundleError, BundleKey, FailureBundle};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{CommitError, Expect, Record, Transaction};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, Locator, Position, ScopeId, SourceCursor, SourceId, TextError, Timestamp,
    WorkerId,
};
use tod_kernel::{Kernel, KernelError};

use crate::mix::{self, Stream};

pub const SEED: u64 = 0;
pub const COMPARTMENTS: usize = 4;
pub const PER_COMPARTMENT: usize = 2;
/// Source `s` is `burst-source-<s>` and lies in compartment `s / 2`.
pub const SOURCES: usize = PER_COMPARTMENT * COMPARTMENTS;
pub const DISTINCT: usize = 240;
/// Each duplicate repeats an earlier distinct delivery from the same source.
pub const DUPLICATES: usize = 80;
pub const SLOTS: usize = DISTINCT + DUPLICATES;
pub const STORED: usize = SOURCES * DISTINCT;
pub const REPEATED: usize = SOURCES * DUPLICATES;
pub const STALE_AFTER_MS: u64 = 3_600_000;
pub const INVARIANTS: [&str; 6] = [
    "invariant-1",
    "invariant-2",
    "invariant-3",
    "invariant-4",
    "invariant-5",
    "invariant-6",
];
pub const MEASURES: [&str; 2] = ["burst_intake", "oldest_pending_age"];

/// The store's clock counts whole milliseconds, so each bound of the age widens by 2 ms.
const SLACK: Duration = Duration::from_millis(2);
/// Every scope ID and the driver's worker ID use `ORIGIN` as their timestamp in milliseconds.
const ORIGIN: u64 = 1_800_000_000_000;
const SCOPE_TAG: u64 = 0x6275_7273_7473_636F;
const SLOT_TAG: u64 = 0x6275_7273_7473_6C6F;
const BUNDLE_TAG: u64 = 0x6275_7273_7462_6E64;

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Mint,
    Text(TextError),
    Bundle(BundleError),
    Push(PortError),
    Clock(PortError),
    Cursors(CommitError),
    Intake(KernelError),
    Health(KernelError),
    Read(PortError),
    /// Delivery `delivery` names a source index of `SOURCES` or above.
    Source {
        delivery: usize,
    },
    /// The workload requires its first delivery to belong to source 0.
    Start,
    Alias {
        slot: usize,
    },
    /// The host's readings run backwards or span zero time.
    Interval,
    End(PortError),
    Counts {
        stored: usize,
        duplicates: usize,
    },
    Position {
        source: usize,
    },
    Unacknowledged {
        source: usize,
    },
    Undelivered {
        source: usize,
    },
    Pending {
        source: usize,
        pending: usize,
        stored: usize,
    },
    NoPending,
    /// The store's `now` after the take-in stands below the oldest pending time.
    Behind {
        end: Timestamp,
        oldest: Timestamp,
    },
    /// The store's age lies outside `low..=high`, the bounds from the host's readings.
    Age {
        age: Duration,
        low: Duration,
        high: Duration,
    },
    #[cfg(feature = "intake-spool")]
    Spool(tod_intake_spool::OpenError),
    #[cfg(feature = "intake-spool")]
    Stores(crate::stores::Error),
    #[cfg(feature = "intake-spool")]
    Run(std::io::ErrorKind),
    #[cfg(feature = "intake-spool")]
    Cleanup(crate::stores::Unremoved),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mint => f.write_str("an id of the workload failed to mint"),
            Self::Text(error) => write!(f, "a text of the workload: {error}"),
            Self::Bundle(error) => write!(f, "a bundle of the workload: {error}"),
            Self::Push(error) => write!(f, "a push failed: {}", error.kind()),
            Self::Clock(error) => write!(
                f,
                "the store's clock failed before the cursors' commit: {}",
                error.kind()
            ),
            Self::Cursors(error) => {
                let kind = match error {
                    CommitError::Conflict(_) => "a conflict",
                    CommitError::Fenced(_) => "a fence",
                    CommitError::Invalid => "an invalid transaction",
                    CommitError::Unavailable => "an unavailable store",
                    _ => "another failure",
                };
                write!(f, "the commit of the cursors met {kind}")
            }
            Self::Intake(KernelError::NotFound(_)) => {
                f.write_str("an intake call found a record of the source absent")
            }
            Self::Health(KernelError::NotFound(_)) => {
                f.write_str("a health call found a record of the source absent")
            }
            Self::Intake(error) => write!(f, "an intake call failed: {error}"),
            Self::Health(error) => write!(f, "a health call failed: {error}"),
            Self::Read(error) => {
                write!(f, "the read of an acknowledgement failed: {}", error.kind())
            }
            Self::Source { delivery } => write!(
                f,
                "delivery {delivery} names a source outside the workload's {SOURCES}"
            ),
            Self::Start => {
                f.write_str("the workload's list is empty or starts with a source other than 0")
            }
            Self::Alias { slot } => write!(f, "source slot {slot} repeats an earlier slot's id"),
            Self::Interval => f.write_str("the host's readings run backwards or span no time"),
            Self::End(error) => {
                write!(
                    f,
                    "the store's clock failed after the last intake: {}",
                    error.kind()
                )
            }
            Self::Counts { stored, duplicates } => write!(
                f,
                "the take-in stored {stored} events and counted {duplicates} duplicates, apart from the \
                 workload's counts"
            ),
            Self::Position { source } => write!(
                f,
                "the last outcome of source {source} stands apart from its last push"
            ),
            Self::Unacknowledged { source } => write!(
                f,
                "source {source} reads an arrival or another position than its last push"
            ),
            Self::Undelivered { source } => write!(
                f,
                "source {source} holds no delivery of the workload and its take-in or its read found one"
            ),
            Self::Pending {
                source,
                pending,
                stored,
            } => write!(
                f,
                "source {source} holds {pending} pending events and its take-in stored {stored}"
            ),
            Self::NoPending => f.write_str("the health answers name no oldest pending time"),
            Self::Behind { end, oldest } => write!(
                f,
                "the store's now, {} ms, stands below the oldest pending time, {} ms",
                end.as_millis(),
                oldest.as_millis()
            ),
            Self::Age { age, low, high } => write!(
                f,
                "the age of {age:?} lies outside the host's bounds {low:?} to {high:?}"
            ),
            #[cfg(feature = "intake-spool")]
            Self::Spool(error) => write!(f, "the spool: {error}"),
            #[cfg(feature = "intake-spool")]
            Self::Stores(error) => write!(f, "the stores: {error}"),
            #[cfg(feature = "intake-spool")]
            Self::Run(kind) => write!(f, "the run's directory: {kind}"),
            #[cfg(feature = "intake-spool")]
            Self::Cleanup(crate::stores::Unremoved(place, kind)) => {
                write!(f, "removing the run's files at {place:?}: {kind}")
            }
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fields {
    pub key: String,
    pub build: String,
    pub seed: u64,
    pub invariant: &'static str,
    pub artifacts: Vec<String>,
}

impl Fields {
    fn draw(seed: u64, source: usize, slot: usize) -> Self {
        let mut draws = Stream::keyed(seed, BUNDLE_TAG, (source * SLOTS + slot) as u64);
        let key = mix::delivery_key(draws.draw(), draws.draw());
        let build = format!(
            "{:016x}{:016x}{:08x}",
            draws.draw(),
            draws.draw(),
            draws.draw() >> 32
        );
        let bundle_seed = draws.draw();
        let invariant = INVARIANTS[(draws.draw() % INVARIANTS.len() as u64) as usize];
        let count = 2 + draws.draw() % 4;
        let artifacts = (0..count)
            .map(|n| {
                let len = (60 + draws.draw() % 61) as usize;
                let mut text = format!("artifacts/burst-source-{source}/{slot}/{n}/");
                while text.len() < len {
                    text.push_str(&format!("{:016x}", draws.draw()));
                }
                text.truncate(len);
                text
            })
            .collect();
        Self {
            key,
            build,
            seed: bundle_seed,
            invariant,
            artifacts,
        }
    }

    /// # Errors
    ///
    /// `bundle` returns `Text` when an artifact text fails locator validation.
    pub fn bundle(&self) -> Result<FailureBundle, Error> {
        let artifacts = self.artifacts.iter().map(|text| Locator::new(text));
        Ok(FailureBundle::new(
            BundleKey::new(&self.key),
            self.build.clone(),
            self.seed,
            self.invariant.to_owned(),
            artifacts.collect::<Result<_, _>>().map_err(Error::Text)?,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub source: usize,
    /// The slot of the source's distinct delivery that this one repeats.
    pub repeats: Option<usize>,
    pub fields: Fields,
    pub arrival: Arrival,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workload {
    pub scopes: [ScopeId; COMPARTMENTS],
    pub sources: [SourceId; SOURCES],
    /// Source 0's slots in order, then source 1's, and so on.
    pub deliveries: Vec<Delivery>,
}

impl Workload {
    /// # Errors
    ///
    /// `Workload::new` returns `Mint` if ID creation fails, `Text` if text creation fails, or `Bundle` if bundle
    /// creation fails.
    pub fn new(seed: u64) -> Result<Self, Error> {
        let mut draws = Stream::keyed(seed, SCOPE_TAG, 0);
        let scopes = array(|_| {
            let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
            ScopeId::mint(Timestamp::from_millis(ORIGIN), draw).ok_or(Error::Mint)
        })?;
        let sources =
            array(|source| SourceId::new(&format!("burst-source-{source}")).map_err(Error::Text))?;
        let mut deliveries: Vec<Delivery> = Vec::with_capacity(SOURCES * SLOTS);
        for source in 0..SOURCES {
            let first = deliveries.len();
            let mut picks = Stream::keyed(seed, SLOT_TAG, source as u64);
            let mut distinct = Vec::with_capacity(DISTINCT);
            let mut left = DUPLICATES;
            for slot in 0..SLOTS {
                let repeat = slot > 0 && picks.draw() % ((SLOTS - slot) as u64) < (left as u64);
                if repeat {
                    left -= 1;
                    let nth = DUPLICATES - left;
                    let at = original(&mut picks, &distinct, slot, nth);
                    let delivery = Delivery {
                        repeats: Some(at),
                        ..deliveries[first + at].clone()
                    };
                    deliveries.push(delivery);
                } else {
                    distinct.push(slot);
                    let fields = Fields::draw(seed, source, slot);
                    let arrival = fields.bundle()?.arrival().map_err(Error::Bundle)?;
                    deliveries.push(Delivery {
                        source,
                        repeats: None,
                        fields,
                        arrival,
                    });
                }
            }
        }
        Ok(Self {
            scopes,
            sources,
            deliveries,
        })
    }

    #[must_use]
    pub fn distinct(&self) -> usize {
        self.deliveries
            .iter()
            .filter(|d| d.repeats.is_none())
            .count()
    }

    #[must_use]
    pub fn duplicates(&self) -> usize {
        self.deliveries.len() - self.distinct()
    }
}

/// The `nth` duplicate of a source, at `slot`, repeats a distinct slot of its own chunk of `COMMIT_BOUND` for an
/// odd `nth` and a distinct slot of an earlier chunk for an even `nth`. Where that group is empty, it draws from
/// the other.
fn original(picks: &mut Stream, distinct: &[usize], slot: usize, nth: usize) -> usize {
    let split = distinct.partition_point(|&at| at < slot - slot % COMMIT_BOUND);
    let (earlier, own) = distinct.split_at(split);
    let (preferred, other) = if nth % 2 == 1 {
        (own, earlier)
    } else {
        (earlier, own)
    };
    let pool = if preferred.is_empty() {
        other
    } else {
        preferred
    };
    pool[(picks.draw() % pool.len() as u64) as usize]
}

fn array<T, const N: usize>(make: impl FnMut(usize) -> Result<T, Error>) -> Result<[T; N], Error> {
    let items: Vec<T> = (0..N).map(make).collect::<Result<_, _>>()?;
    Ok(items
        .try_into()
        .unwrap_or_else(|_| unreachable!("the range holds N items")))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub stored: usize,
    pub duplicates: usize,
    /// Events per second.
    pub burst_intake: f64,
    /// Seconds.
    pub oldest_pending_age: f64,
}

fn shape(workload: &Workload) -> Result<(), Error> {
    let deliveries = &workload.deliveries;
    if deliveries.first().is_none_or(|first| first.source != 0) {
        return Err(Error::Start);
    }
    if let Some(delivery) = deliveries.iter().position(|d| d.source >= SOURCES) {
        return Err(Error::Source { delivery });
    }
    let sources = &workload.sources;
    match (1..SOURCES).find(|&slot| sources[..slot].contains(&sources[slot])) {
        Some(slot) => Err(Error::Alias { slot }),
        None => Ok(()),
    }
}

/// Each workload cursor must be new to the record store when `drive` starts because `drive` commits each cursor
/// as new. `push` appends to the intake that `ports.intake` reads. `host` returns elapsed time from one monotonic
/// origin; the age comes from the record store's timestamps. A workload may be a prefix of the generated list,
/// and each delivery's source index must lie below `SOURCES`, with the first delivery from source 0.
///
/// # Errors
///
/// Before pushing, `drive` returns `Start` when the workload is empty or its first delivery's source is not 0.
/// Otherwise, before pushing, `drive` returns `Source` with the position of the first delivery whose source
/// index is at least `SOURCES`, if any, and then `Alias` with the first source slot whose id repeats an earlier
/// slot's. `drive` returns `Push` as soon as a push fails, a port or kernel error for a failed call, and
/// `Interval`, `Counts`, `Position`, `Unacknowledged`, `Undelivered`, `Pending`, `NoPending`, `Behind` or `Age`
/// when a check after the take-in fails. The pushes, commits and take-in that ran before an error stay in the
/// ports.
pub fn drive(
    ports: &Ports,
    workload: &Workload,
    push: &dyn Fn(&SourceId, &Arrival) -> Result<Position, PortError>,
    host: &dyn Fn() -> Duration,
) -> Result<Reading, Error> {
    shape(workload)?;
    let mut pushed = [None; SOURCES];
    for delivery in &workload.deliveries {
        let source = &workload.sources[delivery.source];
        pushed[delivery.source] = Some(push(source, &delivery.arrival).map_err(Error::Push)?);
    }
    let created = ports.record_store.now().map_err(Error::Clock)?;
    let mut cursors = Transaction::new();
    for (source, id) in workload.sources.iter().enumerate() {
        let scope = workload.scopes[source / PER_COMPARTMENT];
        let cursor = SourceCursor::new(
            id.clone(),
            STALE_AFTER_MS,
            scope,
            CompartmentId::of(scope),
            created,
        );
        cursors = cursors.put(Record::SourceCursor(cursor), Expect::Absent);
    }
    ports.record_store.commit(cursors).map_err(Error::Cursors)?;
    let worker = WorkerId::mint(Timestamp::from_millis(ORIGIN), 0).ok_or(Error::Mint)?;
    let kernel = Kernel::new(ports.clone(), worker);

    let h0 = host();
    let first = kernel
        .intake(&workload.sources[0], COMMIT_BOUND)
        .map_err(Error::Intake)?;
    let h1 = host();
    let mut outcomes = Vec::with_capacity(SOURCES);
    for source in &workload.sources {
        outcomes.push(kernel.intake(source, usize::MAX).map_err(Error::Intake)?);
    }
    let end = ports.record_store.now();
    let h2 = host();
    let end = end.map_err(Error::End)?;
    if h1 < h0 || h2 < h1 || h2 == h0 {
        return Err(Error::Interval);
    }
    let (total, after_first) = (h2 - h0, h2 - h1);

    let mut health = Vec::with_capacity(SOURCES);
    for source in &workload.sources {
        health.push(kernel.intake_health(source).map_err(Error::Health)?);
    }

    let mut taken: Vec<usize> = outcomes.iter().map(|o| o.stored.len()).collect();
    taken[0] += first.stored.len();
    let stored = taken.iter().sum::<usize>();
    let duplicates = first.duplicates + outcomes.iter().map(|o| o.duplicates).sum::<usize>();
    if (stored, duplicates) != (workload.distinct(), workload.duplicates()) {
        return Err(Error::Counts { stored, duplicates });
    }
    for (source, (outcome, pushed)) in outcomes.iter().zip(pushed).enumerate() {
        let id = &workload.sources[source];
        let read = ports
            .intake
            .read(id, Position::START, 1)
            .map_err(Error::Read)?;
        if let Some(last) = pushed {
            if outcome.position != last {
                return Err(Error::Position { source });
            }
            if !read.arrivals().is_empty() || read.position() != last {
                return Err(Error::Unacknowledged { source });
            }
        } else {
            let took = taken[source] > 0 || outcome.duplicates > 0;
            if took || !read.arrivals().is_empty() {
                return Err(Error::Undelivered { source });
            }
        }
        if health[source].pending != taken[source] {
            return Err(Error::Pending {
                source,
                pending: health[source].pending,
                stored: taken[source],
            });
        }
    }
    let oldest = health
        .iter()
        .filter_map(|answer| answer.oldest_pending_at)
        .min()
        .ok_or(Error::NoPending)?;
    let millis = end
        .as_millis()
        .checked_sub(oldest.as_millis())
        .ok_or(Error::Behind { end, oldest })?;
    let age = Duration::from_millis(millis);
    let low = after_first.saturating_sub(SLACK);
    let high = total.saturating_add(SLACK);
    if age < low || age > high {
        return Err(Error::Age { age, low, high });
    }
    Ok(Reading {
        stored,
        duplicates,
        burst_intake: stored as f64 / total.as_secs_f64(),
        oldest_pending_age: millis as f64 / 1_000.0,
    })
}

/// `line` produces a `tod-measure` line for a name in `MEASURES` when the counts and value meet its output
/// requirements.
#[must_use]
pub fn line(measure: &str, reading: &Reading) -> Option<String> {
    let value = match measure {
        "burst_intake" => reading.burst_intake,
        "oldest_pending_age" => reading.oldest_pending_age,
        _ => return None,
    };
    let whole = reading.stored == STORED && reading.duplicates == REPEATED;
    (whole && value.is_finite() && value > 0.0)
        .then(|| format!(r#"tod-measure {{"measure": "{measure}", "value": {value}}}"#))
}

#[cfg(feature = "intake-spool")]
pub use disk::{Filled, bench, bench_into, on_disk, reading, remove};

#[cfg(feature = "intake-spool")]
mod disk {
    use std::fmt;
    use std::io::{self, ErrorKind, Write};
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::Instant;

    use tod_core::ports::clock::InMemoryClock;
    use tod_core::ports::compute::InMemoryCompute;
    use tod_core::ports::destination::InMemoryDestination;
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::model_access::InMemoryModelAccess;
    use tod_core::ports::sandbox::InMemorySandbox;
    use tod_core::ports::wiring::Ports;
    use tod_core::records::CompartmentId;
    use tod_intake_spool::IntakeSpool;
    use tod_store_sqlite::system_clock;

    use super::{COMPARTMENTS, Error, MEASURES, Reading, SEED, Workload, drive, line};
    use crate::stores::{self, BLOBS, ENGINE_SUFFIXES, RECORDS, Scratch};

    const SPOOL: &str = "spool";
    const STORES: &str = "stores";

    /// `Filled` holds the `Scratch` that a successful `on_disk` filled and its workload's compartments.
    #[derive(Debug)]
    pub struct Filled {
        scratch: Scratch,
        compartments: [CompartmentId; COMPARTMENTS],
    }

    impl Filled {
        #[must_use]
        pub fn scratch(&self) -> &Scratch {
            &self.scratch
        }
    }

    pub fn on_disk(scratch: Scratch, workload: &Workload) -> Result<(Reading, Filled), Error> {
        let dir = scratch.path();
        stores::check_private_root(dir).map_err(|error| Error::Run(error.kind()))?;
        let now = system_clock();
        let spool = IntakeSpool::create_sole(&dir.join(SPOOL), now).map_err(Error::Spool)?;
        let spool = Arc::new(spool);
        let made = stores::create(&dir.join(STORES)).map_err(Error::Stores)?;
        let compute = Arc::new(InMemoryCompute::default());
        let ports = Ports {
            record_store: Arc::new(made.records),
            blob_store: Arc::new(made.blobs),
            clock: Arc::new(InMemoryClock::ticking(now)),
            entropy: Arc::new(InMemoryEntropy::new(SEED)),
            intake: Arc::clone(&spool) as _,
            destination: Arc::new(InMemoryDestination::new()),
            sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
            compute,
            model_access: Arc::new(InMemoryModelAccess::default()),
        };
        let origin = Instant::now();
        let push = |source: &_, arrival: &_| spool.append(source, arrival);
        let reading = drive(&ports, workload, &push, &|| origin.elapsed())?;
        let filled = Filled {
            scratch,
            compartments: workload.scopes.map(CompartmentId::of),
        };
        Ok((reading, filled))
    }

    pub fn remove(filled: &Filled) -> Result<(), Error> {
        let scratch = &filled.scratch;
        let run = scratch.path();
        let (spool, stores) = (run.join(SPOOL), run.join(STORES));
        let base = tod_intake_spool::FILE_NAME;
        let mut first = vec![spool.join(base)];
        first.extend(ENGINE_SUFFIXES.map(|suffix| spool.join(format!("{base}{suffix}"))));
        first.push(stores.join(RECORDS).join(tod_store_sqlite::FILE_NAME));
        first.push(stores.join(BLOBS).join("LAYOUT"));
        first.push(spool.join(tod_intake_spool::LOCK_FILE));
        scratch
            .remove(&first, &[spool])
            .and_then(|()| scratch.remove_stores(&stores, &filled.compartments))
            .and_then(|()| scratch.remove(&[], &[run.to_path_buf()]))
            .map_err(Error::Cleanup)
    }

    enum Failure {
        Burst(Error),
        Measure,
        Root(ErrorKind),
        Dir(ErrorKind),
        Owner,
        Figure,
        Output(ErrorKind),
    }

    impl From<Error> for Failure {
        fn from(error: Error) -> Self {
            Self::Burst(error)
        }
    }

    impl fmt::Display for Failure {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Burst(error) => error.fmt(f),
                Self::Measure => f.write_str("the measure is none of the burst's"),
                Self::Root(kind) => write!(
                    f,
                    "checking the scratch root, which must be a directory no group or other user can write: \
                     {kind}"
                ),
                Self::Dir(kind) => write!(f, "making the run's directory: {kind}"),
                Self::Owner => {
                    f.write_str("the run's directory and the scratch root have different owners")
                }
                Self::Figure => f.write_str("the reading gives no figure for the measure"),
                Self::Output(kind) => write!(f, "writing the line: {kind}"),
            }
        }
    }

    pub fn bench(measure: &str, scratch: &Path) -> ExitCode {
        bench_into(measure, scratch, &mut io::stdout().lock())
    }

    pub fn bench_into(measure: &str, scratch: &Path, out: &mut dyn Write) -> ExitCode {
        report(run(measure, scratch, out), &mut io::stderr())
    }

    fn report(result: Result<(), Failure>, err: &mut dyn Write) -> ExitCode {
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(failure) => {
                let _ = writeln!(err, "the burst bench failed: {failure}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(measure: &str, scratch: &Path, out: &mut dyn Write) -> Result<(), Failure> {
        if !MEASURES.contains(&measure) {
            return Err(Failure::Measure);
        }
        let (dir, workload) = made(measure, scratch)?;
        finish(measure, on_disk(dir, &workload), out, remove)
    }

    pub fn reading(scratch: &Path) -> Result<Reading, String> {
        let (dir, workload) = made("burst", scratch).map_err(|failure| failure.to_string())?;
        let (reading, filled) = on_disk(dir, &workload).map_err(|error| error.to_string())?;
        remove(&filled).map_err(|error| error.to_string())?;
        Ok(reading)
    }

    fn made(name: &str, scratch: &Path) -> Result<(Scratch, Workload), Failure> {
        let refused = |error: io::Error| Failure::Root(error.kind());
        let scratch = stores::resolve(scratch).map_err(refused)?;
        let root = stores::check_private_root(&scratch).map_err(refused)?;
        let workload = Workload::new(SEED)?;
        let failure = |error: io::Error| Failure::Dir(error.kind());
        let dir = Scratch::new(&scratch, &format!("{name}-{SEED}")).map_err(failure)?;
        if stores::check_private_root(dir.path())
            .map_err(failure)?
            .uid()
            != root.uid()
        {
            return Err(Failure::Owner);
        }
        Ok((dir, workload))
    }

    /// `finish` writes the line, then calls `remove` whether or not the write succeeded.
    fn finish<T>(
        measure: &str,
        filled: Result<(Reading, T), Error>,
        out: &mut dyn Write,
        remove: impl FnOnce(&T) -> Result<(), Error>,
    ) -> Result<(), Failure> {
        let (reading, filled) = filled?;
        let line = line(measure, &reading).ok_or(Failure::Figure)?;
        let written = writeln!(out, "{line}").and_then(|()| out.flush());
        let removed = remove(&filled);
        written.map_err(|error| Failure::Output(error.kind()))?;
        Ok(removed?)
    }

    #[cfg(test)]
    mod tests {
        use std::cell::{Cell, RefCell};
        use std::fs::{self, DirBuilder, Permissions};
        use std::io::{self, ErrorKind, Write};
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

        use super::{Error, Failure, Reading, finish};
        use crate::stores::{Place, Scratch, Unremoved};

        fn refused(kind: ErrorKind) -> Error {
            Error::Cleanup(Unremoved(Place::Run, kind))
        }

        fn filled() -> &'static str {
            "the run's own value"
        }

        struct Seen<'a> {
            bytes: &'a RefCell<Vec<u8>>,
            flushes: &'a Cell<usize>,
        }

        impl Write for Seen<'_> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.bytes.borrow_mut().extend_from_slice(bytes);
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                self.flushes.set(self.flushes.get() + 1);
                Ok(())
            }
        }

        struct Refusing;

        impl Write for Refusing {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Err(ErrorKind::BrokenPipe.into())
            }
        }

        const WHOLE: Reading = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 531.5,
            oldest_pending_age: 3.538,
        };

        #[test]
        fn a_failed_push_reports_failure_without_a_measure() {
            use tod_core::port_error::{PortError, PortErrorKind};
            use tod_core::ports::wiring::InMemoryPorts;

            let workload = super::Workload::new(super::SEED).expect("the workload builds");
            let ports = InMemoryPorts::new(super::SEED).ports();
            let refused = PortError::new(PortErrorKind::Refused, "burst-private-detail");
            let reading = super::drive(&ports, &workload, &|_, _| Err(refused.clone()), &|| {
                panic!("timing starts after the pushes")
            });
            assert_eq!(reading, Err(Error::Push(refused)));
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let reading = reading.map(|reading| (reading, filled()));
            let result = finish("burst_intake", reading, &mut out, |_| {
                panic!("the failed run stays")
            });
            assert_eq!(super::report(result, &mut err), super::ExitCode::FAILURE);
            assert!(out.is_empty(), "a failed push emits no measure");
            assert_eq!(
                String::from_utf8(err).unwrap(),
                "the burst bench failed: a push failed: refused\n"
            );
        }

        #[test]
        fn the_line_stands_before_a_failed_removal() {
            let (bytes, flushes) = (RefCell::new(Vec::new()), Cell::new(0));
            let at_removal = Cell::new((0, 0));
            let calls = Cell::new(0);
            let mut out = Seen {
                bytes: &bytes,
                flushes: &flushes,
            };
            let failed = finish("burst_intake", Ok((WHOLE, filled())), &mut out, |run| {
                assert_eq!(*run, filled(), "the removal takes the run's own value");
                at_removal.set((bytes.borrow().len(), flushes.get()));
                calls.set(calls.get() + 1);
                Err(refused(ErrorKind::PermissionDenied))
            });
            let refused = refused(ErrorKind::PermissionDenied);
            assert!(matches!(failed, Err(Failure::Burst(error)) if error == refused));
            assert_eq!(calls.get(), 1);
            let text = String::from_utf8(bytes.into_inner()).expect("the line is text");
            assert_eq!(
                text,
                "tod-measure {\"measure\": \"burst_intake\", \"value\": 531.5}\n"
            );
            assert_eq!(
                at_removal.get(),
                (text.len(), 1),
                "the removal follows the whole line and its one flush"
            );
        }

        #[test]
        fn a_part_reading_writes_nothing_and_keeps_the_run() {
            let mut out = Vec::new();
            let calls = Cell::new(0);
            let part = Reading {
                stored: 64,
                ..WHOLE
            };
            let failed = finish("oldest_pending_age", Ok((part, filled())), &mut out, |_| {
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert!(matches!(failed, Err(Failure::Figure)));
            assert_eq!((calls.get(), out.len()), (0, 0));
        }

        #[test]
        fn a_failed_write_still_removes_the_run() {
            let calls = Cell::new(0);
            let failed = finish("burst_intake", Ok((WHOLE, filled())), &mut Refusing, |_| {
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert!(matches!(
                failed,
                Err(Failure::Output(ErrorKind::BrokenPipe))
            ));
            assert_eq!(calls.get(), 1);
        }

        #[test]
        fn making_and_removing_print_apart() {
            let kind = ErrorKind::NotADirectory;
            let made = Failure::Dir(kind).to_string();
            assert_eq!(made, format!("making the run's directory: {kind}"));
            for (place, label) in [(Place::Run, "Run"), (Place::Named(5), "Named(5)")] {
                let removed = Error::Cleanup(Unremoved(place, kind));
                assert_eq!(
                    Failure::Burst(removed).to_string(),
                    format!("removing the run's files at {label}: {kind}")
                );
            }
        }

        #[test]
        fn a_refused_scratch_root_prints_its_own_text() {
            let binary = std::env::current_exe().expect("the test binary");
            let parent = binary.parent().expect("the test binary's directory");
            let case = Scratch::new(parent, "burst-root").expect("a new scratch directory");
            let shared = case.path().join("shared");
            DirBuilder::new()
                .mode(0o700)
                .create(&shared)
                .expect("the directory is new");
            fs::set_permissions(&shared, Permissions::from_mode(0o770)).expect("the mode is set");
            let file = case.path().join("file");
            fs::write(&file, b"sentinel").expect("the file is written");
            let refusals = [
                (&shared, ErrorKind::PermissionDenied),
                (&file, ErrorKind::NotADirectory),
            ];
            for (root, kind) in refusals {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let result = super::run("burst_intake", root, &mut out);
                assert_eq!(super::report(result, &mut err), super::ExitCode::FAILURE);
                assert!(out.is_empty(), "a refused scratch root writes no line");
                assert_eq!(
                    String::from_utf8(err).expect("the line is text"),
                    format!(
                        "the burst bench failed: checking the scratch root, which must be a directory no group or \
                         other user can write: {kind}\n"
                    )
                );
            }
            let entries = fs::read_dir(&shared).expect("the directory lists");
            assert_eq!(entries.count(), 0, "the refused root holds no run");
            assert_eq!(fs::read(&file).ok(), Some(b"sentinel".to_vec()));
            let mut err = Vec::new();
            let exit = super::report(Err(Failure::Owner), &mut err);
            assert_eq!(exit, super::ExitCode::FAILURE);
            assert_eq!(
                String::from_utf8(err).expect("the line is text"),
                "the burst bench failed: the run's directory and the scratch root have different owners\n"
            );
            fs::set_permissions(&shared, Permissions::from_mode(0o700)).expect("the mode is set");
            case.remove(&[file], &[shared, case.path().to_path_buf()])
                .expect("the case's names are removed");
        }
    }
}
