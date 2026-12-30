//! A Tod host keeps both stores under one root, and the wiring refuses a root that holds only one of them.
//!
//! The caller keeps the root and every directory above it in place and writable by the owner alone while it calls
//! `create`, `open`, `open_on`, `open_as_found` or `open_as_found_on` and until both returned handles are dropped.
//!
//! A caller takes an exclusive advisory lock on a directory through `lock` or `lock_within`; `create` and `open`
//! leave every lock to their caller.
//!
//! The caller holds the root's lock while running `drop_logs` before calling `open`, `open_on`, `open_as_found` or
//! `open_as_found_on`.
//!
//! Callers run `HostFns::read_pairs` before `open`, `open_on`, `open_as_found` or `open_as_found_on`.

use std::fmt;
use std::fs::{self, DirBuilder, File, Metadata, Permissions, TryLockError};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_blob_fs::{Durability, FsBlobStore, SyncRange};
use tod_core::records::CompartmentId;
use tod_store_sqlite::{HeldRead, HostClock, READ_FLAGS, SqliteStore, system_clock};

pub const RECORDS: &str = "records";
pub const BLOBS: &str = "blobs";
pub(crate) const PIECE: usize = 1 << 20;
/// SQLite's `unixOpenSharedMemory` path also truncates a `-shm` file to 3 bytes when the first connection attaches.
const CUT: u64 = 3;
#[cfg(all(feature = "host-os", target_os = "linux"))]
const SYNC_RANGE: Option<SyncRange> = Some(tod_host_os::cache::sync_range);
#[cfg(not(all(feature = "host-os", target_os = "linux")))]
const SYNC_RANGE: Option<SyncRange> = None;

#[derive(Debug)]
pub struct Stores {
    pub records: SqliteStore,
    pub blobs: FsBlobStore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    /// Exactly one of `root/records` and `root/blobs` exists.
    OneOfTwo,
    /// `open` requires `Durability::Full`; `NotFull` carries the durability reported by the blob store.
    NotFull(Durability),
    /// Resolving, making, checking or syncing the root failed. `NotADirectory` names a root that is a link or
    /// another file, and `PermissionDenied` a root that a group or other user can write.
    Root(ErrorKind),
    /// The record store's adapter returned a handle whose `fault()` names this fault.
    Quarantined(tod_store_sqlite::Fault),
    /// `drop_logs` returns `Held` with the main file when `sole` returns an error for the main file or its log,
    /// or when `leased` returns `Ok(false)` or `Err(_)` for either file.
    Held(PathBuf),
    /// `drop_logs` returns `Log` with the main file and the error's kind when `advise` fails on `main_lease` or
    /// `log_lease`, or when `digest` fails on `log_lease`.
    Log(PathBuf, ErrorKind),
    /// `Told` carries the main file's path and the word that `read` returned.
    Told(PathBuf, &'static str),
    /// `Moved` carries the main file's path. The digest of its log changed during `drop_logs`.
    Moved(PathBuf),
    /// `drop_logs` returns `Uncut` with the main file and the error's kind when `cut_index` fails.
    Uncut(PathBuf, ErrorKind),
}

impl Error {
    /// `is_newer` is true for `Records(NewerFormLevel)` and `Records(NewerLayout)`, for which `source` is `None`.
    #[must_use]
    pub const fn is_newer(&self) -> bool {
        use tod_store_sqlite::OpenError::{NewerFormLevel, NewerLayout};
        matches!(
            self,
            Self::Records(NewerFormLevel { .. } | NewerLayout { .. })
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use tod_store_sqlite::OpenError::{NewerFormLevel, NewerLayout};
        match self {
            Self::Records(NewerFormLevel { found, known }) => write!(
                f,
                "the record store's form level {found} is newer than this binary's form level {known}"
            ),
            Self::Records(NewerLayout { found, known }) => write!(
                f,
                "the record store's layout {found} is newer than this binary's layout {known}"
            ),
            Self::Records(_) => f.write_str("the record store's adapter refused the store"),
            Self::Blobs(_) => f.write_str("the blob store's adapter refused the store"),
            Self::OneOfTwo => f.write_str("the root holds one store of the two"),
            Self::NotFull(durability) => write!(f, "the blob store's durability is {durability:?}"),
            Self::Root(kind) => write!(f, "the root: {kind}"),
            Self::Quarantined(fault) => {
                write!(f, "the record store's handle is quarantined: {fault}")
            }
            Self::Held(main) => write!(f, "no sole lease stood on {} or its log", main.display()),
            Self::Log(main, kind) => {
                write!(f, "the advice on the log of {}: {kind}", main.display())
            }
            Self::Told(_, read) => write!(
                f,
                "the main file and its log are not of one life ({read}){}",
                act(read)
            ),
            Self::Moved(main) => write!(
                f,
                "the log of {} does not stand on the volume as this start first read it; the volume lost writes, \
                 and events handled behind them may be absent from this volume; lay the whole directory of one copy",
                main.display()
            ),
            Self::Uncut(main, kind) => {
                write!(f, "the cut of the index of {}: {kind}", main.display())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            _ if self.is_newer() => None,
            Self::Records(error) => Some(error),
            Self::Blobs(error) => Some(error),
            _ => None,
        }
    }
}

fn act(read: &str) -> &'static str {
    match read {
        "index" => {
            ": a page that the index counts as copied does not stand in the main file as its frame in the log \
             holds it; the volume lost writes, or the files were put back from copies of two \
             ages; lay the whole directory of one copy"
        }
        "tail" => {
            ": the main file does not hold the pages that the last whole pass of this log wrote, and events \
             handled ahead of that pass may be absent from this volume; the volume lost writes, or the files \
             were put back from copies of two ages; lay the whole directory of one copy"
        }
        _ => "; lay the whole directory of one copy",
    }
}

/// Makes the two stores under `root`: the blob store with `Durability::Full`, and the record store over the
/// system clock. `create` resolves `root` to an absolute path once, makes it with mode 0700 where it is
/// absent, and syncs the directory that holds it before it makes either store, so the root's own entry is
/// durable; the caller keeps every higher directory durable.
///
/// # Errors
///
/// `create` returns `Root` when the root cannot be resolved, made, checked or synced, or is a link, another
/// file or a directory a group or other user can write; `OneOfTwo` when exactly one store path exists;
/// `Records(PathExists)` for a root that already holds both stores; and `Quarantined` when the record store's
/// new handle holds a fault. After a `Quarantined` or `Blobs` error, `root/records` holds the record store that
/// `create` made, and a second `create` on that root returns `OneOfTwo` or `Records(PathExists)`.
pub fn create(root: &Path) -> Result<Stores, Error> {
    create_on(root, Arc::new(system_clock))
}

/// `create_on` is `create` with `clock` as the record store's clock.
///
/// # Errors
///
/// The errors of `create`.
pub fn create_on(root: &Path, clock: HostClock) -> Result<Stores, Error> {
    create_with(root, clock, File::sync_all)
}

fn create_with(
    root: &Path,
    clock: HostClock,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    make_private_root(&root).map_err(root_error)?;
    if one_of_two(&root)? {
        return Err(Error::Records(tod_store_sqlite::OpenError::PathExists));
    }
    File::open(root.join(".."))
        .and_then(|parent| sync(&parent))
        .map_err(root_error)?;
    let records = SqliteStore::create(&root.join(RECORDS), clock).map_err(Error::Records)?;
    check_fault(&records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    let blobs = blobs.ranged(SYNC_RANGE);
    Ok(Stores { records, blobs })
}

/// `open` requires both stores to exist under `root` and opens them in place. It resolves `root` to an
/// absolute path once and uses that path for every check and both adapters.
///
/// `open` runs the record store's pending layout steps and raises a form level below this binary's.
///
/// # Errors
///
/// `open` returns `Root` for a root that is absent, a link, another file or a directory a group or other user
/// can write; `OneOfTwo` when exactly one store path exists; `NotFull` for a blob store of another durability;
/// and `Quarantined` when the record store's handle holds a fault, with both handles dropped. `open` wraps
/// adapter errors in `Records` or `Blobs`.
pub fn open(root: &Path) -> Result<Stores, Error> {
    open_on(root, Arc::new(system_clock))
}

/// `open_as_found` preserves the store's existing form level.
pub fn open_as_found(root: &Path) -> Result<Stores, Error> {
    open_as_found_on(root, Arc::new(system_clock))
}

/// `open_on` is `open` with `clock` as the record store's clock.
/// `open_on` raises the record store's form level if it is below this binary's level.
///
/// # Errors
///
/// The errors of `open`.
pub fn open_on(root: &Path, clock: HostClock) -> Result<Stores, Error> {
    open_by(root, clock, SqliteStore::open)
}

/// `open_as_found_on` preserves the record store's existing form level.
///
/// # Errors
///
/// `open_as_found_on` returns `Error::Records` when a layout step is pending.
pub fn open_as_found_on(root: &Path, clock: HostClock) -> Result<Stores, Error> {
    open_by(root, clock, SqliteStore::open_as_found)
}

fn open_by(
    root: &Path,
    clock: HostClock,
    open_records: fn(&Path, HostClock) -> Result<SqliteStore, tod_store_sqlite::OpenError>,
) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    check_private_root(&root).map_err(root_error)?;
    one_of_two(&root)?;
    let blobs = FsBlobStore::open(&root.join(BLOBS)).map_err(Error::Blobs)?;
    if blobs.durability() != Durability::Full {
        return Err(Error::NotFull(blobs.durability()));
    }
    let records = open_records(&root.join(RECORDS), clock).map_err(Error::Records)?;
    check_fault(&records)?;
    let blobs = blobs.ranged(SYNC_RANGE);
    Ok(Stores { records, blobs })
}

/// `create` and `open` return `Error::Quarantined` when the adapter returns a faulted handle.
pub fn check_fault(records: &SqliteStore) -> Result<(), Error> {
    records.fault().map(Error::Quarantined).map_or(Ok(()), Err)
}

pub fn main_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let root = resolve(root)?;
    check_private_root(&root)?;
    for store in [RECORDS, BLOBS] {
        match fs::symlink_metadata(root.join(store)) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(found) if !found.is_dir() => return Err(ErrorKind::NotADirectory.into()),
            Ok(_) => {}
        }
    }
    let mut mains = Vec::new();
    match fs::read_dir(root.join(BLOBS)) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        listing => {
            for entry in listing? {
                let name = entry?.file_name();
                if tod_blob_fs::is_compartment_file(&name) {
                    mains.push(root.join(BLOBS).join(name));
                }
            }
        }
    }
    mains.sort();
    mains.push(root.join(RECORDS).join(tod_store_sqlite::FILE_NAME));
    Ok(mains)
}

pub fn drop_logs(
    mains: &[PathBuf],
    sole: fn(&Path) -> io::Result<Option<File>>,
    advise: fn(&File) -> io::Result<bool>,
    leased: fn(&File) -> io::Result<bool>,
    read: fn(&File, &File, &Path) -> Option<HeldRead>,
    lock: fn(&File) -> io::Result<()>,
) -> Result<(), Error> {
    drop_logs_advised(mains, sole, advise, leased, read, lock, |_| None).map(drop)
}

pub fn drop_logs_advised(
    mains: &[PathBuf],
    sole: fn(&Path) -> io::Result<Option<File>>,
    advise: fn(&File) -> io::Result<bool>,
    leased: fn(&File) -> io::Result<bool>,
    read: fn(&File, &File, &Path) -> Option<HeldRead>,
    lock: fn(&File) -> io::Result<()>,
    direct: impl Fn(&Path) -> Option<tod_store_sqlite::ReadBlock>,
) -> Result<Vec<PathBuf>, Error> {
    let mut held = Vec::new();
    for main in mains {
        let log = beside(main, "-wal");
        match fs::symlink_metadata(&log) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Ok(found) if found.len() == 0 => continue,
            _ => {}
        }
        let Some(main_lease) = sole(main).map_err(|_| Error::Held(main.clone()))? else {
            return Ok(Vec::new());
        };
        let Some(log_lease) = sole(&log).map_err(|_| Error::Held(main.clone()))? else {
            return Ok(Vec::new());
        };
        held.push((main, main_lease, log_lease));
    }
    let log_error = |main: &PathBuf, error: io::Error| Error::Log(main.clone(), error.kind());
    let mut digests = Vec::new();
    for (main, _, log_lease) in &held {
        digests.push(digest(log_lease).map_err(|error| log_error(main, error))?);
    }
    let mut judged = Vec::new();
    for (main, main_lease, log_lease) in &held {
        let found = read(main_lease, log_lease, main);
        if let Some(word) = found.and_then(HeldRead::word) {
            return Err(Error::Told((*main).clone(), word));
        }
        judged.push(found);
    }
    let read_back = |main: &PathBuf, main_lease, log_lease| {
        let both = leased(main_lease).unwrap_or(false) && leased(log_lease).unwrap_or(false);
        both.then_some(()).ok_or_else(|| Error::Held(main.clone()))
    };
    let firsts = digests.into_iter().zip(judged);
    for ((main, main_lease, log_lease), (first, judged)) in held.iter().zip(firsts) {
        read_back(main, main_lease, log_lease)?;
        let compartment = main
            .file_name()
            .is_some_and(tod_blob_fs::is_compartment_file);
        let taken = compartment && judged == Some(HeldRead::Unsynced);
        if let Some(direct) = taken.then(|| direct(main)).flatten() {
            advise(log_lease).map_err(|error| log_error(main, error))?;
            let again = digest(log_lease).map_err(|error| log_error(main, error))?;
            let read = || tod_store_sqlite::read_direct(main_lease, log_lease, main, direct);
            if again == first && read() == judged {
                continue;
            }
        }
        for lease in [main_lease, log_lease] {
            advise(lease).map_err(|error| log_error(main, error))?;
        }
        let after = read(main_lease, log_lease, main);
        if after.and_then(HeldRead::word) != Some("index") {
            continue;
        }
        if digest(log_lease).map_err(|error| log_error(main, error))? != first {
            return Err(Error::Moved((*main).clone()));
        }
        if judged.is_some() {
            read_back(main, main_lease, log_lease)?;
            if after == Some(HeldRead::ShortIndex) {
                return Err(Error::Told((*main).clone(), "index"));
            }
            cut_index(main, lock).map_err(|error| Error::Uncut((*main).clone(), error.kind()))?;
        }
    }
    for (main, main_lease, log_lease) in &held {
        read_back(main, main_lease, log_lease)?;
    }
    Ok(held.iter().map(|(main, ..)| (*main).clone()).collect())
}

#[cfg(any(test, all(feature = "intake-spool", feature = "destination-file")))]
pub(crate) use readback::read_named_blocks;

#[cfg(any(test, all(feature = "intake-spool", feature = "destination-file")))]
mod readback {
    use super::{File, FileExt, OpenOptionsExt, PIECE, Path, PathBuf, READ_FLAGS, beside, io};
    use std::collections::BTreeSet;
    use std::ops::Range;

    use tod_blob_fs::{LONG_LOG, LONGEST_PIECE, ReadRange, is_compartment_file};

    const LOG_HEADER: usize = 32;
    /// `PAGE` equals the `page_size` that `layout` sets in `crates/tod-blob-fs/src/build.rs`.
    const PAGE: u64 = 512;
    const FRAME: usize = 24 + PAGE as usize;
    const BLOCK: u64 = 4_096;
    /// `read_blocks_of` groups successive named blocks into the same run when at most `GAP` blocks lie between them.
    const GAP: u64 = 16;
    const CUT_BLOCKS: u64 = LONGEST_PIECE / BLOCK;

    pub(crate) fn read_named_blocks(
        mains: &[PathBuf],
        read: ReadRange,
    ) -> Vec<(PathBuf, Vec<Range<u64>>)> {
        let mut named = Vec::new();
        for main in mains {
            let left = read_blocks_of(main, read).unwrap_or_default();
            if !left.is_empty() {
                named.push((main.clone(), left));
            }
        }
        named
    }

    fn read_blocks_of(main: &Path, read: ReadRange) -> io::Result<Vec<Range<u64>>> {
        let mut options = File::options();
        let options = options.read(true).custom_flags(READ_FLAGS);
        let (file, log) = (options.open(main)?, options.open(beside(main, "-wal"))?);
        let (frames, blocks) = named_blocks(&log, file.metadata()?.len())?;
        let long = frames >= LONG_LOG && main.file_name().is_some_and(is_compartment_file);
        let parted = |one: &u64, next: &u64| long && one / CUT_BLOCKS != next / CUT_BLOCKS;
        let mut left = Vec::new();
        for run in blocks.chunk_by(|one, next| next - one <= GAP + 1 && !parted(one, next)) {
            let (first, last) = (run[0], run[run.len() - 1]);
            if long {
                left.push(first * BLOCK..(last + 1) * BLOCK);
            } else {
                read(&file, first * BLOCK, (last - first + 1) * BLOCK)?;
            }
        }
        Ok(left)
    }

    /// `named_blocks` returns, in rising order, the blocks of the pages that the log's frames name, up to the first frame
    /// whose salts differ from the header's. A log of another page size than `PAGE` yields an empty list. See item 3 of
    /// "The read back" in
    /// `docs/decisions/608-a-start-reads-back-the-main-file-s-blocks-that-its-log-names.md`.
    fn named_blocks(log: &File, main_length: u64) -> io::Result<(i64, Vec<u64>)> {
        let word = |bytes: &[u8]| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let mut header = [0; LOG_HEADER];
        log.read_exact_at(&mut header, 0)?;
        if u64::from(word(&header[8..])) != PAGE {
            return Ok((0, Vec::new()));
        }
        let (mut frames, mut blocks) = (0, BTreeSet::new());
        let end = log.metadata()?.len();
        let span = PIECE / FRAME * FRAME;
        let mut piece = vec![0; span];
        'walk: for at in (LOG_HEADER as u64..end).step_by(span) {
            piece.truncate(usize::try_from(end - at).unwrap_or(span));
            log.read_exact_at(&mut piece, at)?;
            for frame in piece.as_chunks::<FRAME>().0 {
                if frame[8..16] != header[16..24] {
                    break 'walk;
                }
                frames += 1;
                let index = word(frame).checked_sub(1);
                let block = index.map(|index| u64::from(index) * PAGE / BLOCK);
                blocks.extend(block.filter(|block| block * BLOCK < main_length));
            }
        }
        Ok((frames, blocks.into_iter().collect()))
    }
}

fn digest(log: &File) -> io::Result<u64> {
    let (length, mut state) = (log.metadata()?.len(), DefaultHasher::new());
    let mut piece = vec![0; PIECE];
    for at in (0..length).step_by(PIECE) {
        piece.truncate(usize::try_from(length - at).unwrap_or(PIECE));
        log.read_exact_at(&mut piece, at)?;
        state.write(&piece);
    }
    Ok(state.finish())
}

/// `cut_index` truncates the `-shm` file beside `main` to `CUT` bytes. It returns `Ok(())` without truncating where the
/// path is missing or the entry is non-regular, has multiple links, or is at most `CUT` bytes long.
fn cut_index(main: &Path, lock: fn(&File) -> io::Result<()>) -> io::Result<()> {
    let index = beside(main, "-shm");
    match fs::symlink_metadata(&index) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        named => cut_named(&index, &named?, lock),
    }
}

fn cut_named(index: &Path, named: &Metadata, lock: fn(&File) -> io::Result<()>) -> io::Result<()> {
    let left = |one: &Metadata| !one.is_file() || one.nlink() > 1 || one.len() <= CUT;
    if left(named) {
        return Ok(());
    }
    if cfg!(target_os = "linux") && READ_FLAGS == 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    let mut options = File::options();
    let options = options.write(true).custom_flags(READ_FLAGS);
    let file = options.open(index)?;
    let found = file.metadata()?;
    if !Lock::matches_identity(&found, (named.dev(), named.ino())) {
        return Err(ErrorKind::NotFound.into());
    }
    if left(&found) {
        return Ok(());
    }
    lock(&file)?;
    file.set_len(CUT)
}

/// `beside` appends `suffix` to the full path `main`: `store.db` with `-wal` yields `store.db-wal`.
pub fn beside(main: &Path, suffix: &str) -> PathBuf {
    let mut path = main.as_os_str().to_owned();
    path.push(suffix);
    PathBuf::from(path)
}

fn root_error(error: io::Error) -> Error {
    Error::Root(error.kind())
}

/// `resolve` returns an absolute path and strips `.` components and trailing separators.
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(path)?.components().collect())
}

/// `resolved` canonicalizes `path`, following symlinks and resolving `..`. Where `fs::canonicalize` answers
/// `NotFound` and `path` ends in a name, `resolved` canonicalizes the parent instead, an empty parent as `.`, and
/// appends the unresolved name to the canonical parent.
#[cfg(all(feature = "intake-spool", feature = "destination-file"))]
pub(crate) fn resolved(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(error);
            };
            let above = if above.as_os_str().is_empty() {
                Path::new(".")
            } else {
                above
            };
            Ok(fs::canonicalize(above)?.join(name))
        }
        resolved => resolved,
    }
}

pub(crate) fn make_private_root(root: &Path) -> io::Result<Metadata> {
    make_private_root_of(root, run_user()?)
}

pub(crate) fn make_private_root_of(root: &Path, uid: u32) -> io::Result<Metadata> {
    match DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => _ = restore_private(root, uid, |dir, mode| fs::set_permissions(dir, mode))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_private_root(root)
}

#[cfg(all(feature = "intake-spool", feature = "destination-file"))]
pub(crate) fn make_owned_dir(dir: &Path, uid: u32) -> io::Result<()> {
    let dir = resolve(dir)?;
    let found = make_private_root_of(&dir, uid)?;
    if found.uid() != uid || found.mode() & 0o077 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    if found.mode() & 0o700 != 0o700 {
        restore_private(&dir, uid, |dir, mode| fs::set_permissions(dir, mode))?;
    }
    Ok(())
}

pub(crate) fn make_new_private_dir(dir: &Path) -> io::Result<u32> {
    let dir = resolve(dir)?;
    let uid = run_user()?;
    DirBuilder::new().mode(0o700).create(&dir)?;
    restore_private(&dir, uid, |dir, mode| fs::set_permissions(dir, mode))?;
    Ok(uid)
}

pub(crate) fn run_user() -> io::Result<u32> {
    let (read, _) = io::pipe()?;
    Ok(File::from(OwnedFd::from(read)).metadata()?.uid())
}

fn restore_private(
    dir: &Path,
    uid: u32,
    set: impl FnOnce(&Path, Permissions) -> io::Result<()>,
) -> io::Result<Metadata> {
    let made = fs::symlink_metadata(dir)?;
    let same = |now: &Metadata| now.is_dir() && (now.dev(), now.ino()) == (made.dev(), made.ino());
    if same(&made) {
        if made.uid() != uid {
            return Err(ErrorKind::PermissionDenied.into());
        }
        if made.mode() & 0o777 == 0o700 {
            return Ok(made);
        }
        if refused(dir, dir.parent().unwrap_or(dir), uid).is_some() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        set(dir, Permissions::from_mode(0o700))?;
        let now = fs::symlink_metadata(dir)?;
        if same(&now) {
            return Ok(now);
        }
    }
    Err(ErrorKind::NotADirectory.into())
}

pub(crate) fn check_private_root(root: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(root)?;
    match metadata.mode() & 0o022 {
        _ if !metadata.is_dir() => Err(ErrorKind::NotADirectory.into()),
        0 => Ok(metadata),
        _ => Err(ErrorKind::PermissionDenied.into()),
    }
}

pub fn stands(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        found => found.map(|_| true),
    }
}

/// `Lock` holds an exclusive advisory lock on one directory through an open of it. Dropping the value closes this
/// process's descriptor; the system releases the lock when it releases that open file description. A forked child
/// inherits a descriptor for the same open file description, and the child's descriptor keeps the lock alive until
/// that descriptor closes.
#[derive(Debug)]
#[must_use = "dropping the value closes the lock's descriptor"]
pub struct Lock {
    dir: File,
}

impl Lock {
    /// `holds` resolves `dir` as `lock` does and returns `true` exactly when the resolved directory and the held
    /// descriptor have the same device and inode.
    ///
    /// # Errors
    ///
    /// `holds` returns the error of reading the descriptor's metadata, of resolving `dir` or of reading the
    /// metadata of the directory it names.
    pub fn holds(&self, dir: &Path) -> io::Result<bool> {
        let held = self.dir.metadata()?;
        let named = fs::metadata(resolve(dir)?.join("."))?;
        Ok(Self::matches_identity(&held, (named.dev(), named.ino())))
    }

    fn matches_identity(held: &Metadata, named: (u64, u64)) -> bool {
        (held.dev(), held.ino()) == named
    }

    /// `stands` returns `true` when `dir` resolves to the leased directory (same device and inode). A mismatch or
    /// lookup error yields `false`.
    #[must_use]
    pub fn stands(&self, dir: &Path) -> bool {
        self.holds(dir).unwrap_or(false)
    }

    /// `path` names the locked directory through this process's descriptor in `/proc/self/fd`. It resolves to the
    /// locked directory across renames while `self` lives. The lookup needs a mounted procfs. Dropping `self` closes the
    /// descriptor, and a later open can reuse its number for another file.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        path_of(&self.dir)
    }
}

/// While `file` stays open and procfs is mounted, the returned path resolves to `file` in this process. Other processes
/// resolve the same descriptor number in their own descriptor tables. After `file` closes, a later open can reuse the
/// number for another file.
#[must_use]
pub fn path_of(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// `stands_at` returns `true` when the entry at `path` has the device and the inode of `dir`. When the final component
/// of `path` is a symlink, `stands_at` compares the symlink's own identity with `dir`. A failed metadata read yields
/// `false`.
#[must_use]
pub fn stands_at(dir: &File, path: &Path) -> bool {
    let named = fs::symlink_metadata(path).map(|named| (named.dev(), named.ino()));
    let held = dir.metadata();
    held.is_ok_and(|held| named.is_ok_and(|named| Lock::matches_identity(&held, named)))
}

/// `Stamp` stores `(inode number, byte length, ctime seconds, ctime nanoseconds)`.
pub type Stamp = (u64, u64, i64, i64);

/// When `at` comes from an open file, `stamp(at)` describes that file even if another file replaces it at its path.
#[must_use]
pub fn stamp(at: &Metadata) -> Stamp {
    (at.ino(), at.len(), at.ctime(), at.ctime_nsec())
}

pub(crate) fn stamp_of(path: &Path) -> io::Result<Option<Stamp>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        found => found.map(|at| Some(stamp(&at))),
    }
}

/// `stamps` reads metadata for `main` and its `-wal`, `-shm` and `-journal` names, in that order. When the final path
/// component is a symlink, `stamps` reads the symlink's own metadata. An absent name reads as `None`.
/// When a metadata read fails with a kind other than `NotFound`, `stamps` returns that error.
pub fn stamps(main: &Path) -> io::Result<[Option<Stamp>; 4]> {
    let read = |suffix| stamp_of(&beside(main, suffix));
    Ok([read("")?, read("-wal")?, read("-shm")?, read("-journal")?])
}

/// `Unlocked` distinguishes lock contention from I/O errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlocked {
    /// Another open of the directory holds its lock.
    Held,
    /// The directory or lock operation failed with this kind. `NotFound` also means that a retry acquired the
    /// lock on a directory whose path now names a different directory.
    Failed(ErrorKind),
}

/// `lock` takes an exclusive advisory lock on `dir` and answers `Unlocked::Held` at once where another open of
/// the directory holds it. The trailing `.` of the opened path requires `dir` to resolve to a directory. The
/// lock follows the directory's inode across a rename and lasts until the system releases that open file
/// description. A `dir` that is a link to a directory locks the link's target.
///
/// # Errors
///
/// `lock` returns `Held` where another open of the directory holds its lock, and `Failed` with the error's kind
/// where `dir` does not resolve or open as a directory or where the lock call fails.
pub fn lock(dir: &Path) -> Result<Lock, Unlocked> {
    lock_within(dir, 0, || {})
}

/// `lock_within` opens `dir` once and uses that one descriptor for every ask of the lock. Where another open of
/// the directory holds the lock, it calls `pause` and asks again, at most `tries` more times.
///
/// # Errors
///
/// `lock_within` returns `Held` where another open still holds the lock at its last ask, and `Failed` with the
/// error's kind at once where `dir` does not resolve or open as a directory or where a lock call fails.
pub fn lock_within(dir: &Path, tries: u32, mut pause: impl FnMut()) -> Result<Lock, Unlocked> {
    let failed = |error: io::Error| Unlocked::Failed(error.kind());
    let path = resolve(dir).map_err(failed)?.join(".");
    let dir = File::open(&path).map_err(failed)?;
    let mut left = tries;
    loop {
        match dir.try_lock() {
            Ok(()) if left == tries => return Ok(Lock { dir }),
            Ok(()) => return named(dir, &path).map_err(failed),
            Err(TryLockError::WouldBlock) if left > 0 => left -= 1,
            Err(TryLockError::WouldBlock) => return Err(Unlocked::Held),
            Err(TryLockError::Error(error)) => return Err(failed(error)),
        }
        pause();
    }
}

fn named(dir: File, path: &Path) -> io::Result<Lock> {
    let (held, named) = (dir.metadata()?, fs::metadata(path)?);
    if Lock::matches_identity(&held, (named.dev(), named.ino())) {
        return Ok(Lock { dir });
    }
    Err(ErrorKind::NotFound.into())
}

fn one_of_two(root: &Path) -> Result<bool, Error> {
    let records = stands(&root.join(RECORDS)).map_err(root_error)?;
    let blobs = stands(&root.join(BLOBS)).map_err(root_error)?;
    (records == blobs).then_some(records).ok_or(Error::OneOfTwo)
}

/// `Place` identifies where a `Scratch` removal stopped by filesystem role or argument index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The scratch root or a directory above it.
    Root,
    Run,
    /// The record store's directory or one of its files.
    Records,
    /// The blob store's directory, its `LAYOUT` or its `.new-LAYOUT`.
    Blobs,
    /// A file of the compartment at this index of the list `remove_stores` takes.
    Compartment(usize),
    /// The directory `remove_stores` takes, where it differs from the run's directory.
    Stores,
    /// The name at this index of the files and then the directories `remove` takes.
    Named(usize),
    Above,
}

/// `Unremoved` names the place where a `Scratch` removal stopped and the `ErrorKind` that stopped it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unremoved(pub Place, pub ErrorKind);

static MADE: AtomicU64 = AtomicU64::new(0);
static FRESH: AtomicU64 = AtomicU64::new(0);

/// `Scratch::fresh` tries up to `ATTEMPTS` names for its prefix, taking the first free name and leaving
/// occupied names untouched.
const ATTEMPTS: u32 = 16;

/// One run's scratch directory under a scratch root, and the run's user, which owns the directory.
#[derive(Debug)]
pub struct Scratch {
    root: PathBuf,
    dir: PathBuf,
    uid: u32,
}

impl Scratch {
    /// `new` makes `root/<name>-<process id>-<nanoseconds since the epoch>-<count>` with mode 0700 through
    /// `DirBuilder::create`, which fails where the name exists; the count rises by one with each call in the
    /// process. The process's user owns the new directory. `remove` checks ancestor directories for the same
    /// owner. Where the process's umask masks an owner permission bit, `new` restores mode 0700.
    /// `fs::set_permissions` follows symlinks at the directory path, so `root` must stay in place until `new`
    /// returns. Throughout the call, the run's user must own `root` and have exclusive write access to it.
    ///
    /// # Errors
    ///
    /// `new` returns `InvalidInput` where the name with its suffix is more than one plain path component, and
    /// the error of the clock reading, of resolving `root` or of making the directory.
    /// `new` propagates errors from `run_user` and returns `PermissionDenied` if the new directory's owner UID
    /// differs from the UID returned by `run_user`.
    /// Ahead of a change of mode, `new` returns `PermissionDenied` where `root` or a directory above it fails
    /// the check `remove` runs.
    pub fn new(root: &Path, name: &str) -> io::Result<Self> {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = since.map_err(io::Error::other)?.as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{nanos}-{count}", std::process::id());
        Self::at(root, &name)
    }

    /// The caller must meet the root ownership requirements of [`Self::new`].
    pub fn fresh(root: &Path, name: &str) -> io::Result<Self> {
        let count = FRESH.fetch_add(1, Ordering::Relaxed);
        Self::available(root, &format!("{name}-{}-{count}", std::process::id()))
    }

    fn available(root: &Path, prefix: &str) -> io::Result<Self> {
        for attempt in 0..ATTEMPTS {
            match Self::at(root, &format!("{prefix}-{attempt}")) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                made => return made,
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    pub(crate) fn at(root: &Path, name: &str) -> io::Result<Self> {
        let root = resolve(root)?;
        if Path::new(name).file_name() != Some(name.as_ref()) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let dir = root.join(name);
        let uid = make_new_private_dir(&dir)?;
        Ok(Self { root, dir, uid })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.dir
    }

    pub fn remove(&self, files: &[PathBuf], dirs: &[PathBuf]) -> Result<(), Unremoved> {
        let names: Vec<&PathBuf> = files.iter().chain(dirs).collect();
        let place = |path: &Path| match names.iter().position(|name| *name == path) {
            _ if path == self.dir => Place::Run,
            Some(named) => Place::Named(named),
            None if path.starts_with(&self.dir) => Place::Above,
            None => Place::Root,
        };
        let gone = |path: &Path, done: io::Result<()>| match done.map_err(|e| e.kind()) {
            Err(ErrorKind::NotFound) if path != self.dir => Ok(()),
            done => done.map_err(|kind| Unremoved(place(path), kind)),
        };
        for path in &names {
            self.check_above(path)
                .map_err(|(dir, kind)| Unremoved(place(dir), kind))?;
        }
        for file in files {
            gone(file, fs::remove_file(file))?;
        }
        for dir in dirs {
            gone(dir, fs::remove_dir(dir))?;
        }
        Ok(())
    }

    pub fn remove_stores(&self, dir: &Path, scopes: &[CompartmentId]) -> Result<(), Unremoved> {
        let (records, blobs) = (dir.join(RECORDS), dir.join(BLOBS));
        let mut files = vec![blobs.join("LAYOUT"), blobs.join(".new-LAYOUT")];
        files.extend(engine_files(&records, tod_store_sqlite::FILE_NAME));
        let mut places = vec![Place::Blobs; 2];
        places.resize(files.len(), Place::Records);
        for (at, compartment) in scopes.iter().enumerate() {
            let bytes = compartment.scope().to_bytes();
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            files.extend(engine_files(&blobs, &(hex + ".db")));
            places.resize(files.len(), Place::Compartment(at));
        }
        places.extend([Place::Records, Place::Blobs, Place::Stores]);
        let removed = self.remove(&files, &[records, blobs, dir.to_path_buf()]);
        removed.map_err(|Unremoved(place, kind)| match place {
            Place::Named(at) => Unremoved(places[at], kind),
            place => Unremoved(place, kind),
        })
    }

    fn check_above<'a>(&self, path: &'a Path) -> Result<(), (&'a Path, ErrorKind)> {
        let confined = path.strip_prefix(&self.dir);
        if !confined.is_ok_and(|below| below.iter().all(|part| part != "..")) {
            return Err((path, ErrorKind::InvalidInput));
        }
        let beneath = |dir: &Path| dir != self.dir && dir.starts_with(&self.dir);
        match refused(path, &self.root, self.uid) {
            Some((dir, ErrorKind::NotFound)) if beneath(dir) => Ok(()),
            first => first.map_or(Ok(()), Err),
        }
    }
}

pub(crate) fn refused<'a>(path: &'a Path, root: &Path, uid: u32) -> Option<(&'a Path, ErrorKind)> {
    let chain: Vec<&Path> = path.ancestors().skip(1).collect();
    chain.into_iter().rev().find_map(|dir| {
        let above = !dir.starts_with(root);
        let kind = match fs::symlink_metadata(dir) {
            Err(error) => error.kind(),
            Ok(found) if !found.is_dir() => ErrorKind::NotADirectory,
            Ok(found) if closed(found.uid(), found.mode(), above, uid) => return None,
            Ok(_) => ErrorKind::PermissionDenied,
        };
        Some((dir, kind))
    })
}

fn closed(owner: u32, mode: u32, above: bool, uid: u32) -> bool {
    let owned = owner == uid || (above && owner == 0);
    owned && (mode & 0o022 == 0 || (above && mode & 0o1000 != 0))
}

pub(crate) const ENGINE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub(crate) fn engine_files(dir: &Path, base: &str) -> impl Iterator<Item = PathBuf> {
    let suffixes = std::iter::once("").chain(ENGINE_SUFFIXES);
    suffixes.map(move |suffix| dir.join(format!("{base}{suffix}")))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, File, Permissions};
    use std::io::{ErrorKind, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use std::sync::Arc;

    use tod_store_sqlite::HeldRead::{self, Mismatch, Silent};
    use tod_store_sqlite::system_clock;

    use super::{
        BLOBS, Error, Place, RECORDS, Scratch, Unremoved, closed, create_with, restore_private,
        stamp, stamps, stands_at,
    };

    fn index_read(mismatch: bool) -> Option<HeldRead> {
        Some(if mismatch { Mismatch("index") } else { Silent })
    }

    fn scratch(case: &str) -> Scratch {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        Scratch::new(root, &format!("stores-{case}")).expect("a new scratch directory")
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).expect("the name reads").mode() & 0o7777
    }

    #[cfg(all(feature = "intake-spool", feature = "destination-file"))]
    #[test]
    fn a_standing_directory_of_another_owner_is_refused_and_kept() {
        let case = scratch("owned");
        let dir = case.path().join("var");
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a directory");
        fs::write(dir.join("kept"), "x").expect("a file in it");
        let uid = super::run_user().expect("the run's user");
        let refused = super::make_owned_dir(&dir, uid + 1).map_err(|error| error.kind());
        assert_eq!(refused, Err(ErrorKind::PermissionDenied));
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(fs::read(dir.join("kept")).expect("the file"), b"x");
        super::make_owned_dir(&dir, uid).expect("the run's user owns it");
        case.remove(&[dir.join("kept")], &[dir, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[cfg(all(feature = "intake-spool", feature = "destination-file"))]
    #[test]
    fn a_standing_directory_with_a_bit_for_a_group_or_others_is_refused_and_kept() {
        let rows = [
            (0o750, Some(ErrorKind::PermissionDenied), 0o750),
            (0o705, Some(ErrorKind::PermissionDenied), 0o705),
            (0o755, Some(ErrorKind::PermissionDenied), 0o755),
            (0o740, Some(ErrorKind::PermissionDenied), 0o740),
            (0o710, Some(ErrorKind::PermissionDenied), 0o710),
            (0o704, Some(ErrorKind::PermissionDenied), 0o704),
            (0o701, Some(ErrorKind::PermissionDenied), 0o701),
            (0o055, Some(ErrorKind::PermissionDenied), 0o055),
            (0o700, None, 0o700),
            (0o500, None, 0o700),
        ];
        for (standing, refused, left) in rows {
            let case = scratch("opened");
            let dir = case.path().join("var");
            DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("a directory");
            fs::set_permissions(&dir, Permissions::from_mode(standing)).expect("a mode");
            let uid = super::run_user().expect("the run's user");
            let answer = super::make_owned_dir(&dir, uid).map_err(|error| error.kind());
            assert_eq!(answer.err(), refused, "{standing:o}");
            assert_eq!(mode(&dir), left, "{standing:o}");
            fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("a mode");
            case.remove(&[], &[dir, case.path().to_path_buf()])
                .expect("the case's names are removed");
        }
    }

    #[cfg(all(feature = "intake-spool", feature = "destination-file"))]
    #[test]
    fn resolved_answers_the_error_of_each_path_that_does_not_resolve() {
        let case = scratch("resolved");
        let root = fs::canonicalize(case.path()).expect("the case's directory");
        let file = case.path().join("file");
        File::create_new(&file).expect("a regular file");
        let rows = [
            (root.join("absent").join(".."), ErrorKind::NotFound),
            (root.join("absent").join("name"), ErrorKind::NotFound),
            (root.join("file").join("name"), ErrorKind::NotADirectory),
        ];
        for (path, kind) in rows {
            let answer = super::resolved(&path).map_err(|error| error.kind());
            assert_eq!(answer, Err(kind), "{}", path.display());
        }
        let link = case.path().join("link");
        std::os::unix::fs::symlink(&root, &link).expect("a link to the case's directory");
        let absent = super::resolved(&link.join("name"));
        assert_eq!(absent.map_err(|error| error.kind()), Ok(root.join("name")));
        case.remove(&[file, link], &[case.path().to_path_buf()])
            .expect("the case's files are removed");
    }

    #[test]
    fn the_mode_is_set_only_on_a_directory() {
        let case = scratch("restore");
        let file = case.path().join("file");
        File::create_new(&file)
            .and_then(|mut made| made.write_all(b"a file"))
            .expect("a regular file");
        fs::set_permissions(&file, Permissions::from_mode(0o640)).expect("the mode is set");
        let refused = restore_private(&file, case.uid, set)
            .err()
            .map(|error| error.kind());
        assert_eq!(
            refused,
            Some(ErrorKind::NotADirectory),
            "a regular file is refused"
        );
        assert_eq!(mode(&file), 0o640, "the file keeps its mode");
        let target = case.path().join("target");
        DirBuilder::new()
            .mode(0o750)
            .create(&target)
            .expect("a directory");
        fs::set_permissions(&target, Permissions::from_mode(0o750)).expect("the mode is set");
        let link = case.path().join("link");
        symlink(&target, &link).expect("a link to the directory");
        let refused = restore_private(&link, case.uid, set)
            .err()
            .map(|error| error.kind());
        assert_eq!(refused, Some(ErrorKind::NotADirectory), "a link is refused");
        assert_eq!(mode(&target), 0o750, "the link's target keeps its mode");
        case.remove(&[file, link], &[target, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    fn set(dir: &Path, mode: Permissions) -> std::io::Result<()> {
        fs::set_permissions(dir, mode)
    }

    #[test]
    fn a_directory_made_at_0700_takes_no_change_of_mode() {
        let case = scratch("unchanged");
        let (made, aside) = (case.path().join("made"), case.path().join("aside"));
        let (other, masked) = (case.path().join("other"), case.path().join("masked"));
        for (dir, at) in [(&made, 0o700), (&other, 0o750), (&masked, 0o600)] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a directory");
            fs::set_permissions(dir, Permissions::from_mode(at)).expect("the mode is set");
        }
        let mut calls = 0;
        let kept = restore_private(&made, case.uid, |dir, mode| {
            calls += 1;
            fs::rename(dir, &aside)?;
            symlink(&other, dir)?;
            set(dir, mode)
        });
        assert_eq!(calls, 0, "a directory of mode 0700 takes no change of mode");
        assert_eq!(
            mode(&other),
            0o750,
            "a link planted behind the read keeps its target's mode"
        );
        let kept = kept.expect("the directory of mode 0700 is accepted");
        let found = fs::symlink_metadata(&made).expect("the directory reads");
        assert_eq!((kept.dev(), kept.ino()), (found.dev(), found.ino()));
        assert_eq!(mode(&made), 0o700);
        let mut calls = 0;
        let changed = restore_private(&masked, case.uid, |dir, mode| {
            calls += 1;
            set(dir, mode)
        });
        assert!(changed.is_ok(), "{changed:?}");
        assert_eq!(
            (calls, mode(&masked)),
            (1, 0o700),
            "a directory whose owner bits a mask took takes mode 0700 by one change"
        );
        case.remove(&[], &[made, other, masked, case.path().to_path_buf()])
            .expect("the case's directories are removed");
    }

    #[test]
    fn a_correction_beneath_a_group_writable_parent_changes_no_mode() {
        let case = scratch("open-parent");
        let (open, other) = (case.path().join("open"), case.path().join("other"));
        let (masked, aside) = (open.join("masked"), open.join("aside"));
        for (dir, at) in [(&open, 0o770), (&masked, 0o600), (&other, 0o750)] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a directory");
            fs::set_permissions(dir, Permissions::from_mode(at)).expect("the mode is set");
        }
        let mut calls = 0;
        let refused = restore_private(&masked, case.uid, |dir, mode| {
            calls += 1;
            fs::rename(dir, &aside)?;
            symlink(&other, dir)?;
            set(dir, mode)
        });
        assert_eq!(
            mode(&other),
            0o750,
            "a link planted behind the first read keeps its target's mode"
        );
        assert_eq!(
            refused.err().map(|error| error.kind()),
            Some(ErrorKind::PermissionDenied),
            "a parent of mode 0770 is refused"
        );
        assert_eq!(
            (calls, mode(&masked)),
            (0, 0o600),
            "the refusal precedes the change of mode"
        );
        fs::set_permissions(&open, Permissions::from_mode(0o700)).expect("the mode is set");
        for target in [&other, &aside] {
            let mut calls = 0;
            let swapped = restore_private(&masked, case.uid, |dir, _| {
                calls += 1;
                fs::rename(dir, &aside)?;
                symlink(target, dir)
            });
            assert_eq!(
                swapped.err().map(|error| error.kind()),
                Some(ErrorKind::NotADirectory),
                "{target:?}: a link planted behind the first read fails the second read"
            );
            assert_eq!(
                (calls, mode(&other), mode(&aside)),
                (1, 0o750, 0o600),
                "{target:?}: the link's target and the directory moved aside keep their modes"
            );
            fs::remove_file(&masked).expect("the link is removed");
            fs::rename(&aside, &masked).expect("the directory moves back");
        }
        let mut calls = 0;
        let changed = restore_private(&masked, case.uid, |dir, mode| {
            calls += 1;
            set(dir, mode)
        });
        assert!(changed.is_ok(), "{changed:?}");
        assert_eq!(
            (calls, mode(&masked)),
            (1, 0o700),
            "beneath the same parent at mode 0700 the directory takes mode 0700 by one change"
        );
        case.remove(&[], &[masked, open, other, case.path().to_path_buf()])
            .expect("the case's directories are removed");
    }

    #[test]
    fn a_new_directory_of_another_user_than_the_runs_is_refused() {
        let case = scratch("run-user");
        let (made, masked) = (case.path().join("made"), case.path().join("masked"));
        let (other, aside) = (case.path().join("other"), case.path().join("aside"));
        for (dir, at) in [(&made, 0o700), (&masked, 0o600), (&other, 0o750)] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a directory");
            fs::set_permissions(dir, Permissions::from_mode(at)).expect("the mode is set");
        }
        let planted = case.uid.max(1) + 1;
        println!(
            "this worker makes no directory that another user owns, so the case plants the run's user: \
             it passes `restore_private` another user's id as the run's user"
        );
        for (dir, at) in [(&made, 0o700), (&masked, 0o600)] {
            let mut calls = 0;
            let refused = restore_private(dir, planted, |dir, mode| {
                calls += 1;
                fs::rename(dir, &aside)?;
                symlink(&other, dir)?;
                set(dir, mode)
            });
            assert_eq!(
                refused.err().map(|error| error.kind()),
                Some(ErrorKind::PermissionDenied),
                "{at:o}: a directory that another user than the run's owns is refused"
            );
            assert_eq!(
                (calls, mode(&other), mode(dir)),
                (0, 0o750, at),
                "{at:o}: the refusal precedes the change of mode, and the link's target keeps its mode"
            );
        }
        case.remove(&[], &[made, masked, other, case.path().to_path_buf()])
            .expect("the case's directories are removed");
    }

    #[test]
    fn a_directory_of_another_owner_is_refused() {
        let case = scratch("owner");
        let file = case.path().join("file");
        File::create_new(&file)
            .and_then(|mut made| made.write_all(b"kept"))
            .expect("a regular file");
        let found = fs::symlink_metadata(case.path()).expect("the run's directory reads");
        let (user, bits) = (found.uid(), found.mode());
        let other = user.max(1) + 1;
        println!(
            "this worker makes no directory that another user owns, so the case plants the owner ids: \
             it passes `closed` another user's id as a directory's owner, and gives a `Scratch` \
             another user's id as the run's user"
        );
        for above in [false, true] {
            assert!(closed(user, bits, above, user), "{above}: the run's user");
            assert!(!closed(other, bits, above, user), "{above}: another user");
        }
        assert!(
            closed(0, bits, true, other),
            "user 0 owns a directory above the scratch root"
        );
        assert!(
            !closed(0, bits, false, other),
            "user 0 owns a directory at or below the scratch root of another user's run"
        );
        let planted = Scratch {
            root: case.root.clone(),
            dir: case.dir.clone(),
            uid: other,
        };
        assert_eq!(
            planted.remove(std::slice::from_ref(&file), &[]),
            Err(Unremoved(Place::Root, ErrorKind::PermissionDenied)),
            "a run of another user takes no removal beneath the worker's directories"
        );
        assert_eq!(
            fs::read(&file).ok(),
            Some(b"kept".to_vec()),
            "the file keeps its bytes"
        );
        case.remove(&[file], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn a_name_that_exists_is_refused_and_kept() {
        let parent = scratch("exists-parent");
        fs::set_permissions(parent.path(), Permissions::from_mode(0o2700))
            .expect("the parent's mode is set");
        let inherited = mode(parent.path()) & 0o2000;
        let case = Scratch::new(parent.path(), "stores-exists").expect("a new scratch directory");
        let held = case.path().join("held");
        let file = held.join("file");
        DirBuilder::new()
            .mode(0o750)
            .create(&held)
            .expect("a directory at the name");
        fs::set_permissions(&held, Permissions::from_mode(0o750)).expect("the mode is set");
        File::create_new(&file)
            .and_then(|mut made| made.write_all(b"kept"))
            .expect("a file in the directory");
        let names = |dir: &Path| {
            let listed = fs::read_dir(dir).expect("the directory lists");
            let mut names: Vec<_> = listed
                .map(|entry| entry.expect("an entry").file_name())
                .collect();
            names.sort();
            names
        };
        let identity = |path: &Path| {
            let found = fs::symlink_metadata(path).expect("the directory reads");
            (found.dev(), found.ino(), found.mode() & 0o7777)
        };
        let before = identity(&held);
        assert_eq!(
            mode(case.path()) & !inherited,
            0o700,
            "the root is owner-only beside the set-group-id bit of its parent"
        );
        let refused = Scratch::at(case.path(), "held")
            .err()
            .map(|error| error.kind());
        assert_eq!(refused, Some(ErrorKind::AlreadyExists), "the name exists");
        assert_eq!(
            identity(&held),
            before,
            "the directory keeps its inode and mode"
        );
        assert_eq!(names(&held), ["file"], "the directory keeps its one entry");
        assert_eq!(
            fs::read(&file).ok(),
            Some(b"kept".to_vec()),
            "the file keeps its bytes"
        );
        assert_eq!(
            names(case.path()),
            ["held"],
            "nothing else is made beneath the root"
        );
        case.remove(&[file], &[held, case.path().to_path_buf()])
            .expect("the case's names are removed");
        parent
            .remove(&[], &[parent.path().to_path_buf()])
            .expect("the parent is removed");
    }

    #[test]
    fn fresh_takes_the_first_free_name_of_its_prefix_and_leaves_each_occupied_one() {
        let parent = scratch("fresh-parent");
        fs::set_permissions(parent.path(), Permissions::from_mode(0o2700))
            .expect("the parent's mode is set");
        let inherited = mode(parent.path()) & 0o2000;
        let first = super::FRESH.load(super::Ordering::Relaxed);
        let case = Scratch::fresh(parent.path(), "stores-fresh").expect("a new scratch directory");
        let next = super::FRESH.load(super::Ordering::Relaxed);
        assert_eq!(
            mode(case.path()) & !inherited,
            0o700,
            "the root is owner-only beside the set-group-id bit of its parent"
        );
        let prefix = format!("stores-fresh-{}-", std::process::id());
        let name = case.path().file_name().unwrap().to_str().unwrap();
        let suffix = name.strip_prefix(&prefix).unwrap();
        let serial = suffix.strip_suffix("-0").and_then(|n| n.parse().ok());
        assert!(serial.is_some_and(|n| (first..next).contains(&n)), "{name}");
        let invalid = Scratch::fresh(case.path(), "../outside").unwrap_err();
        assert_eq!(invalid.kind(), ErrorKind::InvalidInput);
        let held = case.path().join("held-0");
        DirBuilder::new()
            .mode(0o750)
            .create(&held)
            .expect("a directory at the first name");
        let file = held.join("file");
        File::create_new(&file)
            .and_then(|mut made| made.write_all(b"kept"))
            .expect("a file in the directory");
        let names = |dir: &Path| {
            let listed = fs::read_dir(dir).expect("the directory lists");
            let mut names: Vec<_> = listed
                .map(|entry| entry.expect("an entry").file_name())
                .collect();
            names.sort();
            names
        };
        let link = case.path().join("held-1");
        symlink(&held, &link).expect("a link at the second name");
        let identity = |path: &Path| {
            let found = fs::symlink_metadata(path).expect("the name reads");
            (found.dev(), found.ino(), found.mode() & 0o7777)
        };
        let before = [identity(&held), identity(&link)];
        let fresh = Scratch::available(case.path(), "held").expect("a fresh directory");
        assert_eq!(fresh.path(), case.path().join("held-2"));
        let after = [identity(&held), identity(&link)];
        assert_eq!(after, before, "each occupied name keeps its inode and mode");
        assert_eq!(fs::read_link(&link).expect("the link remains"), held);
        assert_eq!(names(&held), ["file"], "the directory keeps its one entry");
        assert_eq!(
            fs::read(&file).ok(),
            Some(b"kept".to_vec()),
            "the file keeps its bytes"
        );
        fs::remove_file(&file).expect("the directory's file is removed");
        fresh
            .remove(&[], &[fresh.path().to_owned()])
            .expect("the fresh directory is removed");
        let rest: Vec<_> = (2..super::ATTEMPTS)
            .map(|attempt| case.path().join(format!("held-{attempt}")))
            .collect();
        for name in &rest {
            File::create_new(name).expect("a file at the name");
        }
        let full = Scratch::available(case.path(), "held").map_err(|error| error.kind());
        let exists = Some(ErrorKind::AlreadyExists);
        assert_eq!(full.err(), exists, "every name of the budget stands");
        let past = case.path().join(format!("held-{}", super::ATTEMPTS));
        assert_eq!(
            super::stands(&past).ok(),
            Some(false),
            "no name past the budget"
        );
        fs::remove_file(link).expect("the link is removed");
        case.remove(&rest, &[held, case.path().to_path_buf()])
            .expect("the case's names are removed");
        parent
            .remove(&[], &[parent.path().to_path_buf()])
            .expect("the parent is removed");
    }

    /// A child process runs this case alone, so its calls of `Scratch::new` are the only ones in the process.
    #[test]
    fn fresh_between_two_calls_of_new_leaves_their_counts_in_sequence() {
        const CASE: &str =
            "stores::tests::fresh_between_two_calls_of_new_leaves_their_counts_in_sequence";
        const CHILD: &str = "stores-sequence-child";
        if !std::env::args().any(|arg| arg == CHILD) {
            let binary = std::env::current_exe().expect("the test binary");
            let child = std::process::Command::new(binary)
                .args(["--exact", CASE, "--nocapture", "--test-threads=1", CHILD])
                .output()
                .expect("the child runs");
            let out = String::from_utf8_lossy(&child.stdout);
            let err = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{out} {err}");
            assert!(
                out.contains(&format!("{CHILD} read both counts\n")),
                "the child ran the case to its end: {out} {err}"
            );
            return;
        }
        let case = scratch("sequence");
        let count = |made: &Scratch| {
            let name = made.path().file_name().unwrap().to_str().unwrap();
            let count = name.rsplit('-').next().unwrap().parse::<u64>();
            count.expect("the count of `new` ends the name")
        };
        let one = Scratch::new(case.path(), "sequence").expect("a first directory");
        let between = Scratch::fresh(case.path(), "sequence").expect("a fresh one");
        let two = Scratch::new(case.path(), "sequence").expect("a second directory");
        let counts = (count(&one), count(&two));
        assert_eq!(counts.1, counts.0 + 1, "`fresh` between two calls of `new`");
        for made in [&one, &between, &two, &case] {
            made.remove(&[], &[made.path().to_owned()])
                .expect("the directory is removed");
        }
        println!("{CHILD} read both counts");
    }

    const ALONE: &str = "stores-alone-child";
    const CONTROL: &str = "stores-alone-control";
    /// The control reserves `SPARES` low descriptor numbers, so the wiring opens the parent above them.
    const SPARES: usize = 32;

    fn descriptors() -> Vec<i32> {
        let listed: Vec<i32> = fs::read_dir("/dev/fd")
            .expect("the process's descriptors list")
            .map(|entry| {
                let name = entry.expect("a descriptor's entry").file_name();
                let number = name.to_str().and_then(|name| name.parse().ok());
                number.expect("a descriptor's number")
            })
            .collect();
        // The listing's own descriptor closed with the statement above, and its entry is gone.
        let mut open: Vec<i32> = listed
            .into_iter()
            .filter(|fd| fs::symlink_metadata(format!("/dev/fd/{fd}")).is_ok())
            .collect();
        open.sort_unstable();
        open
    }

    fn numbers(out: &str, word: &str) -> Vec<i32> {
        let mark = format!("{ALONE} {word} ");
        out.lines()
            .filter_map(|line| line.split_once(&mark))
            .map(|(_, rest)| {
                let number = rest.split(' ').next().and_then(|fd| fd.parse().ok());
                number.expect("a descriptor's number")
            })
            .collect()
    }

    /// The child process runs this case alone, so each open takes the lowest free descriptor number.
    #[test]
    fn the_roots_parent_is_closed_before_either_store_is_made() {
        const CASE: &str = "stores::tests::the_roots_parent_is_closed_before_either_store_is_made";
        if !std::env::args().any(|arg| arg == ALONE) {
            let alone = |mode: &[&str]| {
                let binary = std::env::current_exe().expect("the test binary");
                let child = std::process::Command::new(binary)
                    .args(["--exact", CASE, "--nocapture", "--test-threads=1", ALONE])
                    .args(mode)
                    .output()
                    .expect("the child runs");
                let out = String::from_utf8_lossy(&child.stdout).into_owned();
                let err = String::from_utf8_lossy(&child.stderr);
                assert!(child.status.success(), "{out} {err}");
                assert!(
                    out.contains(&format!("{ALONE} listed the stores' descriptors\n")),
                    "the child ran the case to its end: {out} {err}"
                );
                out
            };
            let (first, control) = (alone(&[]), alone(&[CONTROL]));
            let kept = numbers(&first, "keeps");
            assert!(!kept.is_empty(), "the stores keep descriptors: {first}");
            assert_eq!(
                numbers(&control, "duplicate"),
                numbers(&first, "parent"),
                "the control's duplicate takes the number of the parent's descriptor in the first run: \
                 {first} {control}"
            );
            let beside = numbers(&control, "keeps");
            assert!(
                beside.last() < numbers(&control, "parent").first(),
                "the control's stores stand below the wiring's own handle on the parent, so that handle's \
                 close moves none of them: {control}"
            );
            let lower: Vec<i32> = beside.iter().map(|fd| fd - 1).collect();
            assert_eq!(
                kept, lower,
                "each descriptor the stores keep stands one number lower than in the control, whose stores \
                 were made beside an open handle on the parent at the parent's number: {first} {control}"
            );
            return;
        }
        let control = std::env::args().any(|arg| arg == CONTROL);
        let case = scratch("parent");
        let root = case.path().join("root");
        let spare = || File::open(case.path()).expect("the case's directory opens");
        // The fill takes each free number below the highest open descriptor, so the free numbers are one range.
        let highest = descriptors().last().copied();
        let mut fill = Vec::new();
        loop {
            let file = spare();
            if Some(file.as_raw_fd()) > highest {
                break;
            }
            fill.push(file);
        }
        let before = descriptors();
        let spares: Vec<File> = (0..if control { SPARES } else { 0 })
            .map(|_| spare())
            .collect();
        let (mut parent, mut held) = (None, None);
        let made = create_with(&root, Arc::new(system_clock), |dir| {
            parent = Some(dir.as_raw_fd());
            drop(spares);
            if control {
                held = Some(dir.try_clone()?);
            }
            dir.sync_all()
        })
        .expect("both stores are made");
        let fd = parent.expect("the sync ran");
        println!("{ALONE} parent {fd}");
        let duplicate = held.as_ref().map(AsRawFd::as_raw_fd);
        if let Some(fd) = duplicate {
            println!("{ALONE} duplicate {fd}");
        }
        for fd in descriptors() {
            if !before.contains(&fd) && Some(fd) != duplicate {
                let target = fs::read_link(format!("/dev/fd/{fd}")).ok();
                println!("{ALONE} keeps {fd} {target:?}");
            }
        }
        drop((made, held, fill));
        case.remove_stores(&root, &[])
            .expect("the stores are removed by name");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case's directory is removed");
        println!("{ALONE} listed the stores' descriptors");
    }

    #[test]
    fn create_stops_at_a_failed_sync_of_the_roots_parent() {
        let case = scratch("sync");
        let parent = case.path().join("parent");
        let anchor = parent.join("anchor");
        for dir in [&parent, &anchor] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a private directory");
        }
        let identity = |path: &Path| {
            let found = fs::metadata(path).expect("the directory reads");
            (found.dev(), found.ino())
        };
        let plain = parent.join("root");
        for (root, holder) in [
            (&plain, &parent),
            (&anchor.join(".."), &case.path().to_path_buf()),
        ] {
            let stores = || root.join(RECORDS).exists() || root.join(BLOBS).exists();
            let mut synced = None;
            let refused = create_with(root, Arc::new(system_clock), |dir| {
                let found = dir.metadata()?;
                synced = Some(((found.dev(), found.ino()), stores()));
                Err(ErrorKind::PermissionDenied.into())
            });
            assert_eq!(
                refused.err(),
                Some(Error::Root(ErrorKind::PermissionDenied)),
                "{root:?}"
            );
            assert_eq!(
                synced,
                Some((identity(holder), false)),
                "{root:?}: the sync takes the directory that holds the root, before either store"
            );
            assert!(!stores(), "{root:?}: a failed sync makes no store");
        }
        case.remove(&[], &[plain, anchor, parent, case.path().to_path_buf()])
            .expect("the case's directories are removed");
    }

    #[test]
    fn holds_answers_whether_the_path_still_names_the_locked_directory() {
        let case = scratch("holds");
        let (dir, aside) = (case.path().join("data"), case.path().join("data.old"));
        fs::create_dir(&dir).expect("a directory");
        let lease = super::lock(&dir).expect("the lock");
        let held = |path| lease.holds(path).map_err(|error| error.kind());
        assert_eq!(held(&dir), Ok(true), "the locked directory");
        fs::rename(&dir, &aside).expect("the directory moves aside");
        fs::create_dir(&dir).expect("a new directory at its name");
        assert_eq!(held(&dir), Ok(false), "a new directory at the name");
        assert_eq!(held(&aside), Ok(true), "the directory at its new name");
        fs::remove_dir(&dir).expect("the new directory is removed");
        fs::rename(&aside, &dir).expect("the first directory is put back");
        assert_eq!(held(&dir), Ok(true), "the first directory put back");
        let absent = case.path().join("absent");
        assert_eq!(held(&absent), Err(ErrorKind::NotFound), "a name of nothing");
        let file = case.path().join("file");
        fs::write(&file, "x").expect("a regular file");
        let other = Err(ErrorKind::NotADirectory);
        assert_eq!(held(&file), other, "a name of a regular file");
        drop(lease);
        case.remove(&[file], &[dir, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn stands_is_true_for_the_locked_directory_and_false_for_another_and_for_a_failed_read() {
        let case = scratch("stands");
        let (dir, other) = (case.path().join("data"), case.path().join("other"));
        fs::create_dir(&dir).expect("a directory");
        fs::create_dir(&other).expect("another directory");
        let lease = super::lock(&dir).expect("the lock");
        let absent = case.path().join("absent");
        let read = lease.holds(&absent).map_err(|error| error.kind());
        assert_eq!(read, Err(ErrorKind::NotFound), "a read that fails");
        let answers = [&dir, &other, &absent].map(|path| lease.stands(path));
        assert_eq!(answers, [true, false, false]);
        drop(lease);
        case.remove(&[], &[dir, other, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_locks_path_names_the_locked_directory_behind_a_rename() {
        let case = scratch("lock-path");
        let (dir, moved) = (case.path().join("data"), case.path().join("moved"));
        fs::create_dir(&dir).expect("a directory");
        fs::write(dir.join("file"), "locked").expect("its file");
        let lease = super::lock(&dir).expect("the lock");
        let path = lease.path();
        fs::rename(&dir, &moved).expect("the locked directory moves");
        fs::create_dir(&dir).expect("another directory at its name");
        fs::write(dir.join("file"), "other").expect("its file");
        let read = |at: PathBuf| fs::read_to_string(at.join("file")).expect("a file");
        assert_eq!(read(path), "locked");
        assert_eq!(read(dir.clone()), "other", "the control");
        drop(lease);
        let files = [&dir, &moved].map(|dir| dir.join("file"));
        case.remove(&files, &[dir, moved, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn holds_tells_two_devices_apart_where_their_inode_numbers_are_equal() {
        let roots = ["/proc", "/sys", "/dev/shm", "/dev", "/run"];
        let read = |root: &&'static str| {
            let found = fs::metadata(root).ok()?;
            Some((*root, found.dev(), found.ino()))
        };
        let found: Vec<(&str, u64, u64)> = roots.iter().filter_map(read).collect();
        let pair = found.iter().find_map(|(held, dev, ino)| {
            let other = |(_, other, number): &&(&str, u64, u64)| number == ino && other != dev;
            Some((*held, found.iter().find(other)?.0))
        });
        let Some((held, named)) = pair else {
            eprintln!("passed over: no two mounted roots with one inode number on two devices");
            return;
        };
        let dir = File::open(held).expect("a mounted root opens");
        let lease = super::Lock { dir };
        let holds = |path: &str| lease.holds(Path::new(path)).map_err(|error| error.kind());
        assert_eq!(holds(named), Ok(false), "{named} against {held}");
        assert_eq!(holds(held), Ok(true), "{held} against itself");
        assert!(
            !lease.stands(Path::new(named)),
            "stands: {named} against {held}"
        );
    }

    #[test]
    fn matches_identity_takes_the_device_with_the_inode() {
        let held = fs::metadata(".").expect("the working directory");
        let matches = |dev| super::Lock::matches_identity(&held, (dev, held.ino()));
        assert!(matches(held.dev()));
        assert!(!matches(held.dev() ^ 1));
    }

    #[test]
    fn main_files_refuses_a_linked_store_and_a_root_a_group_can_write() {
        let case = scratch("mains");
        let root = case.path().to_path_buf();
        let (records, blobs) = (root.join(RECORDS), root.join(BLOBS));
        let target = root.join("target");
        let target_log = target.join("store.db-wal");
        DirBuilder::new()
            .mode(0o700)
            .create(&target)
            .expect("a directory");
        fs::write(&target_log, "x").expect("a log that holds bytes");
        let refused = |path: &Path| super::main_files(path).map_err(|error| error.kind());
        symlink(&target, &records).expect("a linked record store");
        assert_eq!(
            refused(&root),
            Err(ErrorKind::NotADirectory),
            "linked records"
        );
        fs::remove_file(&records).expect("the link is removed");
        DirBuilder::new()
            .mode(0o700)
            .create(&records)
            .expect("the record store's directory");
        symlink(&target, &blobs).expect("a linked blob store");
        assert_eq!(
            refused(&root),
            Err(ErrorKind::NotADirectory),
            "linked blobs"
        );
        fs::remove_file(&blobs).expect("the link is removed");
        let record_main = records.join(tod_store_sqlite::FILE_NAME);
        assert_eq!(refused(&root), Ok(vec![record_main.clone()]), "no blobs");
        DirBuilder::new()
            .mode(0o700)
            .create(&blobs)
            .expect("the blob store's directory");
        assert_eq!(refused(&root), Ok(vec![record_main]), "empty blobs");
        fs::set_permissions(&root, Permissions::from_mode(0o770)).expect("a group bit");
        assert_eq!(
            refused(&root),
            Err(ErrorKind::PermissionDenied),
            "a group can write"
        );
        fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("the owner's bits");
        case.remove(&[target_log], &[target, records, blobs, root.clone()])
            .expect("the case's names are removed");
    }

    static ADVISED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[test]
    fn a_log_whose_length_does_not_read_ends_the_step_with_no_advice() {
        let case = scratch("unread-log");
        let proven = case.path().join("a.db");
        let proven_log = case.path().join("a.db-wal");
        let long = case.path().join("b".repeat(252));
        for file in [&proven, &long] {
            fs::write(file, "").expect("a main file");
        }
        fs::write(&proven_log, "x").expect("a log that holds bytes");
        let unread = fs::symlink_metadata(format!("{}-wal", long.display()));
        assert_eq!(
            unread.map(|_| ()).map_err(|error| error.kind()),
            Err(ErrorKind::InvalidFilename),
            "the long main file's log"
        );
        let answer = super::drop_logs(
            &[proven.clone(), long.clone()],
            |path| Ok(File::options().write(true).open(path).ok()),
            |_| {
                ADVISED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(true)
            },
            |_| Ok(true),
            |_, _, path| panic!("a read of {path:?}"),
            |file| panic!("a lock of {file:?}"),
        );
        assert_eq!(
            answer,
            Ok(()),
            "no digest of a log that opened to write alone"
        );
        assert_eq!(ADVISED.load(std::sync::atomic::Ordering::Relaxed), 0);
        case.remove(&[proven, proven_log, long], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    static CALLS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    fn called(call: String) {
        CALLS.lock().expect("the list of calls").push(call);
    }

    #[derive(Clone, Copy, Default)]
    struct Plan {
        words: [Option<&'static str>; 2],
        changed_at: Option<&'static str>,
        failed_at: Option<&'static str>,
        lost: Option<&'static str>,
    }

    thread_local! {
        static PLAN: std::cell::Cell<Plan> = std::cell::Cell::default();
        static SHORT: std::cell::RefCell<PathBuf> = const { std::cell::RefCell::new(PathBuf::new()) };
        static NEXT: std::cell::RefCell<PathBuf> = const { std::cell::RefCell::new(PathBuf::new()) };
    }

    fn planned(call: &str) {
        called(call.to_owned());
        if PLAN.get().changed_at == Some(call) {
            let log = SHORT.with_borrow(|main| super::beside(main, "-wal"));
            fs::write(log, "y").expect("another byte in the log");
        }
    }

    fn part(file: &File) -> &'static str {
        let (short, next) = (
            SHORT.with_borrow(Clone::clone),
            NEXT.with_borrow(Clone::clone),
        );
        let named = [
            ("main", short.clone()),
            ("log", super::beside(&short, "-wal")),
            ("next main", next.clone()),
            ("next log", super::beside(&next, "-wal")),
        ];
        let entry = |found: fs::Metadata| (found.dev(), found.ino());
        let held = entry(file.metadata().expect("a held file"));
        let stands = |path: &Path| fs::symlink_metadata(path).is_ok_and(|one| entry(one) == held);
        let found = named.iter().find(|(_, path)| stands(path));
        found.expect("a file of the two stores").0
    }

    #[cfg(all(feature = "host-os", target_os = "linux"))]
    #[test]
    fn slices_run_the_host_s_call_on_the_store_s_descriptor_until_the_word_is_cleared() {
        use std::os::unix::fs::FileExt as _;
        use tod_core::ports::blob_store::BlobStore as _;
        use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

        let case = scratch("sliced");
        let data = case.path().join("data");
        let stores = super::create(&data).expect("the stores");
        let scope = ScopeId::mint(Timestamp::from_millis(7), 677).expect("a scope");
        let compartment = CompartmentId::of(scope);
        let long = vec![7; 2_200_000];
        stores.blobs.put(compartment, &long).expect("a long put");
        let index = data.join(BLOBS).join(format!("{scope}.db-shm"));
        let index = File::open(index).expect("the live index");
        let word = || {
            let mut word = [0; 4];
            index.read_exact_at(&mut word, 132).expect("the word");
            u32::from_ne_bytes(word)
        };
        assert_eq!(word(), 1, "a copy stands unsynced");
        let mut rows = vec![long];
        while word() == 1 {
            let n = rows.len();
            assert!(n < 64, "the round ends");
            let row = n.to_be_bytes().to_vec();
            let stored = stores.blobs.put(compartment, &row);
            assert!(stored.is_ok(), "slice {n}: {stored:?}");
            rows.push(row);
        }
        assert_eq!(stores.blobs.fault(), None);
        let read = stores.blobs.get(compartment, &ContentHash::of(&rows[0]));
        assert!(read.is_ok_and(|read| read.as_ref() == rows.first()));
        drop(stores);
        drop(index);
        let stores = super::open(&data).expect("the stores open again");
        for row in rows {
            let read = stores.blobs.get(compartment, &ContentHash::of(&row));
            assert!(read == Ok(Some(row)), "a payload behind the close");
        }
        drop(stores);
        case.remove_stores(&data, &[compartment])
            .expect("the stores are removed");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case's directory is removed");
    }

    #[test]
    fn a_log_of_one_byte_is_leased_and_a_store_whose_log_is_absent_or_empty_opens_no_file() {
        let case = scratch("short-logs");
        let [absent, empty, short, next] =
            ["a.db", "b.db", "c.db", "d.db"].map(|name| case.path().join(name));
        let log = |main: &Path| super::beside(main, "-wal");
        for main in [&absent, &empty, &short, &next] {
            fs::write(main, "").expect("a main file");
        }
        fs::write(log(&empty), "").expect("a log that holds no byte");
        fs::write(log(&next), "z").expect("a log of another byte");
        SHORT.set(short.clone());
        NEXT.set(next.clone());
        let index = super::beside(&short, "-shm");
        let sole: fn(&Path) -> std::io::Result<Option<File>> = |path| {
            called(format!("sole {}", path.display()));
            File::open(path).map(Some)
        };
        let leased: fn(&File) -> std::io::Result<bool> = |file| {
            let index = SHORT.with_borrow(|main| super::beside(main, "-shm"));
            let length = fs::metadata(index).map_or(0, |found| found.len());
            called(format!("leased {} {length}", part(file)));
            Ok(PLAN.get().lost != Some(part(file)))
        };
        let advise: fn(&File) -> std::io::Result<bool> = |file| {
            let call = format!("advise {}", part(file));
            planned(&call);
            match PLAN.get().failed_at == Some(&call) {
                true => Err(ErrorKind::TimedOut.into()),
                false => Ok(true),
            }
        };
        let read: fn(&File, &File, &Path) -> Option<HeldRead> = |main, log, path| {
            let mut plan = PLAN.get();
            let of_short = SHORT.with_borrow(|short| path == short);
            let parts = match of_short {
                true => ["main", "log"],
                false => ["next main", "next log"],
            };
            assert_eq!([part(main), part(log)], parts, "{path:?}");
            if of_short {
                planned("read");
                let [word, next] = plan.words;
                plan.words = [next, None];
                PLAN.set(plan);
                return Some(word.map_or(Silent, Mismatch));
            }
            called("read the next".to_owned());
            Some(Silent)
        };
        let lock: fn(&File) -> std::io::Result<()> = |file| {
            let index = SHORT.with_borrow(|main| super::beside(main, "-shm"));
            let named = fs::metadata(index).expect("the index");
            let found = file.metadata().expect("the locked file");
            assert_eq!((found.dev(), found.ino()), (named.dev(), named.ino()));
            called(format!("lock index {}", found.len()));
            Ok(())
        };
        let taken = || std::mem::take(&mut *CALLS.lock().expect("the list of calls"));
        let step = |mains: &[PathBuf], plan: Plan| {
            fs::write(log(&short), "x").expect("a log of one byte");
            PLAN.set(plan);
            let answer = super::drop_logs(mains, sole, advise, leased, read, lock);
            (answer, taken())
        };
        let soles = |main: &Path| [main, &log(main)].map(|file| format!("sole {}", file.display()));
        let behind = |calls: &[&str]| -> Vec<String> {
            let calls = calls.iter().map(|call| (*call).to_owned());
            soles(&short).into_iter().chain(calls).collect()
        };
        let backs = ["leased main 200", "leased log 200"];
        let turn = [&backs[..], &["advise main", "advise log", "read"]].concat();
        let read_twice = [&["read"][..], &turn].concat();
        let one = std::slice::from_ref(&short);

        fs::write(&index, [7; 200]).expect("an index");
        let (answer, calls) = step(
            &[absent.clone(), empty.clone(), short.clone()],
            Plan::default(),
        );
        assert_eq!(answer, Ok(()));
        assert_eq!(calls, behind(&[&read_twice[..], &backs].concat()));

        let second = |word| Plan {
            words: [None, Some(word)],
            ..Plan::default()
        };
        for word in ["cover", "tail", "rows"] {
            let (answer, calls) = step(one, second(word));
            assert_eq!(answer, Ok(()), "{word} behind the advices");
            assert_eq!(calls, behind(&[&read_twice[..], &backs].concat()), "{word}");
        }
        let kept = |leg: &str| {
            let length = fs::metadata(&index).expect("the index").len();
            assert_eq!(length, 200, "{leg}: the index keeps its bytes");
            fs::write(&index, [7; 200]).expect("an index for the next leg");
        };
        kept("another word than index");

        for word in ["cover", "index", "tail", "rows"] {
            let plan = Plan {
                words: [Some(word), None],
                ..Plan::default()
            };
            let (answer, calls) = step(&[next.clone(), short.clone()], plan);
            assert_eq!(answer, Err(Error::Told(short.clone(), word)));
            let soles = [soles(&next), soles(&short)].concat();
            let reads = ["read the next", "read"].map(str::to_owned);
            let every = [&soles[..], &reads[..]].concat();
            assert_eq!(calls, every, "{word}: each store is read, none is advised");
            kept(word);
        }

        for (call, count) in [("advise main", 4), ("advise log", 5)] {
            let plan = Plan {
                failed_at: Some(call),
                ..second("index")
            };
            let (answer, calls) = step(one, plan);
            let failed = Error::Log(short.clone(), ErrorKind::TimedOut);
            assert_eq!(answer, Err(failed), "{call}");
            assert_eq!(calls, behind(&read_twice[..count]), "no call behind it");
            kept(call);
        }

        for changed_at in ["advise log", "read"] {
            let plan = Plan {
                changed_at: Some(changed_at),
                ..second("index")
            };
            let (answer, calls) = step(one, plan);
            assert_eq!(answer, Err(Error::Moved(short.clone())), "{changed_at}");
            assert_eq!(
                calls,
                behind(&read_twice),
                "{changed_at}: no later read back"
            );
            kept(changed_at);
        }

        for (part, count) in [("main", 1), ("log", 2)] {
            let lost = Plan {
                lost: Some(part),
                ..second("index")
            };
            let (answer, calls) = step(one, lost);
            assert_eq!(answer, Err(Error::Held(short.clone())), "{part}: lost");
            assert_eq!(calls, behind(&read_twice[..=count]), "{part}: no advice");
            kept("a lost lease");
            let mains = [next.clone(), short.clone()];
            let (answer, _) = step(&mains, lost);
            assert_eq!(answer, Err(Error::Held(short.clone())), "{part}: of two");
            kept("a lost lease of the second store");
        }

        fs::set_permissions(&index, Permissions::from_mode(0o400)).expect("no write bit");
        let bound = File::options().write(true).open(&index).is_err();
        let (answer, calls) = step(one, second("index"));
        fs::set_permissions(&index, Permissions::from_mode(0o600)).expect("the write bit");
        if bound {
            let uncut = Error::Uncut(short.clone(), ErrorKind::PermissionDenied);
            assert_eq!(answer, Err(uncut));
            assert_eq!(calls, behind(&[&read_twice[..], &backs].concat()));
            kept("a failed cut");
        } else {
            eprintln!("passed over: a failed cut: this process writes a file of mode 0400");
            fs::write(&index, [7; 200]).expect("an index");
        }

        let (answer, calls) = step(one, second("index"));
        assert_eq!(answer, Ok(()), "a lost pass over a log that held");
        let cut = ["leased main 3", "leased log 3"];
        let locked = [&backs[..], &["lock index 200"]].concat();
        assert_eq!(calls, behind(&[&read_twice[..], &locked, &cut].concat()));
        assert_eq!(fs::read(&index).expect("the index"), [7; 3]);

        let of_short = [&turn[..], &locked].concat();
        let of_next = ["advise next main", "advise next log", "read the next"];
        let next_cut = ["leased next main 3", "leased next log 3"];
        let next_backs = ["leased next main 200", "leased next log 200"];
        let turns = [
            (
                [&short, &next],
                [
                    &["read", "read the next"][..],
                    &of_short,
                    &next_cut,
                    &of_next,
                ],
                [cut, next_cut],
            ),
            (
                [&next, &short],
                [
                    &["read the next", "read"][..],
                    &next_backs,
                    &of_next,
                    &of_short,
                ],
                [next_cut, cut],
            ),
        ];
        for (mains, turns, backs) in turns {
            fs::write(&index, [7; 200]).expect("an index");
            let (answer, calls) = step(&mains.map(Clone::clone), second("index"));
            assert_eq!(answer, Ok(()), "{mains:?}: two held stores");
            let calls_of = [turns.concat(), backs.concat()].concat();
            let calls_of = calls_of.into_iter().map(str::to_owned);
            let soles = mains.into_iter().flat_map(|main| soles(main));
            let every: Vec<String> = soles.chain(calls_of).collect();
            assert_eq!(calls, every, "{mains:?}: each store in its turn");
        }

        let failed = Error::Log(next.clone(), ErrorKind::TimedOut);
        let lost = Error::Held(next.clone());
        for (failed_at, lost_part, ended, last) in [
            (Some("advise next main"), None, failed, "advise next main"),
            (None, Some("next main"), lost, "leased next main 3"),
        ] {
            fs::write(&index, [7; 200]).expect("an index");
            let plan = Plan {
                failed_at,
                lost: lost_part,
                ..second("index")
            };
            let (answer, calls) = step(&[short.clone(), next.clone()], plan);
            assert_eq!(answer, Err(ended), "{last}: behind the cut of a store");
            assert_eq!(calls.last().map(String::as_str), Some(last));
            assert_eq!(fs::read(&index).expect("the index"), [7; 3], "{last}");
        }

        let other = case.path().join("other");
        let left = |leg: &str, length: u64| {
            let (answer, _) = step(one, second("index"));
            assert_eq!(answer, Ok(()), "{leg}");
            let found = fs::metadata(&index).map(|found| found.len()).ok();
            assert_eq!(found, Some(length).filter(|length| *length > 0), "{leg}");
        };
        fs::write(&index, [7; 3]).expect("an index of three bytes");
        left("an index of three bytes", 3);
        fs::write(&index, [7; 2]).expect("a short index");
        left("an index of two bytes", 2);
        fs::remove_file(&index).expect("the index is removed");
        left("no index", 0);
        fs::write(&other, [7; 200]).expect("another file");
        symlink(&other, &index).expect("a link at the index's name");
        left("a link", 200);
        fs::remove_file(&index).expect("the link is removed");
        fs::hard_link(&other, &index).expect("a second name");
        left("an index of two links", 200);
        fs::remove_file(&index).expect("the second name is removed");
        fs::create_dir(&index).expect("a directory at the index's name");
        let (answer, _) = step(one, second("index"));
        assert_eq!(answer, Ok(()), "a directory");
        fs::remove_dir(&index).expect("the directory is removed");

        PLAN.set(second("index"));
        let unread = std::io::Error::from_raw_os_error(9);
        let answer = super::drop_logs(
            one,
            |path| {
                called(format!("sole {}", path.display()));
                File::options().write(true).open(path).map(Some)
            },
            advise,
            leased,
            read,
            lock,
        );
        assert_eq!(answer, Err(Error::Log(short.clone(), unread.kind())));
        assert_eq!(taken(), behind(&[]), "no read of the pair and no advice");

        let logs = [log(&empty), log(&short), log(&next)];
        let files = [&logs[..], &[absent, empty, short, next, other]].concat();
        case.remove(&files, &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_cut_writes_the_index_that_it_looked_at_and_no_other_entry_at_its_name() {
        let case = scratch("cut-names");
        let [index, moved, other] = ["a-shm", "moved", "other"].map(|name| case.path().join(name));
        fs::write(&index, [7; 200]).expect("an index");
        fs::write(&other, [8; 200]).expect("another file");
        let named = fs::symlink_metadata(&index).expect("the look at the index");
        let cut = || super::cut_named(&index, &named, |_| Ok(())).map_err(|error| error.kind());
        let whole = |leg: &str| {
            assert_eq!(fs::read(&moved).expect("the index"), [7; 200], "{leg}");
            assert_eq!(fs::read(&other).expect("the other"), [8; 200], "{leg}");
        };
        fs::rename(&index, &moved).expect("the index leaves its name");
        for target in [&moved, &other] {
            symlink(target, &index).expect("a link at the index's name");
            assert!(cut().is_err(), "a link to {target:?}");
            whole("a link");
            fs::remove_file(&index).expect("the link is removed");
        }
        fs::rename(&other, &index).expect("the other file at the index's name");
        assert_eq!(cut(), Err(ErrorKind::NotFound), "another file");
        fs::rename(&index, &other).expect("the other file leaves");
        whole("another file");
        let made = std::process::Command::new("mkfifo").arg(&index).status();
        assert!(made.expect("mkfifo runs").success(), "a named pipe");
        assert!(cut().is_err(), "a pipe with no reader");
        fs::remove_file(&index).expect("the pipe is removed");
        fs::hard_link(&moved, &index).expect("a second name");
        assert_eq!(cut(), Ok(()), "a second link behind the look");
        whole("a second link behind the look");
        fs::remove_file(&moved).expect("the second name is removed");
        fs::write(&index, [7; 2]).expect("a shorter index");
        assert_eq!(cut(), Ok(()), "a shorter index behind the look");
        assert_eq!(fs::read(&index).expect("the index"), [7; 2]);
        fs::write(&index, [7; 200]).expect("the index at its length");
        assert_eq!(cut(), Ok(()), "the index that was looked at");
        assert_eq!(fs::read(&index).expect("the index"), [7; 3]);
        let short = fs::symlink_metadata(&index).expect("the look at three bytes");
        fs::remove_file(&index).expect("the index leaves its name");
        let unopened = super::cut_named(&index, &short, |file| panic!("a lock of {file:?}"));
        let unopened = unopened.map_err(|error| error.kind());
        assert_eq!(unopened, Ok(()), "an index of three bytes is not opened");
        fs::write(&index, [7; 3]).expect("an index for the removal");
        case.remove(&[index, other], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_cut_takes_no_lock_on_another_file_at_the_index_s_name_or_on_an_index_that_it_leaves() {
        let case = scratch("cut-locks");
        let [index, moved, other] = ["a-shm", "moved", "other"].map(|name| case.path().join(name));
        fs::write(&index, [7; 200]).expect("an index");
        fs::write(&other, [8; 200]).expect("another file");
        let named = fs::symlink_metadata(&index).expect("the look at the index");
        let cut = || {
            let cut = super::cut_named(&index, &named, |file| panic!("a lock of {file:?}"));
            cut.map_err(|error| error.kind())
        };
        fs::rename(&index, &moved).expect("the index leaves its name");
        fs::rename(&other, &index).expect("the other file at the index's name");
        assert_eq!(cut(), Err(ErrorKind::NotFound), "another file");
        fs::rename(&index, &other).expect("the other file leaves");
        fs::hard_link(&moved, &index).expect("a second name");
        assert_eq!(cut(), Ok(()), "a second link behind the look");
        fs::remove_file(&moved).expect("the second name is removed");
        fs::write(&index, [7; 2]).expect("a shorter index");
        assert_eq!(cut(), Ok(()), "a shorter index behind the look");
        assert_eq!(fs::read(&index).expect("the index"), [7; 2]);
        assert_eq!(fs::read(&other).expect("the other"), [8; 200]);
        case.remove(&[index, other], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_cut_locks_the_one_descriptor_that_the_process_holds_on_the_index() {
        let case = scratch("cut-descriptor");
        let index = case.path().join("a-shm");
        fs::write(&index, [7; 200]).expect("an index");
        let named = fs::symlink_metadata(&index).expect("the look at the index");
        let cut = super::cut_named(&index, &named, |file| {
            use std::os::fd::AsRawFd;
            let locked = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
            let table = fs::read_dir("/proc/self/fd")?;
            let held = table.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
            let held = held.filter(|path| *path == locked).count();
            assert_eq!(held, 1, "descriptors of this process on {locked:?}");
            assert!(locked.ends_with("a-shm"), "{locked:?}");
            Ok(())
        });
        assert_eq!(cut.map_err(|error| error.kind()), Ok(()));
        assert_eq!(fs::read(&index).expect("the index"), [7; 3]);
        case.remove(&[index], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn a_digest_tells_a_change_of_either_end_of_a_log_of_two_pieces() {
        let case = scratch("digest");
        let log = case.path().join("a.db-wal");
        let digest = |bytes: &[u8]| {
            fs::write(&log, bytes).expect("a log");
            super::digest(&File::open(&log).expect("the log opens")).expect("a digest")
        };
        let mut bytes = vec![7; super::PIECE + 5];
        let first = digest(&bytes);
        assert_eq!(digest(&bytes), first, "the same bytes");
        for at in [0, super::PIECE, super::PIECE + 4] {
            bytes[at] = 8;
            assert_ne!(digest(&bytes), first, "byte {at}");
            bytes[at] = 7;
        }
        case.remove(&[log], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    type Member = fn(&File, u64, u64) -> std::io::Result<u64>;

    thread_local! {
        static RANGES: std::cell::RefCell<Vec<(u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn ranged(_: &File, offset: u64, length: u64) -> std::io::Result<u64> {
        assert_eq!((offset % 4_096, length % 4_096), (0, 0), "whole blocks");
        let blocks = (offset / 4_096, (offset + length) / 4_096 - 1);
        RANGES.with_borrow_mut(|ranges| ranges.push(blocks));
        Ok(length)
    }

    fn header(page_size: u32) -> Vec<u8> {
        let mut header = vec![9; 32];
        header[8..12].copy_from_slice(&page_size.to_be_bytes());
        header[16..24].copy_from_slice(&[7; 8]);
        header
    }

    fn frame(page: u32, salts: [u8; 8]) -> Vec<u8> {
        let mut frame = vec![5; 536];
        frame[..4].copy_from_slice(&page.to_be_bytes());
        frame[8..16].copy_from_slice(&salts);
        frame
    }

    #[test]
    fn the_read_back_takes_the_runs_of_the_blocks_that_the_frames_of_the_header_s_salts_name() {
        let case = scratch("named-blocks");
        let [absent, main] = ["absent.db", "a.db"].map(|name| case.path().join(name));
        let log = super::beside(&main, "-wal");
        let file = File::create(&main).expect("a main file");
        let blocks = |count: u64, bytes| file.set_len(count * 4_096 + bytes);
        blocks(100, 1).expect("100 blocks and one byte");
        let (first, last) = (|block: u32| block * 8 + 1, |block: u32| block * 8 + 8);
        let laid = |page_size, pages: &[u32]| {
            let frames = pages.iter().flat_map(|page| frame(*page, [7; 8]));
            header(page_size).into_iter().chain(frames).collect()
        };
        let read = |mains: &[PathBuf], member: Member| {
            super::read_named_blocks(mains, member);
            RANGES.take()
        };
        let named = [
            last(40),
            last(3),
            first(4),
            last(21),
            first(57),
            0,
            first(101),
            first(58),
            first(100),
            last(3),
        ];
        let ended = |mut log: Vec<u8>, salts| {
            log.extend([frame(first(30), salts), frame(first(90), [7; 8])].concat());
            log
        };
        let mixed = ended(laid(512, &named), [8, 7, 7, 7, 7, 7, 7, 7]);
        let other_salt = ended(laid(512, &[last(3)]), [7, 7, 7, 7, 7, 7, 7, 8]);
        let falling: Vec<u32> = (0..101).rev().map(last).collect();
        let mut long = vec![0; 1_999];
        long[0] = first(3);
        long.push(first(90));
        let mut stopped: Vec<u8> = laid(512, &long);
        stopped[32 + 536 + 8] = 8;
        let apart = [first(3), first(21)];
        let mut cut: Vec<u8> = laid(512, &apart);
        cut.pop();
        for (leg, bytes, runs) in [
            ("a gap of 17", laid(512, &apart), &[(3, 3), (21, 21)][..]),
            ("every block", laid(512, &falling), &[(0, 100)]),
            ("2,000 frames", laid(512, &long), &[(3, 3), (90, 90)]),
            ("other salts ahead of a second piece", stopped, &[(3, 3)]),
            ("a cut frame", cut, &[(3, 3)]),
            ("a page of 4,096 bytes", laid(4_096, &apart), &[]),
            ("31 bytes", header(512)[..31].to_vec(), &[]),
            ("another second salt", other_salt, &[(3, 3)]),
        ] {
            fs::write(&log, bytes).expect("a log");
            let mains = [absent.clone(), main.clone()];
            assert_eq!(read(&mains, ranged), runs, "{leg}");
        }
        fs::write(&log, mixed).expect("a mixed log");
        let runs = [(3, 21), (40, 58), (100, 100)];
        assert_eq!(read(&[absent, main.clone()], ranged), runs, "a mixed log");
        let second = case.path().join("b.db");
        let second_log = super::beside(&second, "-wal");
        fs::write(&second, [0; 4_096]).expect("a second main file");
        fs::write(&second_log, laid(512, &[first(0)])).expect("a second log");
        let both = read(&[main.clone(), second.clone()], ranged);
        assert_eq!(both, [&runs[..], &[(0, 0)]].concat(), "two stores");
        let failing: Member = |file, offset, length| {
            ranged(file, offset, length)?;
            Err(ErrorKind::Other.into())
        };
        let once_each = read(&[main.clone(), main.clone()], failing);
        assert_eq!(once_each, [(3, 21), (3, 21)], "one call a store");
        blocks(100, 0).expect("100 blocks");
        let one = std::slice::from_ref(&main);
        let runs = [(3, 21), (40, 58)];
        assert_eq!(read(one, ranged), runs, "a block at the end is left");
        let aside = case.path().join("aside");
        for name in [&log, &main] {
            fs::rename(name, &aside).expect("the file leaves its name");
            assert_eq!(read(one, ranged), [], "no file at {name:?}");
            symlink(&aside, name).expect("a link at the file's name");
            if super::READ_FLAGS != 0 {
                assert_eq!(read(one, ranged), [], "a link at {name:?}");
            }
            fs::remove_file(name).expect("the link is removed");
            let made = std::process::Command::new("mkfifo").arg(name).status();
            assert!(made.expect("mkfifo runs").success(), "a named pipe");
            if super::READ_FLAGS != 0 {
                assert_eq!(read(one, ranged), [], "a pipe at {name:?}");
            }
            fs::remove_file(name).expect("the pipe is removed");
            fs::rename(&aside, name).expect("the file is put back");
        }
        assert_eq!(read(one, ranged), runs, "both files at their names");
        let files = [log, main, second_log, second];
        case.remove(&files, &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_read_back_opens_both_files_for_reading_alone_and_goes_on_behind_a_store_with_no_log() {
        let case = scratch("named-blocks-opens");
        let names = ["bare.db", "a.db", "link.db"];
        let [bare, main, link] = names.map(|name| case.path().join(name));
        let [log, link_log] = [&main, &link].map(|main| super::beside(main, "-wal"));
        for file in [&bare, &main] {
            let file = File::create(file).expect("a main file");
            file.set_len(8 * 4_096).expect("8 blocks");
        }
        let frames = [1, 41].map(|page| frame(page, [7; 8])).concat();
        let bytes = [header(512), frames].concat();
        fs::write(&log, &bytes).expect("a log");
        let read = |mains: &[PathBuf]| {
            super::read_named_blocks(mains, ranged);
            RANGES.take()
        };
        let behind = read(&[bare.clone(), main.clone()]);
        assert_eq!(behind, [(0, 5)], "the store behind one with no log");
        let modes = |mode| {
            for file in [&main, &log] {
                fs::set_permissions(file, Permissions::from_mode(mode)).expect("the mode");
            }
        };
        modes(0o400);
        let one = std::slice::from_ref(&main);
        assert_eq!(read(one), [(0, 5)], "two files that admit no write");
        modes(0o600);
        symlink(&main, &link).expect("a link at a main file's name");
        fs::write(&link_log, &bytes).expect("a log beside the link");
        if super::READ_FLAGS != 0 {
            let linked = read(std::slice::from_ref(&link));
            assert_eq!(linked, [], "a linked main file");
        }
        let files = [bare, log, link_log, link, main];
        case.remove(&files, &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_read_back_goes_on_behind_a_store_whose_log_is_shorter_than_its_header() {
        let case = scratch("named-blocks-short-log");
        let [short, main] = ["a.db", "b.db"].map(|name| case.path().join(name));
        let [short_log, log] = [&short, &main].map(|main| super::beside(main, "-wal"));
        for file in [&short, &main] {
            let file = File::create(file).expect("a main file");
            file.set_len(8 * 4_096).expect("8 blocks");
        }
        fs::write(&short_log, &header(512)[..31]).expect("a log of 31 bytes");
        let bytes = [header(512), frame(1, [7; 8])].concat();
        fs::write(&log, bytes).expect("a log of one frame");
        super::read_named_blocks(&[short.clone(), main.clone()], ranged);
        assert_eq!(RANGES.take(), [(0, 0)], "the store behind the short log");
        let files = [short_log, log, short, main];
        case.remove(&files, &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_read_back_hands_on_the_pieces_of_a_compartments_long_log_and_reads_every_other_store() {
        let case = scratch("named-blocks-long");
        let compartment = "0".repeat(32) + ".db";
        let mut files = Vec::new();
        for (name, frames, handed) in [
            (compartment.as_str(), 4_096, true),
            (&"1".repeat(32), 4_096, false),
            (compartment.as_str(), 4_095, false),
            ("store.db", 4_096, false),
        ] {
            let main = case.path().join(name);
            let log = super::beside(&main, "-wal");
            let file = File::create(&main).expect("a main file");
            file.set_len(100 * 4_096).expect("100 blocks");
            let pages = [30, 33, 60, 70].map(|block| 8 * block + 1).into_iter();
            let pages = pages.cycle().take(frames);
            let frames = pages.flat_map(|page| frame(page, [7; 8]));
            let bytes: Vec<u8> = header(512).into_iter().chain(frames).collect();
            fs::write(&log, bytes).expect("a log");
            let left = super::read_named_blocks(std::slice::from_ref(&main), ranged);
            let pieces = [30..34, 60..61, 70..71].map(|run| run.start * 4_096..run.end * 4_096);
            let expected = [(main.clone(), pieces.to_vec())];
            assert_eq!(left, expected[..usize::from(handed)], "{name}");
            let read = [(30, 33), (60, 70)];
            assert_eq!(RANGES.take(), read[usize::from(handed) * 2..], "{name}");
            files.extend([log, main]);
        }
        case.remove(&files, &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_read_back_lays_a_page_whose_first_byte_stands_at_four_gibibytes_to_its_own_block() {
        let case = scratch("named-blocks-far-page");
        let main = case.path().join("a.db");
        let log = super::beside(&main, "-wal");
        let file = File::create(&main).expect("a main file");
        let far = 1 << 20;
        let sparse = file.set_len((far + 1) * 4_096);
        sparse.expect("a sparse file of 4 GiB and one block");
        let bytes = [header(512), frame((1 << 23) + 1, [7; 8])].concat();
        fs::write(&log, bytes).expect("a log of one frame");
        super::read_named_blocks(std::slice::from_ref(&main), ranged);
        assert_eq!(RANGES.take(), [(far, far)], "the block at 4 GiB");
        case.remove(&[log, main], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_step_lists_each_advised_store_and_none_where_one_file_proves_nothing() {
        let case = scratch("advised-list");
        let mains = ["a.db", "b.db"].map(|name| case.path().join(name));
        let logs = mains.each_ref().map(|main| super::beside(main, "-wal"));
        for file in mains.iter().chain(&logs) {
            fs::write(file, "x").expect("a file of one byte");
        }
        let listed = |sole| {
            let (advise, leased) = (|_: &File| Ok(true), |_: &File| Ok(true));
            let read = |_: &File, _: &File, _: &Path| Some(Silent);
            super::drop_logs_advised(&mains, sole, advise, leased, read, |_| Ok(()), |_| None)
        };
        assert_eq!(
            listed(|path| File::open(path).map(Some)),
            Ok(mains.to_vec())
        );
        let unproven = listed(|path| match path.ends_with("b.db-wal") {
            true => Ok(None),
            false => File::open(path).map(Some),
        });
        assert_eq!(unproven, Ok(Vec::new()), "the last log proves nothing");
        for held in [1, 0] {
            fs::write(&logs[held], "").expect("a log of no byte");
            let found = listed(|path| File::open(path).map(Some));
            assert_eq!(found, Ok(mains[..held].to_vec()), "{held} held stores");
        }
        case.remove(&[mains, logs].concat(), &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    thread_local! {
        static READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn an_index_of_three_bytes_without_a_write_bit_is_left_and_the_step_ends_whole() {
        let case = scratch("unwritable-index");
        let main = case.path().join("a.db");
        let [log, index] = ["-wal", "-shm"].map(|end| super::beside(&main, end));
        fs::write(&main, "").expect("a main file");
        fs::write(&log, "x").expect("a log of one byte");
        fs::write(&index, [7; 3]).expect("an index of three bytes");
        fs::set_permissions(&index, Permissions::from_mode(0o400)).expect("no write bit");
        let bound = File::options().write(true).open(&index).is_err();
        let answer = super::drop_logs(
            std::slice::from_ref(&main),
            |path| File::open(path).map(Some),
            |_| Ok(true),
            |_| Ok(true),
            |_, _, _| {
                READS.set(READS.get() + 1);
                index_read(READS.get() == 2)
            },
            |file| panic!("a lock of {file:?}"),
        );
        assert_eq!(READS.get(), 2, "one read ahead of the advices, one behind");
        if bound {
            assert_eq!(answer, Ok(()), "the step opens no index of three bytes");
        } else {
            eprintln!("passed over: this process writes a file of mode 0400");
        }
        assert_eq!(fs::read(&index).expect("the index"), [7; 3]);
        case.remove(&[log, index, main], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    thread_local! {
        static STEPS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn stepped(call: &str, file: &File) {
        STEPS.with_borrow_mut(|steps| steps.push(format!("{call} {}", part(file))));
    }

    #[test]
    fn a_first_read_that_could_not_judge_a_pair_earns_no_read_back_ahead_of_a_cut_and_no_cut() {
        let case = scratch("unjudged-pair");
        let [unjudged, judged] = ["a.db", "b.db"].map(|name| case.path().join(name));
        let files = |main: &Path| ["", "-wal", "-shm"].map(|end| super::beside(main, end));
        for main in [&unjudged, &judged] {
            let [main, log, index] = files(main);
            fs::write(main, "").expect("a main file");
            fs::write(log, "x").expect("a log of one byte");
            fs::write(index, [7; 200]).expect("an index");
        }
        SHORT.set(unjudged.clone());
        NEXT.set(judged.clone());
        let answer = super::drop_logs(
            &[unjudged.clone(), judged.clone()],
            |path| File::open(path).map(Some),
            |file| {
                stepped("advise", file);
                Ok(true)
            },
            |file| {
                stepped("leased", file);
                Ok(true)
            },
            |main, _, _| {
                let advice = format!("advise {}", part(main));
                let behind = STEPS.with_borrow(|steps| steps.contains(&advice));
                stepped("read", main);
                match (behind, part(main)) {
                    (true, _) => Some(Mismatch("index")),
                    (false, "main") => None,
                    (false, _) => Some(Silent),
                }
            },
            |_| Ok(()),
        );
        assert_eq!(answer, Ok(()));
        let index = |main: &Path| fs::read(super::beside(main, "-shm")).expect("the index");
        assert_eq!(index(&unjudged), [7; 200], "the store that no read judged");
        assert_eq!(
            index(&judged),
            [7; 3],
            "the store that a read judged silent"
        );
        let steps = [
            &["read main", "read next main"][..],
            &["leased main", "leased log"],
            &["advise main", "advise log", "read main"],
            &["leased next main", "leased next log"],
            &["advise next main", "advise next log", "read next main"],
            &["leased next main", "leased next log"],
            &["leased main", "leased log"],
            &["leased next main", "leased next log"],
        ];
        assert_eq!(STEPS.take(), steps.concat());

        let moved = super::drop_logs(
            std::slice::from_ref(&unjudged),
            |path| File::open(path).map(Some),
            |_| Ok(true),
            |file| {
                stepped("leased", file);
                Ok(true)
            },
            |_, _, path| {
                let log = super::beside(path, "-wal");
                let first = fs::read(&log).expect("the log") == b"x";
                fs::write(&log, "y").expect("another byte in the log");
                (!first).then_some(Mismatch("index"))
            },
            |file| panic!("a lock of {file:?}"),
        );
        assert_eq!(moved, Err(Error::Moved(unjudged.clone())));
        assert_eq!(STEPS.take(), ["leased main", "leased log"]);
        assert_eq!(index(&unjudged), [7; 200], "a log that moved");

        fs::write(super::beside(&judged, "-shm"), [7; 200]).expect("an index");
        let unread = super::drop_logs(
            std::slice::from_ref(&judged),
            |path| File::open(path).map(Some),
            |_| Ok(true),
            |file| {
                stepped("leased", file);
                Ok(true)
            },
            |main, _, _| {
                let first = STEPS.with_borrow(Vec::is_empty);
                stepped("read", main);
                first.then_some(Silent)
            },
            |file| panic!("a lock of {file:?}"),
        );
        assert_eq!(unread, Ok(()), "a second read that could not judge");
        let read = ["read next main"];
        let backs = ["leased next main", "leased next log"];
        let steps = [&read[..], &backs, &read, &backs].concat();
        assert_eq!(STEPS.take(), steps);
        assert_eq!(index(&judged), [7; 200], "no cut at such a read");
        case.remove(
            &[files(&unjudged), files(&judged)].concat(),
            &[case.path().to_path_buf()],
        )
        .expect("the case's names are removed");
    }

    thread_local! {
        static LOST: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    }

    #[test]
    fn a_lease_lost_behind_the_advices_or_a_lock_that_fails_ends_the_step_ahead_of_the_cut() {
        let case = scratch("late-lease");
        let main = case.path().join("a.db");
        let [log, index] = ["-wal", "-shm"].map(|end| super::beside(&main, end));
        fs::write(&main, "").expect("a main file");
        fs::write(&log, "x").expect("a log of one byte");
        fs::write(&index, [7; 200]).expect("an index");
        SHORT.set(main.clone());
        let backs = ["leased main", "leased log"];
        let held = Error::Held(main.clone());
        let uncut = Error::Uncut(main.clone(), ErrorKind::TimedOut);
        for (lost, ends, ended) in [
            ("main", &["leased main"][..], held.clone()),
            ("log", &backs, held),
            ("lock", &["leased main", "leased log", "lock 200"], uncut),
        ] {
            LOST.set(lost);
            let answer = super::drop_logs(
                std::slice::from_ref(&main),
                |path| File::open(path).map(Some),
                |file| {
                    stepped("advise", file);
                    Ok(true)
                },
                |file| {
                    let advised =
                        STEPS.with_borrow(|steps| steps.contains(&"advise log".to_owned()));
                    stepped("leased", file);
                    Ok(!advised || part(file) != LOST.get())
                },
                |main, _, _| {
                    let first = STEPS.with_borrow(Vec::is_empty);
                    stepped("read", main);
                    index_read(!first)
                },
                |file| {
                    let length = file.metadata().expect("the index").len();
                    STEPS.with_borrow_mut(|steps| steps.push(format!("lock {length}")));
                    Err(ErrorKind::TimedOut.into())
                },
            );
            assert_eq!(answer, Err(ended), "{lost}");
            let turn = ["advise main", "advise log", "read main"];
            let steps = [&["read main"][..], &backs, &turn, ends];
            assert_eq!(STEPS.take(), steps.concat(), "{lost}");
            assert_eq!(fs::read(&index).expect("the index"), [7; 200], "{lost}");
        }
        case.remove(&[log, index, main], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn a_short_index_behind_the_advices_is_refused_behind_the_read_back_and_only_where_judged() {
        let case = scratch("short-index");
        let main = case.path().join("a.db");
        let [log, index] = ["-wal", "-shm"].map(|end| super::beside(&main, end));
        fs::write(&main, "").expect("a main file");
        fs::write(&log, "x").expect("a log of one byte");
        fs::write(&index, [7; 200]).expect("an index");
        SHORT.set(main.clone());
        let backs = ["leased main", "leased log"];
        let held = Error::Held(main.clone());
        let told = Error::Told(main.clone(), "index");
        for (lost, ends, ended) in [
            ("main", &["leased main"][..], Err(held.clone())),
            ("log", &backs, Err(held)),
            ("", &backs, Err(told)),
            ("first read", &backs, Ok(())),
        ] {
            LOST.set(lost);
            let answer = super::drop_logs(
                std::slice::from_ref(&main),
                |path| File::open(path).map(Some),
                |file| {
                    stepped("advise", file);
                    Ok(true)
                },
                |file| {
                    let advised =
                        STEPS.with_borrow(|steps| steps.contains(&"advise log".to_owned()));
                    stepped("leased", file);
                    Ok(!advised || part(file) != LOST.get())
                },
                |main, _, _| {
                    let first = STEPS.with_borrow(Vec::is_empty);
                    stepped("read", main);
                    match (first, LOST.get()) {
                        (true, "first read") => None,
                        (true, _) => Some(Silent),
                        (false, _) => Some(HeldRead::ShortIndex),
                    }
                },
                |file| panic!("a lock of {file:?}"),
            );
            assert_eq!(answer, ended, "{lost}");
            let turn = ["advise main", "advise log", "read main"];
            let steps = [&["read main"][..], &backs, &turn, ends];
            assert_eq!(STEPS.take(), steps.concat(), "{lost}");
            assert_eq!(fs::read(&index).expect("the index"), [7; 200], "{lost}");
        }
        case.remove(&[log, index, main], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn a_look_at_the_index_that_fails_ends_the_step_for_any_user() {
        let case = scratch("uncut-look");
        let long = case.path().join("b".repeat(252));
        let log = case.path().join("a-wal");
        fs::write(&long, "").expect("a main file");
        fs::write(&log, "x").expect("a log of one byte");
        SHORT.set(log.clone());
        READS.set(0);
        let answer = super::drop_logs(
            std::slice::from_ref(&long),
            |path| {
                let is_log = path.to_string_lossy().ends_with("-wal");
                let log = SHORT.with_borrow(Clone::clone);
                File::open(if is_log { log.as_path() } else { path }).map(Some)
            },
            |_| Ok(true),
            |_| Ok(true),
            |_, _, _| {
                READS.set(READS.get() + 1);
                index_read(READS.get() == 2)
            },
            |file| panic!("a lock of {file:?}"),
        );
        assert_eq!(READS.get(), 2, "one read ahead of the advices, one behind");
        let uncut = Error::Uncut(long.clone(), ErrorKind::InvalidFilename);
        assert_eq!(answer, Err(uncut));
        case.remove(&[long, log], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn main_files_judges_ahead_of_its_listing_and_answers_the_compartments_by_name() {
        let case = scratch("mains-order");
        let root = case.path().to_path_buf();
        let (records, blobs) = (root.join(RECORDS), root.join(BLOBS));
        for dir in [&records, &blobs] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a store's directory");
        }
        let answer = |path: &Path| super::main_files(path).map_err(|error| error.kind());
        let name = |digit: &str| format!("{}.db", digit.repeat(32));
        let made = ["2", "0", "3", "1"].map(|digit| blobs.join(name(digit)));
        let others = [
            "LAYOUT".to_owned(),
            format!("{}-wal", name("0")),
            format!("{}-shm", name("0")),
            "stray.db".to_owned(),
        ]
        .map(|name| blobs.join(name));
        for file in made.iter().chain(&others) {
            fs::write(file, "").expect("a file under blobs");
        }
        let mut expected: Vec<PathBuf> = ["0", "1", "2", "3"]
            .map(|digit| blobs.join(name(digit)))
            .to_vec();
        expected.push(records.join(tod_store_sqlite::FILE_NAME));
        assert_eq!(answer(&root), Ok(expected), "four compartments");
        for file in made.iter().chain(&others) {
            fs::remove_file(file).expect("the file is removed");
        }
        fs::set_permissions(&blobs, Permissions::from_mode(0o300)).expect("no read bit");
        let unlisted = fs::read_dir(&blobs).map(drop).map_err(|error| error.kind());
        let unread = answer(&root);
        fs::set_permissions(&blobs, Permissions::from_mode(0o700)).expect("the owner's bits");
        if unlisted == Err(ErrorKind::PermissionDenied) {
            assert_eq!(
                unread,
                Err(ErrorKind::PermissionDenied),
                "a listing that fails"
            );
        } else {
            assert_eq!(
                unlisted,
                Ok(()),
                "the case's own listing of blobs at mode 0300"
            );
            eprintln!(
                "passed over: blobs at mode 0300: this process lists a directory of mode 0300"
            );
        }
        fs::remove_dir(&blobs).expect("the directory is removed");
        symlink(BLOBS, &blobs).expect("a link that leads to itself");
        assert_eq!(
            answer(&root),
            Err(ErrorKind::NotADirectory),
            "the stores ahead of the listing"
        );
        fs::set_permissions(&root, Permissions::from_mode(0o770)).expect("a group bit");
        assert_eq!(
            answer(&root),
            Err(ErrorKind::PermissionDenied),
            "the root ahead of the stores"
        );
        fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("the owner's bits");
        case.remove(&[blobs], &[records, root.clone()])
            .expect("the case's names are removed");
    }

    #[test]
    fn the_steps_refusals_name_the_main_file() {
        let main = Path::new("/root/records/store.db").to_path_buf();
        assert_eq!(
            Error::Held(main.clone()).to_string(),
            "no sole lease stood on /root/records/store.db or its log"
        );
        assert_eq!(
            Error::Log(main.clone(), ErrorKind::Other).to_string(),
            "the advice on the log of /root/records/store.db: other error"
        );
        assert_eq!(
            Error::Moved(main.clone()).to_string(),
            "the log of /root/records/store.db does not stand on the volume as this start first read it; \
             the volume lost writes, and events handled behind them may be absent from this volume; \
             lay the whole directory of one copy"
        );
        assert_eq!(
            Error::Uncut(main, ErrorKind::PermissionDenied).to_string(),
            "the cut of the index of /root/records/store.db: permission denied"
        );
    }

    #[test]
    fn a_newer_record_store_names_both_numbers_and_hands_on_no_source() {
        use std::error::Error as _;
        use tod_store_sqlite::OpenError::{NewerFormLevel, NewerLayout};

        let rows = [
            (
                Error::Records(NewerFormLevel { found: 3, known: 2 }),
                "the record store's form level 3 is newer than this binary's form level 2",
            ),
            (
                Error::Records(NewerLayout { found: 5, known: 4 }),
                "the record store's layout 5 is newer than this binary's layout 4",
            ),
        ];
        for (error, text) in rows {
            assert!(error.is_newer(), "{text}");
            assert_eq!(error.to_string(), text);
            assert!(error.source().is_none(), "{text}");
        }
        let others = [
            Error::Records(tod_store_sqlite::OpenError::PathExists),
            Error::Blobs(tod_blob_fs::OpenError::NewerLayout { found: 3 }),
        ];
        for error in others {
            assert!(!error.is_newer(), "{error:?}");
            assert!(error.source().is_some(), "{error:?}: the adapter's error");
        }
    }

    #[test]
    fn a_look_reads_the_inode_length_and_time_of_change_of_each_of_the_four_names() {
        let case = scratch("stamps");
        let main = case.path().join("store.db");
        let names = [
            "store.db",
            "store.db-wal",
            "store.db-shm",
            "store.db-journal",
        ];
        let names = names.map(|name| case.path().join(name));
        assert_eq!(stamps(&main).expect("four absent names"), [None; 4]);
        for (at, name) in names.iter().enumerate() {
            let file = File::create(name).expect("a file of the store");
            file.set_len(at as u64 + 1).expect("the file's length");
            file.set_modified(std::time::UNIX_EPOCH)
                .expect("an old time of write");
        }
        let made = names.each_ref().map(|name| {
            let found = fs::symlink_metadata(name).expect("the file's metadata");
            let [seconds, nanos] = [found.ctime(), found.ctime_nsec()];
            assert_ne!(found.mtime(), seconds, "the two times differ");
            Some((found.ino(), found.size(), seconds, nanos))
        });
        assert_eq!(stamps(&main).expect("four files"), made);
        let other = case.path().join("other");
        for (at, name) in names.iter().enumerate() {
            let read = || stamps(&main).expect("four files")[at].expect("a stamp");
            let first = read();
            let file = File::options().append(true).open(name);
            let longer = file.and_then(|mut file| file.write_all(b"x"));
            longer.expect("a byte more");
            let longer = read();
            assert_eq!((longer.0, longer.1), (first.0, first.1 + 1), "{name:?}");
            fs::copy(name, &other).expect("another file of the same length");
            fs::rename(&other, name).expect("the file is replaced");
            let replaced = read();
            assert_ne!(replaced.0, longer.0, "{name:?}");
            assert_eq!(replaced.1, longer.1, "{name:?}");
        }
        fs::remove_file(&names[1]).expect("the log goes");
        symlink("absent", &names[1]).expect("a link at the log's name");
        let linked = stamps(&main).expect("a link is no absent name");
        let link = fs::symlink_metadata(&names[1]).expect("the link's metadata");
        let own = (link.ino(), link.size(), link.ctime(), link.ctime_nsec());
        assert_eq!(linked[1], Some(own), "the link's own stamp");
        let beneath = stamps(&main.join("file")).map_err(|error| error.kind());
        assert_eq!(beneath, Err(ErrorKind::NotADirectory));
        case.remove(&names, &[case.path().to_path_buf()])
            .expect("the case's files and its directory go");
    }

    #[test]
    fn a_handle_opened_in_another_directory_reads_another_stamp_behind_equal_names() {
        let case = scratch("stamps-handle");
        let [records, other, aside] = ["records", "other", "aside"].map(|at| case.path().join(at));
        for dir in [&records, &other] {
            fs::create_dir(dir).expect("a directory of a store");
            fs::write(dir.join("store.db"), "one page").expect("a main file");
        }
        let main = records.join("store.db");
        let opened = || {
            let file = File::open(&main).and_then(|file| file.metadata());
            Some(stamp(&file.expect("the opened file's metadata")))
        };
        let held = File::open(&records).expect("the directory");
        let ahead = stamps(&main).expect("a main file alone");
        assert_eq!(opened(), ahead[0], "the file that the name gives");
        assert!(stands_at(&held, &records));

        fs::rename(&records, &aside).expect("the directory moves");
        assert!(!stands_at(&held, &records), "an absent name");
        symlink(&aside, &records).expect("a link to the directory");
        assert!(!stands_at(&held, &records), "a link to the same directory");
        fs::remove_file(&records).expect("the link goes");
        fs::rename(&other, &records).expect("another directory takes the name");
        assert!(!stands_at(&held, &records), "another directory");
        let elsewhere = opened();
        fs::rename(&records, &other).expect("the other directory goes back");
        fs::rename(&aside, &records).expect("the first directory goes back");
        assert!(stands_at(&held, &records));
        assert_eq!(stamps(&main).expect("a main file alone"), ahead);
        assert_ne!(elsewhere, ahead[0], "the file of the other directory");
        let files = [main.clone(), other.join("store.db")];
        case.remove(&files, &[records, other, case.path().to_path_buf()])
            .expect("the case's files and its directories go");
    }
}
