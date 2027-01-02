//! The intake spool keeps every source's deliveries in one SQLite file, `spool.db`, inside the spool's
//! directory. `append` returns a delivery's position after the engine has synced the delivery's commit. The
//! kernel reads and acknowledges the deliveries through the `Intake` port. Positions start above a base B, the
//! creation time in milliseconds times 2^20, and the k-th append of a source takes B + k, up to B + 2^20.
//!
//! The spool directory contains the lock file `spool.lock`, the file `spool.db`, and the engine's log
//! `spool.db-wal` and its index `spool.db-shm`, which the engine makes and removes.

#![forbid(unsafe_code)]

mod error;
mod layout;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{ErrorKind, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params,
};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{DeliveryKey, EventKind, Key, MAX_BODY_LEN, Position, SourceId, Timestamp};

pub use error::OpenError;
use error::{busy, code, port};

/// The name of the spool's file inside its directory.
pub const FILE_NAME: &str = "spool.db";
/// A spool file's `user_version` counts applied layout steps.
pub const LAYOUT: i64 = layout::LAYOUT;
/// Paths using `LOCK_FILE` resolve relative to the spool directory.
pub const LOCK_FILE: &str = "spool.lock";
/// `append` accepts at most `MAX_SUBJECTS` subjects per arrival; at 16 bytes a subject the bound leaves 4,096
/// bytes of an event's 1,048,576-byte stored body for the event's other fields.
pub const MAX_SUBJECTS: usize = 65_280;
/// `append` returns `Refused` with this detail where the arrival passes the payload and subject bounds and the
/// source's position range is full. The producer retains the arrival for the spool that
/// [`IntakeSpool::replacement`] creates.
pub const EXHAUSTED: &str = "the source has exhausted its position range";
pub const LOG_FULL: &str = "the spool's log has no room for another write";
/// `append` returns this detail before writing or checkpointing when the file reaches its size budget.
/// The producer keeps the arrival and its key. Draining deliveries can free enough pages to retry on the
/// same handle. If all fed sources are drained and the refusal persists, the host redirects producers to
/// the spool created by [`IntakeSpool::replacement`].
pub const FILE_FULL: &str = "the spool's file has reached its size budget";

const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);
/// The engine loads no row longer than `ROW_LIMIT` bytes on a connection the crate opens. A row that `append`
/// stores stays under 2,097,152 bytes: the two size bounds, the texts, the ids and the row's header.
const ROW_LIMIT: i32 = 1 << 22;
const FULL: i64 = 2;
const BASE_SHIFT: u32 = 20;
const NOW_LIMIT: u64 = 1 << 43;
const OWNER_DIR: u32 = 0o700;
const OWNER_FILE: u32 = 0o600;
const SYNCHRONOUS: &str = "set synchronous to FULL";
const CHECK: &str = "read the application id, the layout number and the base";
const RANGE: &str = "read the source's positions";
const WRITE: &str = "begin the write";
const COMMIT: &str = "commit the write";
const RESOLVE: &str = "resolve the spool path";
const DIR_SYNC: &str = "sync the spool directory";
const PARENT_SYNC: &str = "sync the spool directory's parent";
const HOLD_STEP: &str = "hold the close checkpoint";
const LIVE: &str = "hold the live spool";
const MARKED: &str = "find the spool's log clear of a failed sync";
const CLOSED: &str = "the spool handle closed after an engine error";
const LOG: &str = "find the spool's log as a regular file";
const ONE_NAME: &str = "find the spool file under one name";
const OWNER: &str = "find the spool's files under this process's user";
const SCRATCH: &str = "build the scratch layout";
const HEADER: &str = "read the log's header";
const TIMEOUT: &str = "set the busy timeout";
const EMPTY: &str = "empty the spool's log";
const LOG_SYNC: &str = "sync the spool's log";
const COMPARE: &str = "compare the log with the engine's index";
const THRESHOLD: u64 = 1_000;
const STEP: Duration = Duration::from_micros(100);
/// The pinned engine's Unix index stores its count of mapped 32 KiB regions in the 16-bit `nRegion` field.
/// `unixShmMap` rounds the requested region count up to a multiple of `max(1, system page size / 32 KiB)`, and
/// a count past 65,535 wraps that field. With 256 KiB system pages (8 regions per group), the last region
/// mapped is 65,535 - 8, and smaller pages map that region too. `walFramePage` puts frame f in region
/// (f + 33) / 4,096: the first region holds 4,062 frames beside the index's 136-byte header, and each later one
/// holds 4,096. The bound is the last frame of region 65,527, below the 2^32 - 33 frames where that sum wraps.
const MAX_FRAMES: u64 = 4_096 * (u16::MAX as u64 - 8) + 4_062;
/// The engine numbers pages in 32 bits and keeps the largest number free.
const MAX_PAGES: u64 = 0xFFFF_FFFE;
const GROWTH: u64 = 8_192;
/// `BUDGET` limits used pages: total pages minus free-list pages.
const BUDGET: u64 = 1 << 22;
const DRAIN: u64 = 244 << BASE_SHIFT;
const _: () = assert!(DRAIN == 255_852_544);
const _: () = assert!(DRAIN + GROWTH <= MAX_FRAMES);
const _: () = assert!(BUDGET + 2 * GROWTH <= MAX_FRAMES);
const _: () = assert!(BUDGET + 3 * GROWTH <= MAX_FRAMES);
const LAYOUT_PAGES: u64 = 5;
const RETRY: Duration = Duration::from_millis(10);
const HOLD: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const STABLE_PLANS: DbConfig = DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG;
const PLANS: &str = "turn on the planner stability setting";
const METADATA: &str = "read the spool's metadata";
/// `READ_FLAGS` encodes `O_NONBLOCK | O_NOFOLLOW` on Linux arm, aarch64, x86, x86_64, and riscv64 targets; it is
/// zero elsewhere.
const READ_FLAGS: i32 = if !cfg!(target_os = "linux") {
    0
} else if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o4000 | 0o100_000
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv64"
)) {
    0o4000 | 0o400_000
} else {
    0
};

trait Kept: std::borrow::Borrow<Connection> {
    fn execute_kept(&self, sql: &str, params: impl Params) -> rusqlite::Result<usize> {
        self.borrow().prepare_cached(sql)?.execute(params)
    }

    fn query_row_kept<T>(
        &self,
        sql: &str,
        params: impl Params,
        row: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        self.borrow().prepare_cached(sql)?.query_row(params, row)
    }
}

impl Kept for Connection {}

/// A handle on one spool file. After an engine error other than a busy lock, after damage, after a failed read
/// of the log's length or header, after a commit failure, after `ack` fails to confirm that the connection's
/// synchronous level reads back as `FULL`, or after a call that ended before it restored that level, every call
/// that uses the handle's connection answers `Unavailable`, and the caller opens a new handle;
/// [`IntakeSpool::replacement`] uses the base the handle holds in memory. A busy lock or [`LOG_FULL`] leaves the
/// handle usable if its transaction ended and the synchronous level reads back as `FULL`.
/// When `entry.faulted` is set, the next `lock` of each handle on that file drops the handle's connection.
/// The handle also closes after a commit whose threshold checkpoint fails to read or restore the busy timeout,
/// and after a busy lock, a refusal or a full answer whose rollback leaves the transaction open.
/// After a commit, a failed `wal_checkpoint(NOOP)` query or a `wal_checkpoint(FULL)` statement that `checkpoint`
/// answers as `Checkpoint::Failed` leaves the handle usable, and the call returns its committed result.
/// Calls that share a connection run one at a time. The busy timeout starts after the call acquires the handle.
/// When `connection.indexed` is `Some`, time spent in `Share::turn` counts toward the `BEGIN IMMEDIATE` retry timeout.
/// Use a separate handle per producer thread to avoid waiting for the handle.
/// On drop, a handle claims `entry.gate` when `entry.owned()` is true, `entry.closing` equals `entry.shares`,
/// `entry.faulted` is false and `entry.gate` is `None`, and then calls `run_checkpoint` with `truncate_sql`,
/// `PRAGMA main.wal_checkpoint(TRUNCATE)`, before its connection closes. When `run_checkpoint` returns
/// `Checkpoint::Complete` beside either result of restoring the busy timeout, `IntakeSpool::drop` opens the log
/// by path and calls `log_sync` on the opened file while holding `entry.gate`. `admit_as` sets `log_sync` to
/// `File::sync_all`. A failed open or a failed `log_sync` sets `entry.faulted` where `entry.lowered` is set. The
/// `_gate` guard releases `entry.gate` when `IntakeSpool::drop` returns, before the connection closes.
pub struct IntakeSpool {
    connection: Mutex<Option<LiveConnection>>,
    // `dead` stays set once a call leaves `connection` empty.
    dead: AtomicBool,
    // Handles with the same `Indexed` entry share its `fault_flag`.
    fault_flag: Arc<AtomicBool>,
    base: i64,
    path: PathBuf,
    // The count of frames that the spool's writes keep the log within: `MAX_FRAMES`, lowered by unit tests.
    frames: u64,
    // File-size budget in used SQLite pages; defaults to `BUDGET`.
    budget: u64,
    // `room` compares the pre-write log length with `threshold` to request a reading after commit, and `copy`
    // compares the reading's live frame count with `threshold`.
    threshold: u64,
    // `append` and `ack` set `synced` after a successful commit. `ack` lowers the synchronous level only when
    // `synced` is true.
    synced: AtomicBool,
    // `ack` sets `lowered` before it lowers the synchronous level and clears it after the level reads back as
    // `FULL`. `run` drops the connection at its entry when `lowered` is true.
    lowered: AtomicBool,
    threshold_sql: &'static str,
    truncate_sql: &'static str,
    commit_sql: &'static str,
    // Unit tests replace the `log_sync` that `admit_as` sets with their own sync functions.
    log_sync: fn(&File) -> std::io::Result<()>,
}

struct LiveConnection {
    db: Connection,
    // `room` treats `log: None` as a log length of zero bytes.
    log: Option<File>,
    // `LiveConnection` keeps its `INDEXES` share until after `db` closes.
    indexed: Option<Share>,
    // Drop the SQLite connection before releasing its directory's live-handle lock.
    live: Option<File>,
}

/// The engine holds its locks on the log's index as record locks, and when the process closes any descriptor of
/// that file, every record lock it holds there ends. So `INDEXES` keeps at most one descriptor on each spool
/// file's index, keyed by the file's device and inode, and the drop of the entry's last `Share` closes it under
/// the list's lock.
static INDEXES: Mutex<BTreeMap<(u64, u64), Indexed>> = Mutex::new(BTreeMap::new());
static RELEASED: Condvar = Condvar::new();

#[derive(Clone, Copy, Default, PartialEq)]
enum Hold {
    #[default]
    Open,
    Held,
    Folding,
}

impl Hold {
    fn settled(held: bool) -> Self {
        if held { Self::Held } else { Self::Open }
    }
}

#[derive(Default)]
struct Indexed {
    shares: usize,
    index: Option<File>,
    lowered: bool,
    faulted: bool,
    /// Handles that share `fault_flag` report faults recorded by `Indexed::mark` through `is_dead`.
    fault_flag: Arc<AtomicBool>,
    gate: Option<std::thread::ThreadId>,
    /// `queue` stores each waiting append's thread ID in `gate` request order.
    queue: Vec<std::thread::ThreadId>,
    /// `acks` counts the acknowledgements that wait for `gate`.
    acks: usize,
    #[cfg(test)]
    waits: usize,
    sole: Option<File>,
    hold: Hold,
    /// `closing` counts shares for which `IntakeSpool::drop` observed `entry.owned() == true`, until
    /// `Share::drop` releases them.
    closing: usize,
}

impl Indexed {
    fn mark(&mut self, fault: bool) -> bool {
        self.faulted |= fault;
        self.fault_flag.fetch_or(self.faulted, Ordering::Relaxed);
        self.faulted
    }

    fn meets(&mut self, error: &rusqlite::Error) -> bool {
        self.mark(self.lowered && code(error) & 0xff == rusqlite::ffi::SQLITE_IOERR)
    }

    fn owned(&mut self) -> bool {
        self.sole.is_some()
    }
}

/// The file's key and whether `IntakeSpool::drop` counted this share into `entry.closing`.
struct Share((u64, u64), bool);

impl Share {
    fn take(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let found = fs::symlink_metadata(path).ok()?;
        let file = (found.dev(), found.ino());
        let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        list.entry(file).or_default().shares += 1;
        Some(Self(file, false))
    }

    fn with<T>(&self, read: impl FnOnce(&mut Indexed) -> T) -> T {
        let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        read(list.entry(self.0).or_default())
    }

    fn hold(&self) -> Hold {
        self.with(|entry| entry.hold)
    }

    fn clear(self) -> Result<Self, OpenError> {
        let (step, code) = (MARKED, 0);
        let free = !self.with(|entry| entry.faulted);
        free.then_some(self).ok_or(OpenError::Failed { step, code })
    }

    /// `turn` returns `Some(entry.faulted)` with `entry.gate` set to the calling thread, or `None` where the timeout
    /// has expired and either another thread holds the gate or an append must wait behind another thread in
    /// `entry.queue`. An acknowledgement takes an unowned gate at once. An append takes an unowned gate when
    /// `entry.queue` is empty or the caller is first, provided `entry.acks` is zero or the append's timeout has
    /// expired.
    fn turn(&self, asker: Asker, started: std::time::Instant, timeout: Duration) -> Option<bool> {
        let me = std::thread::current().id();
        let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = list.entry(self.0).or_default();
        // A nested call returns ahead of `queue` and `acks`, so a thread that holds the gate never waits for itself.
        if entry.gate == Some(me) {
            return Some(entry.faulted);
        }
        match asker {
            Asker::Append => entry.queue.push(me),
            Asker::Ack => entry.acks += 1,
        }
        let ack = asker == Asker::Ack;
        loop {
            let entry = list.entry(self.0).or_default();
            let may_take = entry.gate.is_none() && (ack || entry.queue.first() == Some(&me));
            let stands_back = !ack && entry.acks > 0;
            let left = if may_take && !stands_back {
                Duration::ZERO
            } else {
                timeout.saturating_sub(started.elapsed())
            };
            if left.is_zero() {
                match asker {
                    Asker::Append => entry.queue.retain(|asked| *asked != me),
                    Asker::Ack => entry.acks -= 1,
                }
                if may_take {
                    entry.gate = Some(me);
                    return Some(entry.faulted);
                }
                drop(list);
                RELEASED.notify_all();
                return None;
            }
            // `RELEASED` serves every file, so releasing another file's `gate` can wake this waiter.
            #[cfg(test)]
            {
                entry.waits += 1;
            }
            let woken = RELEASED.wait_timeout(list, left);
            list = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Asker {
    Append,
    Ack,
}

/// `Gate::drop` releases the keyed file's `entry.gate` only if the dropping thread owns it, and then calls
/// `notify_all`, because waiters of every file share `RELEASED`. `Gate(None)` leaves all gates unchanged.
struct Gate(Option<(u64, u64)>);

impl Drop for Gate {
    fn drop(&mut self) {
        let me = std::thread::current().id();
        let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = self.0.and_then(|file| list.get_mut(&file));
        let held = entry.and_then(|entry| entry.gate.take_if(|held| *held == me));
        drop(list);
        if held.is_some() {
            RELEASED.notify_all();
        }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = list.get_mut(&self.0) {
            entry.closing -= usize::from(self.1);
            entry.shares -= 1;
            if entry.shares == 0 {
                drop(list.remove(&self.0));
            }
        }
    }
}

impl std::ops::Deref for LiveConnection {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.db
    }
}

impl std::ops::DerefMut for LiveConnection {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.db
    }
}

impl LiveConnection {
    fn file<T>(&self, read: impl FnOnce(&mut Indexed) -> T) -> Option<T> {
        self.indexed.as_ref().map(|share| share.with(read))
    }

    fn marked(&self) -> bool {
        self.file(|entry| entry.faulted) == Some(true)
    }

    fn sole(&self) -> bool {
        self.file(Indexed::owned) == Some(true)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lock {
    Kept,
    Shared,
    Sole,
    Held,
}

impl std::fmt::Debug for IntakeSpool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntakeSpool")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl Drop for IntakeSpool {
    fn drop(&mut self) {
        let mut slot = self.lock();
        let Some(connection) = slot.as_mut() else {
            return;
        };
        let Some(share) = connection.indexed.as_mut() else {
            return;
        };
        let file = share.0;
        let (sole, last) = share.with(|entry| {
            let sole = entry.owned();
            entry.closing += usize::from(sole);
            let last = sole
                && entry.closing == entry.shares
                && !entry.faulted
                && entry.hold == Hold::Open
                && entry.gate.is_none();
            if last {
                entry.gate = Some(std::thread::current().id());
            }
            (sole, last)
        });
        // Set ahead of the return below, so that `Share::drop` takes off `closing` each share this step counted.
        share.1 = sole;
        if !last {
            return;
        }
        // `_gate` releases the gate when this function returns, before the fields drop and the connection closes.
        let _gate = Gate(Some(file));
        let ran = run_checkpoint(connection, self.truncate_sql, false);
        // On `Checkpoint::Complete`, `IntakeSpool::drop` attempts to sync the log even if restoring the busy
        // timeout fails.
        if let Ok((Checkpoint::Complete, _)) = ran
            && let Err(_) =
                File::open(sidecar(&self.path, "-wal")).and_then(|log| (self.log_sync)(&log))
        {
            connection.file(|entry| entry.mark(entry.lowered));
        }
        let answer =
            ran.and_then(|(statement, restored)| checkpoint_answer(statement, restored, false));
        if let Ok(Checkpoint::Failed(error)) | Err(error) = answer {
            connection.file(|entry| entry.meets(&error));
        }
    }
}

enum WriteKind<'a> {
    Append,
    Ack {
        name: &'a [u8],
        through: i64,
        acked: i64,
    },
}

enum Fault {
    Refused(&'static str),
    LogFull,
    FileFull,
    Engine(&'static str, rusqlite::Error),
    Commit(rusqlite::Error),
    Open(OpenError),
    Damage,
    Closed,
    /// `ack` failed to restore the `FULL` synchronous level. The first field holds the fault of `ack`'s `body`,
    /// `None` where `body` answered `Ok`, and the second holds the error of `full`.
    Lowered(Option<Box<Fault>>, OpenError),
}

impl Fault {
    fn engine(step: &'static str) -> impl Fn(rusqlite::Error) -> Self {
        move |error| Self::Engine(step, error)
    }

    /// `Fault::Refused`, `Fault::LogFull`, `Fault::FileFull` and busy `Fault::Engine` errors preserve the
    /// connection; every other fault closes it.
    fn settle(self, connection: &mut Option<LiveConnection>) -> PortError {
        let answer = match self {
            Self::Refused(detail) => return PortError::new(PortErrorKind::Refused, detail),
            Self::LogFull => return PortError::new(PortErrorKind::Unavailable, LOG_FULL),
            Self::FileFull => return PortError::new(PortErrorKind::Unavailable, FILE_FULL),
            Self::Engine(step, error) if busy(&error) => {
                return port(PortErrorKind::Unavailable, step, code(&error));
            }
            Self::Engine(step, error) => port(PortErrorKind::Unavailable, step, code(&error)),
            Self::Commit(error) => port(PortErrorKind::OutcomeUnknown, COMMIT, code(&error)),
            Self::Open(error) => PortError::new(PortErrorKind::Unavailable, &error.to_string()),
            Self::Damage => PortError::new(
                PortErrorKind::Unavailable,
                "the source's stored deliveries are damaged",
            ),
            Self::Lowered(Some(fault), _) => fault.settle(connection),
            Self::Lowered(None, error) => {
                PortError::new(PortErrorKind::OutcomeUnknown, &error.to_string())
            }
            Self::Closed => PortError::new(PortErrorKind::Unavailable, CLOSED),
        };
        *connection = None;
        answer
    }
}

impl IntakeSpool {
    /// `create` makes a new spool at `dir`, whose parent must exist, and returns its handle. It refuses a `now`
    /// of 0 or of 2^43 milliseconds or more before it touches a path, then a path that exists. It makes `dir`
    /// with mode 0700 and `spool.db` empty with mode 0600, whatever the umask, and syncs the file. On the
    /// engine's connection it sets and reads back `synchronous=FULL`, switches to the write-ahead log and reads
    /// once, which makes the log and its index, then syncs the handle on `dir` it opened before `spool.db`
    /// existed and the handle on the parent it opened before `dir` existed, before the layout transaction
    /// commits. One transaction writes the application id, the layout step's tables, the base row and the layout
    /// number, and a last sync of the handle on `dir` follows it. Each of the three syncs runs on a held handle.
    /// A directory handle's sync reports each writeback error of the directory recorded since the handle's open,
    /// once. It can also report one recorded before its open that no descriptor had been told of. It never
    /// reports one that another descriptor was told of before this handle opened. The engine's own directory
    /// sync is such a descriptor. `create` holds `dir`'s advisory lock exclusively from its first entry to that
    /// last sync, and on every early return its connection closes before the lock is released.
    ///
    /// A host that replaces a spool makes the new spool through [`IntakeSpool::replacement`] on the old spool's
    /// handle.
    ///
    /// Use a separate, non-nested spool directory with one physical parent. The spool reserves the advisory
    /// lock on `dir`. Close other SQLite clients before opening the first handle or upgrading the adapter.
    /// `create` and `open` resolve the links of `dir`'s parent once and then name each file by its path; the
    /// caller keeps `dir` and its ancestors in place and writable by the owner alone for the call and for the
    /// handle's life, and only this crate's handles make or replace entries in `dir`.
    ///
    /// # Errors
    ///
    /// `NowOutOfRange`, `PathExists`, `ApplicationId` for a `main.application_id` mismatch, `Layout` for a
    /// `main.user_version` mismatch, `Schema` for a `schema` mismatch, or `Failed` with its step for any other
    /// failure. A failed call keeps
    /// what it made. If `create` makes `dir` and then fails before the layout transaction commits, `open`
    /// rejects the incomplete spool; after that commit `open` runs its admission checks on it, and producers may
    /// have appended to it. The operator removes the directory only where `open` rejects it and no producer has had its path.
    /// After a failed directory sync the caller removes what the call left only where that call made it and the
    /// caller has had exclusive access since, and creates again; the layout can already stand.
    pub fn create(dir: &Path, now: Timestamp) -> Result<Self, OpenError> {
        Self::make(dir, now, |path| File::open(path))
    }

    /// `open_dir` lets tests observe when `make` opens the parent and spool directories.
    fn make(
        dir: &Path,
        now: Timestamp,
        open_dir: impl Fn(&Path) -> std::io::Result<File>,
    ) -> Result<Self, OpenError> {
        let millis = now.as_millis();
        if millis == 0 || millis >= NOW_LIMIT {
            return Err(OpenError::NowOutOfRange);
        }
        let dir = &resolve(dir).map_err(OpenError::io(RESOLVE))?;
        // The parent's handle opens before `dir` exists, so its sync reports a writeback error of `dir`'s entry;
        // its error waits for the directory's making, which answers an existing path first.
        let parent = dir.parent().unwrap_or(dir);
        let above = match fs::symlink_metadata(parent) {
            Ok(found) if found.is_dir() => open_dir(parent),
            Ok(_) => Err(ErrorKind::NotADirectory.into()),
            Err(error) => Err(error),
        };
        DirBuilder::new()
            .mode(OWNER_DIR)
            .create(dir)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => OpenError::PathExists,
                _ => OpenError::io("make the spool directory")(error),
            })?;
        let above = above.map_err(OpenError::io("open the spool directory's parent"))?;
        fs::set_permissions(dir, Permissions::from_mode(OWNER_DIR))
            .map_err(OpenError::io("set the spool directory's mode"))?;
        let live = open_dir(dir).map_err(OpenError::io("open the spool directory"))?;
        live.try_lock()
            .map_err(|error| OpenError::io(LIVE)(error.into()))?;
        fresh(
            &dir.join(LOCK_FILE),
            [
                "create the spool's lock file",
                "set the spool's lock file's mode",
                "sync the spool's lock file",
            ],
        )?;
        let path = dir.join(FILE_NAME);
        fresh(
            &path,
            [
                "create the spool file",
                "set the spool file's mode",
                "sync the spool file",
            ],
        )?;
        // `_made` keeps the entry's index descriptor open through `connect` and `Self::lay`.
        let _made = Share::take(&path).ok_or(MISMATCH)?;
        let base = i64::try_from(millis << BASE_SHIFT).expect("a base below 2^63");
        Self::lay(
            connect(&path)?,
            dir,
            base,
            &File::sync_all,
            Some(live),
            Some(above),
        )
    }

    /// `lay` runs `create`'s steps on the engine's connection to the empty file: `synchronous=FULL`, the switch
    /// to the write-ahead log, a call to `sync` for the directory's handle `live`, a call to `sync` for the
    /// parent's handle `above`, the layout transaction, a last call to `sync` for `live`, and `adopt`, which runs
    /// no further sync; a handle that is `None` is not synced. It keeps the connection's hooks and takes `sync`
    /// as an argument, so the unit tests reach a refused commit of the switch and the order of the syncs around
    /// the layout's commit.
    fn lay(
        connection: Connection,
        dir: &Path,
        base: i64,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        live: Option<File>,
        above: Option<File>,
    ) -> Result<Self, OpenError> {
        const WAL: &str = "switch to the write-ahead log";
        const LAYOUT: &str = "write the first layout";
        // The connection closes before `live` releases the directory's lock on every return.
        let connection = LiveConnection {
            db: connection,
            log: None,
            indexed: None,
            live,
        };
        let synced = |handle: Option<&File>, step| match handle {
            Some(handle) => sync(handle).map_err(OpenError::io(step)),
            None => Ok(()),
        };
        full(&connection)?;
        let mode: String = connection
            .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine(WAL))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::Failed { step: WAL, code: 0 });
        }
        // The first read in the log's mode makes the log and its index, so the syncs below cover their names.
        connection
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(OpenError::engine(WAL))?;
        // The directory's sync also covers the engine's unlink of the journal that the switch to the log used.
        synced(connection.live.as_ref(), DIR_SYNC)?;
        synced(above.as_ref(), PARENT_SYNC)?;
        write_layout(&connection, base).map_err(OpenError::engine(LAYOUT))?;
        synced(connection.live.as_ref(), DIR_SYNC)?;
        let LiveConnection { db, live, .. } = connection;
        Self::adopt(db, &dir.join(FILE_NAME), live, Some(base), &|_| Ok(()))
    }

    /// `open` requires an existing spool at `dir`: a directory with a regular file `spool.db`. Before
    /// connecting, `open` rejects group or other permissions on `dir` or `spool.db` with `ModeBits`. In `sound`, a
    /// `spool.db` with the same UID as a new pipe, one hard link, and a length of zero or one byte yields
    /// `ApplicationId { found: 0 }`. For a longer file, `open` yields `Failed` where a rollback
    /// journal exists, the log has an irregular file type, or the log or its index is a regular file with more
    /// than one hard link.
    /// After the `dir` mode check and before the `spool.db` mode check, `open` refuses a `spool.db` whose owner
    /// differs from the owner UID of a new pipe, with `Failed` at "find the spool's files under this process's user"
    /// and code 0. After the `spool.db` mode
    /// check passes, `sound` refuses a `spool.db` with more than one hard link with `Failed` at "find the spool file
    /// under one name" and code 0.
    /// For a regular log file with one hard link, `sound` rejects an owner mismatch at "find the spool's files
    /// under this process's user" and a nonempty log missing either the owner read bit or the owner write bit at
    /// "find the spool's log as a regular file", each with code 0; an empty log passes whatever its mode.
    /// An index of irregular file type yields `Failed` at "find the spool's log as a regular file" with code 0.
    /// Admission checks the application id, layout and base in one read transaction, and the connection the
    /// handle keeps reads these entries and runs both size guards again before its first read. The operational
    /// connection then sets and verifies `synchronous=FULL`. The first handle checks the file under `dir`'s
    /// exclusive advisory lock; while another SQLite client holds the file and its log holds frames, that check
    /// answers `Failed` with the engine's busy code 5 once the busy timeout has passed, and changes nothing.
    /// If the check passes and the log is nonempty, `empty_log` calls `rewrite` and then truncates the log before
    /// `open` returns the handle.
    /// Under the exclusive lock, after `check_quiescent` succeeds and before `kept` opens the connection, `repair`
    /// sets mode 0600 by path when the log is an empty regular file with one hard link, the same UID as a new pipe, and
    /// its low nine permission bits differ from 0600.
    /// Admission compares the stored schema rows with the layout's expected rows in the same read transaction, after
    /// validating `main.user_version` and before reading `base.position`. A mismatch immediately returns
    /// `OpenError::Schema` under either lock.
    /// After `check_quiescent` succeeds under the exclusive lock, the first handle applies `index_owner_only` to
    /// `spool.db-shm` before opening the kept connection.
    /// SQLite's `sqlite3WalOpen` opens `spool.db-wal` with `SQLITE_OPEN_CREATE` at the kept connection's first
    /// read. Where that read makes the log under the exclusive lock, the directory sync after it makes the log's
    /// name durable on storage that honors a directory sync: `open` opened the directory's handle before the read
    /// and syncs it once. A directory handle's sync reports each writeback error of the directory recorded since
    /// the handle's open, once. It can also report one recorded before its open that no descriptor had been told
    /// of. It never reports one that another descriptor was told of before this handle opened. The engine's own
    /// directory sync is such a descriptor. In the window that the limit below names, a
    /// joiner's passed sync is no evidence for the name of a log that another opener made.
    /// A failed shared-lock join releases the lock, allowing the retry to acquire the exclusive lock.
    ///
    /// `open` waits up to the busy timeout for another `open` of the same directory.
    ///
    /// # Errors
    ///
    /// `open` returns `NoSpoolFile`, `ModeBits`, `ApplicationId`, `Layout`, or `Schema` for the corresponding
    /// validation errors. For other failures, `Failed` identifies the step. In `empty_log`, a busy `BEGIN IMMEDIATE` or
    /// checkpoint returns `Failed` at "empty the spool's log" with code 5; another engine error of
    /// `PRAGMA main.page_size`, `BEGIN IMMEDIATE`, `ROLLBACK` or the checkpoint returns `Failed` there with the
    /// engine's code. A failed open, read, write or sync of the log returns `Failed` at "sync the spool's log" with
    /// the system's code, and a log whose opened file differs from its checked entry or has a second name returns
    /// `Failed` at "find the spool's log as a regular file" with code 0.
    /// `held_log` requires the opened `-wal` file to be a regular file.
    /// When `compare` detects a log/index header mismatch, `whole_header` rejects the log header, or
    /// `index_header(share, path)` returns `None`, the open
    /// returns `Failed` at "compare the log with the engine's index" with code 0.
    /// The mode checks resolve entries by name, so the
    /// caller must keep `dir` and its entries stable throughout the call and the handle's lifetime, under
    /// the directory-lock and ownership contract of [`Self::create`].
    ///
    /// If the directory's sync fails, the engine attempts to remove the empty log when the last connection closes.
    /// A later successful `open` leaves both the earlier log's removal and the durability of its directory entry
    /// uncertain. `admit` calls `empty_log` behind a successful `sync(live)`, so an `open` whose directory sync
    /// fails returns before `rewrite` or the log checkpoint.
    ///
    /// A power loss after the `PRAGMA main.wal_checkpoint(TRUNCATE)` of `empty_log` and before its last `sync`
    /// can leave the log's truncation unpersisted.
    pub fn open(dir: &Path) -> Result<Self, OpenError> {
        Self::enter(dir, connect, |dir: &Path| File::open(dir), &File::sync_all)
    }

    pub fn open_sole(dir: &Path) -> Result<Self, OpenError> {
        Self::enter_sole(dir, Lock::Sole)
    }

    pub fn open_sole_held(dir: &Path) -> Result<Self, OpenError> {
        Self::enter_sole(dir, Lock::Held)
    }

    fn enter_sole(dir: &Path, lock: Lock) -> Result<Self, OpenError> {
        let (hold, now) = (|dir: &Path| File::open(dir), std::time::Instant::now);
        let sync = &File::sync_all;
        Self::enter_by(Some(lock), dir, connect, hold, sync, now, sleep_to_retry)
    }

    /// The file's hold stands through the fold's last sync and remains set if the fold fails.
    pub fn fold(&self) -> Result<(), OpenError> {
        let mut slot = self.lock();
        let (step, code) = (CLOSED, 0);
        let connection = slot.as_mut().ok_or(OpenError::Failed { step, code })?;
        let share = connection.indexed.as_ref().ok_or(MISMATCH)?;
        let _gate = Gate(Some(share.0));
        let turn = share.turn(Asker::Ack, std::time::Instant::now(), BUSY_TIMEOUT);
        let (step, code) = (EMPTY, 5);
        turn.ok_or(OpenError::Failed { step, code })?;
        if share.hold() == Hold::Open {
            return Ok(());
        }
        share.with(|entry| entry.hold = Hold::Folding);
        let (share, owed) = (Some(share), Owed::Stood);
        let folded = empty_log(&mut connection.db, share, &self.path, owed, &self.log_sync);
        connection.file(|entry| entry.hold = Hold::settled(folded.is_err()));
        if !connection.is_autocommit() {
            *slot = None;
            self.dead.store(true, Ordering::Relaxed);
        }
        folded
    }

    /// Dropping `create`'s handle releases `dir`'s advisory lock before `open_sole` tries to acquire it. Where
    /// another opener still holds the lock when retries end, `create_sole` returns `open_sole`'s error and the new
    /// spool stays in place.
    pub fn create_sole(dir: &Path, now: Timestamp) -> Result<Self, OpenError> {
        drop(Self::create(dir, now)?);
        Self::open_sole(dir)
    }

    /// `enter` runs `open` with the functions that open the kept connection, open the directory's handle and
    /// sync that handle as arguments, so the unit tests reach each step.
    fn enter(
        dir: &Path,
        connect: impl Fn(&Path) -> Result<Connection, OpenError>,
        hold: impl FnOnce(&Path) -> std::io::Result<File>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
    ) -> Result<Self, OpenError> {
        Self::enter_then(
            dir,
            connect,
            hold,
            sync,
            std::time::Instant::now,
            sleep_to_retry,
        )
    }

    /// `retry` receives the shared elapsed-time clock and the error to return if it declines another attempt.
    fn enter_then(
        dir: &Path,
        connect: impl Fn(&Path) -> Result<Connection, OpenError>,
        hold: impl FnOnce(&Path) -> std::io::Result<File>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        now: impl Fn() -> std::time::Instant,
        retry: impl FnMut(&dyn Fn() -> Duration, &OpenError) -> bool,
    ) -> Result<Self, OpenError> {
        Self::enter_as(false, dir, connect, hold, sync, now, retry)
    }

    fn enter_as(
        sole: bool,
        dir: &Path,
        connect: impl Fn(&Path) -> Result<Connection, OpenError>,
        hold: impl FnOnce(&Path) -> std::io::Result<File>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        now: impl Fn() -> std::time::Instant,
        retry: impl FnMut(&dyn Fn() -> Duration, &OpenError) -> bool,
    ) -> Result<Self, OpenError> {
        let sole = sole.then_some(Lock::Sole);
        Self::enter_by(sole, dir, connect, hold, sync, now, retry)
    }

    fn enter_by(
        sole: Option<Lock>,
        dir: &Path,
        connect: impl Fn(&Path) -> Result<Connection, OpenError>,
        hold: impl FnOnce(&Path) -> std::io::Result<File>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        now: impl Fn() -> std::time::Instant,
        mut retry: impl FnMut(&dyn Fn() -> Duration, &OpenError) -> bool,
    ) -> Result<Self, OpenError> {
        let dir = &resolve(dir).map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => OpenError::NoSpoolFile,
            _ => OpenError::io(RESOLVE)(error),
        })?;
        let directory = entry(dir, fs::Metadata::is_dir)?;
        if directory.permissions().mode() & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        let user = run_user().map_err(OpenError::io(OWNER))?;
        let path = dir.join(FILE_NAME);
        let file = entry(&path, fs::Metadata::is_file)?;
        owned(&file, user)?;
        if file.permissions().mode() & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        sound(&path, user)?;
        let gate = gate(dir);
        let live = hold(dir).map_err(OpenError::io("open the spool directory"))?;
        let started = now();
        let elapsed = || now() - started;
        if let Some(gate) = &gate {
            until(elapsed, || gate.try_lock())?;
        }
        let gated = gate.is_some();
        let mut answer = OpenError::io(LIVE)(TryLockError::WouldBlock.into());
        loop {
            // Exclusive: no live handle. Shared: other holders, which the check below tells apart.
            let exclusive = match live.try_lock() {
                Ok(()) => Some(true),
                Err(TryLockError::WouldBlock) if sole.is_some() || !gated => None,
                Err(TryLockError::WouldBlock) => match live.try_lock_shared() {
                    Ok(()) => Some(false),
                    Err(TryLockError::WouldBlock) => None,
                    Err(TryLockError::Error(error)) => return Err(OpenError::io(LIVE)(error)),
                },
                Err(TryLockError::Error(error)) => return Err(OpenError::io(LIVE)(error)),
            };
            if let Some(exclusive) = exclusive {
                if elapsed() >= BUSY_TIMEOUT {
                    return Err(answer);
                }
                // `_attempt` keeps the entry's descriptor open across the attempt's connections: an entry's last
                // `Share` closes it, and that close ends every record lock the process holds on the index.
                let _attempt = Share::take(&path).ok_or(MISMATCH)?;
                match check_quiescent(&path, user) {
                    Ok((base, _)) if exclusive => {
                        index_owner_only(&sidecar(&path, "-shm"), user)?;
                        let log = sidecar(&path, "-wal");
                        let (owed, prior) = match optional_metadata(&log)? {
                            Some(found) => (Owed::Stood, repair(&log, &found, user)?),
                            None => (Owed::Made, None),
                        };
                        let mut live = Some(live);
                        let lock = match (sole, gated) {
                            (Some(lock), _) => lock,
                            (None, true) => Lock::Shared,
                            (None, false) => Lock::Kept,
                        };
                        let opened = kept(&connect, &path, user).and_then(|kept| {
                            Self::admit_as(kept, &path, &mut live, Some(base), sync, lock, owed)
                        });
                        match opened {
                            Err(error) => {
                                if let Some((identity, mode)) = prior
                                    && live.is_some()
                                    && let Some(now) = optional_metadata(&log)?
                                    && empty_identity(&now, user) == Some(identity)
                                    && now.permissions().mode() & 0o7777 == OWNER_FILE
                                {
                                    fs::set_permissions(&log, Permissions::from_mode(mode))
                                        .map_err(OpenError::io(LOG))?;
                                }
                                return Err(error);
                            }
                            Ok(handle) => return Ok(handle),
                        }
                    }
                    Ok((base, log)) => {
                        if let Some(kept) = joined(&connect, &path, user)? {
                            let owed = if log == 0 { Owed::Nothing } else { Owed::Bytes };
                            let live = &mut Some(live);
                            return Self::admit(kept, &path, live, Some(base), sync, true, owed);
                        }
                        live.unlock().map_err(OpenError::io(LIVE))?;
                    }
                    // An engine connection holds the file: beside live handles it is theirs.
                    Err(OpenError::Failed { step: CHECK, code })
                        if !exclusive && code & 0xff == 5 =>
                    {
                        if let Some(kept) = joined(&connect, &path, user)? {
                            return Self::adopt(kept, &path, Some(live), None, sync);
                        }
                        live.unlock().map_err(OpenError::io(LIVE))?;
                    }
                    Err(OpenError::Failed { step: CHECK, code })
                        if !exclusive || code & 0xff == 5 =>
                    {
                        answer = OpenError::Failed { step: CHECK, code };
                        live.unlock().map_err(OpenError::io(LIVE))?;
                    }
                    Err(error) => return Err(error),
                }
            } else if gated
                && let Some(owner) = Share::take(&path)
                    .filter(|share| share.with(Indexed::owned))
                    .map(Share::clear)
                    .transpose()?
                && (sole != Some(Lock::Held) || owner.hold() == Hold::Held)
                && let Some(kept) = joined(&connect, &path, user)?
            {
                return Self::admit(kept, &path, &mut None, None, sync, true, Owed::Nothing);
            }
            if !retry(&elapsed, &answer) {
                return Err(answer);
            }
        }
    }

    /// `adopt` uses `Owed::Nothing` for the newly created spool and for a join beside a live connection.
    fn adopt(
        connection: Connection,
        path: &Path,
        mut live: Option<File>,
        expected: Option<i64>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
    ) -> Result<Self, OpenError> {
        let live = &mut live;
        Self::admit(connection, path, live, expected, sync, true, Owed::Nothing)
    }

    /// When `empty_log` returns an error, `admit` drops the connection before clearing `HOLD`.
    /// An error before the `live.try_lock_shared()` call leaves the file in `held`, so the caller still holds its
    /// lock. If `shared` is `Err`, `connection` owns the file and drops it as `admit` returns the error. When `share`
    /// is false, an error of `PRAGMA wal_autocheckpoint = 0` or of the last `set_db_config` also leaves the file in
    /// `held`.
    fn admit(
        connection: Connection,
        path: &Path,
        held: &mut Option<File>,
        expected: Option<i64>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        share: bool,
        owed: Owed,
    ) -> Result<Self, OpenError> {
        let lock = if share { Lock::Shared } else { Lock::Kept };
        Self::admit_as(connection, path, held, expected, sync, lock, owed)
    }

    fn admit_as(
        connection: Connection,
        path: &Path,
        held: &mut Option<File>,
        expected: Option<i64>,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
        lock: Lock,
        owed: Owed,
    ) -> Result<Self, OpenError> {
        use rusqlite::functions::FunctionFlags;
        let mut connection = LiveConnection {
            db: connection,
            log: None,
            indexed: Some(Share::take(path).ok_or(MISMATCH)?.clear()?),
            live: None,
        };
        connection
            .set_db_config(HOLD, true)
            .map_err(OpenError::engine(HOLD_STEP))?;
        connection
            .set_db_config(STABLE_PLANS, true)
            .map_err(OpenError::engine(PLANS))?;
        let base = check(&connection)?;
        if expected.is_some_and(|expected| expected != base) {
            return Err(OpenError::Failed {
                step: CHECK,
                code: 0,
            });
        }
        connection.log = held_log(path)?;
        connection
            .create_scalar_function(
                "spool_check_size",
                7,
                FunctionFlags::SQLITE_UTF8
                    | FunctionFlags::SQLITE_DETERMINISTIC
                    | FunctionFlags::SQLITE_DIRECTONLY,
                |ctx| {
                    let budget: i64 = ctx.get(0)?;
                    let mut total = 0i64;
                    for index in 1..7 {
                        total = total.saturating_add(ctx.get::<Option<i64>>(index)?.unwrap_or(0));
                    }
                    if total > budget {
                        return Err(rusqlite::Error::SqliteFailure(
                            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_TOOBIG),
                            None,
                        ));
                    }
                    Ok(true)
                },
            )
            .map_err(OpenError::engine("register delivery size check"))?;
        full(&connection)?;
        if let Some(live) = held.as_ref() {
            if let Err(error) = sync(live) {
                if fs::symlink_metadata(sidecar(path, "-wal")).is_ok_and(|log| log.len() == 0) {
                    // The sync's error is the answer, also where this release fails.
                    let _ = connection.set_db_config(HOLD, false);
                }
                return Err(OpenError::io(DIR_SYNC)(error));
            }
            connection.file(|entry| entry.hold = Hold::settled(lock == Lock::Held));
            empty_log(
                &mut connection.db,
                connection.indexed.as_ref(),
                path,
                owed,
                sync,
            )?;
            if lock == Lock::Shared {
                let started = std::time::Instant::now();
                let shared = until(|| started.elapsed(), || live.try_lock_shared());
                connection.live = held.take();
                shared?;
            }
        } else if !matches!(owed, Owed::Nothing) {
            return Err(OpenError::Failed {
                step: LIVE,
                code: 0,
            });
        }
        connection
            .query_row("PRAGMA wal_autocheckpoint = 0", [], |_| Ok(()))
            .map_err(OpenError::engine("turn the automatic checkpoint off"))?;
        if matches!(lock, Lock::Sole | Lock::Held) {
            connection.file(|entry| entry.sole = entry.sole.take().or(held.take()));
        }
        if !connection.sole() {
            connection
                .set_db_config(HOLD, false)
                .map_err(OpenError::engine(HOLD_STEP))?;
        }
        connection.live = connection.live.or(held.take());
        let fault_flag = connection.file(|entry| Arc::clone(&entry.fault_flag));
        Ok(Self {
            base,
            dead: AtomicBool::new(false),
            fault_flag: fault_flag.unwrap_or_default(),
            connection: Mutex::new(Some(connection)),
            path: path.to_owned(),
            frames: MAX_FRAMES,
            budget: BUDGET,
            threshold: THRESHOLD,
            synced: AtomicBool::new(false),
            lowered: AtomicBool::new(false),
            threshold_sql: "PRAGMA main.wal_checkpoint(FULL)",
            truncate_sql: "PRAGMA main.wal_checkpoint(TRUNCATE)",
            commit_sql: "COMMIT",
            log_sync: File::sync_all,
        })
    }

    /// `append` stores `arrival` as a new delivery of `source` and returns its position once the commit is
    /// synced. A source's k-th append takes B + k, also when its key repeats.
    ///
    /// # Errors
    ///
    /// `append` returns `Refused` if the payload exceeds 1,048,576 bytes, the arrival names more than 65,280
    /// subjects, or the source has reached its last position, the lesser of B + 2^20 and 2^63 - 1; that last
    /// refusal carries the detail [`EXHAUSTED`], and the producer keeps the arrival for the replacement spool.
    /// The bound leaves every later millisecond's delivery positions free; a stored row above it is damage.
    /// Refusal leaves storage unchanged.
    /// `Unavailable` with the detail [`LOG_FULL`] where the log has no room for the write, and for a write lock
    /// that stays held past the busy timeout. A full log or busy lock leaves deliveries and positions unchanged.
    /// If rollback leaves the transaction open, the handle closes.
    /// `append` also returns `Unavailable` for another pre-commit engine error, a failed read of the log's length or
    /// header, or a failed handle. `append` returns `OutcomeUnknown` for an error of the
    /// commit itself, after which the handle has failed.
    pub fn append(&self, source: &SourceId, arrival: &Arrival) -> Result<Position, PortError> {
        const RAISE: &str = "raise the source's last position";
        const INSERT: &str = "insert the delivery";
        self.run(|connection| {
            if arrival.payload().len() > MAX_BODY_LEN {
                return Err(Fault::Refused("the payload is longer than 1,048,576 bytes"));
            }
            if arrival.subjects().len() > MAX_SUBJECTS {
                return Err(Fault::Refused("the arrival names more than 65,280 subjects"));
            }
            let subjects: Vec<u8> = arrival.subjects().iter().flat_map(|id| id.to_bytes()).collect();
            let write = begin(connection, Asker::Append)?;
            // Under the write lock, `range` checks the source row and tests for a conflicting delivery in one
            // snapshot, so the position after `last` holds no delivery when the row passes.
            let (last, acked) = self.range(&write, source)?;
            if last == self.base.saturating_add(1 << BASE_SHIFT) {
                return Err(Fault::Refused(EXHAUSTED));
            }
            let (name, last) = (source.as_str().as_bytes(), last + 1);
            let long = self.room(connection, WriteKind::Append)?;
            write
                .execute_kept(
                    "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?3)
                     ON CONFLICT (name) DO UPDATE SET last = ?2",
                    params![name, last, acked],
                )
                .map_err(Fault::engine(RAISE))?;
            write
                .execute_kept(
                    "INSERT INTO delivery (source, position, key, kind, subjects, payload, correlation, task)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        name,
                        last,
                        arrival.key().as_str().as_bytes(),
                        arrival.kind().as_str().as_bytes(),
                        subjects,
                        arrival.payload(),
                        arrival.correlation_id().map(|id| id.to_bytes()),
                        arrival.task().map(|id| id.to_bytes()),
                    ],
                )
                .map_err(Fault::engine(INSERT))?;
            let at = position(last)?;
            write.execute_batch(self.commit_sql).map_err(Fault::Commit)?;
            self.synced.store(true, Ordering::Relaxed);
            Ok((at, long))
        })
    }

    /// `acked` returns the source's acknowledged position, B for a source with no append.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed read or a failed handle.
    pub fn acked(&self, source: &SourceId) -> Result<Position, PortError> {
        self.run(|connection| {
            let (_, acked) = self.range(connection, source)?;
            Ok((position(acked)?, false))
        })
    }

    /// `replacement` creates the successor spool at `dir` with the creation time `now` and returns its handle.
    /// The method returns [`OpenError::NowOutOfRange`] if `now` is zero or at least 2^43 milliseconds.
    /// The method returns [`OpenError::NowNotLater`] if `now` is less than 2 milliseconds after the creation time in this handle's base.
    /// Both time checks precede path resolution, even on a closed handle.
    /// The host supplies a `dir` outside this spool's directory that meets the requirements of [`IntakeSpool::create`].
    /// A passed call gives a base of this spool's base plus 2^21 or more, above this spool's ceiling, so each
    /// position of the successor stands above every position this spool issued and every cursor a kernel kept
    /// from it. For a spool created in the last two milliseconds under 2^43 the call refuses every `now`.
    ///
    /// # The host's order
    ///
    /// 1. The host watches [`IntakeSpool::left`] of each source it feeds, or meets a producer's [`EXHAUSTED`],
    ///    or meets a persistent, size-based `append` refusal ([`FILE_FULL`]).
    /// 2. It calls `replacement` on a handle of the newest spool.
    /// 3. It points every producer at the new spool, and each producer appends its kept arrival there under
    ///    the same key, so that every later append goes to the new spool.
    /// 4. The kernel drains the old spool through `intake`, which commits each chunk before acknowledging it.
    ///    After every append routed to the old spool has returned, the host checks `acked` and `last` for each
    ///    source it feeds and continues the drain until the two positions match for every source.
    /// 5. The host stops scheduling `intake` on the old spool, waits for its running `intake` calls to return,
    ///    and builds a new kernel value over a handle on the new spool.
    ///
    /// # The host's rules
    ///
    /// - Every producer moves at step (3). If a producer appends through the old handle after the kernel
    ///   finishes draining the old spool, the delivery stays unread.
    /// - The kernel moves at step (5). A kernel built over the new handle before the drain passes over the old
    ///   spool's unread deliveries, which stay stored and readable through the old handle; a read of the old
    ///   spool after a position of the new one answers `Refused`.
    /// - The host creates at most one successor per spool, using a handle to the newest spool. For two
    ///   successors created from the same handle, equal `now` values give identical position ranges, and `now`
    ///   values one millisecond apart give adjacent ranges.
    /// - The host names every source it feeds; step (1) watches and step (4) waits for the named sources.
    ///
    /// If the call's [`IntakeSpool::create`] fails, the host retries at a fresh path with `now` at least two
    /// milliseconds greater than the failed call's `now`. The host leaves any directory the failed call
    /// created unused and continues to use pre-existing directories as before.
    ///
    /// # Errors
    ///
    /// If the source file carries a failed-sync mark, the method returns `Failed` at "find the spool's log clear of a failed sync", even on a closed handle.
    /// If the source file remains held, the method returns `Failed` at "begin the write" with code 5.
    pub fn replacement(&self, dir: &Path, now: Timestamp) -> Result<IntakeSpool, OpenError> {
        let millis = now.as_millis();
        if millis == 0 || millis >= NOW_LIMIT {
            return Err(OpenError::NowOutOfRange);
        }
        let earlier = self.base.unsigned_abs() >> BASE_SHIFT;
        if millis < earlier.saturating_add(2) {
            return Err(OpenError::NowNotLater {
                earlier: Timestamp::from_millis(earlier),
            });
        }
        if let Some(share) = Share::take(&self.path) {
            let me = std::thread::current().id();
            if share.with(|entry| entry.hold == Hold::Folding && entry.gate != Some(me)) {
                let _gate = Gate(Some(share.0));
                share.turn(Asker::Append, std::time::Instant::now(), BUSY_TIMEOUT);
            }
            let (step, code) = (WRITE, 5);
            if share.clear()?.hold() != Hold::Open {
                return Err(OpenError::Failed { step, code });
            }
        }
        Self::create(dir, now)
    }

    /// `left` returns the count of positions `source` has left in this spool: its ceiling, the lesser of
    /// B + 2^20 and 2^63 - 1, less its last position. A source the spool never saw reads the whole range, 2^20,
    /// or 2^20 - 1 in a spool created in the last millisecond under 2^43. Each accepted append lowers the count
    /// by one, and a refused append and an acknowledgement preserve it. `left` measures the remaining capacity
    /// for `source` at the time of the call. A source is drained where `acked` equals `last`, and exhausted
    /// where `left` is 0.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed read or a failed handle.
    pub fn left(&self, source: &SourceId) -> Result<u64, PortError> {
        self.run(|connection| {
            let (last, _) = self.range(connection, source)?;
            Ok((
                self.base.saturating_add(1 << BASE_SHIFT).abs_diff(last),
                false,
            ))
        })
    }

    /// Returns the position before the first delivery of every source in this spool.
    #[must_use]
    pub const fn base_position(&self) -> Position {
        Position::new(self.base.unsigned_abs()).expect("the spool base is positive")
    }

    /// `last` returns the source's last position, or [`Self::base_position`] if the source has never appended.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed read or a failed handle.
    pub fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.run(|connection| {
            let (last, _) = self.range(connection, source)?;
            Ok((position(last)?, false))
        })
    }

    /// `last_as_found` returns `source`'s stored `last`, defaulting to the spool's base for a missing row. The lookup
    /// preserves the contents of `spool.db`, its log, and its index.
    pub fn last_as_found(dir: &Path, source: &SourceId) -> Result<Position, OpenError> {
        let path = resolve(dir)
            .map_err(OpenError::io(RESOLVE))?
            .join(FILE_NAME);
        let user = run_user().map_err(OpenError::io(OWNER))?;
        let (connection, base, _) = quiescent(&path, user)?;
        let sql = "SELECT last FROM source WHERE name = ?1";
        let last = connection
            .query_row(sql, [source.as_str().as_bytes()], |row| row.get(0))
            .optional()
            .map_err(OpenError::engine(RANGE))?;
        position(last.unwrap_or(base)).map_err(|_| OpenError::Failed {
            step: RANGE,
            code: 0,
        })
    }

    /// `is_dead` returns `true` after a call returns with the handle's connection closed, or after `Indexed::mark`
    /// marks the handle's file. A call that races `Indexed::mark` may return either answer. Later calls that use the
    /// connection return `Unavailable`; [`IntakeSpool`] lists the causes.
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed) || self.fault_flag.load(Ordering::Relaxed)
    }

    /// `run` answers `Unavailable` on a failed handle before `body` runs, and settles `body`'s fault.
    fn run<T>(
        &self,
        body: impl Fn(&LiveConnection) -> Result<(T, bool), Fault>,
    ) -> Result<T, PortError> {
        let mut slot = self.lock();
        let me = Some(std::thread::current().id());
        let free = slot.as_ref().and_then(|kept| kept.indexed.as_ref());
        let free = free.filter(|share| share.with(|entry| entry.gate != me));
        let _gate = Gate(free.map(|share| share.0));
        let Some(connection) = slot.as_mut() else {
            let detail = "the spool handle closed after an engine error";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        };
        let mut answer = body(connection);
        if matches!(answer, Err(Fault::LogFull)) && connection.is_autocommit() {
            answer = match checkpoint(connection, self.truncate_sql, true) {
                Ok(Checkpoint::Complete) => match body(connection) {
                    Err(Fault::FileFull) => Err(Fault::LogFull),
                    retried => retried,
                },
                Ok(Checkpoint::Held) => Err(Fault::LogFull),
                Ok(Checkpoint::Failed(error)) => Err(Fault::Engine("truncate the log", error)),
                Err(error) => {
                    connection.file(|entry| entry.meets(&error));
                    Err(Fault::Engine(TIMEOUT, error))
                }
            };
        }
        // When restoring `FULL` fails, `Fault::Lowered(Some(wrapped), _)` preserves the fault from `ack`'s `body`
        // for file marking.
        let met = match &answer {
            Err(Fault::Lowered(Some(wrapped), _)) => Some(&**wrapped),
            answer => answer.as_ref().err(),
        };
        if let Some(Fault::Commit(error) | Fault::Engine("truncate the log", error)) = met {
            connection.file(|entry| entry.meets(error));
        }
        let answer = match answer {
            Ok((value, long)) => {
                if long && self.copy(connection).is_err() {
                    *slot = None;
                }
                Ok(value)
            }
            Err(fault) => {
                let answer = fault.settle(&mut slot);
                if slot.as_ref().is_some_and(|kept| !kept.is_autocommit()) {
                    // Dropping the kept connection releases the open transaction's lock.
                    *slot = None;
                }
                Err(answer)
            }
        };
        if slot.is_none() {
            self.dead.store(true, Ordering::Relaxed);
        }
        answer
    }

    fn copy(&self, connection: &mut LiveConnection) -> rusqlite::Result<()> {
        let reading = connection.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        });
        let Ok((0, log, copied)) = reading else {
            return Ok(());
        };
        if u64::try_from(log).is_ok_and(|log| log >= self.threshold)
            && log > copied
            && let Checkpoint::Failed(error) = checkpoint(connection, self.threshold_sql, false)
                .inspect_err(|error| _ = connection.file(|entry| entry.meets(error)))?
            && connection.file(|entry| entry.meets(&error)) == Some(true)
        {
            return Err(error);
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Option<LiveConnection>> {
        let mut slot = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.lowered.load(Ordering::Relaxed) || slot.iter().any(LiveConnection::marked) {
            *slot = None;
            self.dead.store(true, Ordering::Relaxed);
        }
        slot
    }

    fn room(&self, write: &LiveConnection, kind: WriteKind<'_>) -> Result<bool, Fault> {
        const ROOM: &str = "check the log's room";
        let number = |sql| {
            let found = write.query_row(sql, [], |row| row.get::<_, i64>(0));
            found.map_err(Fault::engine(ROOM))
        };
        let count = |sql| Ok(u64::try_from(number(sql)?).unwrap_or(0));
        let damaged = || {
            Fault::Open(OpenError::Failed {
                step: ROOM,
                code: 11,
            })
        };
        let free_pages = || {
            let free = i32::try_from(number("PRAGMA freelist_count")?).map_err(|_| damaged())?;
            Ok(u64::from(free.cast_unsigned()))
        };
        let pages = count("PRAGMA page_count")?;
        let more = match kind {
            WriteKind::Append => {
                let more = pages.saturating_add(2 * GROWTH);
                if more > self.frames {
                    return Err(Fault::FileFull);
                }
                if pages >= self.budget {
                    let free = free_pages()?;
                    if free.saturating_add(LAYOUT_PAGES) > pages {
                        return Err(damaged());
                    }
                    if pages - free >= self.budget {
                        return Err(Fault::FileFull);
                    }
                }
                more
            }
            WriteKind::Ack {
                name,
                through,
                acked,
            } if pages > DRAIN => {
                let covered: i64 = write
                    .query_row(
                        "SELECT count(*) FROM
                         (SELECT 1 FROM delivery WHERE source = ?1 AND position <= ?2 LIMIT ?3)",
                        params![name, through, through - acked + 1],
                        |row| row.get(0),
                    )
                    .map_err(Fault::engine(ROOM))?;
                if covered > through - acked {
                    return Err(Fault::Damage);
                }
                let vacuum = count("PRAGMA auto_vacuum")?;
                let reserve = if vacuum == 0 && count("PRAGMA secure_delete")? != 1 {
                    DRAIN
                } else if vacuum != 0 && pages > MAX_FRAMES - GROWTH {
                    // Each pointer map covers at least 96 other pages. Full vacuum also relocates
                    // live pages into free slots, including slots already free before the delete.
                    let free = if vacuum == 1 { free_pages()? } else { 0 };
                    let touched = (covered.unsigned_abs() + 1) * GROWTH;
                    let bound = MAX_PAGES.div_ceil(96) + 8 * (free + touched);
                    bound.clamp(DRAIN, pages)
                } else {
                    pages
                };
                reserve.saturating_add(GROWTH)
            }
            WriteKind::Ack { .. } => pages.saturating_add(GROWTH),
        };
        let page = count("PRAGMA page_size")?;
        let end = |mut log: &File| log.seek(SeekFrom::End(0));
        #[cfg(test)]
        let end = |log| tests::stand_in(&sidecar(&self.path, "-wal"), || end(log));
        let log = write.log.as_ref().map_or(Ok(0), end);
        let log = log.map_err(OpenError::io(METADATA)).map_err(Fault::Open)?;
        if within(&self.path, page, log, more, self.frames).map_err(Fault::Open)? {
            return Ok(whole(page, log) >= self.threshold);
        }
        Err(Fault::LogFull)
    }

    /// The source's `(last, acked)`, `(B, B)` for a source with no row. A stored row keeps
    /// `B <= acked <= last` and `B < last <= min(B + 2^20, 2^63 - 1)`, and each delivery of the source stands
    /// in `(acked, last]`; a source with no row has no delivery.
    fn range(&self, connection: &Connection, source: &SourceId) -> Result<(i64, i64), Fault> {
        // One SQL statement checks the source row and its deliveries against the same snapshot.
        let stored = connection
            .query_row_kept(
                "SELECT s.last, s.acked,
                   EXISTS (SELECT 1 FROM delivery WHERE source = ?1 AND position <= s.acked)
                   OR EXISTS (SELECT 1 FROM delivery WHERE source = ?1 AND position > s.last)
                   OR EXISTS (SELECT 1 FROM delivery WHERE source = ?1 AND position IS NULL)
                 FROM source AS s WHERE s.name = ?1
                 UNION ALL SELECT NULL, NULL, 1 WHERE NOT EXISTS (SELECT 1 FROM source WHERE name = ?1)
                   AND EXISTS (SELECT 1 FROM delivery WHERE source = ?1)",
                [source.as_str().as_bytes()],
                |row| {
                    let last = row.get::<_, Option<i64>>(0)?;
                    Ok((last, row.get::<_, Option<i64>>(1)?, row.get::<_, bool>(2)?))
                },
            )
            .optional()
            .map_err(Fault::engine(RANGE))?;
        match stored {
            None => Ok((self.base, self.base)),
            Some((Some(last), Some(acked), false))
                if acked >= self.base
                    && acked <= last
                    && last > self.base
                    && last <= self.base.saturating_add(1 << BASE_SHIFT) =>
            {
                Ok((last, acked))
            }
            Some(_) => Err(Fault::Damage),
        }
    }
}

impl Intake for IntakeSpool {
    /// `read` runs in one read transaction, so the source's positions and its rows come from one snapshot. The
    /// rows must be exactly the positions `start + 1` to `start + n`, with `start` the greater of `after` and
    /// the acknowledged position and `n` the lesser of `max` and the count after `start`; any other rows in
    /// that window, a repeated position among them, and a stored text or id that the core's constructors
    /// refuse, are damage, which fails the handle.
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        const BEGIN: &str = "begin the read";
        const ROWS: &str = "read the deliveries";
        self.run(|connection| {
            let after = signed(after)?;
            let max = i64::try_from(max).unwrap_or(i64::MAX);
            let read = Transaction::new_unchecked(connection, TransactionBehavior::Deferred)
                .map_err(Fault::engine(BEGIN))?;
            let (last, acked) = self.range(&read, source)?;
            if after > last {
                return Err(Fault::Refused(
                    "the read starts past the source's last position",
                ));
            }
            let start = after.max(acked);
            let count = max.min(last - start);
            let budget = i64::from(read.limit(Limit::SQLITE_LIMIT_LENGTH).map_err(Fault::engine(ROWS))?) - 8 - source.as_str().len() as i64;
            // The window's bound and a limit of one row past `count` let a repeated position anywhere in the
            // window shift the rows, which the checks below answer as damage.
            let mut statement = read
                .prepare_cached(
                    "SELECT position, key, kind, subjects, payload, correlation, task FROM delivery
                     WHERE source = ?1 AND position > ?2 AND position <= ?5
                       AND spool_check_size(?4, octet_length(key), octet_length(kind), octet_length(subjects),
                         octet_length(payload), octet_length(correlation), octet_length(task))
                     ORDER BY position LIMIT ?3",
                )
                .map_err(Fault::engine(ROWS))?;
            let rows = statement
                .query_map(
                    params![source.as_str().as_bytes(), start, count + 1, budget, start + count],
                    stored,
                )
                .map_err(Fault::engine(ROWS))?;
            let mut entries = Vec::new();
            for (offset, row) in (1..).zip(rows) {
                let (at, arrival) = row.map_err(Fault::engine(ROWS))?;
                if at.checked_sub(offset) != Some(start) {
                    return Err(Fault::Damage);
                }
                entries.push((position(at)?, arrival.ok_or(Fault::Damage)?));
            }
            if i64::try_from(entries.len()) != Ok(count) {
                return Err(Fault::Damage);
            }
            drop(statement);
            read.commit().map_err(Fault::engine("end the read"))?;
            let batch = Batch::new(position(start)?, entries).ok_or(Fault::Damage)?;
            Ok((batch, false))
        })
    }

    /// Repeated acknowledgements return before taking the write lock.
    /// An advancing acknowledgement updates the cursor and deletes the covered deliveries in one transaction.
    /// `Share::turn` gives an advancing acknowledgement an unowned gate at once.
    /// If the reserve exceeds the available log space, `ack` attempts a truncating checkpoint.
    /// A completed checkpoint permits one retry. A blocked checkpoint leaves the cursor and deliveries unchanged.
    /// The handle closes if rollback leaves the transaction open.
    /// After a successful commit of this handle, an advancing acknowledgement on a connection for which `sole`
    /// answers `true` commits at `PRAGMA synchronous = NORMAL`, and `ack` returns with the handle open only after
    /// the level reads back as `FULL`.
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        const SET: &str = "set the acknowledged position";
        const UNDO: &str = "roll the acknowledgement back";
        const LOWER: &str = "lower the sync level";
        let body = |connection: &LiveConnection| {
            let through = signed(through)?;
            let (_, acked) = self.range(connection, source)?;
            if through <= acked {
                return Ok(((), false));
            }
            if self.synced.load(Ordering::Relaxed) && connection.sole() {
                self.lowered.store(true, Ordering::Relaxed);
                connection
                    .execute_batch("PRAGMA synchronous = NORMAL")
                    .map_err(Fault::engine(LOWER))?;
            }
            let write = begin(connection, Asker::Ack)?;
            let (last, acked) = self.range(&write, source)?;
            if through > last || through <= acked {
                write.rollback().map_err(Fault::engine(UNDO))?;
                if through > last {
                    let detail = "the acknowledgement passes the source's last position";
                    return Err(Fault::Refused(detail));
                }
                return Ok(((), false));
            }
            let name = source.as_str().as_bytes();
            let long = self.room(
                connection,
                WriteKind::Ack {
                    name,
                    through,
                    acked,
                },
            )?;
            write
                .execute_kept(
                    "UPDATE source SET acked = ?2 WHERE name = ?1",
                    params![name, through],
                )
                .and_then(|_| {
                    write.execute_kept(
                        "DELETE FROM delivery WHERE source = ?1 AND position <= ?2",
                        params![name, through],
                    )
                })
                .map_err(Fault::engine(SET))?;
            connection.file(|entry| entry.lowered |= self.lowered.load(Ordering::Relaxed));
            write.commit().map_err(Fault::Commit)?;
            self.synced.store(true, Ordering::Relaxed);
            Ok(((), long))
        };
        self.run(|connection| {
            let answer = body(connection);
            if !self.lowered.load(Ordering::Relaxed) {
                return answer;
            }
            match full(connection) {
                Ok(()) => {
                    self.lowered.store(false, Ordering::Relaxed);
                    answer
                }
                Err(error) => Err(Fault::Lowered(answer.err().map(Box::new), error)),
            }
        })
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        Self::last(self, source)
    }
}

enum Checkpoint {
    Complete,
    Held,
    Failed(rusqlite::Error),
}

enum Owed {
    Nothing,
    Made,
    Bytes,
    Stood,
}

fn checkpoint(
    connection: &mut Connection,
    sql: &str,
    patient: bool,
) -> rusqlite::Result<Checkpoint> {
    let (statement, restored) = run_checkpoint(connection, sql, patient)?;
    checkpoint_answer(statement, restored, patient)
}

/// `run_checkpoint` returns an outer `Err` when the first `timeout` call fails, before it runs `sql`. Otherwise it
/// returns the checkpoint's outcome beside the result of restoring and rereading the busy timeout.
/// If `busy_handler` fails, `run_checkpoint` records `Checkpoint::Held` and proceeds directly to restoring the
/// busy timeout.
fn run_checkpoint(
    connection: &mut Connection,
    sql: &str,
    patient: bool,
) -> rusqlite::Result<(Checkpoint, rusqlite::Result<Duration>)> {
    let wait = timeout(connection)?;
    let interrupt = connection.get_interrupt_handle();
    let started = std::time::Instant::now();
    let handler = move |_| {
        if patient && remains(started.elapsed(), wait) {
            std::thread::sleep(STEP);
            return true;
        }
        interrupt.interrupt();
        false
    };
    let answer = match connection.busy_handler(Some(handler)) {
        Err(_) => Checkpoint::Held,
        Ok(()) => match connection.query_row(sql, [], |row| row.get::<_, i64>(0)) {
            Ok(0) => Checkpoint::Complete,
            Ok(_) => Checkpoint::Held,
            Err(error) if matches!(code(&error) & 0xff, 5 | 9) => Checkpoint::Held,
            Err(error) => Checkpoint::Failed(error),
        },
    };
    let restored = connection
        .busy_timeout(wait)
        .and_then(|()| timeout(connection));
    Ok((answer, restored))
}

/// A checkpoint failure takes precedence over a restoration error, and a restoration error takes precedence over
/// `Checkpoint::Complete` and `Checkpoint::Held`. Where both fail, `patient == true` yields
/// `Ok(Checkpoint::Failed(error))`; `patient == false` yields `Err(error)`.
fn checkpoint_answer(
    answer: Checkpoint,
    restored: rusqlite::Result<Duration>,
    patient: bool,
) -> rusqlite::Result<Checkpoint> {
    match (answer, restored) {
        (failed @ Checkpoint::Failed(_), Err(_)) if patient => Ok(failed),
        (Checkpoint::Failed(error), Err(_)) => Err(error),
        (answer, restored) => restored.map(|_| answer),
    }
}

fn timeout(connection: &Connection) -> rusqlite::Result<Duration> {
    let millis: i64 = connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    Ok(Duration::from_millis(u64::try_from(millis).unwrap_or(0)))
}

fn empty_log(
    connection: &mut Connection,
    share: Option<&Share>,
    path: &Path,
    owed: Owed,
    sync: &dyn Fn(&File) -> std::io::Result<()>,
) -> Result<(), OpenError> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let (absent, stood) = match owed {
        Owed::Nothing => return Ok(()),
        Owed::Made => (true, false),
        Owed::Bytes => (false, false),
        Owed::Stood => (false, true),
    };
    let name = sidecar(path, "-wal");
    let checked = match (optional_metadata(&name)?, absent) {
        (Some(log), _) if log.is_file() && !has_second_link(&log) => log,
        (None, true) => return Ok(()),
        _ => return Err(OpenError::Failed { step: LOG, code: 0 }),
    };
    let log = File::options()
        .read(true)
        .write(true)
        .open(&name)
        .map_err(OpenError::io(LOG_SYNC))?;
    let opened = log.metadata().map_err(OpenError::io(LOG_SYNC))?;
    if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino()) || has_second_link(&opened) {
        return Err(OpenError::Failed { step: LOG, code: 0 });
    }
    if log.read_at(&mut [0], 0).map_err(OpenError::io(LOG_SYNC))? != 0 {
        rewrite(connection, share, path, &log, sync)?;
        if share.is_some_and(|share| share.hold() == Hold::Held) {
            return Ok(());
        }
        match checkpoint(connection, "PRAGMA main.wal_checkpoint(TRUNCATE)", true) {
            Ok(Checkpoint::Complete) => {}
            Ok(Checkpoint::Held) => {
                return Err(OpenError::Failed {
                    step: EMPTY,
                    code: 5,
                });
            }
            Ok(Checkpoint::Failed(error)) => return Err(OpenError::engine(EMPTY)(error)),
            Err(error) => return Err(OpenError::engine(TIMEOUT)(error)),
        }
    } else if !stood {
        return Ok(());
    }
    sync(&log).map_err(OpenError::io(LOG_SYNC))
}

fn rewrite(
    connection: &Connection,
    share: Option<&Share>,
    path: &Path,
    log: &File,
    sync: &dyn Fn(&File) -> std::io::Result<()>,
) -> Result<(), OpenError> {
    let page: i64 = connection
        .query_row("PRAGMA main.page_size", [], |row| row.get(0))
        .map_err(OpenError::engine(EMPTY))?;
    if let Err(error) = connection.execute_batch("BEGIN IMMEDIATE") {
        let code = if busy(&error) { 5 } else { code(&error) };
        return Err(OpenError::Failed { step: EMPTY, code });
    }
    let frame = 24 + page.unsigned_abs();
    let sql = "SELECT rootpage, base.position,
               (SELECT coalesce(sum(last - base.position), 0) FROM main.source)
               FROM main.sqlite_schema, main.base WHERE type = 'table' AND name = 'source' AND id = 1";
    let positions = |row: &rusqlite::Row<'_>| {
        Ok(Positions {
            root: row.get(0)?,
            base: row.get(1)?,
            admitted: row.get(2)?,
        })
    };
    let unread = std::cell::Cell::new(Ok(()));
    let read = &|| match connection.query_row(sql, [], positions) {
        Ok(positions) => Ok(Some(positions)),
        Err(error) if connection.is_autocommit() => Err(OpenError::engine(EMPTY)(error)),
        Err(error) => {
            unread.set(Err(OpenError::engine(EMPTY)(error)));
            Ok(None)
        }
    };
    let written = compare(share, path, log, Source { frame, read }, sync);
    let ended = connection.execute_batch("ROLLBACK");
    written.and(unread.into_inner())?;
    ended.map_err(OpenError::engine(EMPTY))
}

const MISMATCH: OpenError = OpenError::Failed {
    step: COMPARE,
    code: 0,
};

struct Positions {
    root: u32,
    base: i64,
    admitted: i64,
}

struct Source<'a> {
    frame: u64,
    read: &'a dyn Fn() -> Result<Option<Positions>, OpenError>,
}

const PIECE: usize = 1 << 20;
const ZERO_RUN: usize = PIECE / 4_096;

/// `compare` reads the index header's `iVersion` at byte 0, `mxFrame` at byte 16, `aFrameCksum` at bytes 24 and 28
/// and `aCksum` at bytes 40 and 44 in host byte order, and its `aSalt` at bytes 32 to 39 as stored.
fn compare<'a>(
    share: Option<&Share>,
    path: &Path,
    log: &File,
    source: impl Into<Source<'a>>,
    sync: &dyn Fn(&File) -> std::io::Result<()>,
) -> Result<(), OpenError> {
    #[cfg(not(test))]
    use std::os::unix::fs::FileExt;
    #[cfg(test)]
    use tests::recorded::FileExt;
    let io = OpenError::io(LOG_SYNC);
    let Source { frame, read } = source.into();
    let index = index_header(share, path).ok_or(MISMATCH)?;
    let word =
        |at: usize| u32::from_ne_bytes([index[at], index[at + 1], index[at + 2], index[at + 3]]);
    let frames = u64::from(word(16));
    let own = checksum(cfg!(target_endian = "big"), (0, 0), &index[..40]);
    if index[..48] != index[48..96] || index[12] == 0 || own != (word(40), word(44)) {
        return Err(MISMATCH);
    }
    (word(0) == 3_007_000).then_some(()).ok_or(MISMATCH)?;
    let length = log.metadata().map_err(&io)?.len();
    if frames == 0 && length < 32 {
        return Ok(());
    }
    let end = 32 + frames * frame;
    if frames > 0 && (u64::from(word(96)) > frames || length < end) {
        return Err(MISMATCH);
    }
    let mut header = [0; 32];
    log.read_exact_at(&mut header, 0).map_err(&io)?;
    if !whole_header(&header) || (frames > 0 && header[16..24] != index[32..40]) {
        return Err(MISMATCH);
    }
    if not_as_written(log, end..length, frame, &header).map_err(&io)? {
        return Err(OpenError::FirstBlockNotAsWritten);
    }
    if header[16..24] != index[32..40] {
        return Ok(());
    }
    let big = header[3] & 1 == 1;
    let mut sum = checksum(big, (0, 0), &header[..24]);
    let last = (word(24), word(28));
    let from = if frames == 0 { sum } else { last };
    let positions = read()?;
    let read_only = positions.is_none() || share.is_some_and(|share| share.hold() == Hold::Held);
    if walk(log, end..length, &header, from, frame, positions).map_err(&io)? {
        return Err(OpenError::CommitsBehindFailingFrame);
    }
    if frames == 0 {
        return Ok(());
    }
    if !read_only {
        log.write_all_at(&header, 0).map_err(&io)?;
    }
    let size = piece_size(frame);
    let (mut piece, each) = (vec![0; size(end - 32)], size(frame));
    let mut at = 32;
    while at < end {
        let bytes = &mut piece[..size(end - at)];
        log.read_exact_at(bytes, at).map_err(&io)?;
        for one in bytes.chunks(each) {
            sum = continued(big, sum, one);
        }
        if !read_only {
            log.write_all_at(bytes, at).map_err(&io)?;
        }
        at += bytes.len() as u64;
    }
    if sum != last {
        return Err(MISMATCH);
    }
    if read_only {
        return Ok(());
    }
    sync(log).map_err(&io)
}

fn piece_size(frame: u64) -> impl Fn(u64) -> usize {
    let most = ((1 << 20) / frame).max(1) * frame;
    move |left| usize::try_from(left.min(most)).unwrap_or(usize::MAX)
}

/// `walk` skips whole pieces within file-system-reported holes because reads from holes return zeros.
fn walk(
    log: &File,
    behind: std::ops::Range<u64>,
    header: &[u8; 32],
    sum: (u32, u32),
    frame: u64,
    positions: Option<Positions>,
) -> std::io::Result<bool> {
    #[cfg(not(test))]
    use rustix::fs::seek;
    #[cfg(not(test))]
    use std::os::unix::fs::FileExt;
    #[cfg(test)]
    use tests::recorded::unnoted::{FileExt, seek};
    let (big, size) = (header[3] & 1 == 1, piece_size(frame));
    let end = behind.end - (behind.end - behind.start) % frame;
    let (mut sums, mut more) = (vec![sum], 0);
    let (mut failed, mut told_mark_chained) = (false, None);
    let blank = vec![0; size(end - behind.start)];
    let mut piece = blank.clone();
    let (each, mut next) = (size(u64::MAX) as u64, behind.start);
    while next < end {
        if failed && more > 1 {
            return Ok(true);
        }
        let at = next;
        next += each;
        piece.truncate(size(end - at));
        log.read_exact_at(&mut piece, at)?;
        if piece == blank[..piece.len()] {
            (sums, failed, told_mark_chained) = (vec![(0, 0)], true, None);
            next = match seek(log, rustix::fs::SeekFrom::Data(next)) {
                Ok(data) => next + data.saturating_sub(next) / each * each,
                Err(rustix::io::Errno::NXIO) => end,
                Err(_) => next,
            };
            continue;
        }
        for one in piece.chunks_exact(size(frame)) {
            let word = |at: usize| u32::from_be_bytes(one.as_chunks::<4>().0[at / 4]);
            let (page, mark, stored) = (word(0), word(4) > 0, (word(16), word(20)));
            let over: Vec<_> = sums.iter().map(|sum| continued(big, *sum, one)).collect();
            let chains = page > 0 && one[8..16] == header[16..24] && over.contains(&stored);
            if chains {
                if told_mark_chained == Some(true) {
                    return Ok(true);
                }
                sums = vec![stored];
                if let Some(positions) = &positions
                    && page == positions.root
                    && let Some(told) = told(&one[24..], positions.base)
                {
                    more = more.max(told.saturating_sub(positions.admitted));
                }
            } else {
                sums = std::iter::once(stored).chain(over).take(3).collect();
                (failed, told_mark_chained) = (true, None);
            }
            if mark && failed {
                if more > 1 || told_mark_chained.is_some() {
                    return Ok(true);
                }
                told_mark_chained = (more > 0).then_some(chains);
            }
        }
    }
    Ok(failed && more > 1)
}

/// `told` subtracts `base` from each decoded second-column value and sums the differences. Subtraction or sum overflow
/// returns `None`.
fn told(page: &[u8], base: i64) -> Option<i64> {
    let short = |at| Some(u16::from_be_bytes(*page.get(at..)?.first_chunk()?).into());
    page.first().filter(|kind| **kind == 10)?;
    let rows: usize = short(3)?;
    let most = (page.len().checked_sub(12)? * 64 / 255).checked_sub(23)?;
    let mut told = 0_i64;
    for row in 0..rows {
        let mut cell = page.get(short(8 + 2 * row)?..)?;
        let payload = varint(&mut cell).filter(|payload| *payload <= most)?;
        let record = cell.get(..payload)?;
        let mut header = record;
        let length = varint(&mut header)?;
        let mut types = record.get(record.len() - header.len()..length)?;
        let (name_type, last_type) = (varint(&mut types)?, varint(&mut types)?);
        let width = *[1, 2, 3, 4, 6, 8].get(last_type.checked_sub(1)?)?;
        let name = name_type.checked_sub(12)? / 2;
        let last = record.get(length + name..)?.get(..width)?;
        let sign = i64::from(last[0].cast_signed() >> 7);
        let value = |high, byte: &u8| high << 8 | i64::from(*byte);
        told = told.checked_add(last.iter().fold(sign, value).checked_sub(base)?)?;
    }
    Some(told)
}

fn varint(bytes: &mut &[u8]) -> Option<usize> {
    let end = bytes.iter().take(3).position(|byte| *byte < 0x80)?;
    let value = |high, byte: &u8| high << 7 | usize::from(byte & 0x7f);
    Some(bytes.split_off(..=end)?.iter().fold(0, value))
}

fn continued(big: bool, sum: (u32, u32), frame: &[u8]) -> (u32, u32) {
    checksum(big, checksum(big, sum, &frame[..8]), &frame[24..])
}

/// `not_as_written` reads bytes 0 to 11 of each whole frame of `behind`, `frame` bytes each, and returns `Ok(true)` at the
/// first whose page number is above 0 where either `ignored` holds or its nonzero first salt, bytes 8 to 11, is 1 to
/// 65,536 above the header's. `behind` starts at byte offset 32 only when the engine admits zero frames.
/// After `ZERO_RUN` consecutive frames with all-zero 12-byte prefixes, `not_as_written` skips to the frame containing the
/// next nonzero byte. If the remaining bytes are all zero, the scan ends.
fn not_as_written(
    log: &File,
    behind: std::ops::Range<u64>,
    frame: u64,
    header: &[u8; 32],
) -> std::io::Result<bool> {
    #[cfg(not(test))]
    use std::os::unix::fs::FileExt;
    #[cfg(test)]
    use tests::recorded::FileExt;
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes.as_chunks::<4>().0[at / 4]);
    let [magic, size, salt] = [0, 8, 16].map(|at| word(header, at));
    let sized = (512..=65_536).contains(&size) && size.is_power_of_two();
    let none_admitted = behind.start == 32;
    let ignored = none_admitted && (magic & !1 != 0x377f_0682 || !sized);
    let (mut at, mut zeros, mut first) = (behind.start, 0, [0; 12]);
    while at + frame <= behind.end {
        log.read_exact_at(&mut first, at)?;
        let (number, frame_salt) = (word(&first, 0), word(&first, 8));
        let newer = frame_salt > 0 && (1..=65_536).contains(&frame_salt.wrapping_sub(salt));
        if number > 0 && (ignored || newer) {
            return Ok(true);
        }
        at += frame;
        zeros = if first == [0; 12] { zeros + 1 } else { 0 };
        if zeros == ZERO_RUN {
            let end = behind.end - (behind.end - at) % frame;
            if at == end {
                break;
            }
            let byte = past_zeros(log, at..end)?;
            at = byte - (byte - behind.start) % frame;
            zeros = 0;
        }
    }
    Ok(false)
}

/// `past_zeros` reads `within` in pieces of at most `PIECE` bytes and returns the offset of the first byte above 0, or
/// the end of `within` where every byte is 0.
/// `past_zeros` skips whole pieces within file-system-reported holes because reads from holes return zeros.
/// When `seek` finds data at or beyond the range end, `past_zeros` stops. `walk` rounds the data offset down to a piece
/// boundary and can read one more zero piece if that boundary falls inside the range.
fn past_zeros(log: &File, within: std::ops::Range<u64>) -> std::io::Result<u64> {
    #[cfg(not(test))]
    use rustix::fs::seek;
    #[cfg(not(test))]
    use std::os::unix::fs::FileExt;
    #[cfg(test)]
    use tests::recorded::{FileExt, unnoted::seek};
    let mut piece = vec![0; PIECE];
    let (blank, each, mut at) = (piece.clone(), PIECE as u64, within.start);
    while at < within.end {
        let left = usize::try_from(within.end - at).map_or(PIECE, |left| left.min(PIECE));
        let read = &mut piece[..left];
        log.read_exact_at(read, at)?;
        if *read != blank[..left] {
            let zeros = read.iter().take_while(|byte| **byte == 0).count();
            return Ok(at + zeros as u64);
        }
        at += each;
        at = match seek(log, rustix::fs::SeekFrom::Data(at)) {
            Ok(data) if data < within.end => at + data.saturating_sub(at) / each * each,
            Ok(_) | Err(rustix::io::Errno::NXIO) => within.end,
            Err(_) => at,
        };
    }
    Ok(within.end)
}

/// `index_header` requires an `INDEXES` entry keyed by `share.0` and reuses `entry.index` only when its device
/// and inode match those observed at the `-shm` path.
fn index_header(share: Option<&Share>, path: &Path) -> Option<[u8; 100]> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let identity = |found: fs::Metadata| (found.dev(), found.ino());
    let name = sidecar(path, "-shm");
    let mut list = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = list.get_mut(&share?.0)?;
    let found = fs::symlink_metadata(&name).ok();
    let named = identity(found.filter(|found| found.is_file() && !has_second_link(found))?);
    let held = match &entry.index {
        Some(index) => Some(identity(index.metadata().ok()?)),
        None => None,
    };
    if held != Some(named) {
        let opened = File::open(&name).ok()?;
        (identity(opened.metadata().ok()?) == named).then_some(())?;
        entry.index = Some(opened);
    }
    let mut header = [0; 100];
    entry.index.as_ref()?.read_exact_at(&mut header, 0).ok()?;
    Some(header)
}

/// `whole_header` returns true where bytes 24 to 31 of the log header hold, as two big-endian words, the checksum
/// of bytes 0 to 23 in the byte order that the low bit of byte 3 names.
fn whole_header(header: &[u8; 32]) -> bool {
    let stored = |at: usize| {
        u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    checksum(header[3] & 1 == 1, (0, 0), &header[..24]) == (stored(24), stored(28))
}

/// `checksum` continues the checksum from (`first`, `second`) over complete 8-byte chunks of `bytes`.
fn checksum(big: bool, (mut first, mut second): (u32, u32), bytes: &[u8]) -> (u32, u32) {
    let word = |four: [u8; 4]| {
        if big {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        }
    };
    for [a, b, c, d, e, f, g, h] in bytes.as_chunks::<8>().0 {
        first = first
            .wrapping_add(word([*a, *b, *c, *d]))
            .wrapping_add(second);
        second = second
            .wrapping_add(word([*e, *f, *g, *h]))
            .wrapping_add(first);
    }
    (first, second)
}

fn begin(connection: &LiveConnection, asker: Asker) -> Result<Transaction<'_>, Fault> {
    let timeout = timeout(connection).map_err(Fault::engine(TIMEOUT))?;
    connection
        .busy_timeout(Duration::ZERO)
        .map_err(Fault::engine(TIMEOUT))?;
    let started = std::time::Instant::now();
    let held = || rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(5), None);
    let share = connection.indexed.as_ref();
    let begun = match share.map(|share| share.turn(asker, started, timeout)) {
        Some(Some(true)) => return Err(Fault::Closed),
        Some(None) => Err(held()),
        _ if share.is_some_and(|share| share.hold() != Hold::Open) => Err(held()),
        None | Some(Some(false)) => loop {
            match Transaction::new_unchecked(connection, TransactionBehavior::Immediate) {
                Err(error) if busy(&error) && remains(started.elapsed(), timeout) => {
                    std::thread::sleep(STEP);
                }
                begun => break begun,
            }
        },
    };
    connection
        .busy_timeout(timeout)
        .map_err(Fault::engine(TIMEOUT))?;
    begun.map_err(Fault::engine(WRITE))
}

/// `stored` reads one delivery row: its position and the arrival, `None` where a stored text or id fails the
/// core's constructors.
fn stored(row: &Row<'_>) -> rusqlite::Result<(i64, Option<Arrival>)> {
    let text = |at| {
        row.get_ref(at)?
            .as_blob()
            .map(|bytes| std::str::from_utf8(bytes).ok())
            .map_err(rusqlite::Error::from)
    };
    let (key, kind) = (text(1)?, text(2)?);
    let (subjects, payload) = (row.get_ref(3)?.as_blob()?, row.get_ref(4)?.as_blob()?);
    let correlation = row.get_ref(5)?.as_blob_or_null()?;
    let task = row.get_ref(6)?.as_blob_or_null()?;
    let arrival = (|| {
        if payload.len() > MAX_BODY_LEN || subjects.len() > MAX_SUBJECTS * 16 {
            return None;
        }
        let key = DeliveryKey::new(key?).ok()?;
        let kind = EventKind::new(kind?).ok()?;
        let subjects = subjects
            .chunks(16)
            .map(|bytes| match Key::from_bytes(RecordKind::Subject, bytes) {
                Ok(Key::Subject(id)) => Some(id),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let mut arrival = Arrival::new(key, kind, subjects, payload.to_vec());
        if let Some(bytes) = correlation {
            let Ok(Key::Wait(id)) = Key::from_bytes(RecordKind::Wait, bytes) else {
                return None;
            };
            arrival = arrival.with_correlation_id(id);
        }
        if let Some(bytes) = task {
            let Ok(Key::Task(id)) = Key::from_bytes(RecordKind::Task, bytes) else {
                return None;
            };
            arrival = arrival.with_task(id);
        }
        Some(arrival)
    })();
    Ok((row.get(0)?, arrival))
}

/// `check` reads the application id, then the layout number, then the base and the pager's page limit, in one
/// read transaction, and returns the base.
fn check(connection: &Connection) -> Result<i64, OpenError> {
    let read = Transaction::new_unchecked(connection, TransactionBehavior::Deferred)
        .map_err(OpenError::engine(CHECK))?;
    let number = |sql| read.query_row(sql, [], |row| row.get::<_, i64>(0));
    let found = number("PRAGMA main.application_id").map_err(OpenError::engine(CHECK))?;
    if found != layout::APPLICATION_ID {
        return Err(OpenError::ApplicationId { found });
    }
    let found = number("PRAGMA main.user_version").map_err(OpenError::engine(CHECK))?;
    if found != layout::LAYOUT {
        let known = layout::LAYOUT;
        return Err(OpenError::Layout { found, known });
    }
    let expected = layout_rows()?;
    let limit = i64::try_from(expected.len() + 1).unwrap_or(i64::MAX);
    if schema(&read, limit).map_err(OpenError::engine(CHECK))? != expected {
        return Err(OpenError::Schema);
    }
    let base =
        number("SELECT position FROM base WHERE id = 1").map_err(OpenError::engine(CHECK))?;
    // The pager raises its page limit to the page count that the log's last commit names when it reads.
    let pages = number("PRAGMA main.max_page_count").map_err(OpenError::engine(CHECK))?;
    if base < 1 << BASE_SHIFT
        || base & ((1 << BASE_SHIFT) - 1) != 0
        || !u64::try_from(pages).is_ok_and(|pages| pages <= MAX_PAGES)
    {
        return Err(OpenError::Failed {
            step: CHECK,
            code: 0,
        });
    }
    read.commit().map_err(OpenError::engine(CHECK))?;
    Ok(base)
}

/// A position above 2^63 - 1 fits no column, so a call that names one is refused.
fn signed(position: Position) -> Result<i64, Fault> {
    i64::try_from(position.get()).map_err(|_| Fault::Refused("the position is above 2^63 - 1"))
}

/// A stored position below 1 is damage.
fn position(stored: i64) -> Result<Position, Fault> {
    u64::try_from(stored)
        .ok()
        .and_then(Position::new)
        .ok_or(Fault::Damage)
}

/// `connect` opens an existing file read-write, never creating it and following no link, and sets the busy
/// timeout and the row length limit.
fn connect(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | CONNECTION_FLAGS;
    configure(Connection::open_with_flags(path, flags))
}

const CONNECTION_FLAGS: OpenFlags = OpenFlags::SQLITE_OPEN_NO_MUTEX
    .union(OpenFlags::SQLITE_OPEN_PRIVATE_CACHE)
    .union(OpenFlags::SQLITE_OPEN_NOFOLLOW);

fn configure(opened: rusqlite::Result<Connection>) -> Result<Connection, OpenError> {
    let connection = opened.map_err(OpenError::engine("open the spool file"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine(TIMEOUT))?;
    connection
        .set_limit(Limit::SQLITE_LIMIT_LENGTH, ROW_LIMIT)
        .map_err(OpenError::engine("set the row length limit"))?;
    Ok(connection)
}

/// `full` sets `synchronous=FULL` and reads the setting back.
fn full(connection: &Connection) -> Result<(), OpenError> {
    connection
        .execute_batch("PRAGMA synchronous = FULL")
        .map_err(OpenError::engine(SYNCHRONOUS))?;
    let level: i64 = connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .map_err(OpenError::engine(SYNCHRONOUS))?;
    if level != FULL {
        return Err(OpenError::Failed {
            step: SYNCHRONOUS,
            code: 0,
        });
    }
    Ok(())
}

/// `entry` reads the metadata at `path` without following a final link. An absent entry, or one that `kind`
/// refuses, is `NoSpoolFile`.
fn entry(path: &Path, kind: fn(&fs::Metadata) -> bool) -> Result<fs::Metadata, OpenError> {
    optional_metadata(path)?
        .filter(kind)
        .ok_or(OpenError::NoSpoolFile)
}

fn optional_metadata(path: &Path) -> Result<Option<fs::Metadata>, OpenError> {
    #[cfg(not(test))]
    use fs::symlink_metadata;
    #[cfg(test)]
    use tests::symlink_metadata;
    match symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(OpenError::io(METADATA)(error)),
    }
}

/// `held_log` returns a read-only handle to the `-wal` sidecar when the opened file is regular, and `None` when
/// the open or the metadata read fails and `optional_metadata(&name)` returns `None`. A non-regular entry yields
/// `OpenError::Failed { step: LOG, code: 0 }`. If `optional_metadata(&name)` finds a regular file, `held_log`
/// returns `Err(OpenError::io(LOG)(error))` with the original open or metadata error.
/// `held_log` propagates an `Err` from `optional_metadata(&name)`, whose step is `METADATA`, in place of `error`.
fn held_log(path: &Path) -> Result<Option<File>, OpenError> {
    let name = sidecar(path, "-wal");
    let mut options = File::options();
    let opened = options.read(true).custom_flags(READ_FLAGS).open(&name);
    match opened.and_then(|log| Ok((log.metadata()?.is_file(), log))) {
        Ok((true, log)) => Ok(Some(log)),
        Ok(_) => Err(OpenError::Failed { step: LOG, code: 0 }),
        Err(error) => match optional_metadata(&name)? {
            None => Ok(None),
            Some(found) if found.is_file() => Err(OpenError::io(LOG)(error)),
            Some(_) => Err(OpenError::Failed { step: LOG, code: 0 }),
        },
    }
}

/// `sound` reads the entries at `path` by name and returns the lengths of `spool.db` and its log, 0 for an
/// absent log. If `spool.db` has length 0 or 1 byte, `sound` returns `ApplicationId { found: 0 }`. For a
/// rollback journal, a log or an index of irregular file type, and a log or its index that is a regular file with
/// more than one hard link, `sound` returns `Failed` with code 0 and the corresponding step. `sound` reports `LOG`
/// for both the log and its index.
fn sound(path: &Path, user: u32) -> Result<(u64, u64), OpenError> {
    let file = entry(path, fs::Metadata::is_file)?;
    owned(&file, user)?;
    if has_second_link(&file) {
        return Err(OpenError::Failed {
            step: ONE_NAME,
            code: 0,
        });
    }
    let length = file.len();
    if length <= 1 {
        return Err(OpenError::ApplicationId { found: 0 });
    }
    if optional_metadata(&sidecar(path, "-journal"))?.is_some() {
        let step = "find the spool file without a rollback journal";
        return Err(OpenError::Failed { step, code: 0 });
    }
    let index = optional_metadata(&sidecar(path, "-shm"))?;
    if index.is_some_and(|index| !index.is_file() || has_second_link(&index)) {
        return Err(OpenError::Failed { step: LOG, code: 0 });
    }
    match optional_metadata(&sidecar(path, "-wal"))? {
        None => Ok((length, 0)),
        Some(log) if log.is_file() && !has_second_link(&log) => {
            owned(&log, user)?;
            if log.len() != 0 && log.permissions().mode() & OWNER_FILE != OWNER_FILE {
                return Err(OpenError::Failed { step: LOG, code: 0 });
            }
            Ok((length, log.len()))
        }
        Some(_) => Err(OpenError::Failed { step: LOG, code: 0 }),
    }
}

/// A metadata read of the log or the index can report zero hard links when it races the engine's unlink at
/// another connection's last close.
fn has_second_link(entry: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    entry.nlink() > 1
}

/// A new pipe's owner UID identifies the user under which the process creates files.
fn run_user() -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    let (read, _) = std::io::pipe()?;
    Ok(File::from(OwnedFd::from(read)).metadata()?.uid())
}

fn owned(found: &fs::Metadata, user: u32) -> Result<(), OpenError> {
    use std::os::unix::fs::MetadataExt;
    if found.uid() != user {
        return Err(OpenError::Failed {
            step: OWNER,
            code: 0,
        });
    }
    Ok(())
}

fn index_owner_only(index: &Path, owner: u32) -> Result<(), OpenError> {
    use std::os::unix::fs::MetadataExt;
    let empty = |found: &fs::Metadata| found.is_file() && found.nlink() == 1 && found.len() == 0;
    let Some(first) = optional_metadata(index)?
        .filter(|found| empty(found) && found.permissions().mode() & 0o777 != OWNER_FILE)
    else {
        return Ok(());
    };
    let require_owner = |found: &fs::Metadata| {
        if found.uid() == owner {
            Ok(())
        } else {
            Err(OpenError::Failed { step: LOG, code: 1 })
        }
    };
    require_owner(&first)?;
    let Some(held) = optional_metadata(index)? else {
        return Ok(());
    };
    require_owner(&held)?;
    if empty(&held) && (held.dev(), held.ino()) == (first.dev(), first.ino()) {
        fs::set_permissions(index, Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io(LOG))?;
    }
    Ok(())
}

/// The engine gives an empty log that it opens the low nine bits of the main file's mode, which are 0600 for a spool
/// that `create` made, so `repair` sets `OWNER_FILE` by path on an empty log left by a crash between creation and
/// the mode change. Path-based chmod works even at mode 0000.
fn repair(log: &Path, found: &fs::Metadata, user: u32) -> Result<Option<RepairedMode>, OpenError> {
    let Some(identity) = empty_identity(found, user) else {
        return Ok(None);
    };
    if found.permissions().mode() & 0o777 != OWNER_FILE
        && let Some(now) = optional_metadata(log)?
        && empty_identity(&now, user) == Some(identity)
        && now.permissions().mode() & 0o777 != OWNER_FILE
    {
        fs::set_permissions(log, Permissions::from_mode(OWNER_FILE)).map_err(OpenError::io(LOG))?;
        return Ok(Some((identity, now.permissions().mode() & 0o7777)));
    }
    Ok(None)
}

type RepairedMode = ((u64, u64), u32);

fn empty_identity(seen: &fs::Metadata, user: u32) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (seen.is_file() && seen.nlink() == 1 && seen.len() == 0 && seen.uid() == user)
        .then(|| (seen.dev(), seen.ino()))
}

const SCHEMA_ROWS: &str =
    "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";

fn schema(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(SCHEMA_ROWS)?;
    let rows = statement.query_map([limit], |row| {
        let cells = [row.get_ref(0)?, row.get_ref(1)?, row.get_ref(2)?, row.get_ref(3)?];
        let long = cells.iter().any(|cell| {
            matches!(cell, ValueRef::Text(bytes) | ValueRef::Blob(bytes) if bytes.len() > layout::CELL)
        });
        Ok(if long { String::new() } else { format!("{cells:?}") })
    })?;
    rows.collect()
}

/// `layout_rows` derives the expected schema rows by applying `layout::STEP_1` to an in-memory database. The rows
/// stay in `ROWS` for later calls. A failing call maps the error with `OpenError::engine(SCRATCH)` and returns
/// before `ROWS.get_or_init`. If `schema` yields an empty row, `layout_rows` likewise leaves the result uncached and
/// returns `Failed` at `SCRATCH` with code 0.
fn layout_rows() -> Result<&'static [String], OpenError> {
    static ROWS: OnceLock<Vec<String>> = OnceLock::new();
    if let Some(rows) = ROWS.get() {
        return Ok(rows);
    }
    fill_layout_rows(&ROWS, Connection::open_in_memory)
}

fn fill_layout_rows(
    rows: &OnceLock<Vec<String>>,
    scratch: impl FnOnce() -> rusqlite::Result<Connection>,
) -> Result<&[String], OpenError> {
    static BUILD: Mutex<()> = Mutex::new(());
    let _guard = BUILD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = rows.get() {
        return Ok(kept);
    }
    let built = scratch()
        .and_then(|scratch| {
            scratch.execute_batch(layout::STEP_1)?;
            schema(&scratch, i64::MAX)
        })
        .map_err(OpenError::engine(SCRATCH))?;
    if built.iter().any(String::is_empty) {
        return Err(OpenError::Failed {
            step: SCRATCH,
            code: 0,
        });
    }
    Ok(rows.get_or_init(|| built))
}

/// `kept` opens the connection a handle keeps and runs `sound` and `fits` again before its first read, which
/// would otherwise meet a file moved in after the check.
fn kept(
    connect: &impl Fn(&Path) -> Result<Connection, OpenError>,
    path: &Path,
    user: u32,
) -> Result<Connection, OpenError> {
    let connection = connect(path)?;
    let (length, log) = sound(path, user)?;
    fits(&connection, path, length, log)?;
    Ok(connection)
}

/// `joined` opens the kept connection of an open under the shared lock beside the log that a live handle keeps,
/// holds its close checkpoint and runs its first read. It answers `None` where no log stands at the name before
/// the connection opens, and the caller then retries.
/// If `spool.db` differs from the file at the start, `joined` returns `Failed` at `CHECK` with code 0.
fn joined(
    connect: &impl Fn(&Path) -> Result<Connection, OpenError>,
    path: &Path,
    user: u32,
) -> Result<Option<Connection>, OpenError> {
    use std::os::unix::fs::MetadataExt;
    let identity = || -> Result<_, OpenError> {
        let file = entry(path, fs::Metadata::is_file)?;
        Ok((file.dev(), file.ino()))
    };
    let before = identity()?;
    if optional_metadata(&sidecar(path, "-wal"))?.is_none() {
        return Ok(None);
    }
    let connection = kept(connect, path, user)?;
    connection
        .set_db_config(HOLD, true)
        .map_err(OpenError::engine(HOLD_STEP))?;
    connection
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(OpenError::engine(CHECK))?;
    if identity()? != before {
        return Err(OpenError::Failed {
            step: CHECK,
            code: 0,
        });
    }
    Ok(Some(connection))
}

/// The caller holds the spool directory's lock across the check and its handoff to the live connection. A
/// lock that another SQLite client holds on the file answers the engine's busy code at once.
fn check_quiescent(path: &Path, user: u32) -> Result<(i64, u64), OpenError> {
    quiescent(path, user).map(|(_, base, log)| (base, log))
}

fn quiescent(path: &Path, user: u32) -> Result<(Connection, i64, u64), OpenError> {
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;

    let (length, log) = sound(path, user)?;
    let connection = if log != 0 {
        // The exclusive locking mode, set before the first read, makes the pager take the file's exclusive lock
        // through the process's shared lock records and rebuild the log's index in heap memory.
        let flags = CONNECTION_FLAGS | OpenFlags::SQLITE_OPEN_READ_WRITE;
        let connection = configure(Connection::open_with_flags(path, flags))?;
        connection
            .busy_timeout(Duration::ZERO)
            .map_err(OpenError::engine(TIMEOUT))?;
        fits(&connection, path, length, log)?;
        if connection
            .is_readonly(rusqlite::MAIN_DB)
            .map_err(OpenError::engine(CHECK))?
        {
            return Err(OpenError::Failed {
                step: CHECK,
                code: rusqlite::ffi::SQLITE_READONLY,
            });
        }
        connection
            .set_db_config(HOLD, true)
            .map_err(OpenError::engine(HOLD_STEP))?;
        connection
            .execute_batch("PRAGMA locking_mode=EXCLUSIVE; PRAGMA query_only=ON")
            .map_err(OpenError::engine(CHECK))?;
        connection
    } else {
        let mut uri = String::from("file:");
        for &byte in path.as_os_str().as_bytes() {
            if byte == b'/' || byte.is_ascii_alphanumeric() {
                uri.push(char::from(byte));
            } else {
                write!(uri, "%{byte:02X}").expect("writing to a String succeeds");
            }
        }
        uri.push_str("?immutable=1");
        let flags =
            CONNECTION_FLAGS | OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        let connection = configure(Connection::open_with_flags(uri, flags))?;
        fits(&connection, path, length, log)?;
        connection
    };
    let base = check(&connection)?;
    Ok((connection, base, log))
}

/// `fits` enforces the size limits before the connection's first read. It returns `Failed` at `CHECK` with
/// code 0 when the main file of `length` bytes exceeds `MAX_PAGES` pages of `PRAGMA page_size` bytes, or when
/// the log of `log` bytes holds more than `MAX_FRAMES` whole frames after its 32-byte header. It counts frames
/// at the engine's smallest frame, a 512-byte page and its 24-byte header, and only for a log past that count
/// reads the log's header: where `header_page` returns the main file's page size, a frame is that page and its
/// 24-byte header, the frame the engine reads. So the count is never below the engine's.
fn fits(connection: &Connection, path: &Path, length: u64, log: u64) -> Result<(), OpenError> {
    let page: i64 = connection
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .map_err(OpenError::engine(CHECK))?;
    let page = u64::try_from(page).unwrap_or(0);
    if page == 0 || length.div_ceil(page) > MAX_PAGES || !within(path, page, log, 0, MAX_FRAMES)? {
        return Err(OpenError::Failed {
            step: CHECK,
            code: 0,
        });
    }
    Ok(())
}

/// `within` answers whether the log of `log` bytes beside `path`, with `more` frames reserved, stays within
/// `max` frames, counted as `fits` describes. A reserve above `max` answers `false` before the header's read.
fn within(path: &Path, page: u64, log: u64, more: u64, max: u64) -> Result<bool, OpenError> {
    let over = |size: u64| whole(size, log).saturating_add(more) > max;
    if !over(512) {
        return Ok(true);
    }
    if more > max {
        return Ok(false);
    }
    Ok(header_page(path, log)? == Some(page) && !over(page))
}

fn whole(page: u64, log: u64) -> u64 {
    log.saturating_sub(32) / page.saturating_add(24)
}

/// `header_page` reads the 32-byte header of the log beside `path`, which `sound` found a regular file of `log`
/// bytes, and returns the page size it names where the engine accepts it: the open file still holds `log` bytes,
/// and the header holds the log's magic, the format version 3007000 and the checksum of its first 24 bytes. A
/// failed open or read answers `Failed` at its own step with the system's code, 0 for a short header.
/// `room` passes the held descriptor's length as `log`, and `header_page` opens the `-wal` name again.
fn header_page(path: &Path, log: u64) -> Result<Option<u64>, OpenError> {
    let (name, mut options) = (sidecar(path, "-wal"), File::options());
    let opened = options.read(true).custom_flags(READ_FLAGS).open(name);
    let mut file = opened.map_err(OpenError::io(HEADER))?;
    let found = file.metadata().map_err(OpenError::io(HEADER))?;
    let mut header = [0; 32];
    std::io::Read::read_exact(&mut file, &mut header).map_err(OpenError::io(HEADER))?;
    let word = |at: usize, big: bool| {
        let bytes = [header[at], header[at + 1], header[at + 2], header[at + 3]];
        if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    };
    // The magic's low bit names the byte order of the checksum's words; the sums are stored big-endian.
    let big = word(0, true) & 1 == 1;
    let (first, second) = checksum(big, (0, 0), &header[..24]);
    let accepted = found.len() == log
        && word(0, true) & !1 == 0x377F_0682
        && word(4, true) == 3_007_000
        && (first, second) == (word(24, true), word(28, true));
    Ok(accepted.then(|| u64::from(word(8, true))))
}

/// The layout metadata, schema, and base row commit atomically.
fn write_layout(connection: &Connection, base: i64) -> rusqlite::Result<()> {
    let write = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    write.execute_batch(&format!(
        "PRAGMA main.application_id = {};\n{}PRAGMA main.user_version = {};",
        layout::APPLICATION_ID,
        layout::STEP_1,
        layout::LAYOUT
    ))?;
    write.execute("INSERT INTO base (id, position) VALUES (1, ?1)", [base])?;
    write.commit()
}

/// `resolve` preserves the final component so `open` can check whether it is a link. The engine's no-follow
/// check operates on a path with a canonical parent, and the engine receives an absolute filename even for a
/// relative name that starts with `file:`.
fn resolve(dir: &Path) -> std::io::Result<PathBuf> {
    let dir = std::path::absolute(dir)?;
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => Ok(fs::canonicalize(parent)?.join(name)),
        _ => fs::canonicalize(&dir),
    }
}

/// `until` counts time already elapsed on the supplied clock toward the lock retry timeout.
fn until(
    elapsed: impl Fn() -> Duration,
    try_lock: impl Fn() -> Result<(), TryLockError>,
) -> Result<(), OpenError> {
    loop {
        match try_lock() {
            Ok(()) if elapsed() >= BUSY_TIMEOUT => {
                return Err(OpenError::io(LIVE)(TryLockError::WouldBlock.into()));
            }
            Err(TryLockError::WouldBlock) if wait_to_retry(&elapsed, std::thread::sleep) => {}
            answer => return answer.map_err(|error| OpenError::io(LIVE)(error.into())),
        }
    }
}

/// `sleep_to_retry` caps the `RETRY` sleep at the time remaining before `BUSY_TIMEOUT` and returns `true` only
/// if time remains afterward.
fn sleep_to_retry(elapsed: &dyn Fn() -> Duration, _answer: &OpenError) -> bool {
    wait_to_retry(elapsed, std::thread::sleep)
}

fn wait_to_retry(elapsed: impl Fn() -> Duration, sleep: impl FnOnce(Duration)) -> bool {
    let remaining = BUSY_TIMEOUT.saturating_sub(elapsed());
    if remaining.is_zero() {
        return false;
    }
    sleep(RETRY.min(remaining));
    remains(elapsed(), BUSY_TIMEOUT)
}

fn remains(elapsed: Duration, wait: Duration) -> bool {
    elapsed < wait
}

fn gate(dir: &Path) -> Option<File> {
    use std::os::unix::fs::MetadataExt;
    let path = dir.join(LOCK_FILE);
    match fs::symlink_metadata(&path) {
        Ok(found) if found.is_file() && found.nlink() <= 1 => File::open(&path).ok(),
        _ => None,
    }
}

fn fresh(path: &Path, [make, mode, sync]: [&'static str; 3]) -> Result<(), OpenError> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(OWNER_FILE)
        .open(path)
        .map_err(OpenError::io(make))?;
    file.set_permissions(Permissions::from_mode(OWNER_FILE))
        .map_err(OpenError::io(mode))?;
    file.sync_all().map_err(OpenError::io(sync))
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == ErrorKind::NotFound)
}
