//! `create` requires a new store directory. `open` and `from_connection` validate the store before applying
//! pending layout steps. `now` reads the store's clock.

mod error;
mod layout;
#[cfg(test)]
mod tests;

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::Timestamp;

pub use error::{ErrorClass, OpenError};

pub type HostClock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

pub const FILE_NAME: &str = "store.db";

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER_DIR: u32 = 0o700;
const OWNER_FILE: u32 = 0o600;
const SYNCHRONOUS_FULL: i64 = 2;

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
    /// parent.
    ///
    /// # Errors
    ///
    /// `PathExists` where `dir` exists, and `Failed` with the step for any other filesystem or engine error.
    /// A failed call leaves what it made in place. If either directory sync returns `Failed`, `open` can open
    /// the initialized store. Power loss may erase its directory entries. Remove `dir` and retry `create`.
    pub fn create(dir: &Path, clock: HostClock) -> Result<Self, OpenError> {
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
        set_synchronous(&connection)?;
        let mode: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine("switch to the write-ahead log"))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::setting("switch to the write-ahead log"));
        }
        layout::run(&connection, layout::STEPS, 0)
            .map_err(OpenError::engine("write the first layout"))?;
        let parent = match dir.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        sync_dir(dir, "sync the store directory")?;
        sync_dir(parent, "sync the store directory's parent")?;
        Ok(Self::new(connection, clock))
    }

    /// Before opening a connection, `open` requires `dir/store.db` to be a regular file (else
    /// `NotRegularFile`), and returns `ModeBits` if `dir`, `store.db`, or either existing sidecar grants any
    /// group or other permissions. It then opens
    /// the existing file read-write, sets a 5-second busy timeout, and passes the connection to
    /// `from_connection`.
    ///
    /// # Errors
    ///
    /// The first reason that holds, in the order of `OpenError`'s variants from `NotRegularFile` to `Meta`,
    /// and `Failed` for any other filesystem or engine error.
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
        for sidecar in ["store.db-wal", "store.db-shm"] {
            match fs::symlink_metadata(dir.join(sidecar)) {
                Ok(found) => mode |= found.permissions().mode(),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(OpenError::io("read an engine file's metadata")(error)),
            }
        }
        if mode & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        Self::from_connection(open_file(&path)?, clock)
    }

    /// The connection keeps its busy timeout, hooks, limits and cache size. After the autocommit check, the
    /// constructor sets and verifies `synchronous=FULL` before validating the store, so a log that a refused
    /// connection folds into the file at close is synced.
    ///
    /// `from_connection` reads the schema table, the header, and the `meta` row in that order, in one read
    /// transaction. Where the store's layout is older than this binary's, the pending steps then run in one
    /// transaction.
    ///
    /// # Errors
    ///
    /// `InTransaction` for a connection inside a transaction, `Damaged` where the engine answers "not a
    /// database" or "corrupt" to any check, then the first reason that holds from `ApplicationId` to `Meta`,
    /// and `Failed` for any other engine error.
    pub fn from_connection(connection: Connection, clock: HostClock) -> Result<Self, OpenError> {
        Self::with_steps(connection, clock, layout::STEPS)
    }

    fn with_steps(
        connection: Connection,
        clock: HostClock,
        steps: &[&str],
    ) -> Result<Self, OpenError> {
        if !connection.is_autocommit() {
            return Err(OpenError::InTransaction);
        }
        set_synchronous(&connection)?;
        connection
            .execute_batch("BEGIN")
            .map_err(OpenError::engine("begin the checks"))?;
        let current = check(&connection, steps)?;
        connection
            .execute_batch("COMMIT")
            .map_err(OpenError::engine("end the checks"))?;
        if current < steps.len() {
            layout::run(&connection, steps, current)
                .map_err(OpenError::engine("run the pending layout steps"))?;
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
    /// `clock_mark`, read with one statement. Successive readings on each handle are nondecreasing.
    ///
    /// # Errors
    ///
    /// `Unavailable` where the clock mark cannot be read.
    pub fn now(&self) -> Result<Timestamp, PortError> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mark = inner
            .connection
            .query_row("SELECT clock_mark FROM meta WHERE id = 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(|error| {
                let code = error::extended_code(&error);
                let class = ErrorClass::of_code(code);
                PortError::new(
                    PortErrorKind::Unavailable,
                    &format!("read the clock mark failed: {class} error, code {code}"),
                )
            })?;
        let mark = u64::try_from(mark).unwrap_or(0);
        inner.last = inner.last.max((self.clock)().as_millis()).max(mark);
        Ok(Timestamp::from_millis(inner.last))
    }
}

/// `check` reports the first failure in validation order. On success, it returns the store's validated
/// `user_version`.
fn check(connection: &Connection, steps: &[&str]) -> Result<usize, OpenError> {
    let pragma = |name: &str, step: &'static str| {
        connection
            .query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0))
            .map_err(OpenError::engine(step))
    };
    let rows = layout::schema_rows(connection).map_err(OpenError::engine("read the schema"))?;
    let found = pragma("application_id", "read the application id")?;
    if found != layout::APPLICATION_ID {
        return Err(OpenError::ApplicationId { found });
    }
    let found = pragma("user_version", "read the layout number")?;
    if found <= 0 {
        return Err(OpenError::NoLayout);
    }
    let known = layout::number(steps).map_err(OpenError::engine("count the layout steps"))?;
    let Some(current) = usize::try_from(found).ok().filter(|_| found <= known) else {
        return Err(OpenError::NewerLayout { found, known });
    };
    let mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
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
        .query_row("SELECT layout FROM meta WHERE id = 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            error => Err(OpenError::engine("read the meta row")(error)),
        })?;
    if meta != Some(found) {
        return Err(OpenError::Meta);
    }
    Ok(current)
}

fn open_file(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags)
        .map_err(OpenError::engine("open the store file"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

fn set_synchronous(connection: &Connection) -> Result<(), OpenError> {
    const STEP: &str = "set synchronous to FULL";
    connection
        .execute_batch("PRAGMA synchronous = FULL")
        .map_err(OpenError::engine(STEP))?;
    let level: i64 = connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .map_err(OpenError::engine(STEP))?;
    if level == SYNCHRONOUS_FULL {
        Ok(())
    } else {
        Err(OpenError::setting(STEP))
    }
}

fn sync_dir(dir: &Path, step: &'static str) -> Result<(), OpenError> {
    File::open(dir)
        .and_then(|handle| handle.sync_all())
        .map_err(OpenError::io(step))
}
