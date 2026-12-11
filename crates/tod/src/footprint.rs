//! The footprint takes the event mix in at seed 0 through a record store and a blob store that it makes under commentlint: allow(JUDGE)
//! the directory it is given, as intake will: the events in mix order, in chunks of 30, each chunk one commit commentlint: allow(JUDGE)
//! of its events and the cursor of its first event's source, after one put of each event's payload. It then commentlint: allow(JUDGE)
//! drops both stores and sums the bytes the filesystem allocates to every file under the two directories. commentlint: allow(JUDGE)
//! `docs/DECISIONS.md`, "The footprint and its counting rule", gives the record values and the rule. commentlint: allow(JUDGE)

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::ops::Range;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind, ScopeId,
    SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_store_sqlite::SqliteStore;

use crate::stores::{BLOBS, RECORDS};
use crate::{Footprint, measure_line, mix};

/// The mix's clock starts here, in milliseconds, and advances one millisecond for each event. commentlint: allow(JUDGE)
pub const START: u64 = 1_800_000_000_000;
/// Every intake commit holds at most this many events. commentlint: allow(JUDGE)
pub const CHUNK: usize = 30;
pub const STALE_AFTER_MS: u64 = 60_000;
const SEED: u64 = 0;
const ID_TAG: u64 = 0x6964;
/// The first mint of an event's id; the event `i` mints at `EVENT_MINTS + 2 i`. commentlint: allow(JUDGE)
const EVENT_MINTS: u64 = 2_504;

/// Why the footprint returned no counts; each variant holds a named reason or an error kind. commentlint: allow(JUDGE)
#[derive(Debug)]
pub enum Error {
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    Mint,
    Text(TextError),
    Put(PortError),
    Commit(CommitError),
    /// A file whose name ends in `-wal` or `-shm` remains after both stores were dropped. commentlint: allow(JUDGE)
    EngineFile,
    Walk(ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::Mint => f.write_str("an id could not be minted"),
            Self::Text(error) => write!(f, "a text of the mix: {error}"),
            Self::Put(error) => write!(f, "a put: {error}"),
            Self::Commit(error) => write!(f, "a commit: {error}"),
            Self::EngineFile => f.write_str("an engine log file remains"),
            Self::Walk(kind) => write!(f, "the walk of the stores: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<TextError> for Error {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}

/// The bench of `measure`: takes the whole mix in under `tmp/<measure>`, which it removes before and after, commentlint: allow(JUDGE)
/// and prints what `measure_line` returns. Where it returns `None`, the bench prints nothing to standard commentlint: allow(JUDGE)
/// output and fails. commentlint: allow(JUDGE)
pub fn bench(measure: &str, tmp: &Path) -> ExitCode {
    let dir = tmp.join(measure);
    let _ = fs::remove_dir_all(&dir);
    let taken = DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|error| Error::Walk(error.kind()))
        .and_then(|()| take_in(&dir, mix::EVENTS));
    let _ = fs::remove_dir_all(&dir);
    let line = match &taken {
        Ok(footprint) => measure_line(measure, footprint),
        Err(error) => {
            eprintln!("the footprint failed: {error}");
            None
        }
    };
    let Some(line) = line else {
        return ExitCode::FAILURE;
    };
    println!("{line}");
    ExitCode::SUCCESS
}

/// Takes the first `count` events of the mix at seed 0 in under `dir`, an existing directory, and returns the commentlint: allow(JUDGE)
/// routine's tallies with the footprint of the two stores. commentlint: allow(JUDGE)
///
/// # Errors
///
/// The adapters' refusals at `create`, a refused put or commit, an id that cannot be minted, a walk that commentlint: allow(JUDGE)
/// fails, and `EngineFile`. commentlint: allow(JUDGE)
pub fn take_in(dir: &Path, count: u64) -> Result<Footprint, Error> {
    let at = Arc::new(AtomicU64::new(START));
    let clock = Arc::clone(&at);
    let host = Arc::new(move || Timestamp::from_millis(clock.load(Ordering::Relaxed)));
    let records = SqliteStore::create(&dir.join(RECORDS), host).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync).map_err(Error::Blobs)?;
    let mut tallies = Footprint {
        events: 0,
        writing_puts: 0,
        distinct_bytes: 0,
        bytes: 0,
    };
    take(&records, &blobs, &at, count, &mut tallies)?;
    drop(records);
    drop(blobs);
    tallies.bytes = allocated(&dir.join(RECORDS))? + allocated(&dir.join(BLOBS))?;
    Ok(tallies)
}

fn take(
    records: &SqliteStore,
    blobs: &FsBlobStore,
    at: &AtomicU64,
    count: u64,
    tallies: &mut Footprint,
) -> Result<(), Error> {
    let scopes = minted(ScopeId::mint, 0..mix::COMPARTMENTS)?;
    let tasks = minted(TaskId::mint, 4..4 + mix::TASKS)?;
    let subjects = minted(SubjectId::mint, 504..504 + mix::SUBJECTS)?;
    let events = mix::events(SEED);
    let mut seen = BTreeSet::new();
    let mut cursors: BTreeMap<u64, (SourceCursor, u64)> = BTreeMap::new();
    let taken = events
        .iter()
        .take(usize::try_from(count).unwrap_or(usize::MAX));
    for (first, chunk) in (0..)
        .step_by(CHUNK)
        .zip(taken.collect::<Vec<_>>().chunks(CHUNK))
    {
        let mut transaction = Transaction::new();
        for (i, event) in (first..).zip(chunk) {
            let now = START + i;
            at.store(now, Ordering::Relaxed);
            let scope = scopes[event.compartment as usize];
            let compartment = CompartmentId::of(scope);
            let bytes = mix::payload(SEED, event.payload, event.len);
            let hash = blobs.put(compartment, &bytes).map_err(Error::Put)?;
            if seen.insert((compartment, hash)) {
                tallies.writing_puts += 1;
                tallies.distinct_bytes += bytes.len() as u64;
            }
            let delivery = DeliveryId::new(
                source(event.source)?,
                DeliveryKey::new(&event.delivery_key)?,
            );
            let kind = EventKind::new(&format!("mix.kind.{}", event.kind))?;
            let id = mint(EventId::mint, now, EVENT_MINTS + 2 * i)?;
            let mut record = Event::new(
                id,
                delivery,
                kind,
                hash,
                scope,
                compartment,
                Timestamp::from_millis(now),
            );
            record.subjects = vec![subjects[event.subject as usize]];
            record.task = Some(tasks[event.task as usize]);
            if event.correlated {
                record.correlation_id =
                    Some(mint(CorrelationId::mint, now, EVENT_MINTS + 1 + 2 * i)?);
            }
            transaction = transaction.put(Record::Event(record), Expect::Absent);
        }
        let lead = chunk[0].source;
        let (cursor, expect) = match cursors.remove(&lead) {
            Some((cursor, version)) => (cursor, Expect::Version(version)),
            None => {
                let scope = scopes[(lead / 2) as usize];
                let created = Timestamp::from_millis(START + first);
                let cursor = SourceCursor::new(
                    source(lead)?,
                    STALE_AFTER_MS,
                    scope,
                    CompartmentId::of(scope),
                    created,
                );
                (cursor, Expect::Absent)
            }
        };
        transaction = transaction.put(Record::SourceCursor(cursor.clone()), expect);
        records.commit(transaction).map_err(Error::Commit)?;
        cursors.insert(lead, (cursor, expect.next().ok_or(Error::Mint)?));
        tallies.events += chunk.len() as u64;
    }
    Ok(())
}

/// The `n`th mint of the mix, at `at` milliseconds: two draws of `Stream(0, "id", n)`, the first the high commentlint: allow(JUDGE)
/// 64 bits. commentlint: allow(JUDGE)
fn mint<T>(make: fn(Timestamp, u128) -> Option<T>, at: u64, n: u64) -> Result<T, Error> {
    let mut draws = mix::Stream::keyed(SEED, ID_TAG, n);
    let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
    make(Timestamp::from_millis(at), draw).ok_or(Error::Mint)
}

fn minted<T>(make: fn(Timestamp, u128) -> Option<T>, mints: Range<u64>) -> Result<Vec<T>, Error> {
    mints.map(|n| mint(make, START, n)).collect()
}

fn source(index: u64) -> Result<SourceId, TextError> {
    SourceId::new(&format!("mix-source-{index}"))
}

/// The bytes the filesystem allocates to the regular files under `dir`: each file's block count times 512. commentlint: allow(JUDGE)
fn allocated(dir: &Path) -> Result<u64, Error> {
    let walk = |error: std::io::Error| Error::Walk(error.kind());
    let mut sum = 0;
    for entry in fs::read_dir(dir).map_err(walk)? {
        let entry = entry.map_err(walk)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with("-wal") || name.ends_with("-shm") {
            return Err(Error::EngineFile);
        }
        let found = entry.metadata().map_err(walk)?;
        if found.is_dir() {
            sum += allocated(&entry.path())?;
        } else if found.is_file() {
            sum += found.blocks() * 512;
        }
    }
    Ok(sum)
}
