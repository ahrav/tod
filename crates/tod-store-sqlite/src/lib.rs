//! `create` makes a new store directory containing `store.db`. `open` requires an existing store.
//! `from_connection` validates a store on a connection the caller opened. Each returns a handle once the
//! checks pass and any pending layout steps have run. `now` reads the store's clock.
//!
//! `SqliteStore` implements the core's `RecordStore`: each commit is one SQL transaction, and the indexed commentlint: allow(JUDGE)
//! reads use the index columns that every put writes. A handle is quarantined when its commit meets an engine commentlint: allow(JUDGE)
//! error other than a busy start, a `BEGIN`, `COMMIT` or `ROLLBACK` that leaves the transaction state as it commentlint: allow(JUDGE)
//! was, a `meta` row or schema that moved since the handle's checks, or damaged stored data; when a read meets commentlint: allow(JUDGE)
//! damage; or when a call finds a transaction a panic left open. `fault()` names the first fault, `Phase` lists commentlint: allow(JUDGE)
//! each cause, and every later commit on that handle returns `Unavailable`. A quarantined handle still reads, commentlint: allow(JUDGE)
//! off the damage, and its reads and `now` return what other handles commit later. Where a `ROLLBACK` left the commentlint: allow(JUDGE)
//! transaction open, the handle closed its connection, and every later read and `now` on it returns commentlint: allow(JUDGE)
//! `Unavailable`; a caller reads through another handle. A read of a row above this binary's form level commentlint: allow(JUDGE)
//! returns `Refused` and quarantines nothing. `put` refuses a body above `MAX_BODY_LEN`, and a stored cell above commentlint: allow(JUDGE)
//! it, which only a writer outside the adapter can make, is loaded by the engine up to the engine's own bound commentlint: allow(JUDGE)
//! before the adapter refuses it. `docs/DECISIONS.md` records the rules under "SQLite record store", and the second commentlint: allow(JUDGE)
//! layout step, its refusal and the two general reads under "Tasks, ledger and gate". commentlint: allow(JUDGE)
#![forbid(unsafe_code)]

mod error;
mod layout;
mod store;
#[cfg(test)]
mod tests;

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// Each handle's `now` readings stay nondecreasing when this clock steps back. `now` calls the clock before
/// it takes the handle's lock.
pub type HostClock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// The store file's name inside the store directory.
pub const FILE_NAME: &str = "store.db";

/// The suffixes of the engine's files beside the store file: the write-ahead log, its shared-memory index
/// and the rollback journal.
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER_DIR: u32 = 0o700;
const OWNER_FILE: u32 = 0o600;
const FULL: i64 = 2;
const SET_SYNCHRONOUS: &str = "set synchronous to FULL";
const ROLLBACK_JOURNAL: &str = "refuse a rollback journal beside the store file";
const OPEN_FILE: &str = "open the store file";
const PENDING_STEPS: &str = "run the pending layout steps";
const POPULATED: &str = "SELECT EXISTS (SELECT 1 FROM main.record)";
const POPULATED_STEP: &str = "check for stored records";
const HOLD_LOG: &str = "set the close checkpoint";
const NO_CHECKPOINT: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

/// The system clock: milliseconds since the Unix epoch, 0 before it.
#[must_use]
pub fn system_clock() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp::from_millis(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// A handle on one store file. Each worker takes a handle of its own.
pub struct SqliteStore {
    inner: Mutex<Inner>,
    clock: HostClock,
}

struct Inner {
    /// `None` once a `ROLLBACK` left the transaction open and the handle closed its connection. commentlint: allow(JUDGE)
    connection: Option<Connection>,
    /// The greatest reading `now` has returned on this handle, in milliseconds.
    last: u64,
    /// A commit requires the `meta` row and the schema to hold what the handle's checks found. commentlint: allow(JUDGE)
    meta: Meta,
    schema: Vec<layout::SchemaRow>,
    fault: Option<Fault>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Meta {
    layout: i64,
    level: i64,
}

/// `check` and every commit read the `meta` row with this statement. commentlint: allow(JUDGE)
const META: &str = "SELECT layout, form_level, clock_mark FROM main.meta WHERE id = 1";

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore").finish_non_exhaustive()
    }
}

impl SqliteStore {
    /// Makes a new store at `dir`, whose parent must exist, and returns its handle.
    ///
    /// In order, `create` makes `dir` with mode 0700, creates `store.db` empty with mode 0600, syncs and closes
    /// it, opens the existing file read-write, sets a 5-second busy timeout and `synchronous=FULL`, switches to
    /// the write-ahead log, runs one `BEGIN IMMEDIATE` transaction that sets the application id, runs every
    /// layout step, inserts the `meta` row at the layout the steps reach, `(1, 2, 1, 0)` at layout 2, and sets
    /// `user_version`, and syncs `dir`, then its
    /// parent. The caller keeps `dir` and its ancestors in place, writable by the owner alone, for the call
    /// and the life of the returned handle.
    ///
    /// # Errors
    ///
    /// If `dir` exists, `create` returns `PathExists` and leaves the path untouched. If the engine answers
    /// "not a database" or "corrupt" at any step, `create` returns `Damaged`. Any other filesystem or engine
    /// error gives `Failed` with its step. A failed call closes its connection without the close checkpoint
    /// and leaves what it made in place, the engine's log and index among it. If either directory
    /// sync fails, the layout has committed and `open` can open the store, but power loss may still erase
    /// its directory entries. Before removing `dir` and retrying `create`, verify that the failed call
    /// created the store and that the caller has had exclusive access since creation.
    pub fn create(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        const WAL: &str = "switch to the write-ahead log";
        const LAYOUT: &str = "write the first layout";
        let dir = &absolute(dir)?;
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
        let path = dir.join(FILE_NAME);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(OWNER_FILE)
            .open(&path)
            .map_err(OpenError::io("create the store file"))?;
        file.set_permissions(Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the store file's mode"))?;
        file.sync_all()
            .map_err(OpenError::io("sync the store file"))?;
        drop(file);
        let connection = open_file(&path)?;
        set_pragma(&connection, "synchronous", FULL, SET_SYNCHRONOUS)?;
        // `query_one` steps the statement to its end, so an error from committing the header reaches `create`.
        let mode: String = connection
            .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine(WAL))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::setting(WAL));
        }
        transaction(
            &connection,
            TransactionBehavior::Immediate,
            LAYOUT,
            |guard| layout::apply(guard, layout::STEPS, 0).map_err(OpenError::engine(LAYOUT)),
        )?;
        sync_dir(dir, "sync the store directory")?;
        let parent = dir.parent().unwrap_or(dir);
        sync_dir(parent, "sync the store directory's parent")?;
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
        )
    }

    /// Before the engine opens the file, `open` returns `NotRegularFile` where `dir` is absent, a symbolic link
    /// or another non-directory entry, or when `dir/store.db` is absent or is
    /// no regular file, or where an engine file beside it (the log, its shared-memory index, a rollback
    /// journal) exists as no regular file. `open` returns `ModeBits` where `dir`, `store.db` or an engine file
    /// grants a group or other permission, and `ApplicationId { found: 0 }` where `store.db` holds 0 or 1
    /// bytes.
    ///
    /// The caller keeps `dir` and its ancestors in place, writable by the owner alone, for the call and the
    /// life of the returned handle, and lets processes of this binary alone create or replace entries in
    /// `dir`: `open` checks the database and sidecar paths by name, and the engine resolves those names again
    /// when opening the files.
    ///
    /// The caller gives a store whose files the engine can write, as for `from_connection`: `open` reads the
    /// owner's write bit of each engine file and the main file's access. A store whose log or index is
    /// read-only for a cause the owner bit does not show (an immutable attribute, a read-only mount) opens, since
    /// the engine opens such a file read-only, and the engine refuses the handle's first write.
    ///
    /// `open` refuses as `Damaged` a main file whose length is no whole number of pages, with or without a log
    /// beside it, also where the engine's own recovery could rebuild the cut page from the log: the adapter
    /// leaves the judgment of a log's frames to the engine. A killed process can leave part of a page, under a
    /// file-size limit or with a page larger than the kernel's write unit; such a store is repaired with the
    /// engine's tools and then opens.
    ///
    /// `open` turns the connection's close checkpoint off before any check of it, and the returned handle turns
    /// it back on. A refused handle closes without the checkpoint, so the main file keeps its bytes and the log
    /// keeps every frame it holds, a peer's frames committed during the checks among them. Where the log reads
    /// absent or empty as the refusal returns, the close runs the checkpoint, which folds nothing and removes the
    /// empty log and index that the connection opened; frames that a peer commits between that read and the close
    /// are folded into the main file. `open` reads the log's length by the path it took, whose bytes need not be commentlint: allow(JUDGE)
    /// UTF-8. A refused pending step can leave uncommitted frames in the log that the engine's cache spilled before commentlint: allow(JUDGE)
    /// the step failed; recovery reads past them. commentlint: allow(JUDGE)
    ///
    /// # Errors
    ///
    /// `open` returns the first error in the order listed, then the errors of `from_connection`.
    pub fn open(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        let dir = &absolute(dir)?;
        // A trailing separator makes lstat follow the final symbolic link on Unix.
        let directory = match fs::symlink_metadata(dir.components().as_path()) {
            Ok(found) if found.is_dir() => found,
            Err(error) if !absent(&error) => {
                return Err(OpenError::io("read the store directory's metadata")(error));
            }
            _ => return Err(OpenError::NotRegularFile),
        };
        let path = dir.join(FILE_NAME);
        let Some(file) = regular(&path)? else {
            return Err(OpenError::NotRegularFile);
        };
        let mut mode = directory.permissions().mode() | file.permissions().mode();
        let (mut journal, mut protected) = (false, false);
        for suffix in ENGINE_FILES {
            if let Some(found) = regular(&dir.join(format!("{FILE_NAME}{suffix}")))? {
                mode |= found.permissions().mode();
                protected |= found.permissions().mode() & 0o200 == 0;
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
        let connection = open_file(&path)?;
        let checked = set_pragma(&connection, "synchronous", FULL, SET_SYNCHRONOUS)
            .and_then(|()| validate(&connection, layout::STEPS, &path));
        // The connection opens at the engine's default sync level, `FULL`, whether or not the statement took effect.
        Self::settle(connection, clock, false, true, Some(&path), checked)
    }

    /// `from_connection` validates the store on a connection the caller opened and returns a handle that
    /// owns the connection.
    /// `open` runs the path, mode and engine-file checks on the store directory.
    ///
    /// `from_connection` preserves the connection's busy timeout, hooks, limits and cache size. It runs its checks commentlint: allow(JUDGE)
    /// in this order. It first turns the connection's close checkpoint off, and the returned handle takes back the commentlint: allow(JUDGE)
    /// caller's setting. Before the connection's first read of the file it refuses a connection inside a commentlint: allow(JUDGE)
    /// transaction or with an active statement, a read-only connection, an attachment, a main file whose name is commentlint: allow(JUDGE)
    /// no UTF-8 (`open` takes such a path), an entry at the main file's name that is no regular file, a symbolic commentlint: allow(JUDGE)
    /// link among them, a main file of 0 or 1 bytes, a rollback journal beside the main file, a connection whose commentlint: allow(JUDGE)
    /// file no longer stands at its name, exclusive main locking, and the schema repair setting commentlint: allow(JUDGE)
    /// (`writable_schema`). A connection inside a transaction or with an active statement is refused after a commentlint: allow(JUDGE)
    /// `ROLLBACK`; where that rollback leaves the connection idle, the refusal comes after the checks up to commentlint: allow(JUDGE)
    /// `synchronous`, and where it leaves the connection in use, no further statement runs. It then drops the commentlint: allow(JUDGE)
    /// connection's cached schema with `writable_schema = RESET`, which reads nothing of the file, and sets and commentlint: allow(JUDGE)
    /// reads back `synchronous=FULL`, the first statement that reads the file. It then refuses a `query_only` commentlint: allow(JUDGE)
    /// connection, sets and reads back `read_uncommitted=OFF` and `count_changes=OFF`, and rejects a connection commentlint: allow(JUDGE)
    /// whose `temp` schema contains an object. In one read transaction it reads the schema table, checks the main commentlint: allow(JUDGE)
    /// file's length against its page size and page count, and reads the header and the `meta` row, in that commentlint: allow(JUDGE)
    /// order, and it then refuses a store that the engine marks read-only. Where the store's layout is older than commentlint: allow(JUDGE)
    /// this binary's, one `BEGIN IMMEDIATE` transaction runs the checks again under the write lock, refuses a store commentlint: allow(JUDGE)
    /// below layout 2 that holds a record with one `SELECT EXISTS` over the record table, and then runs the steps commentlint: allow(JUDGE)
    /// still pending. The `PopulatedOlderLayout` refusal runs no statement that writes; its close follows the rule commentlint: allow(JUDGE)
    /// of the next paragraph, under which a close checkpoint folds into the main file the frames a peer commits commentlint: allow(JUDGE)
    /// after the log reads empty. commentlint: allow(JUDGE)
    /// An error from the migration's `COMMIT` can come after the new layout became durable, and the caller reopens
    /// the store to learn its layout.
    ///
    /// A refused connection closes without the checkpoint, as `open`'s refused handle does, except where commentlint: allow(JUDGE)
    /// `synchronous=FULL` read back before the refusal and the main file's log reads absent or empty as the refusal commentlint: allow(JUDGE)
    /// returns: the connection then takes back the caller's setting, and a caller's setting that skips the close commentlint: allow(JUDGE)
    /// checkpoint or keeps the log leaves the empty log and index beside the file. A connection refused inside a commentlint: allow(JUDGE)
    /// transaction whose `ROLLBACK` left it idle reaches that readback. Every other refused connection keeps the commentlint: allow(JUDGE)
    /// checkpoint off whatever its logs hold: one refused before that readback, an attachment among them, and one commentlint: allow(JUDGE)
    /// whose `ROLLBACK` left it in use. A peer's commit can reach the log after the refusal reads its length, and a commentlint: allow(JUDGE)
    /// close below `FULL` would fold it without a sync. Such a close leaves beside the file the empty log and index commentlint: allow(JUDGE)
    /// that the connection's first read opened, and the next connection that closes last checkpoints the log at its commentlint: allow(JUDGE)
    /// own level and removes both; an attached database's log keeps every frame it holds. commentlint: allow(JUDGE)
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
    /// normal. The read-only checks read the main file's access, which a read-only log index leaves writable:
    /// a store whose log or index is read-only for a cause the owner bit does not show (an immutable attribute, a
    /// read-only mount) opens, and the engine refuses the handle's first write.
    /// A recovery that the caller ran before adoption stands. The caller hands over a connection with no
    /// authorizer of its own, as the record store's transaction unit states it: an authorizer that ignores the
    /// schema reset keeps a schema cached in repair mode. The journal-mode check judges the mode the engine
    /// opened the file in: a rollback-mode file beside a non-empty log opens in write-ahead-log mode until a
    /// close removes the log.
    ///
    /// The caller's connection owns its SQLite handle, holds no unfinalized statement and is the source of no commentlint: allow(JUDGE)
    /// unfinished backup: the handle closes that connection, to free the write lock, when a `ROLLBACK` leaves its commentlint: allow(JUDGE)
    /// transaction open. The handle checks that commentlint: allow(JUDGE)
    /// `BEGIN`, `COMMIT` and `ROLLBACK` change the transaction state. An authorizer the caller installed that commentlint: allow(JUDGE)
    /// answers `Ignore` or `Deny` for the store's data statements or columns is outside this adapter's contract: commentlint: allow(JUDGE)
    /// such a hook can drop a write that the engine then reports as done. commentlint: allow(JUDGE)
    ///
    /// # Errors
    ///
    /// `InTransaction` for a connection inside a transaction or with an active statement. commentlint: allow(JUDGE)
    /// `NotRegularFile` where the entry at the main file's name is no regular file. commentlint: allow(JUDGE)
    /// `ApplicationId { found: 0 }` for a main file of 0 or 1 bytes. commentlint: allow(JUDGE)
    /// `Damaged` where the engine answers "not a database" or "corrupt" at any step, where the main file's length commentlint: allow(JUDGE)
    /// is no whole number of pages, and where the main file, beside an absent or empty log, is shorter than its commentlint: allow(JUDGE)
    /// page count times its page size. commentlint: allow(JUDGE)
    /// Then the first reason that holds from `ApplicationId` to `PopulatedOlderLayout`, in `OpenError`'s order. commentlint: allow(JUDGE)
    /// `Failed` for each refusal of the connection named above that has no variant of its own (a read-only or commentlint: allow(JUDGE)
    /// `query_only` connection, an attachment, a rollback journal, exclusive locking, the schema repair setting, a commentlint: allow(JUDGE)
    /// `temp` object), for a setting that reads back other than as set, and for any other engine or filesystem commentlint: allow(JUDGE)
    /// error, with "read the store file's metadata" where the main file's metadata reads with an error before the commentlint: allow(JUDGE)
    /// first read, and "check that the store file stands at its name" where the connection's file no longer commentlint: allow(JUDGE)
    /// stands at its name. commentlint: allow(JUDGE)
    pub fn from_connection(connection: Connection, clock: HostClock) -> Result<Self, OpenError> {
        Self::with_steps(connection, clock, layout::STEPS)
    }

    fn with_steps(
        connection: Connection,
        clock: HostClock,
        steps: &[&str],
    ) -> Result<Self, OpenError> {
        let keep = hold(&connection)?;
        let mut full = false;
        let checked =
            admit(&connection, &mut full).and_then(|main| validate(&connection, steps, &main));
        Self::settle(connection, clock, keep, full, None, checked)
    }

    /// An admitted handle takes back `keep`, the close checkpoint setting that the connection had before the commentlint: allow(JUDGE)
    /// call. A refused connection closes without the checkpoint, except where `full` holds, the connection's sync commentlint: allow(JUDGE)
    /// level is `FULL`, and the main file's log reads absent or empty as the refusal returns: the connection then commentlint: allow(JUDGE)
    /// takes back `keep`, and a close checkpoint removes the empty log and index that the connection opened. A commentlint: allow(JUDGE)
    /// checkpoint at a lower level, such as `OFF`, would fold a peer's later frames into the main file unsynced. commentlint: allow(JUDGE)
    /// The attachment check comes before that readback, and the main log's length says nothing of an attached commentlint: allow(JUDGE)
    /// database's log. `open` and `create` pass `main`, the main file's path as they took it, whose bytes need not commentlint: allow(JUDGE)
    /// be UTF-8; `from_connection` passes none, and `settle` then reads the connection's own name, which `admit` commentlint: allow(JUDGE)
    /// refuses as no name before the first read where it is no UTF-8. commentlint: allow(JUDGE)
    fn settle(
        connection: Connection,
        clock: HostClock,
        keep: bool,
        full: bool,
        main: Option<&Path>,
        checked: Result<(Meta, Vec<layout::SchemaRow>), OpenError>,
    ) -> Result<Self, OpenError> {
        let main = main.or_else(|| connection.path().map(Path::new));
        let empty =
            |main: &Path| !main.as_os_str().is_empty() && log_len(main).is_ok_and(|n| n == 0);
        let released = (checked.is_ok() || full && main.is_some_and(empty))
            .then(|| connection.set_db_config(NO_CHECKPOINT, keep));
        let (meta, schema) = checked?;
        released.transpose().map_err(OpenError::engine(HOLD_LOG))?;
        Ok(Self::new(connection, clock, meta, schema))
    }

    fn new(
        connection: Connection,
        clock: HostClock,
        meta: Meta,
        schema: Vec<layout::SchemaRow>,
    ) -> Self {
        Self {
            inner: Mutex::new(Inner {
                connection: Some(connection),
                schema,
                last: 0,
                meta,
                fault: None,
            }),
            clock,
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

    /// The store's time: the greatest of the host clock, this handle's last reading and the `meta` row's
    /// `clock_mark`, read with one statement. Readings on one handle are nondecreasing. commentlint: allow(JUDGE)
    ///
    /// `now` calls the host clock before it takes the handle's lock, also on a call that then fails.
    ///
    /// # Errors
    ///
    /// `Unavailable` where the clock mark is unreadable, while a transaction of this handle stays open, or once commentlint: allow(JUDGE)
    /// the handle closed its connection after a `ROLLBACK` left its transaction open. A missing `meta` row and commentlint: allow(JUDGE)
    /// a mark that is negative or of another storage class quarantine the handle as damage. commentlint: allow(JUDGE)
    pub fn now(&self) -> Result<Timestamp, PortError> {
        let host = (self.clock)().as_millis();
        let mut inner = self.settled();
        let mark = inner.mark()?;
        inner.last = inner.last.max(host).max(mark);
        Ok(Timestamp::from_millis(inner.last))
    }
}

fn validate(
    connection: &Connection,
    steps: &[&str],
    main: &Path,
) -> Result<(Meta, Vec<layout::SchemaRow>), OpenError> {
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
    let (current, mut meta, mut schema) = transaction(
        connection,
        TransactionBehavior::Deferred,
        "run the checks",
        |guard| check(guard, steps, main),
    )?;
    // The engine marks the store read-only at its first read where the header's write version is above 2.
    writable(connection, "check that the store file writes")?;
    if current < steps.len() {
        (meta, schema) = migrate(connection, steps, main)?;
    }
    Ok((meta, schema))
}

/// `check` reports the first failure in validation order. On success, it returns the store's validated commentlint: allow(JUDGE)
/// `user_version`, the `meta` row's layout and form level, and the schema rows of that layout. commentlint: allow(JUDGE)
fn check(
    connection: &Connection,
    steps: &[&str],
    main: &Path,
) -> Result<(usize, Meta, Vec<layout::SchemaRow>), OpenError> {
    const APPLICATION_ID: &str = "PRAGMA main.application_id";
    const USER_VERSION: &str = "PRAGMA main.user_version";
    const JOURNAL_MODE: &str = "PRAGMA main.journal_mode";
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
        .query_row(META, [], |row| {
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
/// `layout::LEAST_POPULATED` that holds a record, before any step runs.
fn migrate(
    connection: &Connection,
    steps: &[&str],
    main: &Path,
) -> Result<(Meta, Vec<layout::SchemaRow>), OpenError> {
    transaction(
        connection,
        TransactionBehavior::Immediate,
        PENDING_STEPS,
        |guard| {
            let (current, meta, schema) = check(guard, steps, main)?;
            if current == steps.len() {
                return Ok((meta, schema));
            }
            if meta.layout < layout::LEAST_POPULATED && scalar(guard, POPULATED, POPULATED_STEP)? {
                return Err(OpenError::PopulatedOlderLayout {
                    found: meta.layout,
                    least: layout::LEAST_POPULATED,
                });
            }
            layout::apply(guard, steps, current).map_err(OpenError::engine(PENDING_STEPS))?;
            // `migrate` requires `check` to confirm completion before `COMMIT`, even when `apply` succeeds.
            // The steps' pages stand in the cache, so the length check reads no whole file here.
            match check(guard, steps, Path::new(""))? {
                (current, meta, schema) if current == steps.len() => Ok((meta, schema)),
                _ => Err(OpenError::setting(PENDING_STEPS)),
            }
        },
    )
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

/// `admit` returns the main file's path, which is empty for a database with no file. A readback of commentlint: allow(JUDGE)
/// `synchronous=FULL` sets `full`, also where `admit` then refuses, `InTransaction` after a rollback that left commentlint: allow(JUDGE)
/// the connection idle among them. commentlint: allow(JUDGE)
fn admit(connection: &Connection, full: &mut bool) -> Result<PathBuf, OpenError> {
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
    held.and(keep).map_err(OpenError::engine(HOLD_LOG))
}

/// The log's length, 0 where its metadata reads `NotFound`.
fn log_len(main: &Path) -> std::io::Result<u64> {
    match fs::symlink_metadata(sidecar(main, "-wal")) {
        Ok(found) => Ok(found.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn sidecar(main: &Path, suffix: &str) -> PathBuf {
    let mut name = main.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// `preflight` reads metadata alone: closing a descriptor on the main file would drop the process's locks.
/// The engine deletes a log beside a main file of no page, and replays a rollback journal at its first read,
/// so a main file whose metadata reads with an error, its name moved away or unreadable, is refused at a named
/// step, and an entry at the name that is no regular file is refused as `NotRegularFile`; `admit` then refuses a
/// connection whose file another entry at the name replaced.
fn preflight(main: &Path) -> Result<(), OpenError> {
    if main.as_os_str().is_empty() {
        return Ok(());
    }
    let found =
        fs::symlink_metadata(main).map_err(OpenError::io("read the store file's metadata"))?;
    // The `unix` VFS follows a symbolic link at the name, so a link to the connection's own 0-byte file passes
    // the moved-file check.
    if !found.is_file() {
        return Err(OpenError::NotRegularFile);
    }
    if found.len() <= 1 {
        return Err(OpenError::ApplicationId { found: 0 });
    }
    match fs::symlink_metadata(sidecar(main, "-journal")) {
        Ok(_) => Err(OpenError::setting(ROLLBACK_JOURNAL)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(OpenError::io(ROLLBACK_JOURNAL)(error)),
    }
}

/// A log reads as absent on `NotFound` alone, and any other error on its metadata is refused at the check's step.
/// The engine alone judges a log's frames, so a length inside a page is refused as damage, with or without a log
/// beside it, also where the engine's recovery could rebuild the page from the log. Where the log is absent or
/// empty, the main file holds every page of the store, so a length short of the page count shows a file that lost
/// its tail; the engine counts a part page at the end as a page.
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

fn open_file(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let connection =
        Connection::open_with_flags(path, flags).map_err(OpenError::engine(OPEN_FILE))?;
    hold(&connection)?;
    writable(&connection, OPEN_FILE)?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

/// Using one absolute path for the call keeps `dir` stable across working-directory changes and prevents a
/// relative `file:` prefix from reaching the engine.
fn absolute(dir: &Path) -> Result<PathBuf, OpenError> {
    std::path::absolute(dir).map_err(OpenError::io("resolve the store directory"))
}

fn regular(path: &Path) -> Result<Option<fs::Metadata>, OpenError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(Some(found)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(OpenError::io("read a store file's metadata")(error)),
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

fn sync_dir(dir: &Path, step: &'static str) -> Result<(), OpenError> {
    File::open(dir)
        .and_then(|handle| handle.sync_all())
        .map_err(OpenError::io(step))
}
