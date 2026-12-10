//! `create` makes a new store directory containing `store.db`. `open` requires an existing store.
//! `from_connection` validates a store on a connection the caller opened. Each returns a handle once the
//! checks pass and any pending layout steps have run. `now` reads the store's clock.

#![forbid(unsafe_code)]

mod error;
mod layout;
#[cfg(test)]
mod tests;

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, TransactionState,
};
use tod_core::port_error::PortError;
use tod_core::records::Timestamp;

pub use error::{ErrorClass, OpenError};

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
const SYNCHRONOUS: &str = "set synchronous to FULL";
const PENDING_STEPS: &str = "run the pending layout steps";

/// The system clock: milliseconds since the Unix epoch, 0 before it.
#[must_use]
pub fn system_clock() -> Timestamp {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    Timestamp::from_millis(millis)
}

/// A handle on one store file. Each worker takes a handle of its own.
pub struct SqliteStore {
    inner: Mutex<Inner>,
    clock: HostClock,
}

struct Inner {
    connection: Connection,
    /// The greatest reading `now` has returned on this handle, in milliseconds.
    last: u64,
}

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
    /// layout step, inserts the `meta` row `(1, 1, 1, 0)` and sets `user_version`, and syncs `dir`, then its
    /// parent. The caller keeps `dir`'s parent in place, writable by the owner alone, for the length of the
    /// call.
    ///
    /// # Errors
    ///
    /// If `dir` exists, `create` returns `PathExists` and leaves the path untouched. If the engine answers
    /// "not a database" or "corrupt" at any step, `create` returns `Damaged`. Any other filesystem or engine
    /// error gives `Failed` with its step. A failed call leaves what it made in place. If either directory
    /// sync fails, the layout has committed and `open` can open the store, but power loss may still erase
    /// its directory entries. Before removing `dir` and retrying `create`, verify that the failed call
    /// created the store and that the caller has had exclusive access since creation.
    pub fn create(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        const WAL: &str = "switch to the write-ahead log";
        const LAYOUT: &str = "write the first layout";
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
        set_pragma(&connection, "synchronous", 2, SYNCHRONOUS)?;
        // `query_one` steps the statement to its end, so an error from committing the header reaches `create`.
        let mode: String = connection
            .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine(WAL))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::setting(WAL));
        }
        transaction(&connection, TransactionBehavior::Immediate, LAYOUT, || {
            layout::apply(&connection, layout::STEPS, 0).map_err(OpenError::engine(LAYOUT))
        })?;
        sync_dir(dir, "sync the store directory")?;
        sync_dir(parent_of(dir), "sync the store directory's parent")?;
        Ok(Self::new(connection, clock))
    }

    /// Before the engine opens the file, `open` returns `NotRegularFile` where `dir/store.db` is absent or is
    /// no regular file, or where an engine file beside it (the log, its shared-memory index, a rollback
    /// journal) exists as no regular file. `open` returns `ModeBits` where `dir`, `store.db` or an engine file
    /// grants a group or other permission, and `ApplicationId { found: 0 }` where `store.db` holds 0 or 1
    /// bytes. `open` then opens the file read-write, refuses a read-only handle, sets a 5-second busy timeout
    /// and passes the connection to `from_connection`. `open` reads each path by name, so the caller keeps
    /// `dir` and its ancestors in place, writable by the owner alone.
    ///
    /// # Errors
    ///
    /// `open` returns the first error in the order listed, then the errors of `from_connection`.
    pub fn open(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
        let path = dir.join(FILE_NAME);
        let file = match fs::symlink_metadata(&path) {
            Ok(file) if file.is_file() => file,
            Ok(_) => return Err(OpenError::NotRegularFile),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                return Err(OpenError::NotRegularFile);
            }
            Err(error) => return Err(OpenError::io("read the store file's metadata")(error)),
        };
        let directory =
            fs::metadata(dir).map_err(OpenError::io("read the store directory's metadata"))?;
        let mut mode = directory.permissions().mode() | file.permissions().mode();
        for suffix in ENGINE_FILES {
            match fs::symlink_metadata(dir.join(format!("{FILE_NAME}{suffix}"))) {
                Ok(found) if found.is_file() => mode |= found.permissions().mode(),
                Ok(_) => return Err(OpenError::NotRegularFile),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(OpenError::io("read an engine file's metadata")(error)),
            }
        }
        if mode & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        if file.len() <= 1 {
            return Err(OpenError::ApplicationId { found: 0 });
        }
        Self::from_connection(open_file(&path)?, clock)
    }

    /// `from_connection` validates the store on a connection the caller opened and returns a handle that
    /// owns the connection.
    /// `open` runs the path, mode and engine-file checks before it calls `from_connection`. commentlint: allow(JUDGE)
    ///
    /// `from_connection` preserves the connection's busy timeout, hooks, limits and cache size. It refuses a
    /// connection inside a transaction or with an active statement. `from_connection` then sets and reads
    /// back `synchronous=FULL` and `read_uncommitted=OFF`, then rejects a connection whose `temp` schema
    /// contains an object. It reads the schema table, the header and the `meta` row, in that order, in one
    /// read transaction. Where the store's layout is older than this binary's, one `BEGIN IMMEDIATE`
    /// transaction runs the checks again under the write lock and then the steps still pending.
    ///
    /// # Errors
    ///
    /// `InTransaction` for a connection inside a transaction or with an active statement. commentlint: allow(JUDGE)
    /// `Damaged` where the engine answers "not a database" or "corrupt" at any step. commentlint: allow(JUDGE)
    /// Then the first reason that holds from `ApplicationId` to `Meta`, in `OpenError`'s order. commentlint: allow(JUDGE)
    /// `Failed` for any other engine error.
    pub fn from_connection(connection: Connection, clock: HostClock) -> Result<Self, OpenError> {
        Self::with_steps(connection, clock, layout::STEPS)
    }

    fn with_steps(
        connection: Connection,
        clock: HostClock,
        steps: &[&str],
    ) -> Result<Self, OpenError> {
        const TEMPORARY: &str = "check the temporary schema";
        let idle = connection.is_autocommit()
            && matches!(
                connection.transaction_state(None::<&str>),
                Ok(TransactionState::None)
            );
        if !idle {
            // A refused connection closes at synchronous=FULL. commentlint: allow(JUDGE)
            let _ = set_pragma(&connection, "synchronous", 2, SYNCHRONOUS);
            return Err(OpenError::InTransaction);
        }
        set_pragma(&connection, "synchronous", 2, SYNCHRONOUS)?;
        set_pragma(
            &connection,
            "read_uncommitted",
            0,
            "turn off uncommitted reads",
        )?;
        let temporary: i64 = connection
            .query_row("SELECT count(*) FROM temp.sqlite_schema", [], |row| {
                row.get(0)
            })
            .map_err(OpenError::engine(TEMPORARY))?;
        if temporary != 0 {
            return Err(OpenError::setting(TEMPORARY));
        }
        let current = transaction(
            &connection,
            TransactionBehavior::Deferred,
            "run the checks",
            || check(&connection, steps),
        )?;
        if current < steps.len() {
            migrate(&connection, steps)?;
        }
        Ok(Self::new(connection, clock))
    }

    fn new(connection: Connection, clock: HostClock) -> Self {
        Self {
            inner: Mutex::new(Inner {
                connection,
                last: 0,
            }),
            clock,
        }
    }

    /// The store's time: the greatest of the host clock, this handle's last reading and the `meta` row's
    /// `clock_mark`, read with one statement. Readings on one handle are nondecreasing, and each reading is
    /// at least the greatest `clock_mark` committed before the call.
    ///
    /// `now` calls the host clock before it takes the handle's lock, also on a call that then fails.
    ///
    /// # Errors
    ///
    /// `Unavailable` where the clock mark is unreadable or negative. commentlint: allow(JUDGE)
    pub fn now(&self) -> Result<Timestamp, PortError> {
        let host = (self.clock)().as_millis();
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mark = inner
            .connection
            .query_row("SELECT clock_mark FROM main.meta WHERE id = 1", [], |row| {
                let mark = row.get::<_, i64>(0)?;
                u64::try_from(mark).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, mark))
            })
            .map_err(error::unavailable("read the clock mark"))?;
        inner.last = inner.last.max(host).max(mark);
        Ok(Timestamp::from_millis(inner.last))
    }
}

/// `check` reports the first failure in validation order. On success, it returns the store's validated
/// `user_version`.
fn check(connection: &Connection, steps: &[&str]) -> Result<usize, OpenError> {
    let integer = |sql: &str, step: &'static str| {
        connection
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .map_err(OpenError::engine(step))
    };
    let rows = layout::schema_rows(connection).map_err(OpenError::engine("read the schema"))?;
    let application_id = integer("PRAGMA main.application_id", "read the application id")?;
    if application_id != layout::APPLICATION_ID {
        return Err(OpenError::ApplicationId {
            found: application_id,
        });
    }
    let user_version = integer("PRAGMA main.user_version", "read the layout number")?;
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
    let mode: String = connection
        .query_row("PRAGMA main.journal_mode", [], |row| row.get(0))
        .map_err(OpenError::engine("read the journal mode"))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(OpenError::JournalMode);
    }
    let expected = layout::scratch_rows(&steps[..current])
        .map_err(OpenError::engine("build the scratch layout"))?;
    if rows != expected {
        return Err(OpenError::Schema);
    }
    let meta = connection
        .query_row("SELECT layout FROM main.meta WHERE id = 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .optional()
        .map_err(OpenError::engine("read the meta row"))?;
    if meta != Some(user_version) {
        return Err(OpenError::Meta);
    }
    Ok(current)
}

/// `migrate` rechecks the store under the write lock, so it applies only the steps that are still pending
/// and refuses a store that another process moved past this binary's layout.
fn migrate(connection: &Connection, steps: &[&str]) -> Result<(), OpenError> {
    transaction(
        connection,
        TransactionBehavior::Immediate,
        PENDING_STEPS,
        || {
            let current = check(connection, steps)?;
            if current < steps.len() {
                layout::apply(connection, steps, current)
                    .map_err(OpenError::engine(PENDING_STEPS))?;
            }
            Ok(())
        },
    )
}

/// If `body` or `commit` fails, dropping `guard` rolls back the transaction and `transaction` returns the
/// original error.
fn transaction<T>(
    connection: &Connection,
    behavior: TransactionBehavior,
    step: &'static str,
    body: impl FnOnce() -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    let guard =
        Transaction::new_unchecked(connection, behavior).map_err(OpenError::engine(step))?;
    let value = body()?;
    guard.commit().map_err(OpenError::engine(step))?;
    Ok(value)
}

fn open_file(path: &Path) -> Result<Connection, OpenError> {
    const STEP: &str = "open the store file";
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection =
        Connection::open_with_flags(engine_name(path), flags).map_err(OpenError::engine(STEP))?;
    // The engine opens a write-protected file read-only under the read-write flag.
    if connection
        .is_readonly(rusqlite::MAIN_DB)
        .map_err(OpenError::engine(STEP))?
    {
        return Err(OpenError::setting(STEP));
    }
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

/// The engine reads a name that starts with `file:` as a URI, so `engine_name` anchors a relative path at
/// `./`.
fn engine_name(path: &Path) -> PathBuf {
    if path.is_relative() {
        Path::new(".").join(path)
    } else {
        path.to_path_buf()
    }
}

fn parent_of(dir: &Path) -> &Path {
    match dir.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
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
    let read: i64 = connection
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .map_err(OpenError::engine(step))?;
    if read == value {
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
