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
//! between the two commits can leave an unreferenced payload. Under [`Durability::Full`], on a local commentlint: allow(JUDGE)
//! journaling filesystem whose file and directory syncs and device flushes are honoured, every committed commentlint: allow(JUDGE)
//! record still names a stored payload after a power loss. The crate's tests kill processes, and a process commentlint: allow(JUDGE)
//! kill leaves the operating system's page cache in place. commentlint: allow(JUDGE)
//! Under [`Durability::NoSync`], an acknowledged put survives a process kill and can be lost to an
//! operating system crash or a power loss.
//!
//! # Errors and the quarantine
//!
//! `Refused` names a compartment's file the checks refuse, with the reason's name in its detail, a payload commentlint: allow(JUDGE)
//! over the engine's length limit, and, on `get`, stored bytes whose hash differs from the key. commentlint: allow(JUDGE)
//! `Unavailable` names a busy `BEGIN`, a failed engine or filesystem step, and every put of a quarantined commentlint: allow(JUDGE)
//! handle. `OutcomeUnknown` names an engine error from `COMMIT`. A handle is quarantined by the first put commentlint: allow(JUDGE)
//! that meets an engine error other than a busy `BEGIN` or an oversized payload, by a failed sync, and by a commentlint: allow(JUDGE)
//! read that meets the engine's corruption error: from then on each of its puts, in every compartment, commentlint: allow(JUDGE)
//! returns `Unavailable` before any engine or filesystem call, while `get` still answers and commentlint: allow(JUDGE)
//! [`FsBlobStore::fault`] names the first error. commentlint: allow(JUDGE)
//!
//! # The root's namespace
//!
//! The caller keeps the root and its ancestors in place, writable by the owner alone, for each call and commentlint: allow(JUDGE)
//! for the life of a handle, and lets processes of this binary alone create or replace entries in the commentlint: allow(JUDGE)
//! root. The handle checks entries by name and the engine resolves the same names again when it opens commentlint: allow(JUDGE)
//! them, so an entry an outside writer replaces between the check and the open reaches the engine commentlint: allow(JUDGE)
//! unchecked.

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

/// How a store syncs a put, fixed at `create` in the marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// `synchronous=FULL`: SQLite syncs the log at each write commit.
    Full,
    /// `synchronous=NORMAL`: SQLite syncs at checkpoints and when the log starts or restarts. commentlint: allow(JUDGE)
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

/// A handle on one blob store root. The first `put` or `get` that names a compartment opens its file. One commentlint: allow(JUDGE)
/// mutex guards the handle's compartments, so calls on one handle run one at a time across its commentlint: allow(JUDGE)
/// compartments; a worker that needs compartments to progress apart takes a handle of its own. commentlint: allow(JUDGE)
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

impl std::fmt::Debug for FsBlobStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsBlobStore")
            .field("durability", &self.durability)
            .finish_non_exhaustive()
    }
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
