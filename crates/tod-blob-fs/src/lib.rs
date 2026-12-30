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
//! Where `file.nlink() > 1`, `leftovers` collects the root's private names whose device and inode match the
//! file, and `sweep` removes them through `self.remove`; `leftovers` returns `Unsupported` at `LINKED_FILE`
//! where `moved` holds or the count differs from `again.nlink()` less one.
//!
//! [`FsBlobStore::create`] creates the root; [`FsBlobStore::open`] requires an existing root.
//! The first `put`, `get`, `get_within` or nonempty `put_batch` that names a compartment opens its file.
//! Opening checks the file as [`FsBlobStore::adopt`] does. The first nonempty write builds a missing file;
//! an empty `put_batch` leaves compartment files untouched. A row holds a payload and its hash,
//! so SQLite commits both atomically: a process kill leaves the payload whole or absent.
//!
//! # Order for callers
//!
//! A caller commits a record that names a payload hash only after `put` succeeds for that hash. A kill
//! between the two commits can leave an unreferenced payload. Under [`Durability::Full`], on a local
//! journaling filesystem whose file and directory syncs and device flushes are honoured, and on storage
//! whose writes are powersafe and that keeps a log's earlier bytes through an interrupted write of the same
//! bytes, every committed record still names a stored payload after a power loss.
//! The promise needs the path down to the root durable before the store is used: the caller makes durable
//! the entries that name the root's parent and every directory above it, the ancestors it made, renamed or
//! linked among them, and the root's own entry too where it installed a store and passes it to `open`,
//! since `create` syncs the root's parent and the root, and `open` runs no sync.
//!
//! Each of those syncs runs on a held handle: `create` opens the parent's handle before it makes the root and
//! the root's handle before it writes the marker, and keeps the root's; `open` opens the root's handle before it
//! reads the marker and keeps it; a compartment's first put on a handle syncs that kept handle, under the store's
//! lock, and then compares the kept handle's device and inode with the entry at the root's path, no link
//! followed. A directory handle's sync reports each writeback error of the directory recorded since the
//! handle's open, once. It can also report one recorded before its open that no descriptor had been told of. It
//! never reports one that another descriptor was told of before this handle opened. The engine's own directory
//! sync is such a descriptor.
//!
//! After a failed sync of the root or of its parent, the caller counts the failed `create` or `put` as having
//! stored nothing and puts nothing more under that root as it stands, through any handle. After a failed
//! `create` it removes what the call left only where that call made it and the caller has had exclusive access
//! since, and creates the store again; the marker can already stand. After a failed `put` it copies the store,
//! after every handle on it is dropped, into a new directory in the order of the restore paragraph below, before
//! it commits a record that names a payload put after the failure. A later sync of that directory that passes
//! shows only that no further error was recorded. A new `open` of the same root returns a handle with no memory
//! of the failure, so the duty binds the caller. A `create` again at a root that a failed `create` left standing
//! is no evidence for the root's entry, so where the caller cannot remove that root it creates the store at
//! another path.
//!
//! In both modes, a restore copies one snapshot of the root into a new directory and places the marker
//! last, so that a restore cut off before the marker leaves a root that `open` refuses, and it closes every
//! descriptor it opened on a restored file before any connection opens that file, since closing a
//! descriptor of a file releases every POSIX lock the process holds on it. Under [`Durability::Full`] the
//! restore first syncs each compartment's file and any log beside it, and the root; then it writes the
//! marker under a private name and syncs it, renames it to `LAYOUT` last and syncs the root again, as
//! `create` publishes its own marker from a private name, and it leaves no marker where a sync failed
//! before the rename. A failed sync of the root after the rename is a failed restore: it leaves a marker
//! that `open` accepts, and a power loss can erase the rename, so a destination whose last root sync failed
//! is not used. Every sync must succeed before `open`, `adopt` or any other program opens a restored file:
//! the first put of a handle syncs the root and the log, and the compartment's file only where `empty`
//! copies frames into it, and a
//! repeat acknowledges a row it finds in the file with no sync of that file. The syncs belong to
//! [`Durability::Full`] alone.
//!
//! The engine opens its log with its powersafe-overwrite default: it assumes that a power loss during a
//! write changes no byte outside the bytes written, and pads no log frame to a sector boundary; storage
//! that can damage neighbouring bytes of a sector on power loss can damage committed frames of the log.
//! The crate's tests kill processes, and a process kill leaves the operating system's page cache in
//! place, so they observe neither condition.
//! The promise holds for an adopted connection on a private cache and the engine's default file system,
//! and, beyond those conditions, with four limits. Where an earlier sync of a compartment's log failed,
//! the kernel can have marked the log's pages clean.
//! A checkpoint pass that ends before the log's live end, because it stopped at a reader's mark
//! or because another connection committed while it ran, advances the log's backfill mark with no sync of
//! the compartment's file. Where writeback of that pass's pages then failed, as a later failed sync of the
//! file reports, the kernel can have marked them clean: a later checkpoint copies only the frames past
//! that mark, and the engine then reuses the log, so those pages never reach the disk. Where a
//! write or a checkpoint was made through a connection before its adoption at a lower `synchronous` level,
//! rows can stand in the compartment's file that no sync covers; that is the caller's duty, since `adopt`
//! takes a connection configured and unused. The promise also needs every connection that writes or
//! checkpoints a compartment's file to run at the store's `synchronous` level: a peer that no handle holds,
//! lazy or adopted handles of other processes, and the checkpoint at the last close of a connection that
//! admission found beside no log or an empty one and that only read, since the engine checkpoints and removes the log at that close. A write or a checkpoint at a
//! lower level can leave acknowledged rows, those of earlier puts included, in pages that no sync covers.
//! The last-close checkpoint applies to an ordinary reader. Dropping a held store interrupts each connection before close.
//! With close cleanup enabled and an empty WAL at admission, the held last close leaves uncopied peer frames in the WAL.
//! SQLite can remove the WAL and index if the WAL is empty or a peer's `FULL` checkpoint has already copied every frame into the compartment's file.
//! A checkpoint that reports a failed file sync fails the put and quarantines the handle. On an adopted
//! connection, the caller's progress handler can mask that failure with `SQLITE_INTERRUPT`. The handle then
//! stays usable: the put returns `Ok` after a commit, or `Unavailable` at first use or at the log bound.
//! The engine discards the result of the checkpoint at a connection's last close; a failed sync of the file there keeps the log.
//! On ext4's default mount, a second write of the same cached pages behind a failed sync can pass its sync and leave them off the disk.
//! A later handle's `empty` is such a write: it can then truncate the log, the only durable copy of a payload whose `put` returned `Ok`.
//! A measurement on a failing device showed that ext4 behavior: limit 4 of `docs/decisions/292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`.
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
//! # A batch
//!
//! [`BlobStore::put_batch`](tod_core::ports::blob_store::BlobStore::put_batch) stores the payloads of one
//! compartment through the write path of `put`. Of a batch's payloads that are new at the write lock, all are
//! stored or none, and no earlier blob changes; the sentence is scoped as a put's "whole or absent", to a failed
//! step and a killed process. An empty batch answers `Ok` with no hash and makes no engine or filesystem call, on a
//! quarantined handle too. A quarantined handle returns `Unavailable` for a nonempty batch before hashing its
//! payloads. A nonempty batch opens or builds the compartment's file. The first put or nonempty batch syncs the
//! root. Under `Full`, the first successful `first_use` syncs the log, including when a `get` or `get_within`
//! runs it before the batch. The batch then probes each payload outside a transaction. The probe
//! is advice: where the file holds every payload, the batch takes no write lock, commits nothing and answers the
//! hashes. Otherwise the payloads the probe found unstored, in input order, take one `BEGIN IMMEDIATE` transaction
//! at the handle's `synchronous` level, each its upsert and a second probe of the written row, and one `COMMIT`;
//! two equal payloads of a batch are one row and two equal hashes. Under [`Durability::Full`] the batch's durable
//! point is the engine's one sync of the log at that commit, for a transaction that writes a row; if another
//! connection commits every payload the probe missed before the batch acquires the write lock, that connection's
//! commit sync makes those rows durable. Beside the commit's sync stand the header's sync of a log that restarts, the
//! syncs of a `pass` in `copy` or when `length >= cut` and, at a connection's first sync of its log, the engine's sync of the
//! root; frames that the connection spills into the log ahead of the commit, where the batch outgrows its page
//! cache and its cache spill is on, carry no commit mark, and that one sync covers them. Each failure takes the
//! class, the quarantine and the fault of a put's step, and a failed step rolls back a transaction that is still
//! active, so no row of a failed batch is stored by a later commit. After `OutcomeUnknown` from a sync that fails
//! inside `COMMIT` before the engine publishes the commit in the log's index, a read that starts afterwards reads
//! the file without the batch, and a later recovery of the file may apply all of it with no sync of its own, as
//! after a put's. An error that an adopted connection's log hook returns behind the commit also answers
//! `OutcomeUnknown` and quarantines the handle; the batch then stands committed, a read that starts afterwards sees
//! it, and the rollback has no transaction left to end. A row that another
//! connection removes after a batch probes it can be missing behind the last `UPSERT`; a row of `rows` that `PROBE`
//! finds missing or unequal there fails the batch at `CHECK` and quarantines the handle. An all-hit batch returns
//! `Ok` before acquiring a write lock and can leave such a row absent at return, as can `put_bytes` in a
//! put's repeat. For a batch that holds a payload, the order for callers, the first-use syncs and the repeat stated
//! above, and the errors and the quarantine stated below, apply to the batch as a whole. The caller determines the
//! batch size. The batch holds the handle's lock through the log hook and `copy`, and
//! the file's write lock from `BEGIN IMMEDIATE` until the transaction commits or rolls back, which ends it ahead of
//! the log hook and `copy`. The open log grows to the frames of its largest batch and can pass them: a batch's frames join
//! those that wait in the log under the compartment's threshold, 1,024,000 bytes counted in its file's pages, and a
//! reader's snapshot can hold back the log's restart. The store leaves `journal_size_limit` at the engine's default and runs `TRUNCATE` in `empty`, when `length >= cut` and, under `Full`, in a pass behind a commit when `standing >= bound.div_ceil(2)`,
//! so in the engine's normal reuse the log keeps its greatest length, which later commits overwrite from its start
//! after a restart, until the compartment's last connection closes with a close-time checkpoint; a close that skips
//! that checkpoint leaves the log in place. A truncating checkpoint that any connection
//! completes, or a `journal_size_limit` that a peer or an adopted connection sets, can cut it sooner.
//! `copy` defers a due pass while the handle's `noted` instant is less than 250 ms old.
//! An index word marks a log copy awaiting sync. The handle that set the word clears it after syncing the copy.
//! See `docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`.
//! Under [`Durability::Full`], `first_use` calls `empty` after `rewrite` succeeds if `uncopied < LONG` and `index(entry)` returns `Ok(Some(_))`. `empty` requests a `TRUNCATE` checkpoint when the compartment's WAL contains at least one byte.
//! Under [`Durability::Full`], `Compartment::drop` requests that SQLite skip the close-time checkpoint if `slices` is `Some`, `clear()` returns `false`, or `is_long` returns `true`.
//! Skipping the checkpoint leaves the compartment's WAL in place.
//! See `docs/decisions/682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`.
//! After a kill a whole batch can stand unreferenced where a put leaves one payload.
//!
//! # Errors and the quarantine
//!
//! `Refused` names a compartment's file the checks refuse, with the reason's name in its detail, a payload
//! over the engine's length limit, and, on `get`, stored bytes whose hash differs from the key. The checks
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
//! store checkpoint. They then set the engine's `max_page_count` to the page cap, the lower of the byte limit
//! in whole pages of the file's page size and one page under the page limit, 2^31 - 1 at the store's 512-byte
//! pages and at 1,024-byte pages, or to an
//! adopted connection's own limit where that is lower, and read the engine's answer; an answer under the
//! cap, or none, is `Unsupported`. They then read `max_page_count` back, which the engine raises to the
//! file's committed page count, and refuse as `Length` a count past the same bound. A put that would grow
//! the file past the cap fails at the step "write the payload", ahead of its commit, with the engine's
//! full error: `Unavailable` of class full, which quarantines the handle.
//! `Unavailable` names a busy probe or `BEGIN`, a failed engine or filesystem step, and every put of a
//! quarantined handle. `OutcomeUnknown` names an engine error from `COMMIT` and a `COMMIT` that leaves
//! its transaction open. By phase: a refusal or a `Failed` step of the lazy open, and a building error
//! that is no failed sync, leave the handle usable. A refusal of the lazy open or of `adopt` leaves the
//! compartment's file and any log, index or journal the open found as they were: the refused connection's
//! close copies no frame into the file. Where the open found none of them before its first read, that
//! close, where it is the file's last and no frame waits in the log, removes the log and index the read
//! made; with `SQLITE_FCNTL_PERSIST_WAL` enabled on the connection, and on a connection the engine opened
//! read-only, that close preserves both. A log that
//! holds a peer's frames stays with its index. A handle
//! is quarantined by an engine error of the
//! probe, `BEGIN`, the upsert or `COMMIT` other than a busy probe or `BEGIN` or an oversized payload, by
//! a failed sync that the adapter runs or that an engine call reports, by a connection closed inside its
//! transaction, by a `BEGIN` that leaves the connection outside a transaction, by a second probe that finds the
//! payload unwritten, as behind a hash index that names a row of another stored hash, and by the engine's
//! corruption error on a payload read. A probe reads the row the hash index names and compares that row's stored
//! hash and bytes, while `get` reads the same row and returns its bytes where they hash to the key, so over a hash
//! index that names a row of another stored hash whose bytes are the payload's, `get` answers the bytes and a put or
//! a batch of that payload fails. A sync inside the engine's
//! automatic checkpoint reports no result, so its failure quarantines nothing; the log keeps the committed
//! frames until a checkpoint completes, except the frames of a pass that ended before the log's live end,
//! the second limit above. From the quarantine on, each put of the handle, in
//! every compartment, returns `Unavailable` before any engine or filesystem call, while `get` still
//! answers and [`FsBlobStore::fault`] names the first error. A `get` of a compartment whose log copy or its sync failed returns `Unavailable`. Where the fault's step is one of `FIRST_USE`, a `get`
//! of a compartment whose entry is not `used` returns that quarantine ahead of any open. A failed sync of the root or its parent leaves the
//! caller the duty stated under "Order for callers".
//! At the first-use checkpoint, `Pass::Held` and engine errors of class `ErrorClass::Busy` leave the handle usable; all other engine errors from the checkpoint quarantine the handle.
//! Before the first-use checkpoint, `rewrite` quarantines the handle if a log read, write, or sync fails.
//! When the log reaches or exceeds `cut` bytes, a `TRUNCATE` checkpoint result of `Pass::Held` or an `ErrorClass::Busy` engine error makes the put return `PortErrorKind::Unavailable` and leaves the handle usable.
//! `failed` quarantines the handle with `PortErrorKind::Unavailable` for all other engine errors of that checkpoint.
//! When `copied` returns an error, `failed` quarantines the handle with `PortErrorKind::OutcomeUnknown` and
//! attempts to enable `NO_CHECKPOINT_ON_CLOSE` on the compartment's connection.
//! `copy` runs behind a `COMMIT` that succeeded, so the put that returns `PortErrorKind::OutcomeUnknown` for an error in `copied` has stored its payload.
//!
//! # The root's namespace
//!
//! The caller keeps the root and its ancestors in place, writable by the owner alone, for each call and
//! for the life of a handle, and lets processes of this binary alone create or replace entries in the
//! root. The handle checks entries by name and the engine resolves the same names again when it opens
//! them, so an entry an outside writer replaces between the check and the open reaches the engine
//! unchecked. A connection handed to [`FsBlobStore::adopt`] checks its file by the inode number alone, so
//! the caller also keeps the root, its ancestors, the compartment's file and its engine files in place,
//! with no mount over any of them, from that connection's open until `adopt` returns.
//!
//! # Modes
//!
//! The root has mode 0700 and every file in it 0600, whatever the process's umask and whatever default
//! access list the root inherits. `create` sets each mode it makes through a handle or by the root's path.
//! The engine creates a log or index under the umask and the access list, and right after sets 0600 through
//! its handle; before the engine opens a compartment's file, the lazy open gives 0600 by path to an empty
//! log or index of one link at another mode without a group or other bit, which a process killed between
//! those two steps leaves, 0000 included. The adapter opens the log, and `Share::header` opens the index into
//! its file's `INDEXES` entry. Dropping the file's last `Share` closes the index descriptor and each main-file descriptor in
//! `retired`; closing a descriptor releases every POSIX lock that this process holds on that file. A `Compartment`
//! drops its `connection` ahead of its `share`. The repair
//! compares a second metadata read with the first and changes the mode by path, since closing any
//! descriptor of the index would release the locks this process's connections hold on it. Two effects
//! remain. Between the engine's create and its mode change, another connection's open of the compartment
//! can fail as `Unavailable`, and a retry succeeds. A default access list's named entries stay on a file,
//! with no permission under the mode's empty group bits.
//!
//! The lazy open returns `Unsupported` at `OWNER` where `file.uid()` or the log's owner differs from
//! `run_user()`. The lazy open returns `Unsupported` at `WRITES` if a `-wal` file checked for `protected`
//! lacks owner-read permission.
//!
//! Where `!entry.synced`, `!entry.used` and `self.durability == Durability::Full`, `write` calls `first_use`,
//! which opens the `-wal` entry through `log_entry`.

#![forbid(unsafe_code)]

mod build;
mod error;
mod file;
mod port;
mod read;
mod root;
mod slices;
#[cfg(test)]
mod tests;
mod write;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tod_core::records::CompartmentId;

pub use error::{ErrorClass, Fault, OpenError};
pub use slices::{LONG as LONG_LOG, RANGE as LONGEST_PIECE};

/// How a store syncs a put, fixed at `create` in the marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// `synchronous=FULL`: SQLite syncs the log at each write commit.
    Full,
    /// `synchronous=NORMAL`: SQLite syncs at checkpoints and when the log starts or restarts.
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

/// The arguments of a `SyncRange` function are the file, the range's byte offset and its byte length.
/// `SyncRange` writes dirty pages in the range and waits for writeback to finish. It returns the error of an earlier failed
/// write of the file for a range past the file's end too.
pub type SyncRange = fn(&File, u64, u64) -> std::io::Result<()>;

/// The arguments of a `ReadRange` function are the file, the range's byte offset and its byte length. `read_pieces`
/// ignores the returned count, so a short read at the file's end consumes the piece.
pub type ReadRange = fn(&File, u64, u64) -> std::io::Result<u64>;

/// A handle on one blob store root. The first `put`, `get` or `put_batch` of a payload that names a compartment
/// opens its file. One mutex guards the handle's compartments, so calls on one handle run one at a time across its
/// compartments; a worker that needs compartments to progress apart takes a handle of its own.
pub struct FsBlobStore {
    root: PathBuf,
    durability: Durability,
    bound: file::Bound,
    sync: fn(&File) -> std::io::Result<()>,
    range: Option<SyncRange>,
    remove: fn(&Path) -> std::io::Result<()>,
    /// The root's handle, which `create` synced and `open` opened before it read the marker, or the fault of
    /// its failed open.
    root_handle: Result<File, Fault>,
    puts: AtomicU64,
    notes: AtomicU64,
    clock: fn() -> Instant,
    state: Mutex<State>,
}

struct State {
    open: BTreeMap<CompartmentId, Compartment>,
    /// While `fault` is set, every put returns `Unavailable` before any engine call.
    fault: Option<Fault>,
    /// `holding` records compartments for which `compare_held` returned `Ok` during `read`.
    holding: Option<BTreeSet<CompartmentId>>,
    /// `threshold` counts frames of 1,024-byte pages. [`Compartment::pass_at`] converts that byte count to frames at the
    /// file's page size.
    threshold: u64,
    /// The log's length in bytes at which a put runs a `TRUNCATE` pass ahead of its write while `catching_up` is `false`.
    /// When `catching_up` is `true`, `cut` equals `bound + 3 * (bound / 4)`, with integer division.
    /// Under `Durability::Full`, `half` prevents `noted` from deferring a due pass when `standing >= bound.div_ceil(2)`.
    bound: u64,
    /// A put whose `TRUNCATE` pass at `bound` is refused as busy inserts its compartment, and the compartment's next
    /// commit removes it.
    pass_held: BTreeSet<CompartmentId>,
    /// `noted` holds the clock reading of the last `arrivals` call, and `None` ahead of the first.
    noted: Option<Instant>,
    named: BTreeMap<PathBuf, slices::Named>,
}

impl Drop for State {
    fn drop(&mut self) {
        if self.holding.is_some() {
            for entry in self.open.values() {
                entry.connection.get_interrupt_handle().interrupt();
            }
        }
    }
}

struct Compartment {
    slices: Option<slices::Slices>,
    named: Option<slices::Named>,
    durability: Durability,
    path: PathBuf,
    connection: Connection,
    /// `synced` records whether this handle has synced the root, and under `Full` the compartment's log,
    /// since it opened the compartment.
    synced: bool,
    used: bool,
    /// `catching_up` raises the log-length cutoff from `bound` to `bound + (bound / 4) * 3`.
    /// `first_use` sets `catching_up` when it leaves a log in place. `settled` keeps `catching_up` set while `long` or
    /// `is_long` holds.
    catching_up: bool,
    /// The file's page size, which admission reads ahead of the page cap, at least the engine's smallest page
    /// of 512 bytes.
    page: u64,
    /// Under `Durability::Full`, `close` holds the deferred checkpoint-on-close setting when admission finds a
    /// nonempty WAL. `first_use` restores `NO_CHECKPOINT_ON_CLOSE` from `close`; `true` disables the close
    /// checkpoint.
    close: Option<bool>,
    /// The lazy-open path passes `BUSY_TIMEOUT` to `write::poll` and records `Some(BUSY_TIMEOUT)` in `wait`; `adopt`
    /// records `None`.
    wait: Option<Duration>,
    /// Fields drop in declaration order, so `connection` closes before `share` drops.
    share: Option<file::Share>,
}

impl std::fmt::Debug for FsBlobStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsBlobStore")
            .field("durability", &self.durability)
            .finish_non_exhaustive()
    }
}

impl FsBlobStore {
    fn new(root: PathBuf, durability: Durability, root_handle: Result<File, Fault>) -> Self {
        Self {
            root,
            durability,
            bound: file::BOUND,
            sync: File::sync_all,
            range: None,
            remove: |path| fs::remove_file(path),
            root_handle,
            puts: AtomicU64::new(0),
            notes: AtomicU64::new(0),
            clock: Instant::now,
            state: Mutex::new(State {
                open: BTreeMap::new(),
                fault: None,
                holding: None,
                threshold: write::THRESHOLD,
                bound: write::LOG_BOUND,
                pass_held: BTreeSet::new(),
                noted: None,
                named: BTreeMap::new(),
            }),
        }
    }

    /// If `range` is `None`, `slice` calls `entry.settled(PortErrorKind::OutcomeUnknown)` directly.
    /// See `docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`.
    #[must_use]
    pub fn ranged(mut self, range: Option<SyncRange>) -> Self {
        self.range = range;
        self
    }

    /// The durability mode that the store's marker names.
    #[must_use]
    pub const fn durability(&self) -> Durability {
        self.durability
    }

    /// The error that quarantined this handle, or `None` while puts still reach the engine. A handle whose root
    /// never opened at `open` reads `None` until a put or a batch of a payload reaches the root's first-use sync,
    /// which answers that open's fault.
    #[must_use]
    pub fn fault(&self) -> Option<Fault> {
        self.lock().fault
    }

    #[must_use]
    pub fn root_fault(&self) -> Option<Fault> {
        self.root_handle.as_ref().err().copied()
    }

    /// This handle counts each `put_bytes` and `put_batch_bytes` call once at entry, so an empty batch and a
    /// quarantined call count too.
    #[must_use]
    pub fn puts(&self) -> u64 {
        self.puts.load(Ordering::Relaxed)
    }

    /// `arrivals` notes the reading of `clock`. While that note is under 250 ms old, a put or a batch into any
    /// compartment of this handle can defer the pass its commit finds due. A put whose log holds at least `cut` bytes
    /// runs `TRUNCATE` before writing, even during the 250 ms window. `cut` equals `bound` when `catching_up` is `false`
    /// and `bound + 3 * (bound / 4)` when `true`, with integer division.
    pub fn arrivals(&self) {
        self.notes.fetch_add(1, Ordering::Relaxed);
        let mut state = self.lock();
        // Reading `clock` after `lock` returns excludes the wait for the lock from the note's age.
        state.noted = Some((self.clock)());
    }

    /// This handle counts each `arrivals` call once.
    #[must_use]
    pub fn notes(&self) -> u64 {
        self.notes.load(Ordering::Relaxed)
    }

    /// The held compartments in ascending order. A busy `TRUNCATE` result at the log bound leaves the handle usable and
    /// marks the compartment held until a put commits there.
    #[must_use]
    pub fn pass_held(&self) -> Vec<CompartmentId> {
        self.lock().pass_held.iter().copied().collect()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The compartment's file name holds the 32 lowercase hex digits of the compartment's 16 bytes, most
    /// significant byte first, then `.db`.
    fn path(&self, compartment: CompartmentId) -> PathBuf {
        self.root.join(hex(compartment) + COMPARTMENT_SUFFIX)
    }
}

const COMPARTMENT_SUFFIX: &str = ".db";

/// `is_compartment_file` recognizes the filename format used by `FsBlobStore::path`: 32 lowercase hex digits
/// followed by `.db`.
#[must_use]
pub fn is_compartment_file(name: &OsStr) -> bool {
    let digits = name
        .to_str()
        .and_then(|name| name.strip_suffix(COMPARTMENT_SUFFIX));
    digits.is_some_and(|digits| {
        digits.len() == 32
            && digits
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hex(compartment: CompartmentId) -> String {
    let bytes = compartment.scope().to_bytes();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
