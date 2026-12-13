//! A Tod host keeps both stores under one root, and the wiring refuses a root that holds only one of them.
//!
//! The caller keeps the root and every directory above it in place and writable by the owner alone, from the
//! call of `create` or `open` until both returned handles are dropped.

use std::fmt;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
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
    /// The record store's adapter returned a handle whose `fault()` names this fault.
    Quarantined(tod_store_sqlite::Fault),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(_) => f.write_str("the record store's adapter refused the store"),
            Self::Blobs(_) => f.write_str("the blob store's adapter refused the store"),
            Self::OneOfTwo => f.write_str("the root holds one store of the two"),
            Self::NotFull(durability) => write!(f, "the blob store's durability is {durability:?}"),
            Self::Root(kind) => write!(f, "the root: {kind}"),
            Self::Quarantined(fault) => {
                write!(f, "the record store's handle is quarantined: {fault}")
            }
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
/// file or a directory a group or other user can write; `OneOfTwo` when exactly one store path exists;
/// `Records(PathExists)` for a root that already holds both stores; and `Quarantined` when the record store's
/// new handle holds a fault. After a `Quarantined` or `Blobs` error, `root/records` holds the record store that
/// `create` made, and a second `create` on that root returns `OneOfTwo` or `Records(PathExists)`.
pub fn create(root: &Path) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    make_private_root(&root).map_err(root_error)?;
    if one_of_two(&root)? {
        return Err(Error::Records(tod_store_sqlite::OpenError::PathExists));
    }
    File::open(root.join(".."))
        .and_then(|dir| dir.sync_all())
        .map_err(root_error)?;
    let records = SqliteStore::create(
        &root.join(RECORDS),
        Arc::new(tod_store_sqlite::system_clock),
    )
    .map_err(Error::Records)?;
    check_fault(&records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok(Stores { records, blobs })
}

/// `open` requires both stores to exist under `root` and opens them in place. It resolves `root` to an
/// absolute path once and uses that path for every check and both adapters.
///
/// # Errors
///
/// `open` returns `Root` for a root that is absent, a link, another file or a directory a group or other user
/// can write; `OneOfTwo` when exactly one store path exists; `NotFull` for a blob store of another durability;
/// and `Quarantined` when the record store's handle holds a fault, with both handles dropped. `open` wraps
/// adapter errors in `Records` or `Blobs`.
pub fn open(root: &Path) -> Result<Stores, Error> {
    let root = resolve(root).map_err(root_error)?;
    check_private_root(&root).map_err(root_error)?;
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
    check_fault(&records)?;
    Ok(Stores { records, blobs })
}

/// `create` and `open` return `Error::Quarantined` when the adapter returns a faulted handle.
pub fn check_fault(records: &SqliteStore) -> Result<(), Error> {
    records
        .fault()
        .map_or(Ok(()), |fault| Err(Error::Quarantined(fault)))
}

fn root_error(error: io::Error) -> Error {
    Error::Root(error.kind())
}

/// `resolve` returns an absolute path and strips `.` components and trailing separators.
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(path)?.components().collect())
}

pub(crate) fn make_private_root(root: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => {
            let dir = File::open(root)?;
            let (made, named) = (dir.metadata()?, fs::symlink_metadata(root)?);
            if (made.dev(), made.ino()) != (named.dev(), named.ino()) {
                return Err(ErrorKind::NotADirectory.into());
            }
            dir.set_permissions(Permissions::from_mode(0o700))?;
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_private_root(root)
}

pub(crate) fn check_private_root(root: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    if metadata.mode() & 0o022 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn stands(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn one_of_two(root: &Path) -> Result<bool, Error> {
    let records = stands(&root.join(RECORDS)).map_err(root_error)?;
    let blobs = stands(&root.join(BLOBS)).map_err(root_error)?;
    if records == blobs {
        Ok(records)
    } else {
        Err(Error::OneOfTwo)
    }
}

pub fn claim(dir: &Path) -> io::Result<File> {
    let mut name = resolve(dir)?.into_os_string();
    name.push(".lock");
    let path = PathBuf::from(name);
    let created = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path);
    let lock = match created {
        Ok(lock) => {
            lock.set_permissions(Permissions::from_mode(0o600))?;
            lock
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let named = fs::symlink_metadata(&path)?;
            if !named.is_file() {
                return Err(ErrorKind::InvalidInput.into());
            }
            let lock = File::options().write(true).open(&path)?;
            let opened = lock.metadata()?;
            if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
                return Err(ErrorKind::InvalidInput.into());
            }
            lock
        }
        Err(error) => return Err(error),
    };
    lock.try_lock()?;
    Ok(lock)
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
    for dir in [&root, &records, &blobs] {
        match check_private_root(dir) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            other => other?,
        }
    }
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

pub(crate) const ENGINE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub(crate) fn engine_files(dir: &Path, base: &str) -> Vec<PathBuf> {
    let mut files = vec![dir.join(base)];
    files.extend(
        ENGINE_SUFFIXES
            .iter()
            .map(|suffix| dir.join(format!("{base}{suffix}"))),
    );
    files
}

pub(crate) fn absent_is_removed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
