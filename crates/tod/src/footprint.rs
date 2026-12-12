//! The footprint takes the event mix in at seed 0 through a record store and a blob store that it makes under commentlint: allow(JUDGE)
//! the directory it is given, as intake will: the events in mix order, in chunks of 30, each chunk one commit commentlint: allow(JUDGE)
//! of its events and the cursor of its first event's source, after one put of each event's payload. It then commentlint: allow(JUDGE)
//! drops both stores and sums the bytes the filesystem allocates to every file under the two directories. commentlint: allow(JUDGE)
//! `docs/DECISIONS.md` gives the record values under "The mix's record values" and the rule under "The footprint commentlint: allow(JUDGE)
//! takes the mix in as intake will, and its counting rule". commentlint: allow(JUDGE)

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, DirBuilder, File};
use std::io::ErrorKind;
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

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
/// `tmp/<measure>-<process id>-<nanoseconds since the epoch>`, with a time of 0 where the clock stands before the commentlint: allow(JUDGE)
/// epoch, resolved to an absolute path once, and prints what `measure_line` returns. A name outside `MEASURED` commentlint: allow(JUDGE)
/// fails before any filesystem call. The caller keeps `tmp` and its ancestors stable and controls writes under commentlint: allow(JUDGE)
/// `tmp` through the run's final `rmdir`. `claim` makes the run's directory by a call that fails commentlint: allow(JUDGE)
/// where the name exists, so the run adopts no earlier entry, and `remove_run` removes what the run made, by commentlint: allow(JUDGE)
/// name, after the take-in. Every failure writes its cause to standard error, prints nothing to standard output commentlint: allow(JUDGE)
/// and returns `ExitCode::FAILURE`; where the removal leaves the run's directory, the cause names its path. commentlint: allow(JUDGE)
pub fn bench(measure: &str, tmp: &Path) -> ExitCode {
    run(measure, tmp, |dir, owned| {
        take_in_at(dir, mix::EVENTS, Some(owned))
    })
}

fn run(
    measure: &str,
    tmp: &Path,
    take_in: impl FnOnce(&Path, &mut OwnedRun) -> Result<Footprint, Error>,
) -> ExitCode {
    let fail = |cause: &dyn fmt::Display| {
        eprintln!("the bench failed: {cause}");
        ExitCode::FAILURE
    };
    if !MEASURED.contains(&measure) {
        return fail(&"the bench names no measured measure");
    }
    let since = UNIX_EPOCH.elapsed().unwrap_or_default();
    let name = format!("{measure}-{}-{}", std::process::id(), since.as_nanos());
    let claimed = std::path::absolute(tmp.join(name))
        .map_err(|error| Error::Directory(error.kind()).to_string())
        .and_then(|dir| claim(&dir).map(|made| (dir, made)));
    let (dir, mut made) = match claimed {
        Ok(claimed) => claimed,
        Err(cause) => return fail(&cause),
    };
    let taken = take_in(&dir, &mut made);
    if let Err(left) = remove_run(&dir, &made) {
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

fn make_dir(dir: &Path) -> std::io::Result<()> {
    DirBuilder::new().mode(0o700).create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

#[derive(Debug)]
struct OwnedRun {
    root: File,
    records: Option<File>,
    blobs: Option<File>,
}

/// The handle pins the inode across renames and prevents inode reuse during cleanup.
fn hold(dir: &Path) -> std::io::Result<File> {
    let found = fs::symlink_metadata(dir)?;
    if !found.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    let handle = File::open(dir)?;
    if !matches_dir(&handle, &found)? {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(handle)
}

fn matches_dir(handle: &File, named: &fs::Metadata) -> std::io::Result<bool> {
    let held = handle.metadata()?;
    Ok(named.is_dir() && (named.dev(), named.ino()) == (held.dev(), held.ino()))
}

fn held_path(handle: &File) -> PathBuf {
    let fds = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    Path::new(fds).join(handle.as_raw_fd().to_string())
}

/// Claims a fresh run name. An existing entry stays untouched.
fn claim(dir: &Path) -> Result<OwnedRun, String> {
    let made = make_dir(dir);
    match made.and_then(|()| hold(dir)) {
        Ok(root) => Ok(OwnedRun {
            root,
            records: None,
            blobs: None,
        }),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(format!(
            "the run's directory {} already exists; the run leaves it and stops",
            dir.display()
        )),
        Err(error) => Err(Error::Directory(error.kind()).to_string()),
    }
}

/// The blob store's marker file, by the blob store's layout 1. commentlint: allow(JUDGE)
const MARKER: &str = "LAYOUT";
/// The engine's log, its index and its rollback journal, each named by a suffix to its database file's name. commentlint: allow(JUDGE)
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// The name of the blob store's file for the compartment of `scope`: the scope's bytes in hexadecimal, then `.db`. commentlint: allow(JUDGE)
fn compartment_file(scope: ScopeId) -> String {
    let hex: String = scope
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    hex + ".db"
}

/// Removes what a run of `bench` made under `dir`, by name, with no walk and no recursive removal. In `records` commentlint: allow(JUDGE)
/// it unlinks the record store's file, and in `blobs` the file of each of the mix's compartments and the blob commentlint: allow(JUDGE)
/// store's marker, each database file with the engine's files beside it, through `remove_file`, where an absent commentlint: allow(JUDGE)
/// name passes; it then removes `records`, `blobs` and `dir` through `remove_dir`, which removes an empty commentlint: allow(JUDGE)
/// directory alone. Cleanup checks every store name against its handle before unlinking files through the commentlint: allow(JUDGE)
/// handles. A mismatch or a removal error stops cleanup and identifies the path that failed. commentlint: allow(JUDGE)
fn remove_run(dir: &Path, made: &OwnedRun) -> Result<(), String> {
    let stays = |path: &Path, cause: &dyn fmt::Display| {
        format!(
            "the run's directory {} stays: {}: {cause}",
            dir.display(),
            path.display()
        )
    };
    let database = |name: String| {
        let engine = ENGINE_FILES.map(|suffix| format!("{name}{suffix}"));
        engine.into_iter().chain([name])
    };
    let scopes = minted(ScopeId::mint, 0..TASK_MINTS).unwrap_or_default();
    let blobs = scopes
        .into_iter()
        .flat_map(|scope| database(compartment_file(scope)));
    let stores: [(_, _, Vec<String>); 2] = [
        (
            RECORDS,
            &made.records,
            database(FILE_NAME.to_owned()).collect(),
        ),
        (
            BLOBS,
            &made.blobs,
            blobs
                .chain([MARKER.to_owned(), format!(".new-{MARKER}")])
                .collect(),
        ),
    ];
    let verify = |handle: &File, at: &Path, display: &Path| {
        let same = fs::symlink_metadata(at).and_then(|found| matches_dir(handle, &found));
        match same {
            Ok(true) => Ok(()),
            Ok(false) => Err(stays(display, &"no longer the directory the run made")),
            Err(error) => Err(stays(display, &error)),
        }
    };
    verify(&made.root, dir, dir)?;
    let root = held_path(&made.root);
    for &(store, owned, _) in &stores {
        let at = root.join(store);
        let display = dir.join(store);
        let Some(handle) = owned else {
            match fs::symlink_metadata(&at) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(stays(&display, &error)),
                Ok(_) => return Err(stays(&display, &"not a directory the run claimed")),
            }
        };
        verify(handle, &at, &display)?;
    }
    for (store, owned, names) in stores {
        let Some(handle) = owned else { continue };
        let at = root.join(store);
        let display = dir.join(store);
        let pinned = held_path(handle);
        for name in names {
            match fs::remove_file(pinned.join(&name)) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(stays(&display.join(name), &error));
                }
                _ => {}
            }
        }
        verify(handle, &at, &display)?;
        fs::remove_dir(&at).map_err(|error| stays(&display, &error))?;
    }
    verify(&made.root, dir, dir)?;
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
    take_in_at(dir, count, None)
}

fn take_in_at(dir: &Path, count: u64, owned: Option<&mut OwnedRun>) -> Result<Footprint, Error> {
    let dir = &stores::absolute(dir).map_err(Error::Directory)?;
    let found = match stores::present(dir).map_err(Error::Directory)? {
        Some(found) if stores::is_private(&found) => found,
        _ => return Err(Error::NotPrivate),
    };
    let pinned;
    let dir = if let Some(run) = &owned {
        if !matches_dir(&run.root, &found).map_err(|error| Error::Directory(error.kind()))? {
            return Err(Error::NotPrivate);
        }
        pinned = held_path(&run.root);
        &pinned
    } else {
        dir
    };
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
    if let Some(owned) = owned {
        let directory = |error: std::io::Error| Error::Directory(error.kind());
        owned.records = Some(hold(&dir.join(RECORDS)).map_err(directory)?);
        // The blob adapter accepts an empty root. Claim it before creation can leave a partial marker.
        let blobs = dir.join(BLOBS);
        make_dir(&blobs).map_err(directory)?;
        owned.blobs = Some(hold(&blobs).map_err(directory)?);
    }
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
    use std::fs::{self, File};
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode};
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{
        CommitError, Expect, Record, RecordKind, RecordStore, Transaction,
    };
    use tod_core::records::{
        CompartmentId, ContentHash, ScopeId, SourceCursor, SourceId, Timestamp,
    };
    use tod_store_sqlite::{FILE_NAME, SqliteStore, system_clock};

    use super::scratch::Scratch;
    use super::{
        BLOBS, Error, MARKER, RECORDS, START, TASK_MINTS, allocated, claim, compartment_file, mint,
        minted, remove_run, run, settle, take, take_in_at,
    };
    use crate::Footprint;

    const NONE: Footprint = Footprint {
        events: 0,
        writing_puts: 0,
        distinct_bytes: 0,
        bytes: 0,
    };

    /// A new directory of this case under the workspace's `target/tmp`, which `Scratch::finish` removes by name. commentlint: allow(JUDGE)
    fn fresh(name: &str) -> Scratch {
        let base = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"));
        fs::create_dir_all(&base).expect("the scratch base is made");
        Scratch::new(&base, &format!("footprint-{name}"), None)
    }

    /// Records for teardown the two stores made under `dir`: `records` with the record store's file, and `blobs` commentlint: allow(JUDGE)
    /// with the marker and the file of each of the mix's compartments, each database file with the engine's files. commentlint: allow(JUDGE)
    fn made_stores(case: &Scratch, dir: &Path) {
        let records = case.made_dir(dir.join(RECORDS));
        case.made_database(records.join(FILE_NAME));
        let blobs = case.made_dir(dir.join(BLOBS));
        case.made_file(blobs.join(MARKER));
        for scope in minted(ScopeId::mint, 0..TASK_MINTS).expect("the start has ids") {
            case.made_database(blobs.join(compartment_file(scope)));
        }
    }

    #[test]
    fn the_walk_fails_on_each_engine_log_name_and_counts_nested_files() {
        let dir = fresh("walk");
        let nested = dir.owner_dir(dir.join("nested"));
        let file = dir.made_file(nested.join("store.db"));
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
            let log = dir.made_file(nested.join(name));
            fs::write(&log, b"log").expect("a log file is written");
            assert!(matches!(allocated(&dir), Err(Error::EngineFile)), "{name}");
            fs::remove_file(&log).expect("the log file is removed");
        }
        dir.finish();
    }

    /// A file whose length lies past its written bytes counts its blocks, which are fewer than its length, and a commentlint: allow(JUDGE)
    /// file whose name starts with a dot counts as any other. A link counts nothing, whatever it names, and a commentlint: allow(JUDGE)
    /// directory's own blocks count nothing. A directory that is gone fails the walk. commentlint: allow(JUDGE)
    #[test]
    fn the_walk_counts_the_allocated_blocks_of_regular_files_alone() {
        let dir = fresh("walk-blocks");
        let walked = dir.owner_dir(dir.join("walked"));
        let sparse = dir.made_file(walked.join("sparse.db"));
        let mut file = File::create(&sparse).expect("a file is made");
        file.write_all(&[7_u8; 5000]).expect("a file is written");
        file.set_len(1 << 20)
            .expect("the file's length is set past its bytes");
        file.sync_all().expect("the file syncs");
        drop(file);
        let outside = dir.made_file(dir.join("outside"));
        fs::write(&outside, [7_u8; 5000]).expect("a file is written");
        File::open(&outside)
            .and_then(|handle| handle.sync_all())
            .expect("the file syncs");
        std::os::unix::fs::symlink(&outside, dir.made_file(walked.join("link.db")))
            .expect("the link is made");
        let many = dir.owner_dir(walked.join("many"));
        for n in 0..64 {
            let name = format!("{n:02}-an-empty-file-with-a-long-name-in-a-directory");
            File::create(dir.made_file(many.join(name))).expect("an empty file is made");
        }
        let blocks = |path: &Path| {
            fs::symlink_metadata(path)
                .expect("the entry's metadata reads")
                .blocks()
                * 512
        };
        let hidden = dir.made_file(walked.join(".hidden"));
        fs::write(&hidden, [7_u8; 5000]).expect("a file is written");
        File::open(&hidden)
            .and_then(|handle| handle.sync_all())
            .expect("the file syncs");
        let held = blocks(&sparse);
        assert!(
            0 < held && held < 1 << 20,
            "the sparse file holds blocks, fewer than its length: {held}"
        );
        assert!(blocks(&hidden) > 0, "the dot file holds blocks");
        assert!(blocks(&outside) > 0, "the link's target holds blocks");
        assert_eq!(
            allocated(&walked).expect("the walk reads"),
            held + blocks(&hidden),
            "the blocks of the sparse file and the dot file alone"
        );
        let absent = allocated(&dir.join("absent"));
        assert!(
            matches!(absent, Err(Error::Walk(ErrorKind::NotFound))),
            "a store directory that is gone fails the walk: {absent:?}"
        );
        dir.finish();
    }

    /// A second handle on the record store, opened while the footprint's handle is live, keeps the engine's log commentlint: allow(JUDGE)
    /// in place across the drop that `settle` makes, so the walk meets it. commentlint: allow(JUDGE)
    #[test]
    fn settle_fails_where_a_second_handle_keeps_the_log() {
        let dir = fresh("settle-log");
        made_stores(&dir, &dir);
        let records = SqliteStore::create(&dir.join(RECORDS), Arc::new(system_clock))
            .expect("the record store is made");
        let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
            .expect("the blob store is made");
        made_stores(&dir, &dir);
        let peer = SqliteStore::open(&dir.join(RECORDS), Arc::new(system_clock))
            .expect("a second handle opens and reads");
        let settled = settle(records, blobs, &dir, NONE);
        assert!(matches!(settled, Err(Error::EngineFile)), "{settled:?}");
        drop(peer);
        dir.finish();
    }

    /// A record store over a host clock that `take` steps, and a `NoSync` blob store, under `dir`, whose commentlint: allow(JUDGE)
    /// directories the case records again once both exist. commentlint: allow(JUDGE)
    fn stepped_pair(dir: &Scratch) -> (SqliteStore, FsBlobStore, Arc<AtomicU64>) {
        let at = Arc::new(AtomicU64::new(START));
        let clock = Arc::clone(&at);
        let host = Arc::new(move || {
            Timestamp::from_millis(clock.load(std::sync::atomic::Ordering::Relaxed))
        });
        let records =
            SqliteStore::create(&dir.join(RECORDS), host).expect("the record store is made");
        let blobs = FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
            .expect("the blob store is made");
        made_stores(dir, dir);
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
            let dir = fresh("refused-commit");
            made_stores(&dir, &dir);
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
            let cause = taken.expect_err("the take ends").to_string();
            assert!(cause.starts_with("a commit: "), "{cause}");
            assert_eq!(
                tallies.events, counted,
                "the refused chunk's events count for nothing"
            );
            // Each payload of the refused chunk went in before its commit, so each reads back, and the first commentlint: allow(JUDGE)
            // new payload behind the refused chunk is absent. commentlint: allow(JUDGE)
            let scopes = minted(ScopeId::mint, 0..TASK_MINTS).expect("the start has ids");
            let stored = |event: &crate::mix::MixEvent| {
                let bytes = crate::mix::payload(0, event.payload, event.len);
                let at = CompartmentId::of(scopes[event.compartment as usize]);
                let read = blobs.get(at, &ContentHash::of(&bytes));
                (read.expect("the blob store reads"), bytes)
            };
            let put = &events[..counted as usize + 30];
            let mut distinct = std::collections::BTreeSet::new();
            for event in put {
                let (read, bytes) = stored(event);
                assert_eq!(read, Some(bytes), "payload {} is stored", event.payload);
                distinct.insert(event.payload);
            }
            assert_eq!(
                tallies.writing_puts,
                distinct.len() as u64,
                "the refused chunk's puts are counted"
            );
            let next = events[put.len()..]
                .iter()
                .find(|event| !distinct.contains(&event.payload))
                .expect("a later event holds a new payload");
            assert_eq!(stored(next).0, None, "the take ends at the refused chunk");
            let committed = records.scan(RecordKind::Event).expect("the store scans");
            assert_eq!(committed.len() as u64, counted);
            drop((records, blobs));
            dir.finish();
        }
    }

    /// A file that is no store file, at the name of the first event's compartment, makes the blob store refuse commentlint: allow(JUDGE)
    /// the first put, which ends the take before any commit. commentlint: allow(JUDGE)
    #[test]
    fn a_refused_put_ends_the_take() {
        let dir = fresh("refused-put");
        made_stores(&dir, &dir);
        let (records, blobs, at) = stepped_pair(&dir);
        let scopes = minted(ScopeId::mint, 0..TASK_MINTS).expect("the start has ids");
        let first = &crate::mix::events(0)[0];
        let file = compartment_file(scopes[first.compartment as usize]);
        fs::write(dir.join(BLOBS).join(file), b"no store file").expect("a file is planted");
        let mut tallies = NONE;
        let taken = take(&records, &blobs, &at, 90, &mut tallies);
        assert!(matches!(taken, Err(Error::Put(_))), "{taken:?}");
        let cause = taken.expect_err("the take ends").to_string();
        assert!(cause.starts_with("a put: "), "{cause}");
        assert_eq!(tallies, NONE, "the refused put counts for nothing");
        let committed = records.scan(RecordKind::Event).expect("the store scans");
        assert!(
            committed.is_empty(),
            "no event commits behind a refused put"
        );
        drop((records, blobs));
        dir.finish();
    }

    /// The record store's clock reads its mark from the `meta` row. The test removes that row through its own commentlint: allow(JUDGE)
    /// connection, so the first clock read fails and the take ends before any put. commentlint: allow(JUDGE)
    #[test]
    fn a_refused_clock_read_ends_the_take() {
        let dir = fresh("refused-clock");
        made_stores(&dir, &dir);
        let (records, blobs, at) = stepped_pair(&dir);
        let connection = rusqlite::Connection::open(dir.join(RECORDS).join(FILE_NAME))
            .expect("the test's connection opens");
        let removed = connection.execute("DELETE FROM meta", []);
        assert_eq!(
            removed.expect("the delete runs"),
            1,
            "the meta row is removed"
        );
        drop(connection);
        let mut tallies = NONE;
        let taken = take(&records, &blobs, &at, 90, &mut tallies);
        assert!(matches!(taken, Err(Error::Clock(_))), "{taken:?}");
        let cause = taken.expect_err("the take ends").to_string();
        assert!(cause.starts_with("the record store's clock: "), "{cause}");
        assert_eq!(tallies, NONE, "the take ends before its first put");
        drop((records, blobs));
        dir.finish();
    }

    /// A time past the ids' range, `2^48` milliseconds, is an error of the mint; the fixed mix never reaches it. commentlint: allow(JUDGE)
    #[test]
    fn a_time_past_the_id_range_is_a_mint_error() {
        let past = Timestamp::from_millis(1 << 48);
        let minted = mint(tod_core::records::EventId::mint, past, 0);
        assert!(matches!(minted, Err(Error::Mint)), "{minted:?}");
    }

    /// `claim` fails where its name exists and leaves the entry there as it was. commentlint: allow(JUDGE)
    #[test]
    fn claim_refuses_an_existing_name_and_leaves_it() {
        let case = fresh("claim");
        let run = case.join("run");
        claim(&run).expect("the run's directory is new");
        case.made_dir(&run);
        let mode = fs::symlink_metadata(&run)
            .expect("the run's directory reads")
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the run's directory is its owner's");
        let sentinel = case.made_file(run.join("sentinel"));
        fs::write(&sentinel, b"kept").expect("a sentinel is written");
        let clash = claim(&run).expect_err("a second claim of the name fails");
        let stops = format!(
            "the run's directory {} already exists; the run leaves it and stops",
            run.display()
        );
        assert_eq!(clash, stops);
        assert_eq!(fs::read(&sentinel).expect("the sentinel reads"), b"kept");
        // A name below a regular file fails as the footprint's directory, with the lookup's kind. commentlint: allow(JUDGE)
        let below = claim(&sentinel.join("run")).expect_err("a claim below a file fails");
        assert_eq!(
            below,
            Error::Directory(ErrorKind::NotADirectory).to_string()
        );
        case.finish();
    }

    /// After a take-in, `remove_run` leaves nothing of the run: the case's own teardown then removes its commentlint: allow(JUDGE)
    /// directory with `rmdir`, which fails on a directory that holds an entry. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_removes_what_a_run_made() {
        let case = fresh("remove-run");
        let run = case.join("run");
        let mut made = claim(&run).expect("the run's directory is new");
        take_in_at(&run, 90, Some(&mut made)).expect("the footprint takes the events in");
        fs::write(run.join(BLOBS).join(".new-LAYOUT"), b"partial")
            .expect("the fixture holds the marker's private name");
        // A failed take-in can leave the engine's files beside a database file; the removal names each. commentlint: allow(JUDGE)
        let scopes = minted(ScopeId::mint, 0..TASK_MINTS).expect("the start has ids");
        let compartments = scopes
            .into_iter()
            .map(|scope| run.join(BLOBS).join(compartment_file(scope)));
        for database in std::iter::once(run.join(RECORDS).join(FILE_NAME)).chain(compartments) {
            assert!(database.is_file(), "the take-in made {database:?}");
            for suffix in ["-wal", "-shm", "-journal"] {
                let mut name = database.clone().into_os_string();
                name.push(suffix);
                fs::write(&name, b"left").expect("an engine file's name is planted");
            }
        }
        remove_run(&run, &made).expect("the run's entries are removed by name");
        assert!(
            fs::symlink_metadata(&run).is_err_and(|error| error.kind() == ErrorKind::NotFound),
            "the run's directory is removed"
        );
        case.finish();
    }

    /// A run whose take-in failed before it made a store, or after it made the record store alone, is removed. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_removes_a_run_that_made_no_store_or_the_record_store_alone() {
        let case = fresh("remove-run-early");
        for name in ["no-store", "records-alone"] {
            let run = case.join(name);
            let mut made = claim(&run).expect("the run's directory is new");
            if name == "records-alone" {
                fs::create_dir(run.join(RECORDS)).expect("an empty records directory is made");
                made.records = Some(super::hold(&run.join(RECORDS)).expect("the directory opens"));
            }
            remove_run(&run, &made).expect("the run's directory is removed");
            assert!(
                fs::symlink_metadata(&run).is_err_and(|error| error.kind() == ErrorKind::NotFound),
                "{name}: the run's directory is removed"
            );
        }
        case.finish();
    }

    /// An entry the run did not make keeps its directory, which `remove_run` names and leaves with the entry. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_leaves_a_directory_that_holds_an_entry_the_run_did_not_make() {
        let case = fresh("remove-run-stray");
        let run = case.join("run");
        let mut made = claim(&run).expect("the run's directory is new");
        take_in_at(&run, 30, Some(&mut made)).expect("the footprint takes the events in");
        case.made_dir(&run);
        let blobs = case.made_dir(run.join(BLOBS));
        let stray = case.made_file(blobs.join("stray"));
        fs::write(&stray, b"kept").expect("a stray file is written");
        let left = remove_run(&run, &made).expect_err("the removal stops at the stray file");
        assert!(left.contains(&blobs.display().to_string()), "{left}");
        assert_eq!(fs::read(&stray).expect("the stray file reads"), b"kept");
        assert!(!run.join(RECORDS).exists(), "the record store is removed");
        // A stray entry beside the two stores keeps the run's own directory. commentlint: allow(JUDGE)
        let bare = case.join("bare");
        let made = claim(&bare).expect("the run's directory is new");
        case.made_dir(&bare);
        let stray = case.made_file(bare.join("stray"));
        fs::write(&stray, b"kept").expect("a stray file is written");
        let left = remove_run(&bare, &made).expect_err("the removal stops at the run's directory");
        assert!(left.contains(&bare.display().to_string()), "{left}");
        assert_eq!(fs::read(&stray).expect("the stray file reads"), b"kept");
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
        case.made_dir(&moved);
        case.owner_dir(&run);
        let records = case.owner_dir(run.join(RECORDS));
        let kept = case.made_file(records.join(FILE_NAME));
        fs::write(&kept, b"kept").expect("a file is written");
        let left = remove_run(&run, &made).expect_err("the replaced directory is refused");
        assert!(left.contains("no longer the directory"), "{left}");
        assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");

        let linked = case.join("linked");
        let made = claim(&linked).expect("the run's directory is new");
        case.made_dir(&linked);
        let link = case.made_file(linked.join(RECORDS));
        std::os::unix::fs::symlink(&records, &link).expect("the link is made");
        let left = remove_run(&linked, &made).expect_err("the linked store is refused");
        assert!(left.contains("directory the run"), "{left}");
        assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");
        case.finish();
    }

    #[test]
    fn remove_run_refuses_an_unowned_store_directory() {
        let case = fresh("remove-run-unowned");
        let run = case.made_dir(case.join("run"));
        let mut made = claim(&run).expect("the run's directory is new");
        case.made_dir(&run);
        let records = case.owner_dir(run.join(RECORDS));
        let note = case.made_file(records.join("note"));
        fs::write(&note, b"fixture").expect("the note is written");
        let left = remove_run(&run, &made).expect_err("an unrecorded directory is refused");
        assert!(left.contains("directory the run"), "{left}");
        made.records = Some(File::open(&*case).expect("the distinct fixture directory opens"));
        let left = remove_run(&run, &made).expect_err("a mismatched directory is refused");
        assert!(left.contains("no longer the directory"), "{left}");
        assert_eq!(fs::read(&note).expect("the note reads"), b"fixture");
        case.finish();
    }

    /// A parent case starts `RUN_CASE` again in a child process, where `RUN_CHILD` names the scratch parent. commentlint: allow(JUDGE)
    const RUN_CHILD: &str = "TOD_FOOTPRINT_RUN_CHILD";
    const RUN_FIXTURE: &str = "TOD_FOOTPRINT_RUN_FIXTURE";
    const RUN_CASE: &str =
        "footprint::tests::a_short_run_fails_prints_no_line_and_removes_its_directory";
    const SHORT: u64 = 600;

    fn prepare_claimed_run(dir: &Path) {
        let fixture = std::env::var(RUN_FIXTURE).expect("the parent selects the fixture");
        let mode = fs::metadata(dir)
            .expect("the claimed directory reads")
            .mode();
        assert_eq!(mode & 0o777, 0o700, "claim restores the masked owner bits");
        match fixture.as_str() {
            "plain" => {}
            "stray" => fs::write(dir.join("stray"), b"kept").expect("the stray file is planted"),
            "read-only" => fs::set_permissions(dir, fs::Permissions::from_mode(0o500))
                .expect("the run's directory becomes read-only"),
            _ => panic!("unknown short-run fixture: {fixture}"),
        }
    }

    /// The child runs under a mask that clears the owner's write bit. Its standard output holds only test harness lines. commentlint: allow(JUDGE)
    fn short_run(tmp: &Path, fixture: &str) -> String {
        let binary = std::env::current_exe().expect("the test binary's path");
        let child = Command::new("sh")
            .args(["-c", "umask 200 && exec \"$@\"", "sh"])
            .arg(binary)
            .args(["--exact", RUN_CASE, "--nocapture", "--test-threads", "1"])
            .env(RUN_CHILD, tmp)
            .env(RUN_FIXTURE, fixture)
            .output()
            .expect("the child runs to completion");
        let (out, err) = (
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr),
        );
        assert!(child.status.success(), "the run fails: {err}");
        assert!(
            out.contains("1 passed")
                && !out.contains("tod-measure")
                && !out.contains("the bench failed"),
            "standard output holds the test harness's lines alone: {out}"
        );
        err.into_owned()
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("the directory reads")
            .map(|entry| entry.expect("the entry reads").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A run over `SHORT` events takes them in under a directory of its own, beside an entry at the measure's commentlint: allow(JUDGE)
    /// bare name, and removes that directory. The line function refuses its footprint, so the run fails, names commentlint: allow(JUDGE)
    /// the refusal on standard error and writes no line and no cause to standard output. commentlint: allow(JUDGE)
    #[test]
    fn a_short_run_fails_prints_no_line_and_removes_its_directory() {
        if let Some(tmp) = std::env::var_os(RUN_CHILD) {
            let status = run("hot_bytes", Path::new(&tmp), |dir, owned| {
                prepare_claimed_run(dir);
                take_in_at(dir, SHORT, Some(owned))
            });
            assert_eq!(status, ExitCode::FAILURE);
            return;
        }
        let case = fresh("run-short");
        let bare = case.owner_dir(case.join("hot_bytes"));
        let sentinel = case.made_file(bare.join("sentinel"));
        fs::write(&sentinel, b"kept").expect("a sentinel is written");
        let err = short_run(&case, "plain");
        let refusal = format!(
            "the bench failed: measure_line refused the footprint Footprint {{ events: {SHORT},"
        );
        assert!(err.contains(&refusal), "{err}");
        assert_eq!(
            entries(&case),
            ["hot_bytes"],
            "the run removed its directory"
        );
        assert_eq!(fs::read(&sentinel).expect("the sentinel reads"), b"kept");
        case.finish();
    }

    /// Whether this process makes an entry in a directory that lacks its owner's write bit, as a privileged commentlint: allow(JUDGE)
    /// process does; a case that rests on such a refusal then observes nothing. commentlint: allow(JUDGE)
    fn writes_past_mode_bits(case: &Scratch) -> bool {
        let probe = case.join("probe");
        fs::create_dir(&probe).expect("a probe directory is made");
        fs::set_permissions(&probe, fs::Permissions::from_mode(0o500)).expect("the mode is set");
        let wrote = fs::create_dir(probe.join("below")).is_ok();
        if wrote {
            fs::remove_dir(probe.join("below")).expect("the probe's entry is removed");
        }
        fs::remove_dir(&probe).expect("the probe directory is removed");
        wrote
    }

    /// A store file that cannot be unlinked, in a directory without its owner's write bit, ends the removal commentlint: allow(JUDGE)
    /// with that file's path; with the bit back, the removal completes. commentlint: allow(JUDGE)
    #[test]
    fn remove_run_names_the_file_it_cannot_unlink() {
        let case = fresh("remove-run-unlink");
        if writes_past_mode_bits(&case) {
            case.finish();
            return;
        }
        let run = case.join("run");
        let mut made = claim(&run).expect("the run's directory is new");
        take_in_at(&run, 30, Some(&mut made)).expect("the footprint takes the events in");
        let records = run.join(RECORDS);
        fs::set_permissions(&records, fs::Permissions::from_mode(0o500)).expect("the mode is set");
        let left = remove_run(&run, &made).expect_err("the removal stops at the store's file");
        let file = records.join(FILE_NAME).display().to_string();
        assert!(left.contains(&file), "{left}");
        fs::set_permissions(&records, fs::Permissions::from_mode(0o700)).expect("the mode is set");
        remove_run(&run, &made).expect("the run's entries are removed by name");
        case.finish();
    }

    /// Removing the run directory's write bit prevents the child from creating the record store. commentlint: allow(JUDGE)
    /// The run fails with that cause after it removed its directory. commentlint: allow(JUDGE)
    #[test]
    fn a_run_whose_take_in_fails_removes_its_directory() {
        let case = fresh("run-refused");
        if !writes_past_mode_bits(&case) {
            let err = short_run(&case, "read-only");
            assert!(err.contains("the bench failed: the record store:"), "{err}");
            assert_eq!(
                entries(&case),
                Vec::<String>::new(),
                "the run removed its directory"
            );
        }
        case.finish();
    }

    /// The child plants an entry in its claimed directory before take-in. The removal then commentlint: allow(JUDGE)
    /// leaves that directory with the entry alone, and the run fails with the directory's path as its cause. commentlint: allow(JUDGE)
    #[test]
    fn a_run_that_cannot_remove_its_directory_fails_and_names_it() {
        let case = fresh("run-stray");
        let err = short_run(&case, "stray");
        let [name]: [String; 1] = entries(&case).try_into().expect("one run directory stays");
        let run = case.made_dir(case.join(name));
        let stray = case.made_file(run.join("stray"));
        let stays = format!(
            "the bench failed: the run's directory {} stays",
            run.display()
        );
        assert_eq!(err.lines().count(), 1, "only cleanup fails: {err}");
        assert!(err.contains(&stays), "{err}");
        assert_eq!(entries(&run), ["stray"], "the run removed both stores");
        assert_eq!(fs::read(&stray).expect("the planted entry reads"), b"kept");
        case.finish();
    }
}
