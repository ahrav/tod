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
//! journaling filesystem whose file and directory syncs and device flushes are honoured, and on storage commentlint: allow(JUDGE)
//! whose writes are powersafe, every committed record still names a stored payload after a power loss. commentlint: allow(JUDGE)
//! The promise needs the path down to the root durable before the store is used: the caller makes durable commentlint: allow(JUDGE)
//! the entries that name the root's parent and every directory above it, the ancestors it made, renamed or commentlint: allow(JUDGE)
//! linked among them, and the root's own entry too where it installed a store and passes it to `open`, commentlint: allow(JUDGE)
//! since `create` syncs the root's parent and the root, and `open` runs no sync. commentlint: allow(JUDGE)
//!
//! In both modes, a restore copies one snapshot of the root into a new directory and places the marker commentlint: allow(JUDGE)
//! last, so that a restore cut off before the marker leaves a root that `open` refuses, and it closes every commentlint: allow(JUDGE)
//! descriptor it opened on a restored file before any connection opens that file, since closing a commentlint: allow(JUDGE)
//! descriptor of a file releases every POSIX lock the process holds on it. Under [`Durability::Full`] the commentlint: allow(JUDGE)
//! restore first syncs each compartment's file and any log beside it, and the root; then it writes the commentlint: allow(JUDGE)
//! marker under a private name and syncs it, renames it to `LAYOUT` last and syncs the root again, as commentlint: allow(JUDGE)
//! `create` publishes its own marker from a private name, and it leaves no marker where a sync failed commentlint: allow(JUDGE)
//! before the rename. A failed sync of the root after the rename is a failed restore: it leaves a marker
//! that `open` accepts, and a power loss can erase the rename, so a destination whose last root sync failed
//! is not used. Every sync must succeed before `open`, `adopt` or any other program opens a restored file:
//! the first put of a handle syncs the root and the log alone, and a
//! repeat acknowledges a row it finds in the file with no sync of that file. The syncs belong to commentlint: allow(JUDGE)
//! [`Durability::Full`] alone. commentlint: allow(JUDGE)
//!
//! The engine opens its log with its powersafe-overwrite default: it assumes that a power loss during a commentlint: allow(JUDGE)
//! write changes no byte outside the bytes written, and pads no log frame to a sector boundary; storage commentlint: allow(JUDGE)
//! that can damage neighbouring bytes of a sector on power loss can damage committed frames of the log. commentlint: allow(JUDGE)
//! The crate's tests kill processes, and a process kill leaves the operating system's page cache in commentlint: allow(JUDGE)
//! place, so they observe neither condition. commentlint: allow(JUDGE)
//! The promise holds for an adopted connection on a private cache and the engine's default file system, commentlint: allow(JUDGE)
//! and, beyond those conditions, with three limits. Where an earlier sync of a compartment's log failed, commentlint: allow(JUDGE)
//! the kernel can have marked the log's pages clean, and the sync before a handle's first put then covers commentlint: allow(JUDGE)
//! nothing. A checkpoint pass that ends before the log's live end, because it stopped at a reader's mark commentlint: allow(JUDGE)
//! or because another connection committed while it ran, advances the log's backfill mark with no sync of commentlint: allow(JUDGE)
//! the compartment's file. Where writeback of that pass's pages then failed, as a later failed sync of the commentlint: allow(JUDGE)
//! file reports, the kernel can have marked them clean: a later checkpoint copies only the frames past commentlint: allow(JUDGE)
//! that mark, and the engine then reuses the log, so those pages never reach the disk. Where a commentlint: allow(JUDGE)
//! write or a checkpoint was made through a connection before its adoption at a lower `synchronous` level, commentlint: allow(JUDGE)
//! rows can stand in the compartment's file that no sync covers; that is the caller's duty, since `adopt` commentlint: allow(JUDGE)
//! takes a connection configured and unused. The promise also needs every connection that writes or commentlint: allow(JUDGE)
//! checkpoints a compartment's file to run at the store's `synchronous` level: a peer that no handle holds, commentlint: allow(JUDGE)
//! lazy or adopted handles of other processes, and the checkpoint at the last close of a connection that commentlint: allow(JUDGE)
//! only read, since the engine checkpoints and removes the log at that close. A write or a checkpoint at a commentlint: allow(JUDGE)
//! lower level can leave acknowledged rows, those of earlier puts included, in pages that no sync covers. commentlint: allow(JUDGE)
//! The length bound of the error section below rests on one rule and one duty. A connection is admitted
//! only where the engine's committed page count for the file, the log's last commit or the file's length
//! with a partial last page counted, is at or under the bound in whole pages, and no statement of a store
//! connection raises that count past it: admission reads `max_page_count` back after it sets the page cap,
//! and that read raises the limit to the committed count; a store commit holds at most its connection's
//! limit, which stands at the cap or at a committed count the engine read from the file; and a store
//! checkpoint, with the chunk size cleared and the memory map off, sets the file's length to the committed
//! count in whole pages. A writer that is no store connection, another program's connection or a peer
//! inside this process, keeps the file's length and the log's committed size within both limbs of the
//! bound, in whole pages, at admission and after it; the bound's promise holds for a file whose other
//! writers keep them.
//! Under [`Durability::NoSync`], an acknowledged put survives a process kill and can be lost to an
//! operating system crash or a power loss.
//!
//! # Errors and the quarantine
//!
//! `Refused` names a compartment's file the checks refuse, with the reason's name in its detail, a payload commentlint: allow(JUDGE)
//! over the engine's length limit, and, on `get`, stored bytes whose hash differs from the key. The checks commentlint: allow(JUDGE)
//! return `Length` when a compartment's file exceeds either the byte limit or the page limit. By its
//! metadata and before any engine call, they refuse a file longer than 2^41 - 512 bytes, just under 2 TiB:
//! the engine counts a file's pages in 32 bits, so at its smallest page of 512 bytes such a file can count
//! 0 pages, and the engine deletes the log beside a file it reads as empty. After the file checks, they
//! refuse a file whose length in whole pages of the file's page size, a partial last page counted, passes
//! 2^31 pages or the byte limit in whole pages; the page limit binds at 512-byte pages, at 1 TiB. Puts
//! through the store's own connections keep the file within both limits. The lazy open and `adopt` refuse
//! an attached database directly after the transaction check, and then clear the main file's
//! chunk size and set `mmap_size` to 0 on each connection they check, before the first check whose refusal
//! turns the close checkpoint back on, so the file's length is its page count times its page size after a
//! store checkpoint. They then set the engine's `max_page_count` to the page cap, the lower limit in whole
//! pages of the file's page size, 2^31 - 1 at 512-byte and at the store's 1,024-byte pages, or to an
//! adopted connection's own limit where that is lower, and read the engine's answer; an answer under the
//! cap, or none, is `Unsupported`. They then read `max_page_count` back, which the engine raises to the
//! file's committed page count, and refuse as `Length` a count past the same bound. A put that would grow
//! the file past the cap fails at the step "write the payload", ahead of its commit, with the engine's commentlint: allow(JUDGE)
//! full error: `Unavailable` of class full, which quarantines the handle. commentlint: allow(JUDGE)
//! `Unavailable` names a busy probe or `BEGIN`, a failed engine or filesystem step, and every put of a commentlint: allow(JUDGE)
//! quarantined handle. `OutcomeUnknown` names an engine error from `COMMIT` and a `COMMIT` that leaves commentlint: allow(JUDGE)
//! its transaction open. By phase: a refusal or a `Failed` step of the lazy open, and a building error commentlint: allow(JUDGE)
//! that is no failed sync, leave the handle usable. A refusal of the lazy open or of `adopt` leaves the commentlint: allow(JUDGE)
//! compartment's file and any log, index or journal the open found as they were: the refused connection's commentlint: allow(JUDGE)
//! close copies no frame into the file. Where the open found none of them before its first read, that commentlint: allow(JUDGE)
//! close, where it is the file's last and no frame waits in the log, removes the log and index the read commentlint: allow(JUDGE)
//! made; with `SQLITE_FCNTL_PERSIST_WAL` enabled on the connection, and on a connection the engine opened
//! read-only, that close preserves both. A log that
//! holds a peer's frames stays with its index. A handle
//! is quarantined by an engine error of the commentlint: allow(JUDGE)
//! probe, `BEGIN`, the upsert or `COMMIT` other than a busy probe or `BEGIN` or an oversized payload, by commentlint: allow(JUDGE)
//! a failed sync that the adapter runs or that an engine call reports, by a connection closed inside its commentlint: allow(JUDGE)
//! transaction, and by the engine's corruption error on a payload read. A sync inside the engine's commentlint: allow(JUDGE)
//! automatic checkpoint reports no result, so its failure quarantines nothing; the log keeps the committed commentlint: allow(JUDGE)
//! frames until a checkpoint completes, except the frames of a pass that ended before the log's live end, commentlint: allow(JUDGE)
//! the second limit above. From the quarantine on, each put of the handle, in commentlint: allow(JUDGE)
//! every compartment, returns `Unavailable` before any engine or filesystem call, while `get` still commentlint: allow(JUDGE)
//! answers and [`FsBlobStore::fault`] names the first error. commentlint: allow(JUDGE)
//!
//! # The root's namespace
//!
//! The caller keeps the root and its ancestors in place, writable by the owner alone, for each call and commentlint: allow(JUDGE)
//! for the life of a handle, and lets processes of this binary alone create or replace entries in the commentlint: allow(JUDGE)
//! root. The handle checks entries by name and the engine resolves the same names again when it opens commentlint: allow(JUDGE)
//! them, so an entry an outside writer replaces between the check and the open reaches the engine commentlint: allow(JUDGE)
//! unchecked. A connection handed to [`FsBlobStore::adopt`] checks its file by the inode number alone, so commentlint: allow(JUDGE)
//! the caller also keeps the root, its ancestors, the compartment's file and its engine files in place, commentlint: allow(JUDGE)
//! with no mount over any of them, from that connection's open until `adopt` returns. commentlint: allow(JUDGE)
//!
//! # Modes
//!
//! The root has mode 0700 and every file in it 0600, whatever the process's umask and whatever default commentlint: allow(JUDGE)
//! access list the root inherits. `create` sets each mode it makes through a handle or by the root's path. commentlint: allow(JUDGE)
//! The engine creates a log or index under the umask and the access list, and right after sets 0600 through commentlint: allow(JUDGE)
//! its handle; before the engine opens a compartment's file, the lazy open gives 0600 by path to an empty commentlint: allow(JUDGE)
//! log or index of one link at another mode without a group or other bit, which a process killed between commentlint: allow(JUDGE)
//! those two steps leaves, 0000 included. The adapter opens the log alone beside the engine: the repair commentlint: allow(JUDGE)
//! compares a second metadata read with the first and changes the mode by path, since closing any commentlint: allow(JUDGE)
//! descriptor of the index would release the locks this process's connections hold on it. Two effects commentlint: allow(JUDGE)
//! remain. Between the engine's create and its mode change, another connection's open of the compartment commentlint: allow(JUDGE)
//! can fail as `Unavailable`, and a retry succeeds. A default access list's named entries stay on a file, commentlint: allow(JUDGE)
//! with no permission under the mode's empty group bits. commentlint: allow(JUDGE)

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
    bound: file::Bound,
    state: Mutex<State>,
}

struct State {
    open: BTreeMap<CompartmentId, Compartment>,
    /// While `fault` is set, every put returns `Unavailable` before any engine call.
    fault: Option<Fault>,
}

struct Compartment {
    connection: Connection,
    /// `synced` records whether this handle has synced the root, and under `Full` the compartment's log, commentlint: allow(JUDGE)
    /// since it opened the compartment. commentlint: allow(JUDGE)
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
            bound: file::BOUND,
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
