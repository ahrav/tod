//! A Tod host keeps both stores under one root, and the wiring refuses a root that holds only one of them.

use std::fs::{self, DirBuilder, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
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
    Root(ErrorKind),
}

/// Makes the two stores under `root`: the blob store with `Durability::Full`, and the record store over the
/// system clock. A `root` that `create` makes gets mode 0700 after the umask applies.
///
/// # Errors
///
/// `create` returns `OneOfTwo` when exactly one store path exists. `Root` carries root-creation and store-path
/// inspection errors. `create` wraps adapter errors in `Records` or `Blobs`.
pub fn create(root: &Path) -> Result<Stores, Error> {
    match DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => fs::set_permissions(root, Permissions::from_mode(0o700))
            .map_err(|error| Error::Root(error.kind()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(Error::Root(error.kind())),
    }
    one_of_two(root)?;
    let records = SqliteStore::create(
        &root.join(RECORDS),
        Arc::new(tod_store_sqlite::system_clock),
    )
    .map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok(Stores { records, blobs })
}

/// `open` requires both stores to exist under `root`.
///
/// # Errors
///
/// `open` returns `OneOfTwo` when exactly one store path exists and `NotFull` for a blob store of another
/// durability. `open` wraps adapter errors in `Records` or `Blobs`.
pub fn open(root: &Path) -> Result<Stores, Error> {
    one_of_two(root)?;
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

/// Removes by name the files the two stores make under `root`, with the files of `compartments`, then the two
/// store directories and `root`. A name that is absent counts as removed.
///
/// # Errors
///
/// `remove` returns the first removal error other than `NotFound`.
pub fn remove(root: &Path, compartments: &[CompartmentId]) -> std::io::Result<()> {
    let records = root.join(RECORDS);
    let blobs = root.join(BLOBS);
    let mut files = vec![blobs.join("LAYOUT")];
    files.extend(engine_files(&records, tod_store_sqlite::FILE_NAME));
    for compartment in compartments {
        let bytes = compartment.scope().to_bytes();
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        files.extend(engine_files(&blobs, &(hex + ".db")));
    }
    for file in files {
        absent_is_removed(fs::remove_file(file))?;
    }
    for dir in [&records, &blobs, root] {
        absent_is_removed(fs::remove_dir(dir))?;
    }
    Ok(())
}

fn engine_files(dir: &Path, base: &str) -> [PathBuf; 4] {
    ["", "-wal", "-shm", "-journal"].map(|suffix| dir.join(format!("{base}{suffix}")))
}

fn absent_is_removed(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
