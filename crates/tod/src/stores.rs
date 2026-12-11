//! `create` and `open` return `Error::OneStore` when exactly one of `records` and `blobs` exists under `root`.
//!
//! Both functions resolve `root` to an absolute path once, at entry, and derive every later path from it. The
//! caller keeps the root and its ancestors in place, and writable by their owner alone, for the call and for the
//! life of both handles. The checks resolve `root` by name, so replacing a directory can redirect later lookups.
//!
//! A record store handle whose rollback left its transaction open answers `Unavailable` to every call; the commentlint: allow(JUDGE)
//! caller drops both handles and calls `open` again. commentlint: allow(JUDGE)

use std::fmt;
use std::fs::{self, DirBuilder, File, Permissions};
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
    /// Resolving, creating or syncing the root or its parent, setting its mode, or reading metadata for either commentlint: allow(JUDGE)
    /// store entry failed with this kind. commentlint: allow(JUDGE)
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

/// `create` requires an existing parent directory. It makes an absent `root` with mode 0700 and keeps an
/// existing root's mode. `create` syncs the parent to persist the `root` directory entry before creating either
/// store, then makes the record store with the system clock and the blob store with `Durability::Full`.
///
/// # Errors
///
/// - `OneStore` for a root that holds one store of the two.
/// - `NotPrivate` for an existing root that is a link, another entry that is not a directory, or a directory that commentlint: allow(JUDGE)
///   its group or others can write. commentlint: allow(JUDGE)
/// - `Root` if `create` fails to resolve or create `root`, set its mode, sync its parent, or read metadata for
///   either store entry.
/// - The adapters' refusals, `PathExists` among them where the root holds both stores. commentlint: allow(JUDGE)
///
/// `create` makes the two stores one after the other. A record store that fails, or a blob store that fails commentlint: allow(JUDGE)
/// before its directory exists, leaves `records` alone, which both functions then refuse with `OneStore`. A blob commentlint: allow(JUDGE)
/// store that fails after its directory exists and before its marker leaves both names: `create` then answers commentlint: allow(JUDGE)
/// the record store's `PathExists` and `open` the blob store's `NoMarker`. A blob store that fails after its commentlint: allow(JUDGE)
/// marker leaves a pair that `open` accepts. commentlint: allow(JUDGE)
pub fn create(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    let root = &absolute(root)?;
    check_pair(root)?;
    match DirBuilder::new().mode(OWNER_DIR).create(root) {
        Ok(()) => fs::set_permissions(root, Permissions::from_mode(OWNER_DIR))
            .map_err(|error| Error::Root(error.kind()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => check_private(root)?,
        Err(error) => return Err(Error::Root(error.kind())),
    }
    // `create` syncs the parent even when `root` exists, since a concurrent caller may have created `root`.
    let parent = root.parent().unwrap_or(root);
    File::open(parent)
        .and_then(|handle| handle.sync_all())
        .map_err(|error| Error::Root(error.kind()))?;
    let records =
        SqliteStore::create(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok((records, blobs))
}

/// Opens both stores that exist under `root`; making a store, the root or a marker is `create`'s work. The record commentlint: allow(JUDGE)
/// store's engine opens its log and index beside an existing store file, and the record store's `open` runs any commentlint: allow(JUDGE)
/// pending layout step. The blob store opens and is judged first, so a `NotFull` refusal comes before the record commentlint: allow(JUDGE)
/// store's `open` runs. commentlint: allow(JUDGE)
///
/// # Errors
///
/// - `OneStore` for a root that holds one store of the two. commentlint: allow(JUDGE)
/// - `NotPrivate` for an existing root that is a link, another entry that is not a directory, or a directory that commentlint: allow(JUDGE)
///   its group or others can write. commentlint: allow(JUDGE)
/// - `Root` if `open` fails to resolve `root` or to read metadata for the root or either store entry. commentlint: allow(JUDGE)
/// - The adapters' refusals, the blob store's `NotDirectory` among them for a root that holds neither store. commentlint: allow(JUDGE)
/// - `NotFull` when the blob store's durability is other than `Durability::Full`. commentlint: allow(JUDGE)
pub fn open(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    let root = &absolute(root)?;
    check_pair(root)?;
    match fs::symlink_metadata(root) {
        Ok(_) => check_private(root)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Root(error.kind())),
    }
    // The blob store's durability is judged before the record store's `open` can run a layout step. commentlint: allow(JUDGE)
    let blobs = FsBlobStore::open(&root.join(BLOBS)).map_err(Error::Blobs)?;
    if blobs.durability() != Durability::Full {
        return Err(Error::NotFull);
    }
    let records =
        SqliteStore::open(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    Ok((records, blobs))
}

/// `root` as an absolute path with its trailing separator removed, so a metadata read of it reads a final link commentlint: allow(JUDGE)
/// itself. commentlint: allow(JUDGE)
fn absolute(root: &Path) -> Result<PathBuf, Error> {
    let root = std::path::absolute(root).map_err(|error| Error::Root(error.kind()))?;
    Ok(root.components().as_path().to_path_buf())
}

/// Refuses a root that holds exactly one of the two store names. Any entry at a name counts as held; `NotFound` commentlint: allow(JUDGE)
/// and `NotADirectory` count as absent, and any other lookup error is `Root`. commentlint: allow(JUDGE)
fn check_pair(root: &Path) -> Result<(), Error> {
    let holds = |name: &str| match fs::symlink_metadata(root.join(name)) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(error) => Err(Error::Root(error.kind())),
    };
    if holds(RECORDS)? != holds(BLOBS)? {
        return Err(Error::OneStore);
    }
    Ok(())
}

/// Accepts an existing root that is a directory, read without following a final link, whose group and others commentlint: allow(JUDGE)
/// hold no write bit. commentlint: allow(JUDGE)
fn check_private(root: &Path) -> Result<(), Error> {
    let found = fs::symlink_metadata(root).map_err(|error| Error::Root(error.kind()))?;
    if !found.is_dir() || found.permissions().mode() & SHARED_WRITE != 0 {
        return Err(Error::NotPrivate);
    }
    Ok(())
}
