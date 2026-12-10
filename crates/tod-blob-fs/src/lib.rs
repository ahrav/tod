//! Tod's local blob store. A root directory keeps every payload once in its compartment, as one row of a
//! SQLite file of that compartment:
//!
//! ```text
//! <root>/                       0700
//!   LAYOUT                      0600  four lines: tod-blob-fs / layout 1 / hash blake3 / durability full|nosync
//!   <compartment, 32 hex>.db    0600  one database for each compartment
//!   .new-<pid>-<counter>.db     0600  a compartment's file being built
//! ```
//!
//! [`FsBlobStore::create`] creates the root; [`FsBlobStore::open`] requires an existing root. A compartment's
//! file opens at the first `put` or `get` that names it, through the same checks as [`FsBlobStore::adopt`],
//! and the first `put` into a compartment with no file builds the file. A row holds a payload and its hash,
//! so SQLite commits both atomically: a process kill leaves the payload whole or absent.
//!
//! # Order for callers
//!
//! A caller commits a record that names a payload hash only after `put` succeeds for that hash. A kill
//! between the two commits can leave an unreferenced payload. Under [`Durability::Full`], every committed
//! record still names a stored payload. Under [`Durability::NoSync`], an acknowledged put survives a process
//! kill and can be lost to an operating system crash or a power loss.

#![forbid(unsafe_code)]

mod build;
mod error;
mod file;
mod port;
mod read;
mod root;
#[cfg(test)]
mod tests;
mod write;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;
use tod_core::records::CompartmentId;

pub use error::{ErrorClass, Fault, OpenError};
pub use root::MARKER;

/// How a store syncs a put, fixed at `create` in the marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// `synchronous=FULL`: SQLite syncs the log at each write commit.
    Full,
    /// `synchronous=NORMAL`: SQLite syncs the log at checkpoints.
    NoSync,
}

impl Durability {
    const fn synchronous(self) -> i64 {
        match self {
            Self::Full => 2,
            Self::NoSync => 1,
        }
    }
}

/// A handle on one blob store root. Each compartment's file has one connection on the handle, opened at the
/// first call that names the compartment and kept for the handle's life.
pub struct FsBlobStore {
    root: PathBuf,
    durability: Durability,
    state: Mutex<State>,
}

struct State {
    open: BTreeMap<CompartmentId, Compartment>,
    /// While `fault` is set, every put returns `Unavailable` before any engine call.
    fault: Option<Fault>,
}

struct Compartment {
    connection: Connection,
    /// `synced` records whether this handle has synced the root after publication of the compartment file.
    synced: bool,
}

impl FsBlobStore {
    fn new(root: PathBuf, durability: Durability) -> Self {
        Self {
            root,
            durability,
            state: Mutex::new(State {
                open: BTreeMap::new(),
                fault: None,
            }),
        }
    }

    /// The durability mode that the store's marker names.
    #[must_use]
    pub const fn durability(&self) -> Durability {
        self.durability
    }

    /// The error that quarantined this handle, or `None` while puts still reach the engine.
    #[must_use]
    pub fn fault(&self) -> Option<Fault> {
        self.lock().fault
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The compartment's file name holds the 32 lowercase hex digits of the compartment's 16 bytes, most
    /// significant byte first, then `.db`.
    fn path(&self, compartment: CompartmentId) -> PathBuf {
        self.root.join(hex(compartment) + ".db")
    }
}

fn hex(compartment: CompartmentId) -> String {
    let bytes = compartment.scope().to_bytes();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
