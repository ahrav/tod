//! The footprint measures the filesystem bytes allocated to both stores after the fixed event mix passes
//! through both adapters.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveredBy, DeliveryId, DeliveryKey, Event,
    EventId, EventKind, ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_kernel::intake_connection;
use tod_store_sqlite::SqliteStore;

use crate::mix::{self, MixEvent, Stream};
use crate::stores::{self, BLOBS, RECORDS, Scratch};
use crate::{Footprint, measured_line};

pub const SEED: u64 = 0;
/// Scope, task, and subject IDs use `START`; event `i` and its IDs use `START + i` milliseconds.
const START: u64 = 1_800_000_000_000;
pub const CHUNK: usize = 30;
const _: () = assert!(
    CHUNK == COMMIT_BOUND,
    "mix version 1 commits 30 events at a time"
);
const STALE_AFTER_MS: u64 = 60_000;
const COMPARTMENTS: usize = mix::COMPARTMENTS as usize;
const TASK_MINTS: u64 = mix::COMPARTMENTS;
const SUBJECT_MINTS: u64 = TASK_MINTS + mix::TASKS;
const EVENT_MINTS: u64 = SUBJECT_MINTS + mix::SUBJECTS;
const ID_TAG: u64 = 0x6964;
const SOURCES: usize = 2 * COMPARTMENTS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// `Dir(AlreadyExists)` means a store path already exists in the target directory when intake begins.
    Dir(ErrorKind),
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    Mint,
    Text(TextError),
    Put(PortError),
    Clock(PortError),
    Commit(CommitError),
    /// A file whose name ends in `-wal`, `-shm` or `-journal` remains in a store directory.
    LogRemains,
    /// A store path is a link, or a store directory holds a link, a device, a pipe or a socket.
    Unexpected,
    Walk(ErrorKind),
}

fn mint<T>(mint: fn(Timestamp, u128) -> Option<T>, at: u64, n: u64) -> Result<T, Error> {
    let mut draws = Stream::keyed(SEED, ID_TAG, n);
    let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
    mint(Timestamp::from_millis(at), draw).ok_or(Error::Mint)
}

/// Scope `c` bounds compartment `c` of the mix.
///
/// # Errors
///
/// `scopes` returns `Error::Mint` if any `ScopeId::mint` call returns `None`.
pub fn scopes() -> Result<[ScopeId; COMPARTMENTS], Error> {
    let scope = |n| mint(ScopeId::mint, START, n);
    Ok([scope(0)?, scope(1)?, scope(2)?, scope(3)?])
}

struct Ids {
    scopes: [ScopeId; COMPARTMENTS],
    tasks: Vec<TaskId>,
    subjects: Vec<SubjectId>,
}

impl Ids {
    fn mint() -> Result<Self, Error> {
        let tasks = (0..mix::TASKS).map(|task| mint(TaskId::mint, START, TASK_MINTS + task));
        let subjects =
            (0..mix::SUBJECTS).map(|subject| mint(SubjectId::mint, START, SUBJECT_MINTS + subject));
        Ok(Self {
            scopes: scopes()?,
            tasks: tasks.collect::<Result<_, _>>()?,
            subjects: subjects.collect::<Result<_, _>>()?,
        })
    }

    fn event(&self, i: u64, event: &MixEvent, hash: ContentHash) -> Result<Event, Error> {
        let at = START + i;
        let scope = self.scopes[event.compartment as usize];
        let key = DeliveryKey::new(&event.delivery_key).map_err(Error::Text)?;
        let kind = EventKind::new(&format!("mix.kind.{}", event.kind)).map_err(Error::Text)?;
        let mut record = Event::new(
            mint(EventId::mint, at, EVENT_MINTS + 2 * i)?,
            DeliveryId::new(source(event.source)?, key),
            kind,
            hash,
            scope,
            CompartmentId::of(scope),
            Timestamp::from_millis(at),
        );
        record.subjects = vec![self.subjects[event.subject as usize]];
        record.task = Some(self.tasks[event.task as usize]);
        record.delivered_by = DeliveredBy::Connection(intake_connection());
        if event.correlated {
            record.correlation_id = Some(mint(CorrelationId::mint, at, EVENT_MINTS + 1 + 2 * i)?);
        }
        Ok(record)
    }
}

fn source(source: u64) -> Result<SourceId, Error> {
    SourceId::new(&format!("mix-source-{source}")).map_err(Error::Text)
}

/// `footprint` processes up to `events` events from the mix at `SEED`. Event records go to `dir/records`.
/// `footprint` puts payloads in `dir/blobs` with `Durability::NoSync` and commits at most `CHUNK` events per
/// transaction, after their payloads' puts. `dir/records` and `dir/blobs` must be absent; `footprint` makes
/// `dir` if it is missing.
/// The parent of a `dir` that `footprint` makes must stay in place and writable by its owner alone until
/// `footprint` has made `dir`.
///
/// # Errors
///
/// `footprint` returns `Error::Dir` if `dir` cannot be resolved, made or checked, or if a store path already
/// exists under `dir`. `footprint` propagates errors from ID minting, store creation, payload writes, and event
/// construction.
pub fn footprint(dir: &Path, events: usize) -> Result<Footprint, Error> {
    let dir_error = |error: std::io::Error| Error::Dir(error.kind());
    let dir = &stores::resolve(dir).map_err(dir_error)?;
    stores::make_private_root(dir).map_err(dir_error)?;
    for name in [RECORDS, BLOBS] {
        if stores::stands(&dir.join(name)).map_err(dir_error)? {
            return Err(Error::Dir(ErrorKind::AlreadyExists));
        }
    }
    let now = Arc::new(AtomicU64::new(START));
    let clock = Arc::clone(&now);
    let clock = Arc::new(move || Timestamp::from_millis(clock.load(Ordering::Relaxed)));
    let records = SqliteStore::create(&dir.join(RECORDS), clock).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync).map_err(Error::Blobs)?;
    let step = |at| now.store(at, Ordering::Relaxed);
    let mut tally = take_in(&records, &blobs, &step, events)?;
    drop((records, blobs));
    tally.bytes = allocated(dir)?;
    Ok(tally)
}

/// `take_in` processes up to `events` events of the mix at `SEED` in mix order, in chunks of at most `CHUNK`
/// events, through `records` and `blobs`.
///
/// # Errors
///
/// `take_in` propagates errors from ID minting, event construction, and payload writes.
pub fn take_in(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    step: &dyn Fn(u64),
    events: usize,
) -> Result<Footprint, Error> {
    let ids = Ids::mint()?;
    let mix = mix::events(SEED);
    let mix = &mix[..events.min(mix.len())];
    let mut cursors: [Option<(SourceCursor, u64)>; SOURCES] = Default::default();
    let mut seen = BTreeSet::new();
    let mut tally = Footprint::default();
    for (first, chunk) in (0..).step_by(CHUNK).zip(mix.chunks(CHUNK)) {
        let mut transaction = Transaction::new();
        for (i, event) in (first..).zip(chunk) {
            step(START + i);
            let compartment = CompartmentId::of(ids.scopes[event.compartment as usize]);
            let bytes = mix::payload(SEED, event.payload, event.len);
            let hash = blobs.put(compartment, &bytes).map_err(Error::Put)?;
            if seen.insert((compartment, hash)) {
                tally.writes += 1;
                tally.distinct_bytes += bytes.len() as u64;
            }
            let record = ids.event(i, event, hash)?;
            transaction = transaction.put(Record::Event(record), Expect::Absent);
        }
        let lead = &chunk[0];
        let (cursor, expect) = match cursors[lead.source as usize].take() {
            Some((cursor, version)) => (cursor, Expect::Version(version)),
            None => {
                let scope = ids.scopes[lead.compartment as usize];
                let (id, compartment) = (source(lead.source)?, CompartmentId::of(scope));
                let at = Timestamp::from_millis(START + first);
                let cursor = SourceCursor::new(id, STALE_AFTER_MS, scope, compartment, at);
                (cursor, Expect::Absent)
            }
        };
        transaction = transaction.put(Record::SourceCursor(cursor.clone()), expect);
        records.now().map_err(Error::Clock)?;
        records.commit(transaction).map_err(Error::Commit)?;
        cursors[lead.source as usize] = expect.next().map(|version| (cursor, version));
        tally.events += chunk.len() as u64;
    }
    Ok(tally)
}

pub fn allocated(dir: &Path) -> Result<u64, Error> {
    let walk = |error: std::io::Error| Error::Walk(error.kind());
    let dir = stores::resolve(dir).map_err(walk)?;
    if !fs::symlink_metadata(&dir).map_err(walk)?.is_dir() {
        return Err(Error::Unexpected);
    }
    Ok(allocated_under(&dir.join(RECORDS))? + allocated_under(&dir.join(BLOBS))?)
}

fn allocated_under(dir: &Path) -> Result<u64, Error> {
    let walk = |error: std::io::Error| Error::Walk(error.kind());
    if !fs::symlink_metadata(dir).map_err(walk)?.is_dir() {
        return Err(Error::Unexpected);
    }
    let mut bytes = 0;
    for entry in fs::read_dir(dir).map_err(walk)? {
        let entry = entry.map_err(walk)?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        let log = |suffix: &&str| name.ends_with(suffix.as_bytes());
        if stores::ENGINE_SUFFIXES.iter().any(log) {
            return Err(Error::LogRemains);
        }
        let metadata = entry.metadata().map_err(walk)?;
        if metadata.is_dir() {
            bytes += allocated_under(&entry.path())?;
        } else if metadata.is_file() {
            bytes += metadata.blocks() * 512;
        } else {
            return Err(Error::Unexpected);
        }
    }
    Ok(bytes)
}

pub fn bench(measure: &str, scratch: impl AsRef<Path>) -> ExitCode {
    let scratch = scratch.as_ref();
    match run(measure, scratch, |dir| footprint(dir, mix::EVENTS as usize)) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

/// # Errors
///
/// `run` returns the line that names the failed step. Where `take` returns `Error::Dir`, `Error::Records` or
/// `Error::Blobs`, a store's create failed: `run` keeps every byte beneath the run's directory, removes that
/// directory only if it is empty, and returns the line of the take-in.
pub fn run(
    measure: &str,
    scratch: &Path,
    take: impl FnOnce(&Path) -> Result<Footprint, Error>,
) -> Result<String, String> {
    let taken = reading(measure, scratch, take)?;
    measured_line(measure, &taken).ok_or_else(|| failed("read a line from the footprint", &taken))
}

pub fn reading(
    name: &str,
    scratch: &Path,
    take: impl FnOnce(&Path) -> Result<Footprint, Error>,
) -> Result<Footprint, String> {
    let compartments = scopes().map_err(|error| failed("mint the scopes", &error))?;
    let dir = Scratch::new(scratch, &format!("{name}-{SEED}"))
        .map_err(|error| failed("make the run's directory", &error.kind()))?;
    let taken = take(dir.path());
    let removed = match &taken {
        Err(Error::Dir(_) | Error::Records(_) | Error::Blobs(_)) => {
            dir.remove(&[], &[dir.path().to_path_buf()])
        }
        _ => dir.remove_stores(dir.path(), &compartments.map(CompartmentId::of)),
    };
    let taken = taken.map_err(|error| failed("take the mix in", &error))?;
    removed.map_err(|error| failed("remove the run's directory after the run", &error))?;
    Ok(taken)
}

fn failed(step: &str, error: &dyn std::fmt::Debug) -> String {
    format!("the bench failed to {step}: {error:?}")
}
