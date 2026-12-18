//! A blob store over one directory. A blob is one file, named by the 64 lowercase hex digits of its hash, in
//! the directory of its compartment, named by the 32 lowercase hex digits of the compartment's 16 bytes.
//!
//! A put writes the bytes under a private name in the compartment's directory and renames that file into the
//! blob's place, so a reader sees a blob whole or absent. Under `Durability::Full` the put syncs the file
//! before the rename, and the compartment's directory and the root after it. A get returns bytes whose hash
//! equals the key.
//!
//! A batch put places each payload that the compartment lacks, in input order; under `Durability::Full` it
//! syncs the compartment's directory and the root once each after the last payload. A bounded read takes the
//! length from the open file's metadata and reads bytes from that handle only if the length is at most the
//! bound.

#![forbid(unsafe_code)]

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod concurrent;
pub mod defaults;
pub mod further;
pub mod newer;
pub mod scratch;
pub mod sequence;

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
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
    pub(crate) fn settle(&self, dir: &Path) -> Result<(), PortError> {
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

    /// `place` publishes `root/dir/name` through a private name and one rename, so the file holds all of
    /// `bytes` or its earlier content; the caller controls directory syncing. A failure is `Unavailable`.
    pub(crate) fn place(&self, dir: &str, name: &str, bytes: &[u8]) -> Result<(), PortError> {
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
        placed
    }

    /// `write` places the file, then syncs its directory and the root under `Full`.
    pub(crate) fn write(&self, dir: &str, name: &str, bytes: &[u8]) -> Result<(), PortError> {
        self.place(dir, name, bytes)?;
        self.settle(&self.root.join(dir))
    }

    /// `measure` opens `root/dir/name` and returns the handle with the length from its metadata, or `None`
    /// for an absent file or directory. Any other failure is `Unavailable`.
    pub(crate) fn measure(&self, dir: &str, name: &str) -> Result<Option<(File, u64)>, PortError> {
        let unavailable = |error: &io::Error| {
            failed(PortErrorKind::Unavailable, "measure the blob's file", error)
        };
        match File::open(self.root.join(dir).join(name)) {
            Ok(file) => {
                let len = file.metadata().map_err(|error| unavailable(&error))?.len();
                Ok(Some((file, len)))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(unavailable(&error)),
        }
    }

    /// `read_measured` expects the handle and length from [`Self::measure`]; a read of another length is
    /// `Unavailable`.
    pub(crate) fn read_measured(file: File, len: u64) -> Result<Vec<u8>, PortError> {
        let unavailable = |detail: &str| PortError::new(PortErrorKind::Unavailable, detail);
        let room = usize::try_from(len)
            .map_err(|_| unavailable("the blob's file is longer than this host can hold"))?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(room)
            .map_err(|_| unavailable("the host has too little room for the blob's bytes"))?;
        // Reading one byte past `len` exposes a file that grew after `measure`.
        file.take(len.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| failed(PortErrorKind::Unavailable, "read the blob's file", &error))?;
        if bytes.len() == room {
            Ok(bytes)
        } else {
            Err(unavailable(
                "the blob's file gave another count of bytes than its length",
            ))
        }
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

    /// `put_batch` places missing payloads in input order, so later duplicates reuse the first copy. Under
    /// `Full` it syncs the compartment's directory and the root once each after the last payload. An empty
    /// batch returns before any file system call. A failed step returns its own kind and keeps the payloads
    /// placed before it.
    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        if payloads.is_empty() {
            return Ok(Vec::new());
        }
        let dir = compartment_name(compartment);
        let mut hashes = Vec::with_capacity(payloads.len());
        for bytes in payloads {
            let hash = ContentHash::of(bytes);
            let name = blob_name(&hash);
            if self.read(&dir, &name)?.as_deref() != Some(*bytes) {
                self.place(&dir, &name, bytes)?;
            }
            hashes.push(hash);
        }
        self.settle(&self.root.join(&dir))?;
        Ok(hashes)
    }

    /// `get_within` uses the open file's metadata to report when the blob exceeds `bound`. It reads a blob
    /// within `bound` from the same handle and compares the blob's hash with the key, as `get` does.
    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        let Some((file, len)) = self.measure(&compartment_name(compartment), &blob_name(hash))?
        else {
            return Ok(BoundedBlob::Absent);
        };
        if len > bound {
            return Ok(BoundedBlob::Longer(len));
        }
        let bytes = Self::read_measured(file, len)?;
        Self::check(&bytes, hash)?;
        Ok(BoundedBlob::Within(bytes))
    }
}
