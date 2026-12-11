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
use std::time::{SystemTime, UNIX_EPOCH};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError, Timestamp,
};
use tod_store_sqlite::{FILE_NAME, SqliteStore};

use crate::mix::MixEvent;
use crate::stores::{self, BLOBS, RECORDS};
use crate::{Footprint, MEASURED, measure_line, mix};

/// The mix's clock starts here, in milliseconds, and advances one millisecond for each event. commentlint: allow(JUDGE)
pub const START: u64 = 1_800_000_000_000;
/// Each commit of the mix holds at most 30 events, the intake commit bound at mix v1, and the last commit of a commentlint: allow(JUDGE)
/// take holds the remainder; a change of the bound fails the build until a decision record moves the mix. commentlint: allow(JUDGE)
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
    /// The directory is absent, a link, another entry that is not a directory, or writable by its group or others. commentlint: allow(JUDGE)
    NotPrivate,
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
    /// Reading an entry or its metadata under the two store directories failed, after both stores were dropped. commentlint: allow(JUDGE)
    Walk(ErrorKind),
    /// Before either store exists: resolving the directory or reading the metadata of it or of a store name commentlint: allow(JUDGE)
    /// failed. `bench` also reports with it a failure to resolve or make its run's directory. commentlint: allow(JUDGE)
    Directory(ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::NotPrivate => {
                f.write_str("the directory is not one that its owner alone can write")
            }
            Self::Occupied => f.write_str("the directory already holds a store name"),
            Self::Mint => f.write_str("an id could not be minted"),
            Self::Text(error) => write!(f, "a text of the mix: {error}"),
            Self::Clock(error) => write!(f, "the record store's clock: {error}"),
            Self::Put(error) => write!(f, "a put: {error}"),
            Self::Commit(error) => write!(f, "a commit: {error}"),
            Self::Version => f.write_str("a cursor's version has no successor"),
            Self::EngineFile => f.write_str("an engine log file remains"),
            Self::Walk(kind) => write!(f, "the walk of the stores: {kind}"),
            Self::Directory(kind) => write!(f, "the footprint's directory: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<TextError> for Error {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}

/// The bench of `measure`, one of `MEASURED`: takes the whole mix in under a new directory of this run, commentlint: allow(JUDGE)
/// `tmp/<measure>-<process id>-<nanoseconds since the epoch>`, resolved to an absolute path once, and prints what commentlint: allow(JUDGE)
/// `measure_line` returns. A name outside `MEASURED` fails before any filesystem call. `tmp` must exist. `claim` commentlint: allow(JUDGE)
/// makes the run's directory by a call that fails where the name exists, so the run adopts no earlier entry, and commentlint: allow(JUDGE)
/// `remove_run` removes what the run made, by name, after the take-in. Every failure writes its cause to standard commentlint: allow(JUDGE)
/// error, prints nothing to standard output and returns `ExitCode::FAILURE`; where the removal leaves the run's commentlint: allow(JUDGE)
/// directory, the cause names its path. commentlint: allow(JUDGE)
pub fn bench(measure: &str, tmp: &Path) -> ExitCode {
    let fail = |cause: &dyn fmt::Display| {
        eprintln!("the bench failed: {cause}");
        ExitCode::FAILURE
    };
    if !MEASURED.contains(&measure) {
        return fail(&"the bench names no measured measure");
    }
    let Ok(since) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return fail(&"the system clock stands before the epoch");
    };
    let name = format!("{measure}-{}-{}", std::process::id(), since.as_nanos());
    let dir = match std::path::absolute(tmp.join(name)) {
        Ok(dir) => dir,
        Err(error) => return fail(&Error::Directory(error.kind())),
    };
    let made = match claim(&dir) {
        Ok(made) => made,
        Err(cause) => return fail(&cause),
    };
    let taken = take_in(&dir, mix::EVENTS);
    if let Err(left) = remove_run(&dir, made) {
        if let Err(error) = &taken {
            eprintln!("the bench failed: {error}");
        }
        return fail(&left);
    }
    let footprint = match taken {
        Ok(footprint) => footprint,
        Err(error) => return fail(&error),
    };
    let Some(line) = measure_line(measure, &footprint) else {
        return fail(&format_args!(
            "measure_line refused the footprint {footprint:?}"
        ));
    };
    println!("{line}");
    ExitCode::SUCCESS
}

/// Makes `dir` with mode 0700 by a call that fails where the name exists, and returns the new directory's commentlint: allow(JUDGE)
/// device and inode, read without following a link. A clash leaves the existing entry as it stands. commentlint: allow(JUDGE)
fn claim(dir: &Path) -> Result<(u64, u64), String> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(format!(
                "the run's directory {} already exists; the run leaves it and stops",
                dir.display()
            ));
        }
        Err(error) => return Err(Error::Directory(error.kind()).to_string()),
    }
    match fs::symlink_metadata(dir) {
        Ok(found) if found.is_dir() => Ok((found.dev(), found.ino())),
        Ok(_) => Err(format!(
            "the run's directory {} is no directory",
            dir.display()
        )),
        Err(error) => Err(format!("the run's directory {}: {error}", dir.display())),
    }
}

/// The blob store's marker file, by the blob store's layout 1. commentlint: allow(JUDGE)
const MARKER: &str = "LAYOUT";
/// The engine's log, its index and its rollback journal, each named by a suffix to its database file's name. commentlint: allow(JUDGE)
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// The name of the blob store's file for the compartment of `scope`: the scope's bytes in hexadecimal, then `.db`. commentlint: allow(JUDGE)
fn compartment_file(scope: ScopeId) -> String {
    let bytes = scope.to_bytes();
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        + ".db"
}

/// Removes what a run of `bench` made under `dir`, by name, with no walk and no recursive removal. In `records` commentlint: allow(JUDGE)
/// it unlinks the record store's file, and in `blobs` the blob store's marker and the file of each of the mix's commentlint: allow(JUDGE)
/// compartments, each database file with the engine's files beside it, through `remove_file`, where an absent commentlint: allow(JUDGE)
/// name passes; it then removes `records`, `blobs` and `dir` through `remove_dir`, which removes an empty commentlint: allow(JUDGE)
/// directory alone. Before it unlinks a name it requires `dir` to keep the device and inode `made` that `claim` commentlint: allow(JUDGE)
/// found, and the store directory to read through `symlink_metadata` as a directory. The first entry it cannot commentlint: allow(JUDGE)
/// remove, among them a directory that holds an entry the run did not make, ends the removal with an error that commentlint: allow(JUDGE)
/// names that path and `dir`, which stay. commentlint: allow(JUDGE)
fn remove_run(dir: &Path, made: (u64, u64)) -> Result<(), String> {
    let stays = |path: &Path, cause: &dyn fmt::Display| {
        format!(
            "the run's directory {} stays: {}: {cause}",
            dir.display(),
            path.display()
        )
    };
    match fs::symlink_metadata(dir) {
        Ok(found) if found.is_dir() && (found.dev(), found.ino()) == made => {}
        Ok(_) => return Err(stays(dir, &"no longer the directory the run made")),
        Err(error) => return Err(stays(dir, &error)),
    }
    let compartments = minted(ScopeId::mint, 0..TASK_MINTS).unwrap_or_default();
    let blob_files = compartments.into_iter().map(compartment_file).collect();
    let stores = [
        (RECORDS, Vec::new(), vec![FILE_NAME.to_owned()]),
        (BLOBS, vec![MARKER.to_owned()], blob_files),
    ];
    for (store, files, databases) in stores {
        let at = dir.join(store);
        match fs::symlink_metadata(&at) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(stays(&at, &"no directory")),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(stays(&at, &error)),
        }
        let engine = databases
            .iter()
            .flat_map(|database| ENGINE_FILES.map(|suffix| format!("{database}{suffix}")));
        let names: Vec<String> = files
            .iter()
            .chain(&databases)
            .cloned()
            .chain(engine)
            .collect();
        for name in names {
            let path = at.join(name);
            match fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(stays(&path, &error));
                }
                _ => {}
            }
        }
        if let Err(error) = fs::remove_dir(&at) {
            return Err(stays(&at, &error));
        }
    }
    fs::remove_dir(dir).map_err(|error| stays(dir, &error))
}

/// Takes the first `count` events of the mix at seed 0, at most all of them, in under `dir`, and returns the commentlint: allow(JUDGE)
/// routine's tallies with the footprint of the two stores. `dir` is an existing directory that its owner alone commentlint: allow(JUDGE)
/// can write and that holds neither `records` nor `blobs` when the call starts. The caller keeps `dir` and its commentlint: allow(JUDGE)
/// ancestors in place, and lets no other process write under `dir`, from the call's start until it returns: the commentlint: allow(JUDGE)
/// walk resolves the two store names again after both handles are dropped, and a check by name pins no entry. commentlint: allow(JUDGE)
///
/// # Errors
///
/// `NotPrivate` and `Occupied` for a `dir` refused before any write; `Directory` where resolving `dir` or reading commentlint: allow(JUDGE)
/// its metadata or a store name's fails; the adapters' refusals at `create`; `Clock`, `Put` and `Commit` for a commentlint: allow(JUDGE)
/// refused clock read, put or commit; `Mint`, `Text` and `Version` for an id, a text or a cursor version the mix commentlint: allow(JUDGE)
/// cannot make; `Walk` where the walk fails; and `EngineFile`. commentlint: allow(JUDGE)
pub fn take_in(dir: &Path, count: u64) -> Result<Footprint, Error> {
    let dir = &stores::absolute(dir).map_err(Error::Directory)?;
    match stores::present(dir).map_err(Error::Directory)? {
        Some(found) if stores::is_private(&found) => {}
        _ => return Err(Error::NotPrivate),
    }
    for name in [RECORDS, BLOBS] {
        if stores::present(&dir.join(name))
            .map_err(Error::Directory)?
            .is_some()
        {
            return Err(Error::Occupied);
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
/// rises with each commit as intake's would; the reading is the event's time and the time of its mints, and commentlint: allow(JUDGE)
/// the chunk's first reading is a new cursor's `created_at`. commentlint: allow(JUDGE)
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
        let mut puts = Vec::with_capacity(chunk.len());
        let mut put = |i: u64, event: &MixEvent| -> Result<Timestamp, Error> {
            at.store(START + i, Ordering::Relaxed);
            let now = records.now().map_err(Error::Clock)?;
            let compartment = CompartmentId::of(ids.scopes[event.compartment as usize]);
            let bytes = mix::payload(SEED, event.payload, event.len);
            let hash = blobs.put(compartment, &bytes).map_err(Error::Put)?;
            if seen.insert((compartment, hash)) {
                tallies.writing_puts += 1;
                tallies.distinct_bytes += bytes.len() as u64;
            }
            puts.push(Record::Event(ids.event(i, now, event, hash)?));
            Ok(now)
        };
        let Some((lead, rest)) = chunk.split_first() else {
            continue;
        };
        let lead_at = put(first, lead)?;
        for (i, event) in (first + 1..).zip(rest) {
            put(i, event)?;
        }
        let mut transaction = Transaction::new();
        for record in puts {
            transaction = transaction.put(record, Expect::Absent);
        }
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
    fn event(
        &self,
        i: u64,
        now: Timestamp,
        event: &MixEvent,
        hash: ContentHash,
    ) -> Result<Event, Error> {
        let scope = self.scopes[event.compartment as usize];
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
            CompartmentId::of(scope),
            now,
        );
        record.subjects = vec![self.subjects[event.subject as usize]];
        record.task = Some(self.tasks[event.task as usize]);
        if event.correlated {
            record.correlation_id = Some(mint(CorrelationId::mint, now, EVENT_MINTS + 2 * i + 1)?);
        }
        Ok(record)
    }

    fn cursor(&self, lead: &MixEvent, created: Timestamp) -> Result<SourceCursor, Error> {
        let scope = self.scopes[lead.compartment as usize];
        Ok(SourceCursor::new(
            source(lead.source)?,
            STALE_AFTER_MS,
            scope,
            CompartmentId::of(scope),
            created,
        ))
    }
}

/// The `n`th mint of the mix, at `at`: two draws of `Stream(0, "id", n)`, the first the high 64 bits. commentlint: allow(JUDGE)
fn mint<T>(make: fn(Timestamp, u128) -> Option<T>, at: Timestamp, n: u64) -> Result<T, Error> {
    let mut draws = mix::Stream::keyed(SEED, ID_TAG, n);
    let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
    make(at, draw).ok_or(Error::Mint)
}

fn minted<T>(make: fn(Timestamp, u128) -> Option<T>, mints: Range<u64>) -> Result<Vec<T>, Error> {
    let start = Timestamp::from_millis(START);
    mints.map(|n| mint(make, start, n)).collect()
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
#[path = "../../tod-blob-fs/tests/support/scratch.rs"]
#[allow(dead_code, reason = "the unit tests use a part of the helper")]
mod scratch;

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

    use std::io::ErrorKind;

    use tod_store_sqlite::FILE_NAME;

    use super::{
        BLOBS, Error, RECORDS, START, allocated, claim, mint, remove_run, settle, take, take_in,
    };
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

    /// A record store over a host clock that `take` steps, and a `NoSync` blob store, under `dir`. commentlint: allow(JUDGE)
    fn stepped_pair(dir: &std::path::Path) -> (SqliteStore, FsBlobStore, Arc<AtomicU64>) {
        let at = Arc::new(AtomicU64::new(START));
        let clock = Arc::clone(&at);
        let host = Arc::new(move || {
            Timestamp::from_millis(clock.load(std::sync::atomic::Ordering::Relaxed))
        });
        let records =
            SqliteStore::create(&dir.join(RECORDS), host).expect("the record store is made");
        let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
            .expect("the blob store is made");
        (records, blobs, at)
    }

    /// A cursor stored beforehand for the lead source of chunk 1, then of chunk 2, makes that chunk's commit commentlint: allow(JUDGE)
    /// under `Absent` a conflict, which ends the take with the earlier chunks' events counted alone. commentlint: allow(JUDGE)
    #[test]
    fn a_refused_commit_ends_the_take() {
        let events = crate::mix::events(0);
        let (lead_1, lead_2) = (events[0].source, events[30].source);
        assert_ne!(
            lead_1, lead_2,
            "the first two chunks lead with different sources"
        );
        for (lead, counted) in [(lead_1, 0), (lead_2, 30)] {
            let dir = scratch("refused-commit");
            let (records, blobs, at) = stepped_pair(&dir);
            let start = Timestamp::from_millis(START);
            let scope = ScopeId::mint(start, 1).expect("the start has ids");
            let source = SourceId::new(&format!("mix-source-{lead}")).expect("a source text");
            let cursor = SourceCursor::new(source, 60_000, scope, CompartmentId::of(scope), start);
            records
                .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent))
                .expect("the cursor commits");
            let mut tallies = NONE;
            let taken = take(&records, &blobs, &at, 90, &mut tallies);
            assert!(
                matches!(taken, Err(Error::Commit(CommitError::Conflict(_)))),
                "{taken:?}"
            );
            assert_eq!(
                tallies.events, counted,
                "the refused chunk's events count for nothing"
            );
            drop((records, blobs));
            fs::remove_dir_all(&dir).expect("the scratch directory is removed");
        }
    }

    /// A time past the ids' range, `2^48` milliseconds, is an error of the mint; the fixed mix never reaches it. commentlint: allow(JUDGE)
    #[test]
    fn a_time_past_the_id_range_is_a_mint_error() {
        let past = Timestamp::from_millis(1 << 48);
        let minted = mint(tod_core::records::EventId::mint, past, 0);
        assert!(matches!(minted, Err(Error::Mint)), "{minted:?}");
    }

    use super::scratch::Scratch;

    /// A new directory of this case under the workspace's `target/tmp`, which `Scratch::finish` removes by name. commentlint: allow(JUDGE)
    fn fresh(name: &str) -> Scratch {
        let base = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"));
        fs::create_dir_all(&base).expect("the scratch base is made");
        Scratch::new(&base, &format!("footprint-{name}"), None)
    }

    /// `claim` fails where its name exists and leaves the entry there as it was. commentlint: allow(JUDGE)
    #[test]
    fn claim_refuses_an_existing_name_and_leaves_it() {
        let case = fresh("claim");
        let run = case.join("run");
        claim(&run).expect("the run's directory is new");
        case.made_dir(&run);
        let sentinel = case.made_file(run.join("sentinel"));
        fs::write(&sentinel, b"kept").expect("a sentinel is written");
        let clash = claim(&run).expect_err("a second claim of the name fails");
        assert!(clash.contains("already exists"), "{clash}");
        assert_eq!(fs::read(&sentinel).expect("the sentinel reads"), b"kept");
        case.finish();
    }

    /// After a take-in, `remove_run` leaves nothing of the run: the case's own teardown then removes its commentlint: allow(JUDGE)
    /// directory with `rmdir`, which fails on a directory that holds an entry. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_removes_what_a_run_made() {
        let case = fresh("remove-run");
        let run = case.join("run");
        let made = claim(&run).expect("the run's directory is new");
        take_in(&run, 90).expect("the footprint takes the events in");
        remove_run(&run, made).expect("the run's entries are removed by name");
        assert!(
            fs::symlink_metadata(&run).is_err_and(|error| error.kind() == ErrorKind::NotFound),
            "the run's directory is removed"
        );
        case.finish();
    }

    /// An entry the run did not make keeps its directory, which `remove_run` names and leaves with the entry. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_leaves_a_directory_that_holds_an_entry_the_run_did_not_make() {
        let case = fresh("remove-run-stray");
        let run = case.join("run");
        let made = claim(&run).expect("the run's directory is new");
        take_in(&run, 30).expect("the footprint takes the events in");
        case.made_dir(&run);
        let blobs = case.made_dir(run.join(BLOBS));
        let stray = case.made_file(blobs.join("stray"));
        fs::write(&stray, b"kept").expect("a stray file is written");
        let left = remove_run(&run, made).expect_err("the removal stops at the stray file");
        assert!(left.contains(&blobs.display().to_string()), "{left}");
        assert_eq!(fs::read(&stray).expect("the stray file reads"), b"kept");
        assert!(!run.join(RECORDS).exists(), "the record store is removed");
        case.finish();
    }

    /// A directory put at the run's name after `claim`, and a link at a store's name, stop `remove_run` before it commentlint: allow(JUDGE)
    /// unlinks a name inside them. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_refuses_a_replaced_directory_and_a_linked_store() {
        let case = fresh("remove-run-replaced");
        let run = case.join("run");
        let made = claim(&run).expect("the run's directory is new");
        let moved = case.made_dir(case.join("moved"));
        fs::rename(&run, &moved).expect("the run's directory moves aside");
        case.owner_dir(&run);
        let records = case.owner_dir(run.join(RECORDS));
        let kept = case.made_file(records.join(FILE_NAME));
        fs::write(&kept, b"kept").expect("a file is written");
        let left = remove_run(&run, made).expect_err("the replaced directory is refused");
        assert!(left.contains("no longer the directory"), "{left}");
        assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");

        let linked = case.join("linked");
        let made = claim(&linked).expect("the run's directory is new");
        case.made_dir(&linked);
        let link = case.made_file(linked.join(RECORDS));
        std::os::unix::fs::symlink(&records, &link).expect("the link is made");
        let left = remove_run(&linked, made).expect_err("the linked store is refused");
        assert!(left.contains("no directory"), "{left}");
        assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");
        case.finish();
    }
}
