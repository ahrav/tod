//! A blob store over one directory. A blob is one file, named by the 64 lowercase hex digits of its hash, in
//! the directory of its compartment, named by the 32 lowercase hex digits of the compartment's 16 bytes.
//!
//! A put writes the bytes under a private name in the compartment's directory and renames that file into the
//! blob's place, so a reader sees a blob whole or absent. Under `Durability::Full` the put syncs the file
//! before the rename, and the compartment's directory and the root after it. A get returns bytes whose hash
//! equals the key.

#![forbid(unsafe_code)]

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod concurrent;
pub mod further;
pub mod scratch;
pub mod sequence;

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

/// Whether a put syncs what it wrote before it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// A put syncs the blob's file, the compartment's directory and the root.
    Full,
    /// A put runs no sync.
    NoSync,
}

/// All handles of a process share `SERIAL` when they form a private name.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// The lowercase hex digits of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

/// The name of a compartment's directory under the root.
#[must_use]
pub fn compartment_name(compartment: CompartmentId) -> String {
    hex(&compartment.scope().to_bytes())
}

/// The name of a blob's file in its compartment's directory.
#[must_use]
pub fn blob_name(hash: &ContentHash) -> String {
    hex(hash.as_bytes())
}

fn failed(kind: PortErrorKind, step: &str, error: &io::Error) -> PortError {
    PortError::new(kind, &format!("{step}: {error}"))
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// A handle on a root directory. Handles on one root share its blobs.
#[derive(Debug)]
pub struct DirBlobStore {
    root: PathBuf,
    durability: Durability,
}

impl DirBlobStore {
    /// A handle on `root`. The first put makes the root where it is absent.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>, durability: Durability) -> Self {
        Self {
            root: root.into(),
            durability,
        }
    }

    /// The root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Under `Full`, syncs the directory `dir`, then the root; a failure is `OutcomeUnknown`. Under `NoSync`
    /// it returns `Ok` at once.
    fn settle(&self, dir: &Path) -> Result<(), PortError> {
        if self.durability == Durability::NoSync {
            return Ok(());
        }
        sync_dir(dir)
            .and_then(|()| sync_dir(&self.root))
            .map_err(|error| {
                failed(
                    PortErrorKind::OutcomeUnknown,
                    "sync the directories",
                    &error,
                )
            })
    }

    /// Writes `bytes` as the file `name` of the directory `dir` under the root. The bytes go to a private name
    /// first and take `name` by one rename, so the file under `name` holds all of them or its earlier content.
    /// A failure up to the rename is `Unavailable` and leaves `name` as it was.
    pub(crate) fn write(&self, dir: &str, name: &str, bytes: &[u8]) -> Result<(), PortError> {
        let unavailable =
            |step: &str, error: &io::Error| failed(PortErrorKind::Unavailable, step, error);
        let dir = self.root.join(dir);
        fs::create_dir_all(&dir)
            .map_err(|error| unavailable("make the compartment's directory", &error))?;
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let private = dir.join(format!(".{name}.{}.{serial}.tmp", std::process::id()));
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&private)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                match self.durability {
                    Durability::Full => file.sync_all(),
                    Durability::NoSync => Ok(()),
                }
            });
        let placed = written
            .map_err(|error| unavailable("write the blob's file", &error))
            .and_then(|()| {
                fs::rename(&private, dir.join(name))
                    .map_err(|error| unavailable("name the blob's file", &error))
            });
        if placed.is_err() {
            // The private file is removed where it stands; the failed step's error is the put's answer.
            let _ = fs::remove_file(&private);
        }
        placed?;
        self.settle(&dir)
    }

    /// Reads the file `name` of the directory `dir` under the root: its bytes, or `None` where the directory
    /// or the file is absent. Any other failure is `Unavailable`.
    pub(crate) fn read(&self, dir: &str, name: &str) -> Result<Option<Vec<u8>>, PortError> {
        match fs::read(self.root.join(dir).join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(failed(
                PortErrorKind::Unavailable,
                "read the blob's file",
                &error,
            )),
        }
    }

    /// `Ok` where `bytes` hash to `hash`, and `Refused` otherwise.
    pub(crate) fn check(bytes: &[u8], hash: &ContentHash) -> Result<(), PortError> {
        if ContentHash::of(bytes) == *hash {
            Ok(())
        } else {
            Err(PortError::new(
                PortErrorKind::Refused,
                "the stored bytes do not hash to the key",
            ))
        }
    }
}

impl BlobStore for DirBlobStore {
    /// A blob that stands with these bytes is a repeat: the put writes no file, syncs the names under `Full`
    /// and returns the hash. A file that stands with other bytes is written again.
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        let (dir, name) = (compartment_name(compartment), blob_name(&hash));
        if self.read(&dir, &name)?.as_deref() == Some(bytes) {
            self.settle(&self.root.join(&dir))?;
        } else {
            self.write(&dir, &name, bytes)?;
        }
        Ok(hash)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let Some(bytes) = self.read(&compartment_name(compartment), &blob_name(hash))? else {
            return Ok(None);
        };
        Self::check(&bytes, hash)?;
        Ok(Some(bytes))
    }
}
