use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use tod_core::records::CompartmentId;

use crate::{Compartment, FsBlobStore, OpenError, State};

pub(crate) const APPLICATION_ID: i64 = 0x546F_6442;

pub(crate) const LAYOUT: &str = "\
CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT;
";

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// The engine files beside a compartment's file: the log, its shared-memory index and a rollback journal.
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
/// The longest expected schema cell is the `blob` table definition, so a cell longer than `CELL_BOUND`
/// indicates a schema mismatch.
const CELL_BOUND: usize = 1024;
const WRITABLE: &str = "check that the connection writes";
const LOCKING: &str = "check the locking mode";
const TEMP: &str = "check the temporary schema";
const CHECKS: &str = "begin the checks";
const SCHEMA: &str = "read the schema";

impl FsBlobStore {
    /// `adopt` runs the checks of a compartment's file on a connection the caller opened on
    /// `<root>/<compartment, 32 hex>.db`, and installs it as the compartment's connection for the handle's
    /// life. `adopt` drops the supplied connection on error. For a connection inside a transaction, `adopt`
    /// first runs `ROLLBACK` and sets `synchronous` to the marker's level, both unchecked, and then returns
    /// `InTransaction`.
    ///
    /// `adopt` keeps the connection's busy timeout, hooks, limits, cache size and checkpoint settings. It sets
    /// `synchronous` from the marker and `read_uncommitted` to 0, and reads both back. The caller runs
    /// the checks of the path, its modes and its engine files that the lazy open runs before the engine
    /// opens a file. The connection's hooks run while the handle's lock is held, during the checks and during
    /// each later `put` and `get`; a hook that calls or waits on any method of the same handle, `fault`
    /// included and in any compartment, deadlocks.
    ///
    /// # Errors
    ///
    /// In this order: `AlreadyOpen`; `InTransaction` for a connection inside a transaction or with an
    /// active statement; `Failed` when writing or reading a setting fails; `Unsupported` for a setting whose
    /// read-back value differs from the value set, a read-only or `query_only` connection, an attached
    /// database, a locking mode other than normal or an object in the `temp` schema; `OtherFile` for a
    /// connection whose main database is a file other than the compartment's file under this root; then the
    /// errors from the file checks, from `Damaged` through `Meta`.
    pub fn adopt(
        &self,
        compartment: CompartmentId,
        connection: Connection,
    ) -> Result<(), OpenError> {
        let mut state = self.lock();
        if state.open.contains_key(&compartment) {
            return Err(OpenError::AlreadyOpen);
        }
        self.install(&mut state, compartment, connection, true)
    }

    /// Before the engine opens a compartment's file, the lazy open refuses, in this order, an entry that is
    /// no regular file at the file's name or at an engine file's name (`NotRegularFile`), a group or other
    /// mode bit on any of them (`ModeBits`), a file of 0 or 1 bytes (`ApplicationId { found: 0 }`), a
    /// rollback journal, and an engine file without its owner's write bit (both `Unsupported`).
    pub(crate) fn opened<'s>(
        &self,
        state: &'s mut State,
        compartment: CompartmentId,
    ) -> Result<Option<&'s mut Compartment>, OpenError> {
        if !state.open.contains_key(&compartment) {
            let path = self.path(compartment);
            let Some(file) = regular(&path)? else {
                return Ok(None);
            };
            let mut mode = file.permissions().mode();
            let (mut journal, mut protected) = (false, false);
            for suffix in ENGINE_FILES {
                if let Some(found) = regular(&sidecar(&path, suffix))? {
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
                return Err(OpenError::unsupported("refuse a rollback journal"));
            }
            if protected {
                return Err(OpenError::unsupported("check that the engine files write"));
            }
            self.install(state, compartment, open_file(&path)?, false)?;
        }
        Ok(state.open.get_mut(&compartment))
    }

    fn install(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        connection: Connection,
        adopted: bool,
    ) -> Result<(), OpenError> {
        let level = self.durability.synchronous();
        if !connection.is_autocommit() || connection.is_busy() {
            let _ = connection.execute_batch("ROLLBACK");
            let _ = set(
                &connection,
                "synchronous",
                level,
                "set the synchronous level",
            );
            return Err(OpenError::InTransaction);
        }
        set(
            &connection,
            "synchronous",
            level,
            "set the synchronous level",
        )?;
        set(
            &connection,
            "read_uncommitted",
            0,
            "turn off uncommitted reads",
        )?;
        let read_only = connection
            .is_readonly(rusqlite::MAIN_DB)
            .map_err(OpenError::engine(WRITABLE))?;
        if read_only || scalar::<bool>(&connection, "PRAGMA query_only", WRITABLE)? {
            return Err(OpenError::unsupported(WRITABLE));
        }
        if connection.db_name(2).is_ok() {
            return Err(OpenError::unsupported("check for attached databases"));
        }
        let locking: String = scalar(&connection, "PRAGMA main.locking_mode", LOCKING)?;
        if !locking.eq_ignore_ascii_case("normal") {
            return Err(OpenError::unsupported(LOCKING));
        }
        if scalar::<bool>(
            &connection,
            "SELECT EXISTS (SELECT 1 FROM temp.sqlite_schema)",
            TEMP,
        )? {
            return Err(OpenError::unsupported(TEMP));
        }
        let named = connection.path().map(Path::new).and_then(resolved);
        if adopted && (named.is_none() || named != resolved(&self.path(compartment))) {
            return Err(OpenError::OtherFile);
        }
        let guard = Transaction::new_unchecked(&connection, TransactionBehavior::Deferred)
            .map_err(OpenError::engine(CHECKS))?;
        if connection.is_autocommit() {
            return Err(OpenError::unsupported(CHECKS));
        }
        check(&guard, compartment)?;
        drop(guard);
        if !connection.is_autocommit() {
            return Err(OpenError::unsupported("end the checks"));
        }
        state.open.insert(
            compartment,
            Compartment {
                connection,
                synced: false,
            },
        );
        Ok(())
    }
}

fn check(connection: &Connection, compartment: CompartmentId) -> Result<(), OpenError> {
    let scratch = Connection::open_in_memory()
        .and_then(|scratch| {
            scratch.execute_batch(LAYOUT)?;
            schema(&scratch, i64::MAX)
        })
        .map_err(OpenError::engine("build the scratch layout"))?;
    let limit = i64::try_from(scratch.len() + 1).unwrap_or(i64::MAX);
    let rows = schema(connection, limit).map_err(OpenError::engine(SCHEMA))?;
    let found: i64 = scalar(
        connection,
        "PRAGMA main.application_id",
        "read the application id",
    )?;
    if found != APPLICATION_ID {
        return Err(OpenError::ApplicationId { found });
    }
    let layout: i64 = scalar(
        connection,
        "PRAGMA main.user_version",
        "read the layout number",
    )?;
    if layout <= 0 {
        return Err(OpenError::NoLayout);
    }
    if layout > 1 {
        return Err(OpenError::NewerLayout { found: layout });
    }
    let mode: String = scalar(
        connection,
        "PRAGMA main.journal_mode",
        "read the journal mode",
    )?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(OpenError::JournalMode);
    }
    if rows != scratch {
        return Err(OpenError::Schema);
    }
    let meta: Option<Option<bool>> = connection
        .query_row(
            "SELECT compartment = ?1 FROM main.meta WHERE id = 1",
            [&compartment.scope().to_bytes()[..]],
            |row| row.get(0),
        )
        .optional()
        .map_err(OpenError::engine("read the meta row"))?;
    if meta != Some(Some(true)) {
        return Err(OpenError::Meta);
    }
    Ok(())
}

fn schema(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1",
    )?;
    let rows = statement.query_map([limit], |row| {
        let cells = [
            row.get_ref(0)?,
            row.get_ref(1)?,
            row.get_ref(2)?,
            row.get_ref(3)?,
        ];
        let long = cells.iter().any(|cell| {
            matches!(cell, ValueRef::Text(bytes) | ValueRef::Blob(bytes) if bytes.len() > CELL_BOUND)
        });
        Ok(if long { String::new() } else { format!("{cells:?}") })
    })?;
    rows.collect()
}

pub(crate) fn open_file(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let connection = Connection::open_with_flags(path, flags)
        .map_err(OpenError::engine("open a compartment's file"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn regular(path: &Path) -> Result<Option<Metadata>, OpenError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(Some(found)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(OpenError::io("read a compartment file's metadata")(error)),
    }
}

fn resolved(path: &Path) -> Option<PathBuf> {
    let parent = fs::canonicalize(path.parent()?).ok()?;
    Some(parent.join(path.file_name()?))
}

fn set(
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
        Err(OpenError::unsupported(step))
    }
}

pub(crate) fn scalar<T: FromSql>(
    connection: &Connection,
    sql: &str,
    step: &'static str,
) -> Result<T, OpenError> {
    connection
        .query_row(sql, [], |row| row.get(0))
        .map_err(OpenError::engine(step))
}
