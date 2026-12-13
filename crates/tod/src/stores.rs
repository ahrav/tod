//! A Tod host keeps both stores under one root, and the wiring refuses a root that holds only one of them.
//!
//! The caller keeps the root and every directory above it in place and writable by the owner alone, from the
//! call of `create` or `open` until both returned handles are dropped.

use std::fmt;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::records::CompartmentId;
use tod_store_sqlite::SqliteStore;

pub const RECORDS: &str = "records";
pub const BLOBS: &str = "blobs";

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
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::OneOfTwo => f.write_str("the root holds one store of the two"),
            Self::NotFull(durability) => write!(f, "the blob store's durability is {durability:?}"),
            Self::Root(kind) => write!(f, "the root: {kind}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Records(error) => Some(error),
            Self::Blobs(error) => Some(error),
            _ => None,
        }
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
/// file or a directory a group or other user can write; `OneOfTwo` when exactly one store path exists; and
/// `Records(PathExists)` for a root that already holds both stores. After a `Blobs` error, `root/records` holds
/// the record store that `create` made, and a second `create` on that root returns `OneOfTwo` or
/// `Records(PathExists)`.
pub fn create(root: &Path) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    private_root(&root, true).map_err(root_error)?;
    let parent = root.parent().unwrap_or(&root);
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(root_error)?;
    one_of_two(&root)?;
    let records = SqliteStore::create(
        &root.join(RECORDS),
        Arc::new(tod_store_sqlite::system_clock),
    )
    .map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok(Stores { records, blobs })
}

/// `open` requires both stores to exist under `root` and opens them in place. It resolves `root` to an
/// absolute path once and uses that path for every check and both adapters.
///
/// # Errors
///
/// `open` returns `Root` for a root that is absent, a link, another file or a directory a group or other user
/// can write; `OneOfTwo` when exactly one store path exists; and `NotFull` for a blob store of another
/// durability. `open` wraps adapter errors in `Records` or `Blobs`.
pub fn open(root: &Path) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    private_root(&root, false).map_err(root_error)?;
    one_of_two(&root)?;
    let blobs = FsBlobStore::open(&root.join(BLOBS)).map_err(Error::Blobs)?;
    if blobs.durability() != Durability::Full {
        return Err(Error::NotFull(blobs.durability()));
    }
    let records = SqliteStore::open(
        &root.join(RECORDS),
        Arc::new(tod_store_sqlite::system_clock),
    )
    .map_err(Error::Records)?;
    Ok(Stores { records, blobs })
}

fn root_error(error: io::Error) -> Error {
    Error::Root(error.kind())
}

/// `resolve` returns an absolute path and strips `.` components and trailing separators.
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(path)?.components().collect())
}

/// When `make` is true, `private_root` creates a missing `root` with mode 0700. It then requires `root`, read
/// without following a link, to be a directory whose group-write and other-write bits are clear.
pub(crate) fn private_root(root: &Path, make: bool) -> io::Result<()> {
    if make {
        match DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => fs::set_permissions(root, Permissions::from_mode(0o700))?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    if metadata.mode() & 0o022 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn one_of_two(root: &Path) -> Result<(), Error> {
    let stands = |name| match fs::symlink_metadata(root.join(name)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Error::Root(error.kind())),
    };
    if stands(RECORDS)? == stands(BLOBS)? {
        Ok(())
    } else {
        Err(Error::OneOfTwo)
    }
}

/// `remove` deletes the named store files under `root`, including those of the given `compartments`, then the
/// store directories and `root`. An absent name counts as removed. Before the first deletion it requires each
/// existing path among `root`, `root/records` and `root/blobs` to be a directory, read without following a
/// link. Each check observes the path only at inspection time.
///
/// # Errors
///
/// `remove` returns `NotADirectory` for a link or other non-directory at any of the three paths. It also
/// propagates path-resolution errors and the first metadata or removal error other than `NotFound`.
pub fn remove(root: &Path, compartments: &[CompartmentId]) -> io::Result<()> {
    let root = resolve(root)?;
    let records = root.join(RECORDS);
    let blobs = root.join(BLOBS);
    directories(&[&root, &records, &blobs])?;
    let mut files = vec![blobs.join("LAYOUT"), blobs.join(".new-LAYOUT")];
    files.extend(engine_files(&records, tod_store_sqlite::FILE_NAME));
    for compartment in compartments {
        let bytes = compartment.scope().to_bytes();
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        files.extend(engine_files(&blobs, &(hex + ".db")));
    }
    for file in files {
        absent_is_removed(fs::remove_file(file))?;
    }
    for dir in [&records, &blobs, &root] {
        absent_is_removed(fs::remove_dir(dir))?;
    }
    Ok(())
}

/// `directories` returns `NotADirectory` for the first path in `paths` whose entry is a symlink or another
/// non-directory. An absent path passes.
pub(crate) fn directories(paths: &[&Path]) -> io::Result<()> {
    for path in paths {
        match fs::symlink_metadata(path) {
            Ok(metadata) if !metadata.is_dir() => return Err(ErrorKind::NotADirectory.into()),
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn engine_files(dir: &Path, base: &str) -> [PathBuf; 4] {
    ["", "-wal", "-shm", "-journal"].map(|suffix| dir.join(format!("{base}{suffix}")))
}

pub(crate) fn absent_is_removed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
