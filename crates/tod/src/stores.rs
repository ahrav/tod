//! `create` and `open` return `Error::OneStore` when exactly one of `records` and `blobs` exists under `root`.
//! If `create` returns an error, the caller retries `create` in a fresh root.
//!
//! Both functions resolve `root` to an absolute path once, at entry, and derive every later path from it. The commentlint: allow(JUDGE)
//! caller provisions the root under its own trusted control and keeps the root and its ancestors in place, and commentlint: allow(JUDGE)
//! writable by their owner alone, for the call and for the life of both handles. Processes of this binary alone commentlint: allow(JUDGE)
//! create or replace `records`, `blobs` and the entries inside them. The checks judge the root and the two names commentlint: allow(JUDGE)
//! by name before the adapters act, so they describe the root as the call found it; an outside write between a commentlint: allow(JUDGE)
//! check and an adapter's call can redirect a lookup or publish a store beside the other. commentlint: allow(JUDGE)
//!
//! A record store handle whose rollback left its transaction open answers `Unavailable` to its record calls and commentlint: allow(JUDGE)
//! `now`, and its `fault()` still returns the first fault; an ordinary quarantined handle still reads. The commentlint: allow(JUDGE)
//! caller drops both handles and calls `open` again. commentlint: allow(JUDGE)

use std::fmt;
use std::fs::{self, DirBuilder, File, Metadata, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_blob_fs::{Durability, FsBlobStore};
use tod_store_sqlite::{SqliteStore, system_clock};

/// The name of the record store's directory under the root.
pub const RECORDS: &str = "records";
/// The name of the blob store's directory under the root.
pub const BLOBS: &str = "blobs";

const OWNER_DIR: u32 = 0o700;
const SHARED_WRITE: u32 = 0o022;

/// Why `create` or `open` returned no stores: an adapter's error or the wiring's refusal, each with named commentlint: allow(JUDGE)
/// reasons and error kinds alone. commentlint: allow(JUDGE)
#[derive(Debug)]
pub enum Error {
    /// The record store's adapter refused or failed at `create` or `open`. commentlint: allow(JUDGE)
    Records(tod_store_sqlite::OpenError),
    /// The blob store's adapter refused or failed at `create` or `open`. commentlint: allow(JUDGE)
    Blobs(tod_blob_fs::OpenError),
    /// Exactly one of `records` and `blobs` exists under the root.
    OneStore,
    /// The blob store's marker names a durability other than `Durability::Full`.
    NotFull,
    /// An existing root is a symbolic link or another entry that is not a directory, or its group or others can commentlint: allow(JUDGE)
    /// write it. commentlint: allow(JUDGE)
    NotPrivate,
    /// Resolving the root, reading the metadata of the root or of either store entry, making the root or setting commentlint: allow(JUDGE)
    /// its mode, or syncing the root's parent, the blob store's directory or, behind the record store's `open`, commentlint: allow(JUDGE)
    /// the record store's directory failed with this kind. commentlint: allow(JUDGE)
    Root(ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::OneStore => f.write_str("the root holds one store of the two"),
            Self::NotFull => f.write_str("the blob store's durability is not full"),
            Self::NotPrivate => {
                f.write_str("the root is not a directory that its owner alone can write")
            }
            Self::Root(kind) => write!(f, "the root: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

/// `create` requires an existing parent directory. It judges an existing root, then the two names under it, commentlint: allow(JUDGE)
/// before any write. It makes an absent `root` with mode 0700 and keeps an existing root's mode. `create` syncs commentlint: allow(JUDGE)
/// the directory that holds the root's entry, opened as `root/..`, to persist that entry before creating either commentlint: allow(JUDGE)
/// store, then makes the record store with the system clock and the blob store with `Durability::Full`. commentlint: allow(JUDGE)
///
/// # Errors
///
/// - `NotPrivate` for an existing root that is a link, another entry that is not a directory, or a directory that commentlint: allow(JUDGE)
///   its group or others can write. commentlint: allow(JUDGE)
/// - `OneStore` for a root that holds one store name of the two. commentlint: allow(JUDGE)
/// - `Root` if `create` fails to resolve `root`, read metadata of the root or either store entry, create `root`, commentlint: allow(JUDGE)
///   set its mode or sync its parent. commentlint: allow(JUDGE)
/// - The adapters' refusals, `PathExists` among them where the root holds both stores. commentlint: allow(JUDGE)
///
/// Over a root that holds neither name, and with paths that stay accessible and unchanged, what a failed call commentlint: allow(JUDGE)
/// leaves depends on where it failed. A failure before the record store's directory exists leaves neither name, commentlint: allow(JUDGE)
/// and a retry of `create` can use the root. A record store that fails after its directory exists, or a blob commentlint: allow(JUDGE)
/// store that fails before its directory exists, leaves `records` alone, which both functions then refuse with commentlint: allow(JUDGE)
/// `OneStore`. A blob store that fails after its directory exists and before its marker leaves both names: commentlint: allow(JUDGE)
/// `create` then answers the record store's `PathExists` and `open` the blob store's `NoMarker`. A blob store commentlint: allow(JUDGE)
/// that fails after its marker leaves a pair that `open` accepts. commentlint: allow(JUDGE)
///
/// The caller opens only a pair whose `create` returned both handles. After `create` returns an error, the
/// caller retries `create` in a fresh root.
pub fn create(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    let root = &absolute(root).map_err(Error::Root)?;
    admit(root)?;
    match DirBuilder::new().mode(OWNER_DIR).create(root) {
        Ok(()) => fs::set_permissions(root, Permissions::from_mode(OWNER_DIR))
            .map_err(|error| Error::Root(error.kind()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => check_private(root)?,
        Err(error) => return Err(Error::Root(error.kind())),
    }
    // `create` syncs the parent even when `root` exists, since a concurrent caller may have created `root`. commentlint: allow(JUDGE)
    sync_dir(&root.join("..")).map_err(Error::Root)?;
    let records =
        SqliteStore::create(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok((records, blobs))
}

/// Opens both stores that exist under `root`; making a store, the root or a marker is `create`'s work. It judges commentlint: allow(JUDGE)
/// an existing root, then the two names under it. The blob store opens and is judged first, so a `NotFull` commentlint: allow(JUDGE)
/// refusal comes before the record store's `open` runs; `open` then syncs the blob store's directory, so its commentlint: allow(JUDGE)
/// marker's entry is behind a completed sync before a record handle exists. The record store's engine opens its commentlint: allow(JUDGE)
/// log and index beside an existing store file, and the record store's `open` runs any pending layout step. commentlint: allow(JUDGE)
/// `open` then syncs the record store's directory and checks the result before it returns the pair: after a clean commentlint: allow(JUDGE)
/// close the engine removes its log, makes it again at its first read, and discards the result of its own sync commentlint: allow(JUDGE)
/// of that directory, so the new log's entry is behind a checked sync before the record handle commits. commentlint: allow(JUDGE)
///
/// # Errors
///
/// - `NotPrivate` for an existing root that is a link, another entry that is not a directory, or a directory that commentlint: allow(JUDGE)
///   its group or others can write. commentlint: allow(JUDGE)
/// - `OneStore` for a root that holds one store name of the two. commentlint: allow(JUDGE)
/// - `Root` if `open` fails to resolve `root`, read metadata of the root or either store entry, sync the blob commentlint: allow(JUDGE)
///   store's directory, or, behind the record store's `open`, sync the record store's directory; the record commentlint: allow(JUDGE)
///   handle is then dropped. commentlint: allow(JUDGE)
/// - The adapters' refusals, the blob store's `NotDirectory` among them for a root that holds neither store. commentlint: allow(JUDGE)
/// - `NotFull` when the blob store's durability is other than `Durability::Full`. commentlint: allow(JUDGE)
pub fn open(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    let root = &absolute(root).map_err(Error::Root)?;
    admit(root)?;
    // The blob store's durability is judged before the record store's `open` can run a layout step. commentlint: allow(JUDGE)
    let blobs = FsBlobStore::open(&root.join(BLOBS)).map_err(Error::Blobs)?;
    if blobs.durability() != Durability::Full {
        return Err(Error::NotFull);
    }
    sync_dir(&root.join(BLOBS)).map_err(Error::Root)?;
    let records =
        SqliteStore::open(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    sync_dir(&root.join(RECORDS)).map_err(Error::Root)?;
    Ok((records, blobs))
}

/// `path` as an absolute path with its trailing separator removed, so a metadata read of it reads a final link commentlint: allow(JUDGE)
/// itself. commentlint: allow(JUDGE)
pub(crate) fn absolute(path: &Path) -> Result<PathBuf, ErrorKind> {
    let path = std::path::absolute(path).map_err(|error| error.kind())?;
    Ok(path.components().as_path().to_path_buf())
}

/// The metadata of the entry at `path`, read without following a final link, or `None` where no entry stands commentlint: allow(JUDGE)
/// there. `NotFound`, and `NotADirectory` for a path below a regular file, count as absent; any other lookup commentlint: allow(JUDGE)
/// error is its kind. commentlint: allow(JUDGE)
pub(crate) fn present(path: &Path) -> Result<Option<Metadata>, ErrorKind> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(error.kind()),
    }
}

/// Whether an entry is a directory, not a link, whose group and others hold no write bit. commentlint: allow(JUDGE)
pub(crate) fn is_private(found: &Metadata) -> bool {
    found.is_dir() && found.permissions().mode() & SHARED_WRITE == 0
}

/// Judges an existing root first, then refuses a root that holds exactly one of the two store names. commentlint: allow(JUDGE)
fn admit(root: &Path) -> Result<(), Error> {
    if present(root)
        .map_err(Error::Root)?
        .is_some_and(|found| !is_private(&found))
    {
        return Err(Error::NotPrivate);
    }
    let holds = |name| present(&root.join(name)).map(|found| found.is_some());
    if holds(RECORDS).map_err(Error::Root)? != holds(BLOBS).map_err(Error::Root)? {
        return Err(Error::OneStore);
    }
    Ok(())
}

/// Judges a root that a concurrent caller made between `admit` and `create`'s own `mkdir`. commentlint: allow(JUDGE)
fn check_private(root: &Path) -> Result<(), Error> {
    let found = fs::symlink_metadata(root).map_err(|error| Error::Root(error.kind()))?;
    if !is_private(&found) {
        return Err(Error::NotPrivate);
    }
    Ok(())
}

fn sync_dir(dir: &Path) -> Result<(), ErrorKind> {
    File::open(dir)
        .and_then(|handle| handle.sync_all())
        .map_err(|error| error.kind())
}
