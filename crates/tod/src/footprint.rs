use std::collections::BTreeSet;
use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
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
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_store_sqlite::SqliteStore;

use crate::mix::{self, MixEvent, Stream};
use crate::stores::{self, BLOBS, RECORDS};
use crate::{Footprint, measured_line};

pub const SEED: u64 = 0;
/// Scope, task, and subject IDs use `START`; event `i` and its IDs use `START + i` milliseconds.
pub const START: u64 = 1_800_000_000_000;
pub const CHUNK: usize = 30;
pub const STALE_AFTER_MS: u64 = 60_000;
const ID_TAG: u64 = 0x6964;
const SOURCES: usize = 2 * mix::COMPARTMENTS as usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Dir(ErrorKind),
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    Mint,
    Text(TextError),
    Put(PortError),
    Commit(CommitError),
    /// A file whose name ends in `-wal` or `-shm` remains in a store directory.
    LogRemains,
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
pub fn scopes() -> Result<[ScopeId; 4], Error> {
    Ok([
        mint(ScopeId::mint, START, 0)?,
        mint(ScopeId::mint, START, 1)?,
        mint(ScopeId::mint, START, 2)?,
        mint(ScopeId::mint, START, 3)?,
    ])
}

struct Ids {
    scopes: [ScopeId; 4],
    tasks: Vec<TaskId>,
    subjects: Vec<SubjectId>,
}

impl Ids {
    fn mint() -> Result<Self, Error> {
        let tasks = (0..mix::TASKS).map(|task| mint(TaskId::mint, START, 4 + task));
        let subjects =
            (0..mix::SUBJECTS).map(|subject| mint(SubjectId::mint, START, 504 + subject));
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
            mint(EventId::mint, at, 2_504 + 2 * i)?,
            DeliveryId::new(source(event.source)?, key),
            kind,
            hash,
            scope,
            CompartmentId::of(scope),
            Timestamp::from_millis(at),
        );
        record.subjects = vec![self.subjects[event.subject as usize]];
        record.task = Some(self.tasks[event.task as usize]);
        if event.correlated {
            record.correlation_id = Some(mint(CorrelationId::mint, at, 2_505 + 2 * i)?);
        }
        Ok(record)
    }
}

fn source(source: u64) -> Result<SourceId, Error> {
    SourceId::new(&format!("mix-source-{source}")).map_err(Error::Text)
}

/// `footprint` processes up to `events` events from the mix at `SEED`. Event records go to `dir/records`.
/// `footprint` puts payloads in `dir/blobs` with `Durability::NoSync` and commits at most `CHUNK` events per
/// transaction, after their payloads' puts.
///
/// # Errors
///
/// `footprint` returns `Error::Dir` if creating `dir` fails with an error other than `AlreadyExists`. It
/// propagates the first error from ID minting, record or source ID construction, store creation, blob puts,
/// transaction commits, or `allocated`.
pub fn footprint(dir: &Path, events: usize) -> Result<Footprint, Error> {
    let ids = Ids::mint()?;
    let mix = mix::events(SEED);
    let mix = &mix[..events.min(mix.len())];
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => {
            return Err(Error::Dir(error.kind()));
        }
        _ => {}
    }
    let now = Arc::new(AtomicU64::new(START));
    let clock = Arc::clone(&now);
    let clock = Arc::new(move || Timestamp::from_millis(clock.load(Ordering::Relaxed)));
    let records = SqliteStore::create(&dir.join(RECORDS), clock).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync).map_err(Error::Blobs)?;
    let mut cursors: [Option<(SourceCursor, u64)>; SOURCES] = Default::default();
    let mut seen = BTreeSet::new();
    let mut tally = Footprint::default();
    for (first, chunk) in (0..).step_by(CHUNK).zip(mix.chunks(CHUNK)) {
        let mut transaction = Transaction::new();
        for (i, event) in (first..).zip(chunk) {
            now.store(START + i, Ordering::Relaxed);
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
                let at = Timestamp::from_millis(START + first);
                let cursor = SourceCursor::new(
                    source(lead.source)?,
                    STALE_AFTER_MS,
                    scope,
                    CompartmentId::of(scope),
                    at,
                );
                (cursor, Expect::Absent)
            }
        };
        transaction = transaction.put(Record::SourceCursor(cursor.clone()), expect);
        records.commit(transaction).map_err(Error::Commit)?;
        cursors[lead.source as usize] = expect.next().map(|version| (cursor, version));
        tally.events += chunk.len() as u64;
    }
    drop(records);
    drop(blobs);
    tally.bytes = allocated(dir)?;
    Ok(tally)
}

/// `allocated` counts 512 bytes per allocated block of each regular file under `dir/records` and `dir/blobs`.
///
/// # Errors
///
/// `allocated` returns `LogRemains` when an entry name ends in `-wal` or `-shm`, and `Walk` when a directory or
/// entry read fails.
pub fn allocated(dir: &Path) -> Result<u64, Error> {
    Ok(allocated_under(&dir.join(RECORDS))? + allocated_under(&dir.join(BLOBS))?)
}

fn allocated_under(dir: &Path) -> Result<u64, Error> {
    let walk = |error: std::io::Error| Error::Walk(error.kind());
    let mut bytes = 0;
    for entry in fs::read_dir(dir).map_err(walk)? {
        let entry = entry.map_err(walk)?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if name.ends_with(b"-wal") || name.ends_with(b"-shm") {
            return Err(Error::LogRemains);
        }
        let metadata = entry.metadata().map_err(walk)?;
        if metadata.is_dir() {
            bytes += allocated_under(&entry.path())?;
        } else if metadata.is_file() {
            bytes += metadata.blocks() * 512;
        }
    }
    Ok(bytes)
}

pub fn bench(measure: &str, scratch: &Path) -> ExitCode {
    let dir = scratch.join(measure);
    let line = scopes().ok().and_then(|scopes| {
        let compartments = scopes.map(CompartmentId::of);
        stores::remove(&dir, &compartments).ok()?;
        let footprint = footprint(&dir, mix::EVENTS as usize);
        stores::remove(&dir, &compartments).ok()?;
        footprint
            .inspect_err(|error| eprintln!("the footprint failed: {error:?}"))
            .ok()
            .and_then(|footprint| measured_line(measure, &footprint))
    });
    match line {
        Some(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    }
}
