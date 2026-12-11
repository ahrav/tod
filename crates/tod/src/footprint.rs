//! The footprint takes the event mix in at seed 0 through a record store and a blob store that it makes under commentlint: allow(JUDGE)
//! the directory it is given, as intake will: the events in mix order, in chunks of 30, each chunk one commit commentlint: allow(JUDGE)
//! of its events and the cursor of its first event's source, after one put of each event's payload. It then commentlint: allow(JUDGE)
//! drops both stores and sums the bytes the filesystem allocates to every file under the two directories. commentlint: allow(JUDGE)
//! `docs/DECISIONS.md` gives the record values under "The mix's record values" and the rule under "The footprint commentlint: allow(JUDGE)
//! takes the mix in as intake will, and its counting rule". commentlint: allow(JUDGE)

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
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_store_sqlite::SqliteStore;

use crate::mix::MixEvent;
use crate::stores::{BLOBS, RECORDS};
use crate::{Footprint, MEASURED, measure_line, mix};

/// The mix's clock starts here, in milliseconds, and advances one millisecond for each event. commentlint: allow(JUDGE)
pub const START: u64 = 1_800_000_000_000;
/// Each commit of the mix holds 30 events, the intake commit bound at mix v1; a change of the bound fails the commentlint: allow(JUDGE)
/// build until a decision record moves the mix. commentlint: allow(JUDGE)
const CHUNK: usize = 30;
const _: () = assert!(CHUNK == COMMIT_BOUND);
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
    /// The record store's adapter refused or failed at `create`. commentlint: allow(JUDGE)
    Records(tod_store_sqlite::OpenError),
    /// The blob store's adapter refused or failed at `create`. commentlint: allow(JUDGE)
    Blobs(tod_blob_fs::OpenError),
    /// `records` or `blobs` already names an entry under the directory, so neither store is made. commentlint: allow(JUDGE)
    Occupied,
    /// An id of the mix fell outside the range its type can mint. commentlint: allow(JUDGE)
    Mint,
    /// A text the mix generates failed its type's validation. commentlint: allow(JUDGE)
    Text(TextError),
    /// The record store refused to read its clock. commentlint: allow(JUDGE)
    Clock(PortError),
    /// The blob store refused a put. commentlint: allow(JUDGE)
    Put(PortError),
    /// The record store refused a commit. commentlint: allow(JUDGE)
    Commit(CommitError),
    /// A source cursor's stored version has no successor. commentlint: allow(JUDGE)
    Version,
    /// A file whose name ends in `-wal` or `-shm` remains after both stores were dropped. commentlint: allow(JUDGE)
    EngineFile,
    /// Resolving the directory, or reading an entry or its metadata under the two store directories, failed. commentlint: allow(JUDGE)
    Walk(ErrorKind),
    /// `bench` alone returns this: making its directory failed. commentlint: allow(JUDGE)
    Directory(ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::Occupied => f.write_str("the directory already holds a store name"),
            Self::Mint => f.write_str("an id could not be minted"),
            Self::Text(error) => write!(f, "a text of the mix: {error}"),
            Self::Clock(error) => write!(f, "the record store's clock: {error}"),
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

/// The bench of `measure`, one of `MEASURED`: takes the whole mix in under `tmp/<measure>`, which it removes commentlint: allow(JUDGE)
/// before and after, and prints what `measure_line` returns. A name outside `MEASURED` fails before any commentlint: allow(JUDGE)
/// filesystem call. Where `measure_line` returns `None`, the bench writes the tallies to standard error, prints commentlint: allow(JUDGE)
/// nothing to standard output and fails. commentlint: allow(JUDGE)
pub fn bench(measure: &str, tmp: &Path) -> ExitCode {
    if !MEASURED.contains(&measure) {
        eprintln!("the bench names no measured measure");
        return ExitCode::FAILURE;
    }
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
        Ok(footprint) => {
            let line = measure_line(measure, footprint);
            if line.is_none() {
                eprintln!("the footprint is short of the whole mix: {footprint:?}");
            }
            line
        }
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

/// Takes the first `count` events of the mix at seed 0, at most all of them, in under `dir`, an existing commentlint: allow(JUDGE)
/// directory that holds neither `records` nor `blobs` when the call starts, and returns the routine's tallies commentlint: allow(JUDGE)
/// with the footprint of the two stores. commentlint: allow(JUDGE)
///
/// # Errors
///
/// `Occupied` where `dir` already holds either name, before any write; `Walk` where resolving `dir` or the commentlint: allow(JUDGE)
/// walk fails; the adapters' refusals at `create`; `Clock`, `Put` and `Commit` for a refused clock read, put or commentlint: allow(JUDGE)
/// commit; `Mint`, `Text` and `Version` for an id, a text or a cursor version the mix cannot make; and commentlint: allow(JUDGE)
/// `EngineFile`. commentlint: allow(JUDGE)
pub fn take_in(dir: &Path, count: u64) -> Result<Footprint, Error> {
    let dir = &std::path::absolute(dir).map_err(|error| Error::Walk(error.kind()))?;
    for name in [RECORDS, BLOBS] {
        match fs::symlink_metadata(dir.join(name)) {
            Ok(_) => return Err(Error::Occupied),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(Error::Walk(error.kind())),
        }
    }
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
    settle(records, blobs, dir, tallies)
}

/// Drops both stores, then counts the bytes allocated under the two store directories into `tallies`. commentlint: allow(JUDGE)
fn settle(
    records: SqliteStore,
    blobs: FsBlobStore,
    dir: &Path,
    mut tallies: Footprint,
) -> Result<Footprint, Error> {
    drop(records);
    drop(blobs);
    tallies.bytes = allocated(&dir.join(RECORDS))? + allocated(&dir.join(BLOBS))?;
    Ok(tallies)
}

/// Steps the host clock to each event's time and reads the record store's clock, so the store's clock mark commentlint: allow(JUDGE)
/// rises with each commit as intake's would; the reading is the event's time and the time of its mints. commentlint: allow(JUDGE)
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
        let mut lead_at = START + first;
        for (i, event) in (first..).zip(chunk) {
            at.store(START + i, Ordering::Relaxed);
            let now = records.now().map_err(Error::Clock)?.as_millis();
            if i == first {
                lead_at = now;
            }
            let compartment = CompartmentId::of(ids.scopes[event.compartment as usize]);
            let bytes = mix::payload(SEED, event.payload, event.len);
            let hash = blobs.put(compartment, &bytes).map_err(Error::Put)?;
            if seen.insert((compartment, hash)) {
                tallies.writing_puts += 1;
                tallies.distinct_bytes += bytes.len() as u64;
            }
            let record = ids.event(i, now, event, hash)?;
            transaction = transaction.put(Record::Event(record), Expect::Absent);
        }
        let lead = &chunk[0];
        let (cursor, expect) = match cursors.remove(&lead.source) {
            Some((cursor, version)) => (cursor, Expect::Version(version)),
            None => (ids.cursor(lead, lead_at)?, Expect::Absent),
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
    fn event(&self, i: u64, now: u64, event: &MixEvent, hash: ContentHash) -> Result<Event, Error> {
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
    use std::fs::{self, DirBuilder, File};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
    use tod_core::records::{CompartmentId, ScopeId, SourceCursor, SourceId, Timestamp};
    use tod_store_sqlite::{SqliteStore, system_clock};

    use super::{BLOBS, Error, RECORDS, START, allocated, settle, take};
    use crate::Footprint;

    const NONE: Footprint = Footprint {
        events: 0,
        writing_puts: 0,
        distinct_bytes: 0,
        bytes: 0,
    };

    /// A new directory of this case under the workspace's `target/tmp`, made with mode 0700 by a call that fails commentlint: allow(JUDGE)
    /// where the name exists, so the case adopts no earlier entry. commentlint: allow(JUDGE)
    fn scratch(name: &str) -> PathBuf {
        let base = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"));
        fs::create_dir_all(&base).expect("the scratch base is made");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is past the epoch")
            .as_nanos();
        let dir = base.join(format!(
            "tod-footprint-{name}-{}-{nanos}",
            std::process::id()
        ));
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("the case's directory is new");
        dir
    }

    #[test]
    fn the_walk_fails_on_each_engine_log_name_and_counts_nested_files() {
        let dir = scratch("walk");
        let nested = dir.join("nested");
        DirBuilder::new()
            .mode(0o700)
            .create(&nested)
            .expect("the nested directory is new");
        let file = nested.join("store.db");
        fs::write(&file, [7_u8; 5000]).expect("a file is written");
        File::open(&file)
            .and_then(|handle| handle.sync_all())
            .expect("the file syncs");
        let blocks = || {
            fs::metadata(&file)
                .expect("the file's metadata reads")
                .blocks()
                * 512
        };
        let before = blocks();
        let counted = allocated(&dir).expect("the walk counts the nested file");
        let after = blocks();
        assert!(before > 0, "the nested file holds blocks");
        assert!(
            counted == before || counted == after,
            "the walk counts the file's own blocks: {counted}, {before}, {after}"
        );
        for name in ["x.db-wal", "x.db-shm"] {
            let log = nested.join(name);
            fs::write(&log, b"log").expect("a log file is written");
            assert!(matches!(allocated(&dir), Err(Error::EngineFile)), "{name}");
            fs::remove_file(&log).expect("the log file is removed");
        }
        fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }

    /// A second handle on the record store, opened while the footprint's handle is live, keeps the engine's log commentlint: allow(JUDGE)
    /// in place across the drop that `settle` makes, so the walk meets it. commentlint: allow(JUDGE)
    #[test]
    fn settle_fails_where_a_second_handle_keeps_the_log() {
        let dir = scratch("settle-log");
        let records = SqliteStore::create(&dir.join(RECORDS), Arc::new(system_clock))
            .expect("the record store is made");
        let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
            .expect("the blob store is made");
        let peer = SqliteStore::open(&dir.join(RECORDS), Arc::new(system_clock))
            .expect("a second handle opens and reads");
        let settled = settle(records, blobs, &dir, NONE);
        assert!(matches!(settled, Err(Error::EngineFile)), "{settled:?}");
        drop(peer);
        fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }

    /// The first chunk at seed 0 leads with source 6; a cursor of that source stored beforehand makes its commentlint: allow(JUDGE)
    /// commit under `Absent` a conflict, which ends the take with none of the chunk's events counted. commentlint: allow(JUDGE)
    #[test]
    fn a_refused_commit_ends_the_take() {
        let dir = scratch("refused-commit");
        let records = SqliteStore::create(&dir.join(RECORDS), Arc::new(system_clock))
            .expect("the record store is made");
        let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
            .expect("the blob store is made");
        let start = Timestamp::from_millis(START);
        let scope = ScopeId::mint(start, 1).expect("the start has ids");
        let source = SourceId::new("mix-source-6").expect("a source text");
        let cursor = SourceCursor::new(source, 60_000, scope, CompartmentId::of(scope), start);
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent))
            .expect("the cursor commits");
        let mut tallies = NONE;
        let taken = take(&records, &blobs, &AtomicU64::new(START), 31, &mut tallies);
        assert!(
            matches!(taken, Err(Error::Commit(CommitError::Conflict(_)))),
            "{taken:?}"
        );
        assert_eq!(tallies.events, 0, "no event of the refused chunk counts");
        drop((records, blobs));
        fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }
}
