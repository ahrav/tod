//! `create` makes a new store directory containing `store.db`. `open` requires an existing store whose
//! `store.db` has one hard link. The process user must own `store.db` and any existing log.
//! `from_connection` validates a store on a connection the caller opened. Each returns a handle once the
//! checks pass, any pending layout steps have run and a store below this binary's form level stands at it.
//! `now` reads the store's clock.
//!
//! `SqliteStore` implements the core's `RecordStore`: each commit is one SQL transaction, and the indexed
//! reads use the index columns, which hold each stored record's `index_entries` after a successful commit. When `checkpoint` returns `Pass::Held`, or the NOOP read
//! returns `SQLITE_BUSY`, the handle stays usable. A handle is quarantined when its commit meets an engine
//! error other than a busy start, a `BEGIN`, `COMMIT` or `ROLLBACK` that leaves the transaction state as it
//! was, a `meta` row that changed since the handle's checks, a schema change since those checks if the commit
//! compares the catalog, or damaged stored data; when a read meets
//! damage; when a call finds a transaction a panic left open; when `room` or `copy` of a commit passes an error
//! to `failed`, which quarantines at `Phase::Checkpoint`; or when `open` or `from_connection` could not open
//! the store directory's handle or its sync failed, as `open` states. `fault()` names the first fault, `Phase` lists
//! each cause, and every later commit on that handle returns `Unavailable`. A quarantined handle still reads,
//! off the damage, and its reads and `now` return what other handles commit later; `quarantine` clears `counted`,
//! so the handle's next `pending_event_summary` reads the pending index again. Where a `ROLLBACK` left the
//! transaction open, the handle closed its connection, and every later read and `now` on it returns
//! `Unavailable`; a caller reads through another handle. A malformed key is damage even when the body is above
//! its kind's level. With a valid key, a read that decodes a body above its kind's level returns `Refused` and
//! leaves the handle usable.
//! `put` refuses bodies longer than `MAX_BODY_LEN`. SQLite can load an oversized cell from an external writer
//! up to the engine's own size limit before the adapter refuses it.
//! See "SQLite record store", "Tasks, ledger and gate" and "Ports" in `docs/decisions/` for the storage contracts.
#![forbid(unsafe_code)]

mod error;
mod layout;
mod rows;
mod store;
#[cfg(test)]
mod tests;
mod trees;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{BufReader, ErrorKind, Read};
use std::marker::PhantomData;
use std::ops::Range;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::ErrorCode;
use rusqlite::config::DbConfig;
use rusqlite::ffi::SQLITE_CORRUPT as CORRUPT;
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{
    Connection, FileControl, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
    TransactionState,
};
use tod_core::port_error::PortError;
use tod_core::records::Timestamp;

pub use error::{ErrorClass, Fault, OpenError, Phase};
pub use trees::{AT_RESTART_BOUND_COLUMN, BODY_COLUMN, CLAIMABLE_FROM_COLUMN, DELIVERY_COLUMN};
pub use trees::{FirstFault, KEY_COLUMN, NotJudged, TreeFault, TreeKind, Trees, Value};
pub use trees::{KIND_COLUMN, OPERATION_TASK_COLUMN, read_cells, read_first_values, read_trees};

/// Each handle's `now` readings stay nondecreasing when this clock steps back. `now` calls the clock before
/// it takes the handle's lock.
pub type HostClock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// The function that opens a directory's handle.
type OpenDir<'a> = &'a dyn Fn(&Path) -> std::io::Result<File>;
/// The function that syncs a directory's handle.
type SyncDir<'a> = &'a dyn Fn(&File) -> std::io::Result<()>;

/// The store file's name inside the store directory.
pub const FILE_NAME: &str = "store.db";
/// The layout number that `layout::STEPS` reach.
pub const LAYOUT: i64 = layout::STEPS.len() as i64;

/// The suffixes of the engine's files beside the store file: the write-ahead log, its shared-memory index
/// and the rollback journal.
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER_DIR: u32 = 0o700;
const OWNER_FILE: u32 = 0o600;
const FULL: i64 = 2;
const SET_SYNCHRONOUS: &str = "set synchronous to FULL";
const AUTOCHECKPOINT: &str = "turn the automatic checkpoint off";
const ROLLBACK_JOURNAL: &str = "refuse a rollback journal beside the store file";
const OPEN_FILE: &str = "open the store file";
const FILE_METADATA: &str = "read the store file's metadata";
const OWNER: &str = "check a store file's owner";
const LOG_LENGTH: &str = "check the log's length";
const LOG_MODE: &str = "set the log's mode";
/// The engine counts a log's frames in 32 bits and its index's mapped 32 KiB regions in the 16-bit `nRegion`
/// field. `MAX_FRAMES` ends at the last frame of region 65,527.
/// `unixShmMap` rounds the requested region count up to a multiple of `max(1, system page size / 32 KiB)`; with 256
/// KiB system pages, 65,527 is the last zero-based region whose rounded region count fits `nRegion`.
/// The first region fits 4,062 frames beside the 136-byte index header; each later region fits 4,096.
/// `MAX_FRAMES` in `crates/tod-intake-spool/src/lib.rs` uses the same bound.
const MAX_FRAMES: u64 = 4_096 * (u16::MAX as u64 - 8) + 4_062;
/// `bounded` counts whole frames after `LOG_HEADER`. Using the smallest frame size (a 512-byte page plus a 24-byte
/// header) keeps the count at least as high as the engine's.
const LOG_HEADER: u64 = 32;
const FRAME: u64 = 536;
const BUDGET: &str = "budget the third step's log";
const FOURTH_BUDGET: &str = "budget the fourth step's log";
const PEAK: &str = "SELECT (2 * page_count + 1 + ?1) * (page_size + 24), secure_delete = 1 OR auto_vacuum <> 0 \
    FROM pragma_page_count(), pragma_page_size(), pragma_secure_delete(), pragma_auto_vacuum()";
#[cfg(test)]
thread_local! {
    /// Each test thread can change its frame limit independently.
    pub(crate) static FRAMES: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_FRAMES) };
}
const PENDING_STEPS: &str = "run the pending layout steps";
const POPULATED: &str = "SELECT EXISTS (SELECT 1 FROM main.record)";
const POPULATED_STEP: &str = "check for stored records";
const HOLD_LOG: &str = "set the close checkpoint";
const CHUNK: &str = "clear the store file's chunk size";
const EMPTY_LOG: &str = "empty the store's log";
const SYNC_LOG: &str = "sync the store's log";
const COMPARE: &str = "compare the log with the engine's index";
const REFUSED: OpenError = OpenError::setting(COMPARE);
const ONE_FORM: &str = "check that this process opens the store in one form";
const PIECE: usize = 1 << 20;
const ZERO_RUN: usize = PIECE / 4_096;
const PAIR_FRAMES: u64 = 1 << 20;
/// `READ_FLAGS` combines `O_NOFOLLOW` and `O_NONBLOCK` on the listed Linux architectures and equals `0` elsewhere.
pub const READ_FLAGS: i32 = if !cfg!(target_os = "linux") {
    0
} else if cfg!(any(
    target_arch = "arm",
    target_arch = "aarch64",
    target_arch = "m68k",
    target_arch = "powerpc",
    target_arch = "powerpc64"
)) {
    0o4000 | 0o100_000
} else if cfg!(any(
    target_arch = "mips",
    target_arch = "mips64",
    target_arch = "mips32r6",
    target_arch = "mips64r6"
)) {
    0o200 | 0o400_000
} else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
    0o40_000 | 0o400_000
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv32",
    target_arch = "riscv64",
    target_arch = "s390x",
    target_arch = "loongarch64",
    target_arch = "csky",
    target_arch = "hexagon"
)) {
    0o4000 | 0o400_000
} else {
    0
};
const NO_CHECKPOINT: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const STABLE_PLANS: DbConfig = DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG;
const PLANS: &str = "turn on the planner stability setting";
/// The connection caches up to `KEPT` prepared statements.
const KEPT: usize = 64;

/// The system clock: milliseconds since the Unix epoch, 0 before it.
#[must_use]
pub fn system_clock() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp::from_millis(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// A handle on one store file. Each worker takes a handle of its own. `M` is `Shared` or `Sole`.
pub struct Store<M> {
    inner: Mutex<Inner>,
    clock: HostClock,
    mode: PhantomData<M>,
}

pub type SqliteStore = Store<Shared>;

/// The engine's `unix` file system keeps the log's index in the `-shm` file, and other processes can open the store.
pub enum Shared {}

/// The engine's `unix-excl` file system keeps the log's index in this process's memory and holds an exclusive lock on
/// the main file from the first read to the close of the process's last connection on it. The close of any other
/// descriptor of the main file in this process drops that lock, so the first open refuses where one stands. `create`
/// makes such a handle; `open_held` and `open_held_as_found` make one whose commits wait for its `fold`.
pub enum Sole {}

use mode::Mode;
mod mode {
    pub trait Mode: Send + Sync {
        const SOLE: bool = false;
    }
    impl Mode for super::Shared {}
    impl Mode for super::Sole {
        const SOLE: bool = true;
    }
}

struct Inner {
    /// `None` once a `ROLLBACK` left the transaction open and the handle closed its connection.
    connection: Option<Connection>,
    /// The greatest reading `now` has returned on this handle, in milliseconds.
    last: u64,
    /// A commit requires the `meta` row to match the handle's checked `meta` value. A commit that compares the
    /// catalog also requires its rows to equal `schema`.
    meta: Meta,
    schema: Vec<layout::SchemaRow>,
    /// The `DATA_VERSION` and `SCHEMA_VERSION` values that `judge` read ahead of the last `layout::holds_kept`
    /// call that returned `true`, and the count of later commits that reused that result. `passed` is `None`
    /// until the first `layout::holds_kept` call that returns `true`.
    passed: Option<([i64; 2], u16)>,
    fault: Option<Fault>,
    threshold: i64,
    bound: u64,
    /// `create` and `open` set `wait` to `BUSY_TIMEOUT`, matching the handler timeout `open_file` configures via
    /// `store::poll`; `from_connection` leaves `wait` at `None`.
    wait: Option<Duration>,
    log: Option<File>,
    /// `counted` maps source bytes to pending-event counts.
    counted: BTreeMap<Vec<u8>, Counted>,
    stamp: Option<i64>,
    /// The store file's path until `fold`, `true` where `fold` raises the form level, and the first `Sole` handle's mark.
    holding: Option<(PathBuf, bool, Option<Mark>)>,
    /// Rust drops a struct's fields in order of declaration, so `connection` closes ahead of this share's drop.
    _share: Option<Share>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _turn = TURN.lock();
        if let Some((main, ..)) = self.holding.take()
            && let Some(connection) = self.connection.take()
            && connection.close().is_ok()
        {
            clean_empty_log(&main, &File::sync_all);
        }
        drop((self.connection.take(), self._share.take()));
    }
}

/// `times` counts one source's pending events by timestamp; `total` is their sum.
struct Counted {
    times: BTreeMap<u64, u64>,
    total: u64,
}

/// `SHARES` holds one entry per `(device, inode)` pair with a live `Share` in the process. `Share::drop` closes
/// the entry's index descriptor, if present, under the `SHARES` lock when `count` reaches 0.
static SHARES: Mutex<BTreeMap<(u64, u64), Entry>> = Mutex::new(BTreeMap::new());
/// A `Sole` open holds the turn from its share to its first read, and a close from its connection's end to its share's.
static TURN: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct Entry {
    count: usize,
    index: Option<File>,
    /// `None` for `Shared` handles. `Some(true)` for `Sole` ones behind the first one's first-use step.
    sole: Option<bool>,
}

struct Share((u64, u64));

impl Share {
    fn take(found: &fs::Metadata) -> Self {
        let key = (found.dev(), found.ino());
        shares().entry(key).or_default().count += 1;
        Self(key)
    }

    /// `enter` returns `true` to the file's first handle. It refuses one beside a handle of the other form, and a
    /// `Sole` one ahead of the end of the first one's first-use step.
    fn enter(&self, sole: bool) -> Result<bool, OpenError> {
        let mut list = shares();
        let entry = list.entry(self.0).or_default();
        let first = entry.count == 1;
        if first {
            entry.sole = sole.then_some(false);
        }
        let stands = first || entry.sole == sole.then_some(true);
        stands.then_some(first).ok_or(OpenError::setting(ONE_FORM))
    }

    fn folded<M: Mode>(share: Option<&Self>) {
        if let (true, Some(share)) = (M::SOLE, share) {
            shares().entry(share.0).or_default().sole = Some(true);
        }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut list = shares();
        if let Some(entry) = list.get_mut(&self.0) {
            entry.count -= 1;
            if entry.count == 0 {
                list.remove(&self.0);
            }
        }
    }
}

fn shares() -> MutexGuard<'static, BTreeMap<(u64, u64), Entry>> {
    SHARES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Meta {
    layout: i64,
    level: i64,
}

/// `Older` selects what `validate` does with a store below this binary's layout or form level.
#[derive(Clone, Copy)]
enum Older {
    /// `migrate` runs pending layout steps and raises the form level if it is below this binary's level.
    Migrate,
    /// `validate` preserves the form level and rejects the store if any layout step is pending.
    AsFound,
    /// `validate` compares the log with the engine's index read-only. `raises: false` rejects the store if any layout
    /// step is pending.
    Held { raises: bool },
}

/// `check` and every commit read the `meta` row with this statement.
const META: &str = "SELECT layout, form_level, clock_mark FROM main.meta WHERE id = 1";

impl<M> std::fmt::Debug for Store<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore").finish_non_exhaustive()
    }
}

impl<M: Mode> Store<M> {
    /// Makes a new store at `dir`, whose parent must exist, and returns its handle.
    ///
    /// In order, `create` makes `dir` with mode 0700, creates `store.db` empty with mode 0600, syncs and closes
    /// it, opens the existing file read-write, installs a busy handler through `store::poll` with a 5-second
    /// wait, sets `synchronous=FULL` and
    /// `wal_autocheckpoint=0` to disable automatic WAL checkpoints, switches to
    /// the write-ahead log, runs one `BEGIN IMMEDIATE` transaction that sets the application id, runs every
    /// layout step, inserts the `meta` row for the resulting layout, and sets
    /// `user_version`. The caller keeps `dir` and its ancestors in place, writable by the owner alone, for the call
    /// and the life of the returned handle.
    ///
    /// After setting the mode of `dir`, `create` resolves `dir` to its canonical path and uses that
    /// path to create `store.db`, to open the database, and for cleanup. The engine refuses symbolic links
    /// during the open.
    ///
    /// Each sync runs on a handle that `create` opened before it made an entry in that directory: the parent's
    /// before it makes `dir`, where the parent's path, links followed, names a directory, and `dir`'s once its
    /// mode is set and before it creates `store.db`. A directory handle's sync reports each writeback error of
    /// the directory recorded since the handle's open, once. It can also report one recorded before its open
    /// that no descriptor had been told of. It never reports one that another descriptor was told of before this
    /// handle opened. The engine's own directory sync is such a descriptor.
    ///
    /// # Errors
    ///
    /// If `dir` exists, `create` returns `PathExists` and leaves the path untouched. If the canonical path of
    /// the directory `create` made names a different directory or no entry, `create` returns `NotRegularFile`
    /// before it creates `store.db`. If the engine answers
    /// "not a database" or "corrupt" at any step, `create` returns `Damaged`. Any other filesystem or engine
    /// error gives `Failed` with its step. A failed call closes its connection without the close checkpoint
    /// and leaves what it made in place, the engine's log and the index of a `Shared` store among it. A handle that cannot be opened is
    /// answered at its sync's step with the open's class and code. After
    /// a failed directory sync the caller removes what the call left only where that call made it and the
    /// caller has had exclusive access since, and creates again.
    pub fn create(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        Self::make(dir, clock, &|path: &Path| File::open(path), &File::sync_all)
    }

    /// `make` runs `create` with the functions that open a directory's handle and sync a handle as arguments,
    /// so the unit tests reach each open and each sync.
    fn make(
        dir: &Path,
        clock: HostClock,
        open: OpenDir<'_>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        const WAL: &str = "switch to the write-ahead log";
        const LAYOUT: &str = "write the first layout";
        let dir = &absolute(dir)?;
        let parent = dir.parent().unwrap_or(dir);
        let above = directory(parent, open);
        DirBuilder::new()
            .mode(OWNER_DIR)
            .create(dir)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => OpenError::PathExists,
                _ => OpenError::io("make the store directory")(error),
            })?;
        // `create` reapplies both modes because the umask can clear owner bits.
        fs::set_permissions(dir, Permissions::from_mode(OWNER_DIR))
            .map_err(OpenError::io("set the store directory's mode"))?;
        let held = open(dir);
        let resolved = resolve(dir)?;
        same_directory(dir, &resolved)?;
        let path = resolved.join(FILE_NAME);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(OWNER_FILE)
            .open(&path)
            .map_err(OpenError::io("create the store file"))?;
        let found = file.metadata().map_err(OpenError::io(FILE_METADATA))?;
        let share = Some(Share::take(&found));
        Share::folded::<M>(share.as_ref());
        file.set_permissions(Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the store file's mode"))?;
        file.sync_all()
            .map_err(OpenError::io("sync the store file"))?;
        #[cfg(test)]
        tests::record_file(
            dir,
            path.clone(),
            file.metadata().expect("stat the created file"),
        );
        drop(file);
        let connection = open_file_as::<M>(&path)?;
        set_pragma(&connection, "synchronous", FULL, SET_SYNCHRONOUS)?;
        set_pragma(&connection, "wal_autocheckpoint", 0, AUTOCHECKPOINT)?;
        // `query_one` steps the statement to its end, so an error from committing the header reaches `create`.
        let mode: String = connection
            .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine(WAL))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::setting(WAL));
        }
        // The first read in the log's mode makes the log and a `Shared` index, so the syncs below cover their names.
        scalar::<i64>(&connection, "SELECT count(*) FROM main.sqlite_schema", WAL)?;
        held.and_then(|handle| sync(&handle))
            .map_err(OpenError::io("sync the store directory"))?;
        above
            .and_then(|handle| sync(&handle))
            .map_err(OpenError::io("sync the store directory's parent"))?;
        transaction(
            &connection,
            TransactionBehavior::Immediate,
            LAYOUT,
            |guard| layout::apply(guard, layout::STEPS, 0).map_err(OpenError::engine(LAYOUT)),
        )?;
        let meta = Meta {
            layout: layout::number(layout::STEPS),
            level: layout::FORM_LEVEL,
        };
        let schema = layout::scratch_rows(layout::STEPS).map_err(OpenError::engine(LAYOUT));
        Self::settle(
            connection,
            clock,
            false,
            true,
            Some(&path),
            schema.map(|schema| (meta, schema)),
            sync,
        )
        .map(|store| store.owning(share).waiting(BUSY_TIMEOUT))
    }
}

impl Store<Shared> {
    /// Before the engine opens the file, `open` returns `NotRegularFile` where `dir` is absent, a symbolic link
    /// or another non-directory entry, where the canonical path of `dir` names a different directory, or when
    /// `dir/store.db` is missing, is not a regular file, or has more than one hard link, or where an engine file
    /// beside it (the log, its shared-memory index, a rollback
    /// journal) has an irregular file type or is a regular file with more than one hard link. `open` returns
    /// `ModeBits` where `dir`, `store.db` or an engine file
    /// grants a group or other permission, and `ApplicationId { found: 0 }` where `store.db` holds 0 or 1
    /// bytes.
    ///
    /// `open` returns `OpenError::setting(OWNER)` if the owner UID of `store.db` or the log differs from the UID
    /// from `run_user`, and `OpenError::setting(LOG_LENGTH)` where `bounded` finds the log past `MAX_FRAMES`.
    /// Both errors take precedence over `ModeBits`.
    ///
    /// `open` resolves `dir` once and requires `dir` and its canonical path, with links followed, to identify
    /// directories with matching device and inode numbers.
    ///
    /// The caller keeps `dir` and its ancestors in place, writable by the owner alone, for the call and the
    /// life of the returned handle, and lets processes of this binary alone create or replace entries in
    /// `dir`: `open` checks the database and sidecar paths by name, and the engine resolves those names again
    /// when opening the files. For the span of the call the caller keeps the modes as they stand: the mode of the
    /// store directory itself, of the main file and of each engine file present. A mode that changes inside the
    /// call to one that `open` refuses can be missed by that call; the next `open` refuses such a mode where it is
    /// still present when that `open` reads it, since a clean last close removes the log and the index and the
    /// engine can reset the mode of an empty log or index.
    ///
    /// The caller gives a store whose files the engine can write, as for `from_connection`: `open` reads the
    /// owner's write bit of the main file, the index and the journal, the owner's read and write bits of a
    /// nonempty log, and the main file's access. If a pending layout
    /// step or form-level raise requires a write, `open` fails when the engine refuses the write.
    ///
    /// `open` refuses a main file without the owner's write bit for every process, a privileged one included.
    ///
    /// If resolving the canonical path of `dir` fails for a cause other than an absent entry, `open` returns
    /// `Failed` at "resolve the store directory" at once. If a metadata read of the directory comparison fails
    /// for such a cause, `open` returns the first error from the file checks. If those checks pass, `open`
    /// returns `Failed` at "resolve the store directory".
    ///
    /// `open` sets `wal_autocheckpoint=0` to disable automatic WAL checkpoints.
    ///
    /// For a store at layout 2 or 3 with bytes in the WAL, admission checks the migration budget
    /// before emptying the WAL. Under the write lock, admission rechecks the budget using the current
    /// WAL length. If the starting page count exceeds the migration's page limit, admission returns
    /// `LogBudget`. An allocation beyond that limit fails with class `Full` and rolls back.
    ///
    /// When `gate` returns `Ok(true)`, `validate` calls `empty_log` after any required migration and before `open` returns.
    /// Where `filled && meta.level < layout::FORM_LEVEL`, a `rewrite` error stops `validate` before `migrate` can update the level in the `meta` row.
    /// When `first_byte` reads a byte, `empty_log` proceeds to the checkpoint only if `rewrite` succeeds. Admission then requires `Pass::Whole(0, 0)` from one `store::TRUNCATE` checkpoint and a subsequent successful sync of the WAL descriptor opened before the checkpoint. For an empty WAL, `empty_log` returns the sync result; for an absent WAL, it returns `Ok(())`.
    /// The sync makes the truncation durable.
    /// The checkpoint waits for a busy lock in steps of `PAUSE` until the connection's busy timeout, `BUSY_TIMEOUT` for `open`, has passed since `store::checkpoint` began.
    /// Before `store::checkpoint` begins, `BEGIN IMMEDIATE` in `locked` waits for the write lock under the connection's busy handler, which `open_file` installs for `open` through `store::poll` with the wait `BUSY_TIMEOUT`.
    /// When `truncate` reads `Pass::Held` and the sync passes, `open` returns `OpenError::Failed` at `EMPTY_LOG`, "empty the store's log", with class `ErrorClass::Busy` and code `SQLITE_BUSY`.
    /// In SQLite 3.54.1 a `Pass::Held` checkpoint beside a reader at the log's end has copied every frame and synced `store.db`, and the log keeps its bytes.
    /// Beside a writer or a reader behind the log's end a `Pass::Held` checkpoint has copied zero frames.
    /// If `rewrite_prefix` returns `Ok(None)` or a checksum that differs from the index header words at bytes 24 to 31, `empty_log` returns `REFUSED` before `truncate`. On a default ext4 mount, affected blocks can remain unwritten even when the retry sync succeeds. Power loss can interrupt the checkpoint after truncation and before `sync` makes the emptied log durable.
    /// When `not_as_written` returns `Ok(true)`, `inspect` returns `OpenError::FirstBlockNotAsWritten` with the log prefix unchanged.
    /// If the log and index header salts match and `later_commit` detects a later commit beyond a failing frame, `open` returns `OpenError::CommitsBehindFailingFrame` before rewriting the log prefix.
    /// If power loss can damage neighbouring bytes in a sector, `rewrite` puts committed frame data at risk wherever it shares a sector with the rewritten log prefix.
    /// On Linux, if `rewrite` attempts to write a byte at an offset greater than or equal to the process's soft file-size limit, the kernel sends `SIGXFSZ`, whose default action terminates the process.
    ///
    /// `open` disables the close checkpoint before validation and restores the checkpoint on admission.
    /// A refused handle keeps the close checkpoint disabled. A separate connection removes the log and index only under an exclusive
    /// lock on the main file and only when the log is empty. Cleanup uses the bytes of the canonical path.
    /// A refused pending step can leave uncommitted frames in the log that the engine's cache spilled before
    /// the step failed; recovery reads past them.
    ///
    /// `open` opens the store directory's handle behind its checks by name and mode and before its first read
    /// of the file, and syncs it once after its checks, every pending layout step and the raise of a lower form
    /// level have passed, behind the
    /// restore of the close checkpoint. The sync covers the entries the call made in the store directory, the
    /// log's name where the call's first read made the log; a passed sync is no evidence for an entry that stood
    /// before the handle opened, an `open` beside a quarantined handle included, and the directory's own name rests
    /// on `create`'s passed sync of the parent. A directory handle's sync
    /// reports each writeback error of the directory recorded since the handle's open, once. It can also report
    /// one recorded before its open that no descriptor had been told of. It never reports one that another
    /// descriptor was told of before this handle opened. The engine's own directory sync is such a descriptor.
    ///
    /// Where the handle could not be opened or its sync failed, `open` returns the handle quarantined: `fault()`
    /// names `Phase::DirectorySync` with the system error's class and number, the reads and `now` answer, and
    /// every commit answers `Unavailable` and runs no statement for a commit. The handle's close still folds
    /// the log into the main file. The caller reads `fault()` after the call, drops every handle on the store,
    /// in every process, and opens again.
    pub fn open(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        Self::enter(dir, clock, &|path: &Path| File::open(path), &File::sync_all)
    }

    /// `open_as_found` preserves the store's form level, which `form_level` returns. When a layout step is pending,
    /// `open_as_found` returns `OpenError::Failed` with step "run the pending layout steps", class `ErrorClass::Other`
    /// and code 0 before `empty_log` runs.
    ///
    /// If opening or syncing the directory handle fails, `synced` preserves any existing fault or records a
    /// `Phase::DirectorySync` fault, and `open_as_found` returns the handle. `fault()` returns that fault.
    pub fn open_as_found(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        let open = |path: &Path| File::open(path);
        Self::enter_by(dir, clock, Older::AsFound, &open, &File::sync_all)
    }
}

impl<M: Mode> Store<M> {
    pub fn open_held(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        let (open, older) = (|path: &Path| File::open(path), Older::Held { raises: true });
        Self::enter_by(dir, clock, older, &open, &File::sync_all)
    }

    /// `open_held_as_found` is `open_held` with `fold` keeping the store's form level.
    ///
    /// # Errors
    ///
    /// When a layout step is pending, `open_held_as_found` returns the error of `open_as_found`.
    pub fn open_held_as_found(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        let open = |path: &Path| File::open(path);
        let older = Older::Held { raises: false };
        Self::enter_by(dir, clock, older, &open, &File::sync_all)
    }

    pub fn fold(&self) -> Result<(), OpenError> {
        self.fold_by(&File::sync_all)
    }

    fn fold_by(&self, sync: SyncDir<'_>) -> Result<(), OpenError> {
        let mut inner = self.raw();
        let Some((main, rise, mark)) = inner.holding.clone() else {
            return Ok(());
        };
        if inner.fault.is_some() {
            return Err(OpenError::setting("fold a quarantined handle"));
        }
        let connection = inner.connection.take();
        let mut connection = connection.ok_or(OpenError::setting("fold a closed handle"))?;
        let older = if rise { Older::Migrate } else { Older::AsFound };
        let checked = gate(&main, sync).and_then(|filled| {
            let (steps, wait) = (layout::STEPS, Some(BUSY_TIMEOUT));
            let at = At { main: &main, mark };
            let filled = filled && M::SOLE == mark.is_some();
            validate(&mut connection, steps, older, at, filled, sync, wait)
        });
        let clock = Arc::clone(&self.clock);
        let folded = Self::settle(connection, clock, false, true, Some(&main), checked, sync)
            .inspect_err(|_| inner._share = None)?;
        Share::folded::<M>(inner._share.as_ref());
        let mut folded = folded.raw();
        inner.connection = folded.connection.take();
        (inner.meta, inner.log) = (folded.meta, folded.log.take());
        inner.schema.clone_from(&folded.schema);
        inner.holding = None;
        Ok(())
    }

    /// `layout_pending` returns `true` on a held handle whose `fold` has a layout step to run.
    #[must_use]
    pub fn layout_pending(&self) -> bool {
        self.raw().meta.layout < LAYOUT
    }

    /// `enter` runs `open` with the functions that open the store directory's handle and sync it as arguments,
    /// so the unit tests reach the open and the sync.
    fn enter(
        dir: &Path,
        clock: HostClock,
        open: OpenDir<'_>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        Self::enter_by(dir, clock, Older::Migrate, open, sync)
    }

    fn enter_by(
        dir: &Path,
        clock: HostClock,
        older: Older,
        open: OpenDir<'_>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        let dir = &absolute(dir)?;
        let user = run_user().map_err(OpenError::io(OWNER))?;
        // A trailing separator makes lstat follow the final symbolic link on Unix.
        let directory = match fs::symlink_metadata(dir.components().as_path()) {
            Ok(found) if found.is_dir() => found,
            Err(error) if !absent(&error) => {
                return Err(OpenError::io("read the store directory's metadata")(error));
            }
            _ => return Err(OpenError::NotRegularFile),
        };
        let (named, dir) = (dir, &resolve(dir)?);
        let compared = same_directory(named, dir);
        if compared == Err(OpenError::NotRegularFile) {
            return Err(OpenError::NotRegularFile);
        }
        let path = dir.join(FILE_NAME);
        let Some(file) = regular(&path)? else {
            return Err(OpenError::NotRegularFile);
        };
        one_name_and_owner(&file, user)?;
        let mut mode = directory.permissions().mode() | file.permissions().mode();
        let (mut journal, mut protected) = (false, file.permissions().mode() & 0o200 == 0);
        let mut masked = None;
        let mut masked_index = None;
        for suffix in ENGINE_FILES {
            if let Some(found) = regular(&dir.join(format!("{FILE_NAME}{suffix}")))? {
                let log = suffix == "-wal";
                if log {
                    one_name_and_owner(&found, user)?;
                    bounded(&found)?;
                } else if has_second_link(&found) {
                    return Err(OpenError::NotRegularFile);
                }
                let bits = found.permissions().mode();
                mode |= bits;
                if log && found.len() == 0 && bits & 0o777 != OWNER_FILE {
                    masked = Some(found);
                } else if suffix == "-shm" && found.len() == 0 && bits & 0o777 != OWNER_FILE {
                    masked_index = Some(found);
                } else {
                    let needed = if log { OWNER_FILE } else { 0o200 };
                    protected |= bits & needed != needed;
                }
                journal |= suffix == "-journal";
            }
        }
        if mode & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        if file.len() <= 1 {
            return Err(OpenError::ApplicationId { found: 0 });
        }
        if journal {
            return Err(OpenError::setting(ROLLBACK_JOURNAL));
        }
        if protected {
            return Err(OpenError::setting(OPEN_FILE));
        }
        compared?;
        if let Some(found) = masked {
            owner_only(&sidecar(&path, "-wal"), &found)?;
        }
        // An empty index at a mode other than 0600 skips the owner-write check above and gets 0600 by path here.
        if let Some(found) = masked_index {
            index_owner_only(&sidecar(&path, "-shm"), &found, file.uid())?;
        }
        // A further `Sole` handle joins the index that this process holds, behind the first one's first-use step.
        let _turn = M::SOLE.then(|| TURN.lock());
        let share = Share::take(&file);
        let first = share.enter(M::SOLE)? && M::SOLE;
        if first && beside(&file).map_err(OpenError::io(ONE_FORM))? {
            return Err(OpenError::setting(ONE_FORM));
        }
        let mark = first.then(|| mark(&path)).transpose()?;
        let (held, share) = (open(dir), Some(share));
        let mut connection = open_file_as::<M>(&path)?;
        let checked = set_pragma(&connection, "synchronous", FULL, SET_SYNCHRONOUS)
            .and_then(|()| set_pragma(&connection, "wal_autocheckpoint", 0, AUTOCHECKPOINT))
            .and_then(|()| gate(&path, sync))
            .and_then(|filled| {
                let filled = filled && M::SOLE == mark.is_some();
                validate(
                    &mut connection,
                    layout::STEPS,
                    older,
                    At { main: &path, mark },
                    filled,
                    sync,
                    Some(BUSY_TIMEOUT),
                )
            });
        let keep = checked.is_ok() && matches!(older, Older::Held { .. });
        let store = Self::settle(connection, clock, keep, true, Some(&path), checked, sync)?;
        let store = store.synced(held, sync).owning(share).waiting(BUSY_TIMEOUT);
        if let Older::Held { raises } = older {
            store.raw().holding = Some((path, raises, mark));
        }
        Ok(store)
    }
}

#[cfg(feature = "fixtures")]
impl Store<Sole> {
    /// `with_connection` runs `act` on the handle's connection, so a case can interrupt the handle's next read. It panics
    /// where `act` leaves a connection to another path in its place. A second connection to the same file passes.
    pub fn with_connection<T>(&self, act: impl FnOnce(&mut Connection) -> T) -> T {
        let mut inner = self.raw();
        let engine = inner.connection.as_mut().expect("a live connection");
        let (named, done) = (engine.path().map(str::to_owned), act(engine));
        assert_eq!(engine.path(), named.as_deref(), "the handle's own path");
        done
    }
}

impl Store<Shared> {
    /// `from_connection` validates the store on a connection the caller opened and returns a handle that
    /// owns the connection.
    /// `open` runs the path, mode and engine-file checks on the store directory.
    ///
    /// `from_connection` preserves the caller's busy timeout, hooks, limits and `cache_size`. After each
    /// `checkpoint`, `busy_timeout` restores the caller's timeout and clears any handler the caller installed with
    /// `busy_handler`.
    /// The adopted connection keeps the `wal_autocheckpoint` setting and the log hook its caller gave it; a caller turns the automatic checkpoint off by setting `wal_autocheckpoint` to 0 before the call.
    /// Validation disables the close checkpoint. Admission restores the caller's `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` setting.
    /// Before the first file read, validation checks the transaction and statement state, access mode and attachments.
    /// The main file must be a regular file at least two bytes long at its original UTF-8 path.
    /// Validation rejects the file if a rollback journal exists. Exclusive locking and `writable_schema` each cause refusal.
    /// An active transaction or statement causes refusal after rollback. If rollback leaves the connection idle,
    /// validation continues through the `synchronous` check; a busy connection ends validation immediately.
    /// `writable_schema = RESET` clears the schema cache before the first file read during `synchronous=FULL` verification.
    /// Validation rejects `query_only`, sets and verifies `read_uncommitted=OFF` and `count_changes=OFF`, and requires an empty `temp` schema.
    /// A read transaction checks the schema, file length against page size and count, header, and `meta` row in order.
    /// Validation then rejects a store SQLite marks read-only.
    /// Where a layout step is pending or the `meta` row's form level is below this binary's, migration repeats
    /// validation under the write lock acquired by `BEGIN IMMEDIATE`, runs the pending steps, raises the form level
    /// with one statement and validates again before its `COMMIT`.
    /// For layouts below 2, `SELECT EXISTS` checks the record table. A populated table yields `PopulatedOlderLayout` before any migration step runs.
    ///
    /// A refused connection keeps its close checkpoint disabled for every database, including attachments.
    /// A WAL comparison failure, a `SYNC_LOG` failure, or `OpenError::CommitsBehindFailingFrame` skips explicit sidecar cleanup. `settle` also skips `clean_empty_log` for `OpenError::FirstBlockNotAsWritten`. For other refusals, empty-log cleanup requires `synchronous=FULL` readback, `keep == false`, a successful `PersistWal` query returning `0`, a nonempty main database path, and a successful connection close.
    ///
    /// `from_connection` takes the store directory as the parent of the connection's path, as the engine names
    /// it, opens that directory's handle before its first read of the file and syncs it at the same point as
    /// `open`, with `open`'s answers: the call can return a handle whose `fault()` is set, and the caller leaves
    /// that state as `open` states. Pending layout steps and the raise commit before the sync.
    ///
    /// `from_connection` is for a connection opened on the file that stands at the path. From the connection's
    /// open to the call's return, the caller keeps the store's directory and its entries as they are. Before the
    /// first read, after the main file's metadata, `from_connection` asks the `unix` VFS whether the connection's
    /// file still stands at its name and refuses a file that another entry replaced; a replacement after that
    /// question reaches the engine, whose first read on a 0-byte file deletes the log at the name.
    ///
    /// The caller opens the connection on SQLite's default `unix` VFS, on a private cache, without
    /// `readonly_shm` and with writable engine files. The checks read the connection at adoption. The `synchronous` readback covers this connection, and on a
    /// shared cache a peer can lower the pager's sync level while the readback still reports `FULL`. The
    /// locking check reads the pager's mode, which a VFS that locks the file itself (`unix-excl`) leaves
    /// normal. The read-only checks read the main file's access, which a read-only log index leaves writable.
    /// With `psow=0`, SQLite can repeat a synced commit's final frame to pad the log to a sector boundary. Several commit marks can therefore belong to one transaction. Where such marks follow a failing frame, `from_connection` and `open` can return `OpenError::CommitsBehindFailingFrame`. `open_as_found` can return it too when no layout step is pending.
    /// If a pending layout step or form-level raise requires a write, `from_connection` fails when the engine
    /// refuses the write.
    /// A recovery that the caller ran before adoption stands. The caller hands over a connection with no
    /// authorizer of its own, as the record store's transaction unit states it: an authorizer that ignores the
    /// schema reset keeps a schema cached in repair mode. The journal-mode check judges the mode the engine
    /// opened the file in: a rollback-mode file beside a non-empty log opens in write-ahead-log mode until a
    /// close removes the log or `empty_log` empties it. A main file whose header then selects rollback mode makes the next `open` or `from_connection` return `JournalMode`.
    ///
    /// The caller's connection owns its SQLite handle, holds no unfinalized statement and is the source of no
    /// unfinished backup: the handle closes that connection, to free the write lock, when a `ROLLBACK` leaves its
    /// transaction open. The handle checks that
    /// `BEGIN`, `COMMIT` and `ROLLBACK` change the transaction state. An authorizer the caller installed that
    /// answers `Ignore` or `Deny` for the store's data statements or columns is outside this adapter's contract:
    /// such a hook can drop a write that the engine then reports as done.
    /// After attempting `BEGIN IMMEDIATE` on the caller's connection, `rewrite` issues `ROLLBACK` if autocommit is off. A transaction rollback invokes the caller's installed rollback hook during `rewrite`. If `ROLLBACK` returns an error and autocommit remains off, `rewrite` retries `ROLLBACK` once.
    ///
    /// Before its busy handler gives up, `store::checkpoint` interrupts the connection through `get_interrupt_handle`; that interrupt reaches the engine only when the connection owns its SQLite handle.
    /// On a connection wrapped by `Connection::from_handle`, if the busy handler returns `false` at a reader's mark behind the log's end, the checkpoint can copy a log prefix and record its mark while the copied pages remain unsynced in the store file.
    ///
    /// # Errors
    ///
    /// `InTransaction` for a connection inside a transaction or with an active statement.
    /// `preflight` requires the entry at the main file's name to be a regular file with a single hard link; it
    /// returns `OpenError::NotRegularFile` for any other entry type or a second hard link.
    /// `preflight` returns `OpenError::Failed` (class `Other`, code 0) with step `OWNER` when the main file's owner
    /// differs from `run_user`, and with step `LOG_LENGTH` when a regular file at the log's name holds more than
    /// `MAX_FRAMES` whole frames of 536 bytes behind its first 32 bytes.
    /// When `absent(&error)` is false for a log metadata error and the journal lookup yields `ErrorKind::NotFound`,
    /// `preflight` returns `OpenError::Failed` with step `LOG_LENGTH` and the class and code from `io_class(&error)`.
    /// `gate` and `empty_log` require each existing `-wal` entry to be a regular file with one hard link and a device and inode pair distinct from those of the store file and the index.
    /// Each function returns `NotRegularFile` if the entry violates any requirement.
    /// `ApplicationId { found: 0 }` for a main file of 0 or 1 bytes.
    /// `Damaged` where the engine answers "not a database" or "corrupt" at any step, where the main file's length
    /// is no whole number of pages, and where the main file, beside an absent or empty log, is shorter than its
    /// page count times its page size.
    /// Then the first reason that holds from `ApplicationId` to `PopulatedOlderLayout`, in `OpenError`'s order.
    /// `Failed` for each refusal of the connection named above that has no variant of its own (a read-only or
    /// `query_only` connection, an attachment, a rollback journal, exclusive locking, the schema repair setting, a
    /// `temp` object), for a setting that reads back other than as set, and for any other engine or filesystem
    /// error, with "read the store file's metadata" where the main file's metadata reads with an error before the
    /// first read, and "check that the store file stands at its name" where the connection's file no longer
    /// stands at its name.
    /// When `store::checkpoint` returns `Pass::Held` and the WAL sync succeeds, `from_connection` returns `OpenError::Failed` with step `EMPTY_LOG` ("empty the store's log"), class `ErrorClass::Busy`, and code `SQLITE_BUSY`.
    /// When `BEGIN IMMEDIATE` returns `ErrorCode::DatabaseBusy`, `from_connection` returns the `EMPTY_LOG` busy error before writing to the log.
    /// After `BEGIN IMMEDIATE` succeeds, `rewrite` returns `OpenError::Failed { step: EMPTY_LOG, class: ErrorClass::Other, code: 0 }` if the state check for `main` yields anything other than `Ok(TransactionState::Write)`. After the write and rollback both succeed, `rewrite` returns the same error if autocommit is off.
    /// `compare` reports `OpenError::setting(COMPARE)` if `index_header` fails, the 48-byte header copies differ, `header[12]` is zero, the checksum mismatches, or `word(0) != 3_007_000`. For `frames > 0`, `copied > frames`, `length < end`, or `Ok(None)` from `rewrite_prefix` yields the same error. For `length >= 32`, `whole_header` rejecting the log's first 32 bytes yields the same error.
    /// When `not_as_written` returns `Ok(true)`, `inspect` returns `OpenError::FirstBlockNotAsWritten` with the log prefix unchanged.
    /// If the log and index header salts match and `later_commit` detects a commit beyond a failing frame, `inspect` returns `OpenError::CommitsBehindFailingFrame` with the log prefix unchanged.
    /// When `first_byte` or the WAL sync fails in `gate` or `empty_log`, or the log's read, write or sync fails in `rewrite`, or `first_byte` or a read of the log by `inspect` fails before `migrate`, `from_connection` returns `OpenError::Failed` with step `SYNC_LOG` ("sync the store's log") and the class and code of the I/O error.
    /// On Linux, if `rewrite` attempts to write a byte at an offset greater than or equal to the process's soft file-size limit, the kernel sends `SIGXFSZ`, whose default action terminates the process before `from_connection` returns.
    /// At a positive admitted frame count, `empty_log` returns `REFUSED` before `truncate` if the log header fails its checksum or if the log salts or prefix checksum differ from their index values. If power loss can damage neighbouring bytes in a sector, rewriting the log prefix puts committed frame data in the same sector at risk.
    /// When the WAL sync in `empty_log` fails, `from_connection` returns the `SYNC_LOG` error in place of the result of `truncate`, including `Damaged` and the `ErrorClass::Busy` error.
    /// `empty_log` returns immediately if `rewrite` fails. For an empty WAL, `empty_log` proceeds directly to the WAL sync.
    pub fn from_connection(connection: Connection, clock: HostClock) -> Result<Self, OpenError> {
        Self::with_steps(connection, clock, layout::STEPS)
    }

    fn with_steps(
        connection: Connection,
        clock: HostClock,
        steps: &[&str],
    ) -> Result<Self, OpenError> {
        Self::adopt(
            connection,
            clock,
            steps,
            &|path: &Path| File::open(path),
            &File::sync_all,
        )
    }

    /// `adopt` runs `with_steps` with the functions that open the store directory's handle and sync it as
    /// arguments, so the unit tests reach the open and the sync.
    fn adopt(
        connection: Connection,
        clock: HostClock,
        steps: &[&str],
        open: OpenDir<'_>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        let named = connection.path().map(fs::symlink_metadata);
        let mut share = named.and_then(Result::ok).map(|found| Share::take(&found));
        // Locals drop in reverse order of declaration, so this `connection` closes ahead of `share`'s drop.
        let mut connection = connection;
        let keep = hold(&connection)?;
        let named = connection.path().map(Path::new);
        let held = match named.and_then(Path::parent) {
            Some(dir) if !dir.as_os_str().is_empty() => directory(dir, open),
            _ => Err(ErrorKind::NotFound.into()),
        };
        let mut full = false;
        let checked = admit(&connection, &mut full, &mut share).and_then(|main| {
            share.as_ref().map(|one| one.enter(false)).transpose()?;
            let filled = gate(&main, sync)?;
            if !main.as_os_str().is_empty() {
                connection
                    .file_control(Some(rusqlite::MAIN_DB), FileControl::ChunkSize(&mut 0))
                    .map_err(OpenError::engine(CHUNK))?;
            }
            let older = Older::Migrate;
            let (main, mark) = (&*main, None);
            let at = At { main, mark };
            validate(&mut connection, steps, older, at, filled, sync, None)
        });
        Self::settle(connection, clock, keep, full, None, checked, sync)
            .map(|store| store.synced(held, sync).owning(share))
    }
}

impl<M: Mode> Store<M> {
    fn settle(
        connection: Connection,
        clock: HostClock,
        keep: bool,
        full: bool,
        main: Option<&Path>,
        checked: Result<(Meta, Vec<layout::SchemaRow>), OpenError>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        let named = main.or_else(|| connection.path().map(Path::new));
        let named = named.filter(|main| !main.as_os_str().is_empty());
        let checked = checked.and_then(|read| Ok((read, named.map_or(Ok(None), held_log)?)));
        let ((meta, schema), log) = match checked {
            Ok(value) => value,
            Err(error) => {
                let mut persist = -1;
                if full
                    && !keep
                    && error != OpenError::setting(COMPARE)
                    && error != OpenError::CommitsBehindFailingFrame
                    && error != OpenError::FirstBlockNotAsWritten
                    && !matches!(error, OpenError::Failed { step: SYNC_LOG, .. })
                    && connection
                        .file_control(
                            Some(rusqlite::MAIN_DB),
                            FileControl::PersistWal(&mut persist),
                        )
                        .is_ok()
                    && persist == 0
                {
                    let main = named.map(Path::to_owned);
                    if let Some(main) = main
                        && connection.close().is_ok()
                    {
                        clean_empty_log(&main, sync);
                    }
                }
                return Err(error);
            }
        };
        connection
            .set_db_config(NO_CHECKPOINT, keep)
            .map_err(OpenError::engine(HOLD_LOG))?;
        Ok(Self::new(connection, clock, meta, schema, log))
    }

    fn owning(self, share: Option<Share>) -> Self {
        self.raw()._share = share;
        self
    }

    fn waiting(self, wait: Duration) -> Self {
        self.raw().wait = Some(wait);
        self
    }

    /// `synced` syncs the store directory's handle, which the call opened before its first read of the file.
    /// Where that open or the sync failed, the handle is quarantined at `DirectorySync`.
    fn synced(self, held: std::io::Result<File>, sync: SyncDir<'_>) -> Self {
        if let Err(error) = held.and_then(|handle| sync(&handle)) {
            self.raw()
                .fault
                .get_or_insert(Fault::directory_sync(&error));
        }
        self
    }

    fn new(
        connection: Connection,
        clock: HostClock,
        meta: Meta,
        schema: Vec<layout::SchemaRow>,
        log: Option<File>,
    ) -> Self {
        Self {
            inner: Mutex::new(Inner {
                connection: Some(connection),
                schema,
                passed: None,
                last: 0,
                meta,
                fault: None,
                threshold: store::THRESHOLD,
                bound: store::BOUND,
                wait: None,
                log,
                counted: BTreeMap::new(),
                stamp: None,
                holding: None,
                _share: None,
            }),
            clock,
            mode: PhantomData,
        }
    }

    fn raw(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn settled(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self.raw();
        inner.settle();
        inner
    }

    /// `form_level` returns the level of the `meta` value that this handle's commits require.
    #[must_use]
    pub fn form_level(&self) -> u64 {
        self.raw().meta.level.cast_unsigned()
    }

    /// The store's time: the greatest of the host clock, this handle's last reading and the `meta` row's
    /// `clock_mark`, read with one statement. Readings on one handle are nondecreasing.
    ///
    /// `now` calls the host clock before it takes the handle's lock, also on a call that then fails.
    ///
    /// # Errors
    ///
    /// `Unavailable` where the clock mark is unreadable, while a transaction of this handle stays open, or once
    /// the handle closed its connection after a `ROLLBACK` left its transaction open. A missing `meta` row and
    /// a mark that is negative or of another storage class quarantine the handle as damage.
    pub fn now(&self) -> Result<Timestamp, PortError> {
        let host = (self.clock)().as_millis();
        let mut inner = self.settled();
        let mark = inner.mark()?;
        inner.last = inner.last.max(host).max(mark);
        Ok(Timestamp::from_millis(inner.last))
    }
}

fn validate(
    connection: &mut Connection,
    steps: &[&str],
    older: Older,
    mut at: At<'_>,
    filled: bool,
    sync: SyncDir<'_>,
    wait: Option<Duration>,
) -> Result<(Meta, Vec<layout::SchemaRow>), OpenError> {
    let main = at.main;
    const TEMPORARY: &str = "check the temporary schema";
    const TEMPORARY_OBJECTS: &str = "SELECT EXISTS (SELECT 1 FROM temp.sqlite_schema)";
    set_pragma(
        connection,
        "read_uncommitted",
        0,
        "turn off uncommitted reads",
    )?;
    set_pragma(connection, "count_changes", 0, "turn off change counts")?;
    if scalar::<bool>(connection, TEMPORARY_OBJECTS, TEMPORARY)? {
        return Err(OpenError::setting(TEMPORARY));
    }
    let (current, mut meta, mut schema, early) = transaction(
        connection,
        TransactionBehavior::Deferred,
        "run the checks",
        |guard| {
            let (current, meta, schema) = check(guard, steps, main)?;
            let migrates = matches!(older, Older::Migrate);
            let early = migrates && filled && meta.layout >= layout::LEAST_POPULATED;
            let budget = if early && layout::third_pending(steps, current) {
                Some(step_room(step_peak(guard, current)?, 0))
            } else if early && layout::fourth_pending(steps, current) {
                Some(migration_page_limit(guard, 0).map(|_| ()))
            } else if early && meta.level < layout::FORM_LEVEL {
                Some(Ok(()))
            } else {
                None
            };
            Ok((current, meta, schema, budget))
        },
    )?;
    // The engine marks the store read-only at its first read where the header's write version is above 2.
    writable(connection, "check that the store file writes")?;
    at.counted(connection)?;
    match older {
        Older::Migrate if !up_to_date(current, steps, meta) => {
            if let Some(budget) = early {
                budget?;
                empty_log(connection, at, sync, wait)?;
            } else if filled {
                // `migrate` refuses a layout 1 store that contains a record.
                let wal = sidecar(main, "-wal");
                // A mark binds the whole prefix ahead of the commit behind which it is made anew.
                let raises = at.mark.is_some() || meta.level < layout::FORM_LEVEL;
                let (log, _) = first_byte(&wal, raises).map_err(OpenError::io(SYNC_LOG))?;
                if raises {
                    rewrite(connection, at, &log, sync)?;
                } else {
                    locked(connection, |frame| inspect(at, &log, frame).map(drop))?;
                }
            }
            (meta, schema) = migrate(connection, steps, main)?;
            at.mark = at.mark.map(|_| mark(main)).transpose()?;
            at.counted(connection)?;
        }
        Older::AsFound | Older::Held { raises: false } if current < steps.len() => {
            return Err(OpenError::setting(PENDING_STEPS));
        }
        Older::Migrate | Older::AsFound | Older::Held { .. } => {}
    }
    if filled && !matches!(older, Older::Held { .. }) {
        empty_log(connection, at, sync, wait)?;
    } else if filled && gate(main, sync)? {
        let (log, _) =
            first_byte(&sidecar(main, "-wal"), false).map_err(OpenError::io(SYNC_LOG))?;
        locked(connection, |frame| {
            prefix(at, &log, frame, &Unwritten(&log)).map(drop)
        })?;
    }
    Ok((meta, schema))
}

/// `check` reports the first failure in validation order. On success, it returns the store's validated
/// `user_version`, the `meta` row's layout and form level, and the schema rows of that layout.
fn check(
    connection: &Connection,
    steps: &[&str],
    main: &Path,
) -> Result<(usize, Meta, Vec<layout::SchemaRow>), OpenError> {
    const APPLICATION_ID: &str = "PRAGMA main.application_id";
    const USER_VERSION: &str = "PRAGMA main.user_version";
    const JOURNAL_MODE: &str = "PRAGMA main.journal_mode";
    const SOLE_META: &str = "SELECT layout, form_level, clock_mark FROM main.meta WHERE id = 1 \
                             AND NOT EXISTS (SELECT 1 FROM main.meta WHERE id <> 1)";
    layout::probe(connection).map_err(OpenError::engine("read the schema"))?;
    check_length(connection, main)?;
    let application_id: i64 = scalar(connection, APPLICATION_ID, "read the application id")?;
    if application_id != layout::APPLICATION_ID {
        return Err(OpenError::ApplicationId {
            found: application_id,
        });
    }
    let user_version: i64 = scalar(connection, USER_VERSION, "read the layout number")?;
    if user_version <= 0 {
        return Err(OpenError::NoLayout);
    }
    let Some(current) = usize::try_from(user_version)
        .ok()
        .filter(|&current| current <= steps.len())
    else {
        return Err(OpenError::NewerLayout {
            found: user_version,
            known: layout::number(steps),
        });
    };
    let mode: String = scalar(connection, JOURNAL_MODE, "read the journal mode")?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(OpenError::JournalMode);
    }
    let expected = layout::scratch_rows(&steps[..current])
        .map_err(OpenError::engine("build the scratch layout"))?;
    if !layout::holds(connection, &expected).map_err(OpenError::engine("read the schema"))? {
        return Err(OpenError::Schema);
    }
    let meta = connection
        .query_row(SOLE_META, [], |row| {
            Ok(match (row.get_ref(0)?, row.get_ref(1)?, row.get_ref(2)?) {
                (ValueRef::Integer(layout), ValueRef::Integer(level), ValueRef::Integer(mark))
                    if layout == user_version && level >= 1 && mark >= 0 =>
                {
                    Some(level)
                }
                _ => None,
            })
        })
        .optional()
        .map_err(OpenError::engine("read the meta row"))?;
    let Some(Some(level)) = meta else {
        return Err(OpenError::Meta);
    };
    if level > layout::FORM_LEVEL {
        return Err(OpenError::NewerFormLevel {
            found: level,
            known: layout::FORM_LEVEL,
        });
    }
    let meta = Meta {
        layout: user_version,
        level,
    };
    Ok((current, meta, expected))
}

/// `migrate` rechecks the store under the write lock, so it applies only the steps that are still pending
/// and refuses a store that another process moved past this binary's layout. It then refuses a store below
/// `layout::LEAST_POPULATED` that holds a record, before any step runs. In the same transaction, after any step,
/// it raises a `meta` row below this binary's form level with one statement, and the last check commits only a
/// store at this binary's layout and form level. A store already at both commits no write.
fn migrate(
    connection: &Connection,
    steps: &[&str],
    main: &Path,
) -> Result<(Meta, Vec<layout::SchemaRow>), OpenError> {
    let mut previous_limit = None;
    let result = transaction(
        connection,
        TransactionBehavior::Immediate,
        PENDING_STEPS,
        |guard| {
            let (current, meta, schema) = check(guard, steps, main)?;
            if up_to_date(current, steps, meta) {
                return Ok((meta, schema));
            }
            if current < steps.len() {
                if meta.layout < layout::LEAST_POPULATED
                    && scalar(guard, POPULATED, POPULATED_STEP)?
                {
                    return Err(OpenError::PopulatedOlderLayout {
                        found: meta.layout,
                        least: layout::LEAST_POPULATED,
                    });
                }
                let third = layout::third_pending(steps, current);
                let fourth = layout::fourth_pending(steps, current);
                if third || fourth {
                    let step = if third { BUDGET } else { FOURTH_BUDGET };
                    let log = log_len(main).map_err(OpenError::io(step))?;
                    if third {
                        step_room(step_peak(guard, current)?, log)?;
                    }
                    if fourth {
                        let limit = migration_page_limit(guard, log)?;
                        let previous = scalar(guard, "PRAGMA main.max_page_count", FOURTH_BUDGET)?;
                        if limit < previous {
                            previous_limit = Some(previous);
                            set_pragma(guard, "main.max_page_count", limit, FOURTH_BUDGET)?;
                        }
                    }
                }
                layout::apply(guard, steps, current).map_err(OpenError::engine(PENDING_STEPS))?;
            }
            if meta.level < layout::FORM_LEVEL {
                layout::raise(guard).map_err(OpenError::engine(PENDING_STEPS))?;
            }
            // `migrate` requires `check` to confirm completion before `COMMIT`, even when `apply` succeeds.
            // The steps' pages stand in the cache, so the length check reads no whole file here.
            match check(guard, steps, Path::new(""))? {
                (current, meta, schema) if up_to_date(current, steps, meta) => Ok((meta, schema)),
                _ => Err(OpenError::setting(PENDING_STEPS)),
            }
        },
    );
    if let Some(previous) = previous_limit {
        set_pragma(connection, "main.max_page_count", previous, FOURTH_BUDGET)?;
    }
    result
}

fn up_to_date(current: usize, steps: &[&str], meta: Meta) -> bool {
    current == steps.len() && meta.level == layout::FORM_LEVEL
}

/// The guard's drop rolls back a transaction that is still open when `body` or `COMMIT` fails. A `COMMIT`
/// error can come after the transaction became durable. A `BEGIN` or `COMMIT` that leaves the autocommit
/// state unchanged fails at `step`.
fn transaction<T>(
    connection: &Connection,
    behavior: TransactionBehavior,
    step: &'static str,
    body: impl FnOnce(&Transaction<'_>) -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    let guard =
        Transaction::new_unchecked(connection, behavior).map_err(OpenError::engine(step))?;
    if connection.is_autocommit() {
        return Err(OpenError::setting(step));
    }
    let value = body(&guard)?;
    connection
        .execute_batch("COMMIT")
        .map_err(OpenError::engine(step))?;
    if !connection.is_autocommit() {
        return Err(OpenError::setting(step));
    }
    drop(guard);
    Ok(value)
}

fn check_attachment(name: rusqlite::Result<String>) -> Result<(), OpenError> {
    const STEP: &str = "check for attached databases";
    match name {
        Ok(_) => Err(OpenError::setting(STEP)),
        Err(rusqlite::Error::InvalidDatabaseIndex(2)) => Ok(()),
        Err(error) => Err(OpenError::engine(STEP)(error)),
    }
}

/// `admit` returns the main file's path, which is empty for a database with no file. A readback of
/// `synchronous=FULL` sets `full`, also where `admit` then refuses, `InTransaction` after a rollback that left
/// the connection idle among them.
fn admit(
    connection: &Connection,
    full: &mut bool,
    share: &mut Option<Share>,
) -> Result<PathBuf, OpenError> {
    const WRITES: &str = "check that the connection writes";
    const LOCKING: &str = "check the main locking mode";
    const NAME: &str = "read the store file's name";
    const REPAIR: &str = "check the schema repair setting";
    const MOVED: &str = "check that the store file stands at its name";
    let idle = || {
        connection.is_autocommit()
            && !connection.is_busy()
            && matches!(
                connection.transaction_state(None::<&str>),
                Ok(TransactionState::None)
            )
    };
    let entered_idle = idle();
    let ready = if entered_idle {
        writable(connection, WRITES)
    } else {
        // A rollback that the caller's authorizer vetoes leaves a leaked backup's write transaction open, and
        // a statement that loads the schema would commit it under autocommit. An active statement also keeps
        // the connection from idle. Where the rollback leaves the connection in use, `admit` returns
        // `InTransaction` with no further statement.
        let _ = connection.execute_batch("ROLLBACK");
        idle().then_some(()).ok_or(OpenError::InTransaction)
    };
    // Every statement before `synchronous` leaves the schema unread, so the engine has not yet opened the
    // log, replayed a journal or deleted a log beside an empty main file.
    let sync = ready.and_then(|()| {
        check_attachment(connection.db_name(2))?;
        let main = PathBuf::from(connection.path().ok_or(OpenError::setting(NAME))?);
        if share.is_none() && !main.as_os_str().is_empty() {
            let found = fs::symlink_metadata(&main).map_err(OpenError::io(FILE_METADATA))?;
            *share = Some(Share::take(&found));
        }
        preflight(&main)?;
        // The engine reads the file through the descriptor the caller opened, and `preflight` reads the entry
        // that stands at the name; the unix VFS compares the two by inode.
        let mut moved = 0;
        if !main.as_os_str().is_empty() {
            connection
                .file_control(Some(rusqlite::MAIN_DB), FileControl::HasMoved(&mut moved))
                .map_err(OpenError::engine(MOVED))?;
        }
        if moved != 0 {
            return Err(OpenError::setting(MOVED));
        }
        if !scalar::<String>(connection, "PRAGMA main.locking_mode", LOCKING)?
            .eq_ignore_ascii_case("normal")
        {
            return Err(OpenError::setting(LOCKING));
        }
        // Repair mode loads a schema with errors suppressed, which hides damage from the checks.
        let repair = connection.db_config(DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA);
        if repair.map_err(OpenError::engine(REPAIR))? {
            return Err(OpenError::setting(REPAIR));
        }
        // A schema loaded while repair mode was on stays cached after the setting goes off. `RESET` drops
        // it without reading the file, so `synchronous` loads the schema again with its errors reported.
        connection
            .execute_batch("PRAGMA writable_schema = RESET")
            .map_err(OpenError::engine(REPAIR))?;
        set_pragma(connection, "synchronous", FULL, SET_SYNCHRONOUS)?;
        *full = true;
        Ok(main)
    });
    if !entered_idle {
        return Err(OpenError::InTransaction);
    }
    let main = sync?;
    if scalar::<bool>(connection, "PRAGMA query_only", WRITES)? {
        return Err(OpenError::setting(WRITES));
    }
    Ok(main)
}

/// A close checkpoint folds the log into the main file, writes zeros past a cut and removes the log. `hold`
/// turns it off before the connection's first read, so a refused connection closes without it whatever a
/// peer wrote to the log meanwhile. It returns the setting it found.
fn hold(connection: &Connection) -> Result<bool, OpenError> {
    let keep = connection.db_config(NO_CHECKPOINT);
    let held = connection.set_db_config(NO_CHECKPOINT, true);
    let keep = held.and(keep).map_err(OpenError::engine(HOLD_LOG))?;
    connection
        .set_db_config(STABLE_PLANS, true)
        .map_err(OpenError::engine(PLANS))?;
    connection.set_prepared_statement_cache_capacity(KEPT);
    Ok(keep)
}

/// The log's length, 0 where its metadata reads `NotFound`.
fn log_len(main: &Path) -> std::io::Result<u64> {
    match fs::symlink_metadata(sidecar(main, "-wal")) {
        Ok(found) => Ok(found.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

/// `held_log` returns a read-only handle to the `-wal` sidecar when the opened file is regular, and `None` when
/// `regular` finds no entry at its name. An entry of another kind yields `NotRegularFile`, and a regular file
/// whose open fails yields `Failed` at `LOG_LENGTH` with the system's code.
fn held_log(main: &Path) -> Result<Option<File>, OpenError> {
    let name = sidecar(main, "-wal");
    let mut options = OpenOptions::new();
    let opened = options.read(true).custom_flags(READ_FLAGS).open(&name);
    match opened.and_then(|log| Ok((log.metadata()?.is_file(), log))) {
        Ok((true, log)) => Ok(Some(log)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) => regular(&name)?.map_or(Ok(None), |_| Err(OpenError::io(LOG_LENGTH)(error))),
    }
}

fn sidecar(main: &Path, suffix: &str) -> PathBuf {
    let mut name = main.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// `Ok(true)` means `first_byte` read a byte from the WAL. Where `first_byte` read none, `gate` syncs the empty log
/// through the descriptor that `first_byte` opened.
fn gate(main: &Path, sync: SyncDir<'_>) -> Result<bool, OpenError> {
    if main.as_os_str().is_empty() {
        return Ok(false);
    }
    let wal = sidecar(main, "-wal");
    match regular(&wal)? {
        Some(found) if shared(main, &found) => Err(OpenError::NotRegularFile),
        Some(_) => {
            let (log, holds) = first_byte(&wal, false).map_err(OpenError::io(SYNC_LOG))?;
            if !holds {
                sync(&log).map_err(OpenError::io(SYNC_LOG))?;
            }
            Ok(holds)
        }
        None => Ok(false),
    }
}

/// `shared` flags possible log aliases: an entry with a second link, or one with the device and inode of the store
/// file or the index.
fn shared(main: &Path, log: &fs::Metadata) -> bool {
    let at = |path: &Path| match fs::metadata(path) {
        Ok(found) => (found.dev(), found.ino()) == (log.dev(), log.ino()),
        Err(error) => !absent(&error),
    };
    has_second_link(log) || at(main) || at(&sidecar(main, "-shm"))
}

/// `empty_log` attempts `sync` on the descriptor from `first_byte` even when `truncate` returns an error. A failed
/// `sync` takes precedence over the error from `truncate`. An error from `rewrite` returns before `truncate` and
/// before that `sync`.
fn empty_log(
    connection: &mut Connection,
    at: At<'_>,
    sync: SyncDir<'_>,
    wait: Option<Duration>,
) -> Result<(), OpenError> {
    let main = at.main;
    let wal = sidecar(main, "-wal");
    match fs::symlink_metadata(&wal) {
        Ok(found) if found.is_file() && !shared(main, &found) => {}
        Ok(_) => return Err(OpenError::NotRegularFile),
        Err(error) if absent(&error) => return Ok(()),
        Err(error) => return Err(OpenError::io(EMPTY_LOG)(error)),
    }
    let (log, holds) = first_byte(&wal, true).map_err(OpenError::io(SYNC_LOG))?;
    if holds {
        rewrite(connection, at, &log, sync)?;
    }
    let emptied = if holds {
        truncate(connection, wait)
    } else {
        Ok(())
    };
    let synced = sync(&log).map_err(OpenError::io(SYNC_LOG));
    synced.and(emptied)
}

fn rewrite(
    connection: &Connection,
    at: At<'_>,
    log: &File,
    sync: SyncDir<'_>,
) -> Result<(), OpenError> {
    locked(connection, |frame| compare(at, log, frame, sync))
}

fn locked(
    connection: &Connection,
    step: impl FnOnce(u64) -> Result<(), OpenError>,
) -> Result<(), OpenError> {
    const HELD: OpenError = OpenError::Failed {
        step: EMPTY_LOG,
        class: ErrorClass::Busy,
        code: rusqlite::ffi::SQLITE_BUSY,
    };
    let engine = OpenError::engine(EMPTY_LOG);
    let page: i64 = scalar(connection, "PRAGMA main.page_size", EMPTY_LOG)?;
    let frame = u64::try_from(page).unwrap_or(0).saturating_add(24);
    let require = |kept: bool| kept.then_some(()).ok_or(OpenError::setting(EMPTY_LOG));
    let begun = match connection.execute_batch("BEGIN IMMEDIATE") {
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => Err(HELD),
        begun => begun.map_err(&engine),
    };
    let state = connection.transaction_state(Some(rusqlite::MAIN_DB));
    let locked = begun.and(require(state == Ok(TransactionState::Write)));
    let written = locked.and_then(|()| step(frame));
    let roll = || match connection.is_autocommit() {
        true => Ok(()),
        false => connection.execute_batch("ROLLBACK"),
    };
    let rolled = roll().or_else(|error| roll().or(Ok(())).and(Err(error)));
    let idle = require(connection.is_autocommit());
    written.and(rolled.map_err(engine)).and(idle)
}

/// `compare` bounds the rewrite by the admitted frame count at byte 16 of the engine's index header, and syncs
/// the log only when `rewrite_prefix` returns the two checksum words stored at bytes 24 to 31. At a count of 0,
/// `compare` performs a read-only check: it accepts logs shorter than 32 bytes; for logs of at least 32 bytes,
/// it reads the first 32 bytes and returns `REFUSED` where `whole_header` refuses them.
fn compare(at: At<'_>, log: &File, frame: u64, sync: SyncDir<'_>) -> Result<(), OpenError> {
    if prefix(at, log, frame, log)? {
        sync(log).map_err(OpenError::io(SYNC_LOG))?;
    }
    Ok(())
}

fn prefix(at: At<'_>, log: &File, frame: u64, back: &impl FileExt) -> Result<bool, OpenError> {
    let Some((end, salts, sum)) = inspect(at, log, frame)? else {
        return Ok(false);
    };
    let digest = &mut DefaultHasher::new();
    let read = rewrite_prefix(back, end, frame, &salts, digest).map_err(OpenError::io(SYNC_LOG))?;
    if read != Some(sum) || at.mark.is_some_and(|mark| mark.3 != digest.finish()) {
        return Err(REFUSED);
    }
    Ok(true)
}

/// `main` is the store file's path. `mark` stands in the place of the `-shm` file's header.
#[derive(Clone, Copy)]
struct At<'a> {
    main: &'a Path,
    mark: Option<Mark>,
}

impl At<'_> {
    /// `counted` requires the engine's count of admitted frames to equal the count in `mark`.
    fn counted(self, connection: &Connection) -> Result<(), OpenError> {
        let Some((frames, ..)) = self.mark else {
            return Ok(());
        };
        let counts = store::row(connection, store::NOOP).map_err(OpenError::engine(EMPTY_LOG))?;
        (counts.1 == i64::from(frames)).then_some(()).ok_or(REFUSED)
    }
}

/// The last whole commit: the number of its last frame, the log's salts, that frame's sum, a digest of the log up to it.
type Mark = (u32, [u8; 8], [u32; 2], u64);

fn mark(main: &Path) -> Result<Mark, OpenError> {
    let read = held_log(main)?.map_or(Ok(Mark::default()), |log| marked(&log));
    read.map_err(OpenError::io(SYNC_LOG))
}

/// `marked` reads the log up to the first frame that a recovery would not admit, each frame once. Under a header that a
/// recovery passes over, and in a log shorter than one, the count is 0.
fn marked(log: &File) -> std::io::Result<Mark> {
    let (mut log, mut head) = (BufReader::with_capacity(PIECE, log), [0; 32]);
    let mut whole = |piece: &mut [u8]| match log.read_exact(piece) {
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(false),
        read => read.map(|()| true),
    };
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes.as_chunks::<4>().0[at / 4]);
    let read = whole(&mut head)? && word(&head, 0) & !1 == 0x377f_0682 && whole_header(&head);
    let (size, salts, big) = (word(&head, 8), head.as_chunks::<8>().0[2], head[3] & 1 == 1);
    if !(read && (512..=65_536).contains(&size) && size.is_power_of_two()) {
        return Ok(Mark::default());
    }
    let (mut sum, mut digest) = (checksum([0, 0], &head[..24], big), DefaultHasher::new());
    digest.write(&head);
    let (mut each, mut count) = (vec![0; size as usize + 24], 0);
    let mut marked = (0, salts, [0; 2], 0);
    while whole(&mut each)? {
        (sum, count) = (frame_sum(sum, &each, big), count + 1);
        digest.write(&each);
        let stored = [16, 20].map(|at| word(&each, at));
        if word(&each, 0) == 0 || each[8..16] != salts || stored != sum {
            break;
        }
        if word(&each, 4) > 0 {
            marked = (count, salts, sum, digest.finish());
        }
    }
    Ok(marked)
}

/// `Unwritten` reads the log and answers each write with its length, so the log keeps its bytes.
struct Unwritten<'a>(&'a File);

impl FileExt for Unwritten<'_> {
    fn read_at(&self, piece: &mut [u8], at: u64) -> std::io::Result<usize> {
        self.0.read_at(piece, at)
    }

    fn write_at(&self, piece: &[u8], _: u64) -> std::io::Result<usize> {
        Ok(piece.len())
    }
}

type Prefix = (u64, [u8; 8], [u32; 2]);

fn indexed(main: &Path) -> Result<Mark, OpenError> {
    let header = index_header(main).map_err(|_| REFUSED)?;
    let word = |at: usize| u32::from_ne_bytes(header.as_chunks::<4>().0[at / 4]);
    let (frames, copied) = (word(16), word(96));
    let sealed =
        checksum([0, 0], &header[..40], cfg!(target_endian = "big")) == [word(40), word(44)];
    if header[..48] != header[48..96] || header[12] == 0 || !sealed || word(0) != 3_007_000 {
        return Err(REFUSED);
    }
    let (salts, sum) = (header.as_chunks::<8>().0[4], [word(24), word(28)]);
    let whole = frames == 0 || copied <= frames;
    whole.then_some((frames, salts, sum, 0)).ok_or(REFUSED)
}

fn inspect(at: At<'_>, log: &File, frame: u64) -> Result<Option<Prefix>, OpenError> {
    let (frames, salts, sum, _) = at.mark.map_or_else(|| indexed(at.main), Ok)?;
    let length = log.metadata().map_err(OpenError::io(SYNC_LOG))?.len();
    let end = u64::from(frames).saturating_mul(frame).saturating_add(32);
    if frames > 0 && length < end {
        return Err(REFUSED);
    }
    if frames == 0 && length < 32 {
        return Ok(None);
    }
    let mut head = [0; 32];
    log.read_exact_at(&mut head, 0)
        .map_err(OpenError::io(SYNC_LOG))?;
    let other_salts = head[16..24] != salts;
    if !whole_header(&head) || (frames > 0 && other_salts) {
        return Err(REFUSED);
    }
    if not_as_written(log, end..length, frame, &head)? {
        return Err(OpenError::FirstBlockNotAsWritten);
    }
    if other_salts && at.mark.is_none() {
        return Ok(None);
    }
    let sum = match frames {
        0 => [24, 28].map(|at| u32::from_be_bytes(head.as_chunks::<4>().0[at / 4])),
        _ => sum,
    };
    if later_commit(log, end..length, frame, &head, sum, at.mark.is_some())? {
        return Err(OpenError::CommitsBehindFailingFrame);
    }
    Ok((frames > 0).then_some((end, salts, sum)))
}

/// `next_data` returns the first data offset at or after the requested offset, or `Errno::NXIO` if the search reaches
/// EOF. When the default `next_data` returns `Errno::NOSYS`, `next_piece` returns the offset `next`.
/// When `next_data` returns an offset, `read_at` must return zeros from the requested offset up to the returned offset.
/// When `next_data` returns `Errno::NXIO`, `read_at` must return zeros from the requested offset to EOF.
/// For `File`, `next_data` relies on the file system's report of holes, and its `seek` moves the file position that
/// `try_clone` handles share. `past_zeros` and `later_commit` read at explicit offsets.
trait Log: FileExt {
    fn next_data(&self, _: u64) -> rustix::io::Result<u64> {
        Err(rustix::io::Errno::NOSYS)
    }
}

impl Log for File {
    #[cfg(any(
        target_vendor = "apple",
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "illumos",
        target_os = "solaris"
    ))]
    fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
        rustix::fs::seek(self, rustix::fs::SeekFrom::Data(from))
    }
}

/// When `next_data(next)` finds data before `end`, `next_piece` returns the start of the piece containing that data.
/// Piece boundaries occur every `each` bytes starting at `next`. If that data starts at or after `end`, or `next_data`
/// returns `Errno::NXIO`, `next_piece` returns `end`. After any other error, it returns `next`.
fn next_piece(log: &impl Log, next: u64, end: u64, each: u64) -> u64 {
    match log.next_data(next) {
        Ok(data) if data < end => next + data.saturating_sub(next) / each * each,
        Ok(_) | Err(rustix::io::Errno::NXIO) => end,
        Err(_) => next,
    }
}

/// `not_as_written` reads bytes 0 to 11 of each whole frame of `behind`, `frame` bytes each, and returns `Ok(true)` at the
/// first whose page number is above 0 where either `ignored` holds or its nonzero first salt, bytes 8 to 11, is 1 to
/// 65,536 above the header's. `behind` starts at byte offset 32 only when the engine admits zero frames.
/// After `ZERO_RUN` consecutive frames with all-zero 12-byte prefixes, `not_as_written` skips to the frame containing the
/// next nonzero byte. If the remaining bytes are all zero, the scan ends.
fn not_as_written(
    log: &impl Log,
    behind: Range<u64>,
    frame: u64,
    header: &[u8; 32],
) -> Result<bool, OpenError> {
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes.as_chunks::<4>().0[at / 4]);
    let [magic, size, salt] = [0, 8, 16].map(|at| word(header, at));
    let sized = (512..=65_536).contains(&size) && size.is_power_of_two();
    let none_admitted = behind.start == 32;
    let ignored = none_admitted && (magic & !1 != 0x377f_0682 || !sized);
    let (mut at, mut zeros, mut first) = (behind.start, 0, [0; 12]);
    while at + frame <= behind.end {
        log.read_exact_at(&mut first, at)
            .map_err(OpenError::io(SYNC_LOG))?;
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
            let byte = past_zeros(log, at..end).map_err(OpenError::io(SYNC_LOG))?;
            at = byte - (byte - behind.start) % frame;
            zeros = 0;
        }
    }
    Ok(false)
}

/// `past_zeros` reads `within` in pieces of at most `PIECE` bytes and returns the offset of the first byte above 0, or
/// the end of `within` where every byte is 0.
/// `past_zeros` skips whole pieces within file-system-reported holes because reads from holes return zeros.
fn past_zeros(log: &impl Log, within: Range<u64>) -> std::io::Result<u64> {
    let mut piece = vec![0; PIECE];
    let (blank, mut at) = (piece.clone(), within.start);
    while at < within.end {
        let left = usize::try_from(within.end - at).map_or(PIECE, |left| left.min(PIECE));
        let read = &mut piece[..left];
        log.read_exact_at(read, at)?;
        if *read != blank[..left] {
            let zeros = read.iter().take_while(|byte| **byte == 0).count();
            return Ok(at + zeros as u64);
        }
        at = next_piece(log, at + PIECE as u64, within.end, PIECE as u64);
    }
    Ok(within.end)
}

enum OnMark {
    Ignore,
    OwnCommit,
    LaterCommit,
}

/// `docs/decisions/577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md` defines a failing frame and specifies which subsequent chained marks cause the store to refuse the open.
/// A failing frame leaves three candidate starting checksums for the next frame: `stored_sum` holds the frame's stored checksum; `computed_sum` and `carried_sum` extend the previous `stored_sum` and `computed_sum`, respectively, through the frame. A passing frame sets all three candidates to its stored checksum.
/// The most recent failing frame determines how many subsequent passing frames with `mark` set trigger `Ok(true)`: one
/// if the failing frame has `mark` set, two otherwise.
/// The first of the two is the last frame of the failing frame's own commit, which a crash can leave partly written.
/// After a zero piece, `later_commit` resumes at the offset returned by `next_piece` and can skip whole pieces within a
/// file-system-reported hole. See
/// `docs/decisions/657-an-open-of-each-store-passes-a-hole-of-its-log-by-the-file-s.md`.
/// Where `marked` holds, a commit that continues the log at the start of `behind` counts as a later one.
fn later_commit(
    log: &impl Log,
    behind: Range<u64>,
    frame: u64,
    header: &[u8; 32],
    sum: [u32; 2],
    marked: bool,
) -> Result<bool, OpenError> {
    let big = header[3] & 1 == 1;
    let end = behind.end - (behind.end - behind.start) % frame;
    let frame = usize::try_from(frame).unwrap_or(PIECE);
    let span = (PIECE / frame).max(1) * frame;
    let mut piece = vec![0; span];
    let (mut stored_sum, mut computed_sum, mut carried_sum) = (sum, sum, sum);
    let (ignored, later) = (OnMark::Ignore, OnMark::LaterCommit);
    let mut on_mark = if marked { later } else { ignored };
    let (blank, mut at) = (vec![0; span], behind.start);
    while at < end {
        piece.truncate(usize::try_from(end - at).unwrap_or(span));
        log.read_exact_at(&mut piece, at)
            .map_err(OpenError::io(SYNC_LOG))?;
        for each in piece.chunks_exact(frame) {
            let chain = |sum| frame_sum(sum, each, big);
            let words = each.as_chunks::<4>().0;
            let (numbered, mark) = (words[0] != [0; 4], words[1] != [0; 4]);
            let stored = [words[4], words[5]].map(u32::from_be_bytes);
            let own = numbered && each[8..16] == header[16..24];
            let next = chain(stored_sum);
            if !(own && next == stored) {
                let other = |sum| if sum == stored_sum { next } else { chain(sum) };
                let second = other(computed_sum);
                if !(own && (second == stored || other(carried_sum) == stored)) {
                    (stored_sum, computed_sum, carried_sum) = (stored, next, second);
                    on_mark = match mark {
                        true => OnMark::LaterCommit,
                        false => OnMark::OwnCommit,
                    };
                    continue;
                }
            }
            (stored_sum, computed_sum, carried_sum) = (stored, stored, stored);
            match on_mark {
                OnMark::OwnCommit if mark => on_mark = OnMark::LaterCommit,
                OnMark::LaterCommit if mark => return Ok(true),
                _ => {}
            }
        }
        at += span as u64;
        if span / frame >= 3 && piece == blank[..piece.len()] {
            at = next_piece(log, at, end, span as u64);
        }
    }
    Ok(false)
}

/// `index_header` reads the header through the index descriptor held by the store file's `SHARES` entry.
fn index_header(main: &Path) -> std::io::Result<[u8; 100]> {
    let found = fs::symlink_metadata(main)?;
    let index = sidecar(main, "-shm");
    let mut list = shares();
    let key = (found.dev(), found.ino());
    let entry = list.get_mut(&key).ok_or(ErrorKind::NotFound)?;
    let named = Some(fs::symlink_metadata(&index)?).filter(fs::Metadata::is_file);
    let named = named.ok_or(ErrorKind::NotFound)?;
    let held = match &mut entry.index {
        Some(held) => held,
        empty => empty.insert(File::open(&index)?),
    };
    let at = held.metadata()?;
    if (at.dev(), at.ino()) != (named.dev(), named.ino()) {
        return Err(ErrorKind::NotFound.into());
    }
    let mut header = [0; 100];
    held.read_exact_at(&mut header, 0)?;
    Ok(header)
}

/// `rewrite_prefix` checksums complete frames in each buffer, then writes the entire buffer back at its original
/// offset. If `header[16..24]` differs from `*salts` or `whole_header` refuses `header`, `rewrite_prefix` returns
/// `Ok(None)` before writing. `digest` takes each byte of each buffer.
fn rewrite_prefix(
    log: &impl FileExt,
    end: u64,
    frame: u64,
    salts: &[u8],
    digest: &mut DefaultHasher,
) -> std::io::Result<Option<[u32; 2]>> {
    let mut header = [0; 32];
    log.read_exact_at(&mut header, 0)?;
    if header[16..24] != *salts || !whole_header(&header) {
        return Ok(None);
    }
    log.write_all_at(&header, 0)?;
    digest.write(&header);
    let big = header[3] & 1 == 1;
    let mut sum = checksum([0, 0], &header[..24], big);
    let frame = usize::try_from(frame).unwrap_or(PIECE);
    let span = (PIECE / frame).max(1) * frame;
    let mut piece = vec![0; span];
    for at in (32..end).step_by(span) {
        piece.truncate(usize::try_from(end - at).unwrap_or(span));
        log.read_exact_at(&mut piece, at)?;
        for each in piece.chunks_exact(frame) {
            sum = frame_sum(sum, each, big);
        }
        digest.write(&piece);
        log.write_all_at(&piece, at)?;
    }
    Ok(Some(sum))
}

fn frame_sum(sum: [u32; 2], each: &[u8], big: bool) -> [u32; 2] {
    checksum(checksum(sum, &each[..8], big), &each[24..], big)
}

/// `whole_header` returns true where bytes 24 to 31 of the log header hold, as two big-endian words, the checksum
/// of bytes 0 to 23 in the byte order that the low bit of byte 3 names.
fn whole_header(header: &[u8; 32]) -> bool {
    let stored = |at: usize| u32::from_be_bytes(header.as_chunks::<4>().0[at / 4]);
    checksum([0, 0], &header[..24], header[3] & 1 == 1) == [stored(24), stored(28)]
}

fn checksum(mut sum: [u32; 2], bytes: &[u8], big: bool) -> [u32; 2] {
    for pair in bytes.as_chunks::<4>().0.as_chunks::<2>().0 {
        let [one, two] = [pair[0], pair[1]].map(|word| match big {
            true => u32::from_be_bytes(word),
            false => u32::from_le_bytes(word),
        });
        sum[0] = sum[0].wrapping_add(one).wrapping_add(sum[1]);
        sum[1] = sum[1].wrapping_add(two).wrapping_add(sum[0]);
    }
    sum
}

#[must_use]
pub fn read_pair(main: &Path) -> Option<&'static str> {
    let (log, index) = (sidecar(main, "-wal"), sidecar(main, "-shm"));
    let (named, logged) = (regular(main).ok()??, regular(&log).ok()??);
    if logged.len() <= LOG_HEADER {
        return None;
    }
    read_files(same_file(main, &named)?, same_file(&log, &logged)?, &index)?.word()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeldRead {
    Silent,
    Mismatch(&'static str),
    ShortIndex,
}

impl HeldRead {
    #[must_use]
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Silent => None,
            Self::Mismatch(word) => Some(word),
            Self::ShortIndex => Some("index"),
        }
    }
}

/// `main` and `log` identify open files. `path` is the main file's path; `read_held` finds the index at that path with
/// `-shm` appended.
///
/// `read_held` returns `None` if a clone, open, or read fails.
///
/// The caller must close all connections to the store across all threads in its process before calling `read_held`:
/// closing a descriptor drops the process's record locks on that file.
#[must_use]
pub fn read_held(main: &File, log: &File, path: &Path) -> Option<HeldRead> {
    let index = sidecar(path, "-shm");
    read_files(main.try_clone().ok()?, log.try_clone().ok()?, &index)
}

fn read_files(main: File, log: File, index: &Path) -> Option<HeldRead> {
    let indexed = regular(index).ok()?;
    let held = main.metadata().ok()?.len();
    let mut header = [0; 100];
    main.read_exact_at(&mut header, 0).ok()?;
    let size = match u16::from_be_bytes([header[16], header[17]]) {
        1 => 65_536,
        size => u64::from(size),
    };
    if !size.is_power_of_two() || size < 512 {
        return None;
    }
    let Walked {
        salts,
        valid,
        older,
    } = walk(&log, size, PAIR_FRAMES)?;
    let pages = held / size;
    let named = valid.frames.iter().map(|one| u64::from(one.0)).collect();
    if uncovered(size, pages, valid.last, &named) {
        return Some(HeldRead::Mismatch("cover"));
    }
    let (copied, admitted, unsynced) = index_counts(index, indexed.as_ref(), salts)?;
    if unsynced && copied > valid.frames.len() {
        return Some(HeldRead::ShortIndex);
    }
    let copied = if unsynced { 0 } else { copied };
    let complete = copied == 0 || (copied <= admitted && admitted <= valid.frames.len());
    let (first, later) = valid.frames.split_at(copied.min(valid.frames.len()));
    let pair = Pair {
        main,
        log,
        size,
        pages,
    };
    let past = |one: &(u32, u64)| u64::from(one.0) > pages;
    if pair.strays(first, later).ok()? || first.iter().any(past) {
        return Some(if complete {
            HeldRead::Mismatch("index")
        } else {
            HeldRead::ShortIndex
        });
    }
    // `strays` takes the page images of the last transaction in `older` as later images. Only pages named before that
    // transaction can trigger `"tail"`.
    let (left, last) = older.frames.split_at(older.before);
    if pair.strays(left, &[last, &valid.frames].concat()).ok()? {
        return Some(HeldRead::Mismatch("tail"));
    }
    let counts = rows::read(&header, &pair, &valid, rows::BUDGET).ok()?;
    let told = counts.is_some_and(|counts| counts.tell());
    if told {
        Some(HeldRead::Mismatch("rows"))
    } else {
        complete.then_some(HeldRead::Silent)
    }
}

/// `same_file` checks the opened handle against `named`, so the caller reads the file that it inspected even if
/// `path` changes.
fn same_file(path: &Path, named: &fs::Metadata) -> Option<File> {
    let mut options = OpenOptions::new();
    let file = options
        .read(true)
        .custom_flags(READ_FLAGS)
        .open(path)
        .ok()?;
    let found = file.metadata().ok()?;
    ((found.dev(), found.ino()) == (named.dev(), named.ino())).then_some(file)
}

fn uncovered(size: u64, pages: u64, last: u32, named: &BTreeSet<u64>) -> bool {
    // SQLite reserves the page that contains byte offset 2^30 for locking.
    let lock = (1 << 30) / size + 1;
    (pages + 1..=u64::from(last)).any(|page| page != lock && !named.contains(&page))
}

/// Returns the copied and admitted frame counts at bytes 96 and 16. Both counts are zero for an absent or short
/// index, differing header copies, or salts from another log.
/// Those cases yield `false`. After a successful header read with matching copies and salts, the third value reports
/// whether the native-endian `u32` at byte 132 is nonzero. A nonzero value marks a log copy awaiting sync.
fn index_counts(
    index: &Path,
    named: Option<&fs::Metadata>,
    salts: [u8; 8],
) -> Option<(usize, usize, bool)> {
    let mut header = [0; 136];
    let Some(named) = named.filter(|named| named.len() >= 136) else {
        return Some((0, 0, false));
    };
    same_file(index, named)?
        .read_exact_at(&mut header, 0)
        .ok()?;
    if header[..48] != header[48..96] || header[32..40] != salts {
        return Some((0, 0, false));
    }
    let words = header.as_chunks::<4>().0;
    let count =
        |at: usize| usize::try_from(u32::from_ne_bytes(words[at / 4])).unwrap_or(usize::MAX);
    Some((count(96), count(16), count(132) > 0))
}

struct Pair {
    main: File,
    log: File,
    size: u64,
    pages: u64,
}

impl Pair {
    /// `strays` compares each page that `first` names and the main file holds with that page's last image in `first`
    /// and then with its images in `later`. It visits `later` in order. Each image extends the matched suffix by the
    /// number of consecutive matching bytes immediately before it, which can be zero. `strays` returns `Ok(false)`
    /// where the matched suffix of each such page is the whole page.
    fn strays(&self, first: &[(u32, u64)], later: &[(u32, u64)]) -> std::io::Result<bool> {
        let mut offsets = BTreeMap::new();
        for &(page, at) in first {
            offsets.insert(page, vec![at]);
        }
        for (page, at) in later {
            if let Some(named) = offsets.get_mut(page) {
                named.push(*at);
            }
        }
        let size = usize::try_from(self.size).unwrap_or(PIECE);
        let (mut stands, mut image) = (vec![0; size], vec![0; size]);
        'pages: for (page, named) in offsets {
            let before = u64::from(page).checked_sub(1);
            let Some(before) = before.filter(|before| *before < self.pages) else {
                continue;
            };
            self.main.read_exact_at(&mut stands, before * self.size)?;
            let mut open = size;
            for at in named {
                self.log.read_exact_at(&mut image, at)?;
                if image[..open] == stands[..open] {
                    continue 'pages;
                }
                let ends = image[..open].iter().rev().zip(stands[..open].iter().rev());
                open -= ends.take_while(|(one, other)| one == other).count();
            }
            return Ok(true);
        }
        Ok(false)
    }
}

/// `frames` stores `(page number, page-image offset in the log)` pairs. `before` counts frames through the penultimate
/// commit frame, and `committed` counts frames through the last one. `last` is the last commit frame's size field, the
/// database's size in pages.
#[derive(Default)]
struct Run {
    frames: Vec<(u32, u64)>,
    first: usize,
    before: usize,
    committed: usize,
    last: u32,
}

impl Run {
    fn push(&mut self, page: u32, last: u32, at: u64) {
        self.frames.push((page, at));
        if last > 0 {
            if self.committed == 0 {
                self.first = self.frames.len();
            }
            (self.before, self.committed) = (self.committed, self.frames.len());
            self.last = last;
        }
    }
}

struct Walked {
    salts: [u8; 8],
    valid: Run,
    older: Run,
}

/// `walk` returns `None` for a log shorter than its 32-byte header, for a header whose magic or page size is
/// unknown, for more than `bound` whole frames by the log's length, and for a failed read. `valid` holds the leading
/// frames that carry the header's salts, a page number above 0 and the running checksum; it is empty under a header
/// that fails its own checksum. `older` holds the later frames whose first salt is the header's less one (wrapping)
/// and whose salts and checksum continue those of the preceding frame. `older` starts with the second frame of such a
/// run. A later frame with the header's first salt empties `older`, and the walk goes on. A frame with other salts
/// ends the walk. A checksum that breaks the run empties `older` and ends the walk. Both runs end at their last commit
/// frame.
fn walk(log: &File, size: u64, bound: u64) -> Option<Walked> {
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes.as_chunks::<4>().0[at / 4]);
    let behind = log.metadata().ok()?.len().checked_sub(LOG_HEADER)?;
    let mut header = [0; 32];
    log.read_exact_at(&mut header, 0).ok()?;
    let count = behind / (size + 24);
    let known = word(&header, 0) & !1 == 0x377f_0682 && u64::from(word(&header, 8)) == size;
    if !known || count > bound {
        return None;
    }
    let (salts, first) = (header.as_chunks::<8>().0[2], word(&header, 16));
    let end = LOG_HEADER + count * (size + 24);
    let frame = usize::try_from(size + 24).unwrap_or(PIECE);
    let span = (PIECE / frame).max(1) * frame;
    let mut piece = vec![0; span];
    let big = header[3] & 1 == 1;
    let mut sum = checksum([0, 0], &header[..24], big);
    let mut chained = whole_header(&header);
    let (mut valid, mut older) = (Run::default(), Run::default());
    let mut ahead: Option<([u8; 8], [u32; 2])> = None;
    'log: for at in (LOG_HEADER..end).step_by(span) {
        piece.truncate(usize::try_from(end - at).unwrap_or(span));
        log.read_exact_at(&mut piece, at).ok()?;
        for (each, offset) in piece.chunks_exact(frame).zip((at + 24..).step_by(frame)) {
            let (page, last, held) = (word(each, 0), word(each, 4), each.as_chunks::<8>().0[1]);
            let (salt, stored) = (word(each, 8), [word(each, 16), word(each, 20)]);
            let chain = |sum| checksum(checksum(sum, &each[..8], big), &each[24..], big);
            if chained {
                sum = chain(sum);
                chained = page > 0 && held == salts && sum == stored;
            }
            if chained {
                valid.push(page, last, offset);
            } else if salt == first {
                (ahead, older) = (None, Run::default());
            } else if salt != first.wrapping_sub(1) || ahead.is_some_and(|one| one.0 != held) {
                break 'log;
            } else if ahead.is_some_and(|one| chain(one.1) != stored) {
                older = Run::default();
                break 'log;
            } else {
                // An interrupted header write can leave the first frame of a run with a new page number but its old
                // salts and page image.
                if ahead.is_some() {
                    older.push(page, last, offset);
                }
                ahead = Some((held, stored));
            }
        }
    }
    valid.frames.truncate(valid.committed);
    older.frames.truncate(older.committed);
    Some(Walked {
        salts,
        valid,
        older,
    })
}

/// `Pass::Whole(0, 0)` is the engine's answer to `store::TRUNCATE` when every frame is copied and the log is truncated to zero bytes.
fn truncate(connection: &mut Connection, wait: Option<Duration>) -> Result<(), OpenError> {
    match store::checkpoint(connection, store::TRUNCATE, true, wait) {
        Ok(store::Pass::Whole(0, 0)) => Ok(()),
        Ok(store::Pass::Whole(..)) => Err(OpenError::setting(EMPTY_LOG)),
        Ok(store::Pass::Held) => Err(OpenError::Failed {
            step: EMPTY_LOG,
            class: ErrorClass::Busy,
            code: rusqlite::ffi::SQLITE_BUSY,
        }),
        Err(error) => Err(OpenError::engine(EMPTY_LOG)(error)),
    }
}

/// The boolean records whether the WAL held data at read time; the returned handle lets callers sync the same
/// file.
fn first_byte(wal: &Path, write: bool) -> std::io::Result<(File, bool)> {
    let log = OpenOptions::new().read(true).write(write).open(wal)?;
    let read = log.read_at(&mut [0], 0)?;
    Ok((log, read > 0))
}

fn clean_empty_log(main: &Path, sync: SyncDir<'_>) {
    let wal = sidecar(main, "-wal");
    let empty = || {
        fs::symlink_metadata(&wal)
            .is_ok_and(|m| m.is_file() && !has_second_link(&m) && m.len() == 0)
    };
    if !empty() {
        return;
    }
    let Ok(cleanup) = open_file(main) else {
        return;
    };
    if cleanup.busy_timeout(Duration::ZERO).is_err()
        || cleanup
            .execute_batch("PRAGMA main.locking_mode = EXCLUSIVE")
            .is_err()
    {
        return;
    }
    // Opening the WAL in exclusive mode requires the main-file lock and uses a private index.
    // SQLite can open the WAL before the query fails to read a damaged schema.
    let _ = cleanup.execute_batch("SELECT 1 FROM main.sqlite_schema LIMIT 1");
    // With a private WAL index, SQLite reports `exclusive` for the NORMAL request and holds the main-file lock until close.
    let mode = cleanup.query_row("PRAGMA main.locking_mode = NORMAL", [], |row| {
        row.get::<_, String>(0)
    });
    if mode.as_deref() == Ok("exclusive")
        && empty()
        && File::open(&wal).and_then(|log| sync(&log)).is_ok()
    {
        let _ = fs::remove_file(sidecar(main, "-shm"));
        let _ = cleanup.set_db_config(NO_CHECKPOINT, false);
    }
}

/// `preflight` reads store-file metadata by path because closing a descriptor on the main file would drop the
/// process's locks.
/// The engine deletes a log beside a main file of no page, and replays a rollback journal at its first read,
/// so a main file whose metadata reads with an error, its name moved away or unreadable, is refused at a named
/// step, and an entry at the name that is no regular file is refused as `NotRegularFile`; `admit` then refuses a
/// connection whose file another entry at the name replaced.
fn preflight(main: &Path) -> Result<(), OpenError> {
    preflight_by(main, fs::symlink_metadata)
}

fn preflight_by(
    main: &Path,
    read_log: impl FnOnce(PathBuf) -> std::io::Result<fs::Metadata>,
) -> Result<(), OpenError> {
    if main.as_os_str().is_empty() {
        return Ok(());
    }
    let user = run_user().map_err(OpenError::io(OWNER))?;
    let found = fs::symlink_metadata(main).map_err(OpenError::io(FILE_METADATA))?;
    // The `unix` VFS follows a symbolic link at the name, so a link to the connection's own 0-byte file passes
    // the moved-file check.
    if !found.is_file() {
        return Err(OpenError::NotRegularFile);
    }
    one_name_and_owner(&found, user)?;
    let mut unread = Ok(());
    match read_log(sidecar(main, "-wal")) {
        Ok(log) if log.is_file() => bounded(&log)?,
        Err(error) if !absent(&error) => unread = Err(OpenError::io(LOG_LENGTH)(error)),
        _ => {}
    }
    if found.len() <= 1 {
        return Err(OpenError::ApplicationId { found: 0 });
    }
    match fs::symlink_metadata(sidecar(main, "-journal")) {
        Ok(_) => Err(OpenError::setting(ROLLBACK_JOURNAL)),
        Err(error) if error.kind() == ErrorKind::NotFound => unread,
        Err(error) => Err(OpenError::io(ROLLBACK_JOURNAL)(error)),
    }
}

/// A log reads as absent on `NotFound` alone, and any other error on its metadata is refused at the check's step.
fn check_length(connection: &Connection, main: &Path) -> Result<(), OpenError> {
    const STEP: &str = "check the store file's length";
    if main.as_os_str().is_empty() {
        return Ok(());
    }
    let log = log_len(main).map_err(OpenError::io(STEP))?;
    let found = fs::symlink_metadata(main).map_err(OpenError::io(STEP))?;
    let page = |sql| scalar::<i64>(connection, sql, STEP).map(|n| u64::try_from(n).unwrap_or(0));
    let size = page("PRAGMA main.page_size")?;
    let whole = found.len().checked_rem(size) == Some(0);
    if whole && (log > 0 || found.len() >= size.saturating_mul(page("PRAGMA main.page_count")?)) {
        return Ok(());
    }
    Err(OpenError::Damaged { code: CORRUPT })
}

/// The engine opens a write-protected file read-only under the read-write flag.
fn writable(connection: &Connection, step: &'static str) -> Result<(), OpenError> {
    let read_only = connection
        .is_readonly(rusqlite::MAIN_DB)
        .map_err(OpenError::engine(step))?;
    if read_only {
        return Err(OpenError::setting(step));
    }
    Ok(())
}

/// `beside` returns `Ok(true)` where a descriptor of this process stands on `file`, as that of each open connection does.
fn beside(file: &fs::Metadata) -> std::io::Result<bool> {
    let linux = cfg!(target_os = "linux");
    for entry in fs::read_dir(if linux { "/proc/self/fd" } else { "/dev/fd" })? {
        match fs::metadata(entry?.path()) {
            Ok(held) if (held.dev(), held.ino()) == (file.dev(), file.ino()) => return Ok(true),
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(false)
}

fn open_file(path: &Path) -> Result<Connection, OpenError> {
    open_file_as::<Shared>(path)
}

fn open_file_as<M: Mode>(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let opened = match M::SOLE {
        true => Connection::open_with_flags_and_vfs(path, flags, "unix-excl"),
        false => Connection::open_with_flags(path, flags),
    };
    let mut connection = opened.map_err(OpenError::engine(OPEN_FILE))?;
    hold(&connection)?;
    writable(&connection, OPEN_FILE)?;
    store::poll(&mut connection, BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

/// Using one absolute path for the call keeps `dir` stable across working-directory changes and prevents a
/// relative `file:` prefix from reaching the engine.
fn absolute(dir: &Path) -> Result<PathBuf, OpenError> {
    std::path::absolute(dir).map_err(OpenError::io("resolve the store directory"))
}

/// `resolve` returns the canonical path for `dir`, or `NotRegularFile` if the entry is missing.
fn resolve(dir: &Path) -> Result<PathBuf, OpenError> {
    fs::canonicalize(dir).map_err(unresolved)
}

/// Distinct mount views can share a directory's device and inode numbers while exposing different `store.db`
/// files.
fn same_directory(named: &Path, resolved: &Path) -> Result<(), OpenError> {
    let identity = |path: &Path| match fs::metadata(path).map_err(unresolved)? {
        found if found.is_dir() => Ok((found.dev(), found.ino())),
        _ => Err(OpenError::NotRegularFile),
    };
    if identity(named)? == identity(resolved)? {
        Ok(())
    } else {
        Err(OpenError::NotRegularFile)
    }
}

fn unresolved(error: std::io::Error) -> OpenError {
    if absent(&error) {
        return OpenError::NotRegularFile;
    }
    OpenError::io("resolve the store directory")(error)
}

fn regular(path: &Path) -> Result<Option<fs::Metadata>, OpenError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(Some(found)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(OpenError::io("read a store file's metadata")(error)),
    }
}

/// A metadata read of an engine file can report zero hard links when it races the engine's unlink at another
/// connection's last close.
fn has_second_link(entry: &fs::Metadata) -> bool {
    entry.nlink() > 1
}

fn one_name_and_owner(found: &fs::Metadata, user: u32) -> Result<(), OpenError> {
    if has_second_link(found) {
        return Err(OpenError::NotRegularFile);
    }
    if found.uid() != user {
        return Err(OpenError::setting(OWNER));
    }
    Ok(())
}

/// A new pipe's owner is the user under which this process creates files.
fn run_user() -> std::io::Result<u32> {
    let (read, _) = std::io::pipe()?;
    Ok(File::from(OwnedFd::from(read)).metadata()?.uid())
}

/// `bounded` returns `OpenError::setting(LOG_LENGTH)` when the log holds more than `MAX_FRAMES` whole frames
/// after its 32-byte header. It counts frames at the engine's smallest frame, a 512-byte page and its 24-byte
/// header, so the count is never below the engine's.
fn bounded(log: &fs::Metadata) -> Result<(), OpenError> {
    if log.len() >= admitted() + FRAME {
        return Err(OpenError::setting(LOG_LENGTH));
    }
    Ok(())
}

#[cfg(not(test))]
const fn frames() -> u64 {
    MAX_FRAMES
}

#[cfg(test)]
fn frames() -> u64 {
    FRAMES.with(std::cell::Cell::get)
}

fn admitted() -> u64 {
    LOG_HEADER + FRAME * frames()
}

/// SQLite's `walFrames` overwrites a page's earlier spill in the same transaction. It appends
/// the last commit frame even if its page already spilled, and can repeat that frame to reach
/// the next sector boundary. The page-number limit covers allocations throughout the transaction,
/// including pages freed again before commit.
fn migration_page_limit(connection: &Connection, log: u64) -> Result<i64, OpenError> {
    let (pages, size): (u32, u32) = connection
        .query_row(
            "SELECT page_count, page_size FROM pragma_page_count(), pragma_page_size()",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(OpenError::engine(FOURTH_BUDGET))?;
    let frame = u64::from(size) + 24;
    // The bundled Unix VFS reports 4096 outside QNX. SQLite caps the VFS result at MAX_SECTOR_SIZE.
    let sector: u64 = if cfg!(target_os = "nto") { 65536 } else { 4096 };
    let overhead = log + LOG_HEADER + (1 + (sector - 1).div_ceil(frame)) * frame;
    let admitted = admitted();
    let budget = overhead + u64::from(pages) * frame;
    if budget > admitted {
        return Err(OpenError::LogBudget {
            step: FOURTH_BUDGET,
            budget,
            admitted,
        });
    }
    Ok(((admitted - overhead) / frame).cast_signed())
}

/// `step_peak` returns the third step's peak log size in bytes and whether `secure_delete` equals 1 or
/// `auto_vacuum` is nonzero.
fn step_peak(connection: &Connection, current: usize) -> Result<(u64, bool), OpenError> {
    let schema_frames = if current == 1 { 64 } else { 0 };
    let read = connection.query_row(PEAK, [schema_frames], |row| {
        Ok((row.get::<_, i64>(0)?, row.get(1)?))
    });
    let (peak, unbudgeted) = read.map_err(OpenError::engine(BUDGET))?;
    Ok((peak.cast_unsigned(), unbudgeted))
}

/// `step_room` rejects the third step with `OpenError::setting(BUDGET)` when `secure_delete` equals 1 or
/// `auto_vacuum` is nonzero. Otherwise, `step_room` returns `OpenError::LogBudget` when
/// `log + LOG_HEADER + peak > admitted()`.
fn step_room((peak, unbudgeted): (u64, bool), log: u64) -> Result<(), OpenError> {
    if unbudgeted {
        return Err(OpenError::setting(BUDGET));
    }
    let (budget, admitted) = (log + LOG_HEADER + peak, admitted());
    if budget > admitted {
        return Err(OpenError::LogBudget {
            step: BUDGET,
            budget,
            admitted,
        });
    }
    Ok(())
}

/// `owner_only` sets 0600 by path when a second metadata read finds an empty regular file with one name and
/// `found`'s device and inode. A name that vanished between the reads passes. Another file, a second name, and
/// a nonempty file whose low nine permission bits differ from 0600 each trigger `OpenError::setting(OPEN_FILE)`.
/// `owner_only` reports permission-change errors at `LOG_MODE`.
fn owner_only(path: &Path, found: &fs::Metadata) -> Result<(), OpenError> {
    let Some(held) = regular(path)? else {
        return Ok(());
    };
    let same = (held.dev(), held.ino(), held.nlink()) == (found.dev(), found.ino(), 1);
    if same && held.len() == 0 {
        fs::set_permissions(path, Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io(LOG_MODE))?;
    } else if !same || held.permissions().mode() & 0o777 != OWNER_FILE {
        return Err(OpenError::setting(OPEN_FILE));
    }
    Ok(())
}

fn index_owner_only(index: &Path, found: &fs::Metadata, owner: u32) -> Result<(), OpenError> {
    #[cfg(test)]
    tests::INDEX_REPAIR_CALLS.set(tests::INDEX_REPAIR_CALLS.get() + 1);
    let held = match fs::symlink_metadata(index) {
        Ok(held) => held,
        Err(error) if absent(&error) => return Ok(()),
        Err(error) => return Err(OpenError::io("read a store file's metadata")(error)),
    };
    if repair_mode(found, &held, owner)? {
        fs::set_permissions(index, Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the index's mode"))?;
    }
    Ok(())
}

fn repair_mode(found: &fs::Metadata, held: &fs::Metadata, owner: u32) -> Result<bool, OpenError> {
    let same = (held.dev(), held.ino(), held.nlink()) == (found.dev(), found.ino(), 1);
    if !same || !held.is_file() || held.uid() != owner || found.uid() != owner {
        Err(OpenError::setting(OPEN_FILE))
    } else if held.len() == 0 {
        Ok(true)
    } else if held.permissions().mode() & 0o777 == OWNER_FILE {
        Ok(false)
    } else {
        Err(OpenError::setting(OPEN_FILE))
    }
}

/// `directory` opens the handle of `path` where `path`, links followed, names a directory. Where it names no
/// directory, `directory` answers an error of class I/O with code 0, and where its metadata cannot be read, that
/// read's error.
fn directory(path: &Path, open: OpenDir<'_>) -> std::io::Result<File> {
    if fs::metadata(path)?.is_dir() {
        open(path)
    } else {
        Err(ErrorKind::NotADirectory.into())
    }
}

/// A path whose lookup ends at a missing entry or at a component that is no directory names no entry.
fn absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn scalar<T: FromSql>(
    connection: &Connection,
    sql: &str,
    step: &'static str,
) -> Result<T, OpenError> {
    connection
        .query_row(sql, [], |row| row.get(0))
        .map_err(OpenError::engine(step))
}

fn set_pragma(
    connection: &Connection,
    name: &str,
    value: i64,
    step: &'static str,
) -> Result<(), OpenError> {
    connection
        .execute_batch(&format!("PRAGMA {name} = {value}"))
        .map_err(OpenError::engine(step))?;
    if scalar::<i64>(connection, &format!("PRAGMA {name}"), step)? == value {
        Ok(())
    } else {
        Err(OpenError::setting(step))
    }
}
