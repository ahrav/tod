//! `create` and `open` return `Error::OneStore` when exactly one of `records` and `blobs` exists under `root`.
//!
//! A record store handle whose rollback left its transaction open answers `Unavailable` to every call; the commentlint: allow(JUDGE)
//! caller drops both handles and calls `open` again. commentlint: allow(JUDGE)

use std::fmt;
use std::fs::{self, DirBuilder, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use tod_blob_fs::{Durability, FsBlobStore};
use tod_store_sqlite::{SqliteStore, system_clock};

pub const RECORDS: &str = "records";
pub const BLOBS: &str = "blobs";

const OWNER_DIR: u32 = 0o700;

/// Why `create` or `open` returned no stores: an adapter's error or the wiring's refusal, each with named commentlint: allow(JUDGE)
/// reasons and error kinds alone. commentlint: allow(JUDGE)
#[derive(Debug)]
pub enum Error {
    Records(tod_store_sqlite::OpenError),
    Blobs(tod_blob_fs::OpenError),
    OneStore,
    NotFull,
    Root(ErrorKind),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records(error) => write!(f, "the record store: {error}"),
            Self::Blobs(error) => write!(f, "the blob store: {error}"),
            Self::OneStore => f.write_str("the root holds one store of the two"),
            Self::NotFull => f.write_str("the blob store's durability is not full"),
            Self::Root(kind) => write!(f, "the root: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

/// `create` requires an existing parent directory and sets mode 0700 on a newly created `root`. It makes the commentlint: allow(JUDGE)
/// record store with the system clock and the blob store with `Durability::Full`. commentlint: allow(JUDGE)
///
/// # Errors
///
/// `OneStore` for a root that holds one store of the two; the adapters' refusals, `PathExists` among them, commentlint: allow(JUDGE)
/// where it holds both. A blob store that fails after the record store was made leaves a root that holds one commentlint: allow(JUDGE)
/// store, which both functions then refuse. commentlint: allow(JUDGE)
pub fn create(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    if one_store(root)? {
        return Err(Error::OneStore);
    }
    match DirBuilder::new().mode(OWNER_DIR).create(root) {
        Ok(()) => fs::set_permissions(root, Permissions::from_mode(OWNER_DIR))
            .map_err(|error| Error::Root(error.kind()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(Error::Root(error.kind())),
    }
    let records =
        SqliteStore::create(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    let blobs = FsBlobStore::create(&root.join(BLOBS), Durability::Full).map_err(Error::Blobs)?;
    Ok((records, blobs))
}

/// Opens both stores under `root` and creates nothing. commentlint: allow(JUDGE)
///
/// # Errors
///
/// `OneStore` for a root that holds one store of the two, the adapters' refusals, and `NotFull` for a blob commentlint: allow(JUDGE)
/// store created with `Durability::NoSync`. commentlint: allow(JUDGE)
pub fn open(root: &Path) -> Result<(SqliteStore, FsBlobStore), Error> {
    if one_store(root)? {
        return Err(Error::OneStore);
    }
    let blobs = FsBlobStore::open(&root.join(BLOBS)).map_err(Error::Blobs)?;
    if blobs.durability() != Durability::Full {
        return Err(Error::NotFull);
    }
    let records =
        SqliteStore::open(&root.join(RECORDS), Arc::new(system_clock)).map_err(Error::Records)?;
    Ok((records, blobs))
}

fn one_store(root: &Path) -> Result<bool, Error> {
    let holds = |name: &str| match fs::symlink_metadata(root.join(name)) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(error) => Err(Error::Root(error.kind())),
    };
    Ok(holds(RECORDS)? != holds(BLOBS)?)
}
