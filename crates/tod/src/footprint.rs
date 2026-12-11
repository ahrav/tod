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
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_store_sqlite::SqliteStore;

use crate::mix::MixEvent;
use crate::stores::{BLOBS, RECORDS};
use crate::{Footprint, measure_line, mix};

/// The mix's clock starts here, in milliseconds, and advances one millisecond for each event. commentlint: allow(JUDGE)
pub const START: u64 = 1_800_000_000_000;
/// Every intake commit holds at most this many events. commentlint: allow(JUDGE)
const CHUNK: usize = 30;
const STALE_AFTER_MS: u64 = 60_000;
const SEED: u64 = 0;
const ID_TAG: u64 = 0x6964;
/// The mints of the scopes start at 0, then the tasks', the subjects' and the events'; event `i` mints its commentlint: allow(JUDGE)
/// id at `EVENT_MINTS + 2 i` and its correlation id at the next. commentlint: allow(JUDGE)
const TASK_MINTS: u64 = mix::COMPARTMENTS;
const SUBJECT_MINTS: u64 = TASK_MINTS + mix::TASKS;
const EVENT_MINTS: u64 = SUBJECT_MINTS + mix::SUBJECTS;

/// Why the footprint returned no counts; each variant holds a named reason or an error kind. commentlint: allow(JUDGE)
#[derive(Debug)]
pub enum Error {
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    Mint,
    Text(TextError),
    Put(PortError),
    Commit(CommitError),
    Version,
    /// A file whose name ends in `-wal` or `-shm` remains after both stores were dropped. commentlint: allow(JUDGE)
    EngineFile,
    Walk(ErrorKind),
    Directory(ErrorKind),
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
            Self::Version => f.write_str("a cursor's version has no successor"),
            Self::EngineFile => f.write_str("an engine log file remains"),
            Self::Walk(kind) => write!(f, "the walk of the stores: {kind}"),
            Self::Directory(kind) => write!(f, "the bench's directory: {kind}"),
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
        .map_err(|error| Error::Directory(error.kind()))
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
    let ids = Ids {
        scopes: minted(ScopeId::mint, 0..TASK_MINTS)?,
        tasks: minted(TaskId::mint, TASK_MINTS..SUBJECT_MINTS)?,
        subjects: minted(SubjectId::mint, SUBJECT_MINTS..EVENT_MINTS)?,
    };
    let events = mix::events(SEED);
    let taken = &events[..events
        .len()
        .min(usize::try_from(count).unwrap_or(usize::MAX))];
    let mut seen = BTreeSet::new();
    let mut cursors = BTreeMap::new();
    for (first, chunk) in (0_u64..).step_by(CHUNK).zip(taken.chunks(CHUNK)) {
        let mut transaction = Transaction::new();
        for (i, event) in (first..).zip(chunk) {
            at.store(START + i, Ordering::Relaxed);
            let compartment = CompartmentId::of(ids.scopes[event.compartment as usize]);
            let bytes = mix::payload(SEED, event.payload, event.len);
            let hash = blobs.put(compartment, &bytes).map_err(Error::Put)?;
            if seen.insert((compartment, hash)) {
                tallies.writing_puts += 1;
                tallies.distinct_bytes += bytes.len() as u64;
            }
            let record = ids.event(i, event, hash)?;
            transaction = transaction.put(Record::Event(record), Expect::Absent);
        }
        let lead = &chunk[0];
        let (cursor, expect) = match cursors.remove(&lead.source) {
            Some((cursor, version)) => (cursor, Expect::Version(version)),
            None => (ids.cursor(lead, START + first)?, Expect::Absent),
        };
        transaction = transaction.put(Record::SourceCursor(cursor.clone()), expect);
        records.commit(transaction).map_err(Error::Commit)?;
        let version = expect.next().ok_or(Error::Version)?;
        cursors.insert(lead.source, (cursor, version));
        tallies.events += chunk.len() as u64;
    }
    Ok(())
}

struct Ids {
    scopes: Vec<ScopeId>,
    tasks: Vec<TaskId>,
    subjects: Vec<SubjectId>,
}

impl Ids {
    fn event(&self, i: u64, event: &MixEvent, hash: ContentHash) -> Result<Event, Error> {
        let now = START + i;
        let scope = self.scopes[event.compartment as usize];
        let delivery = DeliveryId::new(
            source(event.source)?,
            DeliveryKey::new(&event.delivery_key)?,
        );
        let kind = EventKind::new(&format!("mix.kind.{}", event.kind))?;
        let id = mint(EventId::mint, now, EVENT_MINTS + 2 * i)?;
        let at = Timestamp::from_millis(now);
        let mut record = Event::new(
            id,
            delivery,
            kind,
            hash,
            scope,
            CompartmentId::of(scope),
            at,
        );
        record.subjects = vec![self.subjects[event.subject as usize]];
        record.task = Some(self.tasks[event.task as usize]);
        if event.correlated {
            record.correlation_id = Some(mint(CorrelationId::mint, now, EVENT_MINTS + 2 * i + 1)?);
        }
        Ok(record)
    }

    fn cursor(&self, lead: &MixEvent, created: u64) -> Result<SourceCursor, Error> {
        let scope = self.scopes[lead.compartment as usize];
        let created = Timestamp::from_millis(created);
        let compartment = CompartmentId::of(scope);
        Ok(SourceCursor::new(
            source(lead.source)?,
            STALE_AFTER_MS,
            scope,
            compartment,
            created,
        ))
    }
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

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Error, allocated};

    #[test]
    fn the_walk_fails_on_each_engine_log_name_and_counts_nested_files() {
        let dir = std::env::temp_dir().join(format!("tod-footprint-walk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("nested")).expect("the scratch directory is made");
        fs::write(dir.join("nested").join("store.db"), [7_u8; 5000]).expect("a file is written");
        let counted = allocated(&dir).expect("the walk counts the nested file");
        assert!(counted >= 5000, "the nested file's blocks count: {counted}");
        for name in ["x.db-wal", "x.db-shm"] {
            let log = dir.join("nested").join(name);
            fs::write(&log, b"log").expect("a log file is written");
            assert!(matches!(allocated(&dir), Err(Error::EngineFile)), "{name}");
            fs::remove_file(&log).expect("the log file is removed");
        }
        fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }
}
