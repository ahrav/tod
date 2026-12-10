use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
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
const WRITABLE: &str = "check that the connection writes";
const SYNCHRONOUS: &str = "set the synchronous level";
const SCHEMA: &str = "read the schema";

impl FsBlobStore {
    pub fn adopt(
        &self,
        compartment: CompartmentId,
        connection: Connection,
    ) -> Result<(), OpenError> {
        let mut state = self.lock();
        if state.open.contains_key(&compartment) {
            return Err(OpenError::AlreadyOpen);
        }
        self.install(&mut state, compartment, connection)
    }

    pub(crate) fn opened<'s>(
        &self,
        state: &'s mut State,
        compartment: CompartmentId,
    ) -> Result<Option<&'s mut Compartment>, OpenError> {
        if !state.open.contains_key(&compartment) {
            let path = self.path(compartment);
            match fs::symlink_metadata(&path) {
                Ok(found) if found.is_file() => {
                    if found.permissions().mode() & 0o077 != 0 {
                        return Err(OpenError::ModeBits);
                    }
                }
                Ok(_) => return Err(OpenError::NotRegularFile),
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(OpenError::io("read a compartment file's metadata")(error));
                }
            }
            self.install(state, compartment, open_file(&path)?)?;
        }
        Ok(state.open.get_mut(&compartment))
    }

    fn install(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        connection: Connection,
    ) -> Result<(), OpenError> {
        if !connection.is_autocommit() || connection.is_busy() {
            return Err(OpenError::InTransaction);
        }
        let read_only = connection
            .is_readonly(rusqlite::MAIN_DB)
            .map_err(OpenError::engine(WRITABLE))?;
        if read_only || scalar::<bool>(&connection, "PRAGMA query_only", WRITABLE)? {
            return Err(OpenError::setting(WRITABLE));
        }
        let level = self.durability.synchronous();
        connection
            .execute_batch(&format!("PRAGMA synchronous = {level}"))
            .map_err(OpenError::engine(SYNCHRONOUS))?;
        if scalar::<i64>(&connection, "PRAGMA synchronous", SYNCHRONOUS)? != level {
            return Err(OpenError::setting(SYNCHRONOUS));
        }
        let guard = Transaction::new_unchecked(&connection, TransactionBehavior::Deferred)
            .map_err(OpenError::engine("begin the checks"))?;
        check(&guard, compartment)?;
        drop(guard);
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
    let meta = connection
        .query_row(
            "SELECT compartment FROM main.meta WHERE id = 1",
            [],
            |row| {
                Ok(matches!(row.get_ref(0)?,
                    ValueRef::Blob(bytes) if bytes == compartment.scope().to_bytes()))
            },
        )
        .optional()
        .map_err(OpenError::engine("read the meta row"))?;
    if meta != Some(true) {
        return Err(OpenError::Meta);
    }
    Ok(())
}

fn schema(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1",
    )?;
    let rows = statement.query_map([limit], |row| {
        let cells = (
            row.get_ref(0)?,
            row.get_ref(1)?,
            row.get_ref(2)?,
            row.get_ref(3)?,
        );
        Ok(format!("{cells:?}"))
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

pub(crate) fn scalar<T: FromSql>(
    connection: &Connection,
    sql: &str,
    step: &'static str,
) -> Result<T, OpenError> {
    connection
        .query_row(sql, [], |row| row.get(0))
        .map_err(OpenError::engine(step))
}
