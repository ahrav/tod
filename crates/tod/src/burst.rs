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

use crate::mix::Stream;

pub const SEED: u64 = 0;
/// Source `s` is `burst-source-<s>` and lies in compartment `s / 2`.
pub const SOURCES: usize = 8;
pub const COMPARTMENTS: usize = 4;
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
    NoPending,
    Age,
    Figure,
    #[cfg(all(
        feature = "intake-spool",
        feature = "store-sqlite",
        feature = "blob-fs"
    ))]
    Spool(tod_intake_spool::OpenError),
    #[cfg(all(
        feature = "intake-spool",
        feature = "store-sqlite",
        feature = "blob-fs"
    ))]
    Stores(crate::stores::Error),
    #[cfg(all(
        feature = "intake-spool",
        feature = "store-sqlite",
        feature = "blob-fs"
    ))]
    Dir(std::io::ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mint => f.write_str("an id of the workload failed to mint"),
            Self::Text(error) => write!(f, "a text of the workload: {error}"),
            Self::Bundle(error) => write!(f, "a bundle of the workload: {error}"),
            Self::Push(error) => write!(f, "a push failed: {error}"),
            Self::Clock(error) => write!(f, "the store's clock failed: {error}"),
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
            Self::Intake(error) => write!(f, "an intake call failed: {}", KernelText(error)),
            Self::Health(error) => write!(f, "a health call failed: {}", KernelText(error)),
            Self::Read(error) => write!(f, "the read of an acknowledgement failed: {error}"),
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
                "source {source} holds no delivery of the workload and its take-in counted one"
            ),
            Self::NoPending => f.write_str("the health answers name no oldest pending time"),
            Self::Age => f.write_str("the age lies outside the bounds of the host's clock"),
            Self::Figure => f.write_str("the reading gives no figure for the measure"),
            #[cfg(all(
                feature = "intake-spool",
                feature = "store-sqlite",
                feature = "blob-fs"
            ))]
            Self::Spool(error) => write!(f, "the spool: {error}"),
            #[cfg(all(
                feature = "intake-spool",
                feature = "store-sqlite",
                feature = "blob-fs"
            ))]
            Self::Stores(error) => write!(f, "the stores: {error}"),
            #[cfg(all(
                feature = "intake-spool",
                feature = "store-sqlite",
                feature = "blob-fs"
            ))]
            Self::Dir(kind) => write!(f, "a directory of the run: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

struct KernelText<'a>(&'a KernelError);

impl fmt::Display for KernelText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            KernelError::NotFound(_) => f.write_str("a source's cursor is absent"),
            error => write!(f, "{error}"),
        }
    }
}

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
        let digits = format!("{:016x}{:016x}", draws.draw(), draws.draw());
        let parts = [
            &digits[..8],
            &digits[8..12],
            &digits[12..16],
            &digits[16..20],
            &digits[20..],
        ];
        let key = parts.join("-");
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
                    let at = original(&mut picks, &distinct, slot, DUPLICATES - left);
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
    pub fn prefix(mut self, len: usize) -> Self {
        self.deliveries.truncate(len);
        self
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

    #[must_use]
    pub fn compartments(&self) -> [CompartmentId; COMPARTMENTS] {
        self.scopes.map(CompartmentId::of)
    }
}

/// The `nth` duplicate of a source, at `slot`, repeats a distinct slot of its own chunk of `COMMIT_BOUND` for an
/// odd `nth` and a distinct slot of an earlier chunk for an even `nth`. Where that group is empty, it draws from
/// the other.
fn original(picks: &mut Stream, distinct: &[usize], slot: usize, nth: usize) -> usize {
    let split = distinct.partition_point(|&at| at < slot - slot % COMMIT_BOUND);
    let (earlier, own) = distinct.split_at(split);
    let pool = if (nth % 2 == 1 && !own.is_empty()) || earlier.is_empty() {
        own
    } else {
        earlier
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

pub fn drive(
    ports: &Ports,
    workload: &Workload,
    push: &dyn Fn(&SourceId, &Arrival) -> Result<Position, PortError>,
    host: &dyn Fn() -> Duration,
) -> Result<Reading, Error> {
    let mut pushed = [None; SOURCES];
    for delivery in &workload.deliveries {
        let source = &workload.sources[delivery.source];
        pushed[delivery.source] = Some(push(source, &delivery.arrival).map_err(Error::Push)?);
    }
    let created = ports.record_store.now().map_err(Error::Clock)?;
    let mut cursors = Transaction::new();
    for (source, id) in workload.sources.iter().enumerate() {
        let scope = workload.scopes[source / 2];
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
    let end = end.map_err(Error::Clock)?;

    let mut pending = Vec::with_capacity(SOURCES);
    for source in &workload.sources {
        let health = kernel.intake_health(source).map_err(Error::Health)?;
        pending.push(health.oldest_pending_at);
    }

    let stored = first.stored.len() + outcomes.iter().map(|o| o.stored.len()).sum::<usize>();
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
            let firsts = if source == 0 { Some(&first) } else { None };
            let took = [Some(outcome), firsts]
                .into_iter()
                .flatten()
                .any(|outcome| !outcome.stored.is_empty() || outcome.duplicates > 0);
            if took || !read.arrivals().is_empty() {
                return Err(Error::Undelivered { source });
            }
        }
    }
    let oldest = pending
        .into_iter()
        .flatten()
        .min()
        .ok_or(Error::NoPending)?;
    let age = end
        .as_millis()
        .checked_sub(oldest.as_millis())
        .ok_or(Error::Age)?;
    let age = Duration::from_millis(age);
    let low = h2.saturating_sub(h1).saturating_sub(SLACK);
    let high = h2.saturating_sub(h0) + SLACK;
    if age < low || age > high {
        return Err(Error::Age);
    }
    Ok(Reading {
        stored,
        duplicates,
        burst_intake: stored as f64 / h2.saturating_sub(h0).as_secs_f64(),
        oldest_pending_age: age.as_secs_f64(),
    })
}

/// The grader consumes the `tod-measure` line for `measure`.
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

#[cfg(all(
    feature = "intake-spool",
    feature = "store-sqlite",
    feature = "blob-fs"
))]
pub use disk::{SPOOL, STORES, bench, on_disk, remove};

#[cfg(all(
    feature = "intake-spool",
    feature = "store-sqlite",
    feature = "blob-fs"
))]
mod disk {
    use std::fs::{self, DirBuilder};
    use std::io::{self, ErrorKind};
    use std::os::unix::fs::DirBuilderExt;
    use std::path::Path;
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use tod_core::ports::clock::InMemoryClock;
    use tod_core::ports::destination::InMemoryDestination;
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::wiring::Ports;
    use tod_core::records::Timestamp;
    use tod_intake_spool::IntakeSpool;

    use super::{Error, MEASURES, Reading, SEED, Workload, drive, line};
    use crate::stores;

    pub const SPOOL: &str = "spool";
    pub const STORES: &str = "stores";

    fn host_millis() -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
    }

    pub fn on_disk(dir: &Path, workload: &Workload) -> Result<Reading, Error> {
        let now = Timestamp::from_millis(host_millis());
        let spool = IntakeSpool::create(&dir.join(SPOOL), now).map_err(Error::Spool)?;
        let spool = Arc::new(spool);
        let made = stores::create(&dir.join(STORES)).map_err(Error::Stores)?;
        let ports = Ports {
            record_store: Arc::new(made.records),
            blob_store: Arc::new(made.blobs),
            clock: Arc::new(InMemoryClock::new(now)),
            entropy: Arc::new(InMemoryEntropy::new(SEED)),
            intake: Arc::clone(&spool) as _,
            destination: Arc::new(InMemoryDestination::new()),
        };
        let origin = Instant::now();
        let push = |source: &_, arrival: &_| spool.append(source, arrival);
        drive(&ports, workload, &push, &|| origin.elapsed())
    }

    pub fn remove(dir: &Path, workload: &Workload) -> Result<(), Error> {
        let spool = dir.join(SPOOL);
        for suffix in ["", "-wal", "-shm"] {
            let name = format!("{}{suffix}", tod_intake_spool::FILE_NAME);
            absent_is_removed(fs::remove_file(spool.join(name)))?;
        }
        absent_is_removed(fs::remove_dir(&spool))?;
        let compartments = workload.compartments();
        let removed = stores::remove(&dir.join(STORES), &compartments);
        removed.map_err(|error| Error::Dir(error.kind()))?;
        absent_is_removed(fs::remove_dir(dir))
    }

    fn absent_is_removed(result: io::Result<()>) -> Result<(), Error> {
        match result {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::Dir(error.kind())),
            _ => Ok(()),
        }
    }

    pub fn bench(measure: &str, scratch: &Path) -> ExitCode {
        match run(measure, scratch) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("the bench {measure} failed: {error}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(measure: &str, scratch: &Path) -> Result<String, Error> {
        if !MEASURES.contains(&measure) {
            return Err(Error::Figure);
        }
        let workload = Workload::new(SEED)?;
        let name = format!("{measure}-{}-{}", std::process::id(), host_millis());
        let dir = scratch.join(name);
        let made = DirBuilder::new().mode(0o700).create(&dir);
        made.map_err(|error| Error::Dir(error.kind()))?;
        let reading = on_disk(&dir, &workload)?;
        let line = line(measure, &reading).ok_or(Error::Figure)?;
        remove(&dir, &workload)?;
        Ok(line)
    }
}
