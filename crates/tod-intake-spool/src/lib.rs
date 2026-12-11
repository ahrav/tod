//! The intake spool keeps every source's deliveries in one SQLite file, `spool.db`, inside the spool's commentlint: allow(JUDGE)
//! directory. `append` returns a delivery's position after the engine has synced the delivery's commit. The commentlint: allow(JUDGE)
//! kernel reads and acknowledges the deliveries through the `Intake` port. Positions start above a base B, the commentlint: allow(JUDGE)
//! creation time in milliseconds times 2^20, and the k-th append of a source takes B + k. commentlint: allow(JUDGE)

#![forbid(unsafe_code)]

mod error;
mod layout;
#[cfg(test)]
mod tests;

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{DeliveryKey, EventKind, Key, MAX_BODY_LEN, Position, SourceId, Timestamp};

pub use error::OpenError;
use error::{busy, code, port};

/// The name of the spool's file inside its directory.
pub const FILE_NAME: &str = "spool.db";
/// The most subjects `append` takes in one arrival: the most an event's stored body holds.
pub const MAX_SUBJECTS: usize = 65_280;

const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);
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
const HOLD: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

/// A handle on one spool file. After an engine error other than a busy lock, every call answers `Unavailable`. commentlint: allow(JUDGE)
pub struct IntakeSpool {
    connection: Mutex<Option<Connection>>,
    base: i64,
}

impl std::fmt::Debug for IntakeSpool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntakeSpool")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

enum Fault {
    Refused(&'static str),
    Engine(&'static str, rusqlite::Error),
    Commit(rusqlite::Error),
    Damage,
}

impl Fault {
    fn engine(step: &'static str) -> impl Fn(rusqlite::Error) -> Self {
        move |error| Self::Engine(step, error)
    }

    /// `Fault::Refused` and busy `Fault::Engine` errors preserve the connection; every other fault closes it.
    fn settle(self, connection: &mut Option<Connection>) -> PortError {
        let answer = match self {
            Self::Refused(detail) => return PortError::new(PortErrorKind::Refused, detail),
            Self::Engine(step, error) if busy(&error) => {
                return port(PortErrorKind::Unavailable, step, code(&error));
            }
            Self::Engine(step, error) => port(PortErrorKind::Unavailable, step, code(&error)),
            Self::Commit(error) => port(PortErrorKind::OutcomeUnknown, COMMIT, code(&error)),
            Self::Damage => PortError::new(
                PortErrorKind::Unavailable,
                "the source's stored deliveries are damaged",
            ),
        };
        *connection = None;
        answer
    }
}

impl IntakeSpool {
    /// `create` makes a new spool at `dir`, whose parent must exist, and returns its handle. It refuses a `now`
    /// of 0 or of 2^43 milliseconds or more before it touches a path, then a path that exists. It makes `dir`
    /// with mode 0700 and `spool.db` empty with mode 0600, whatever the umask, and syncs the file. On the
    /// engine's connection it sets and reads back `synchronous=FULL`, switches to the write-ahead log and runs
    /// one transaction that sets the application id, runs the layout step, inserts the base row and sets the
    /// layout number. It then syncs `dir` and `dir`'s parent.
    ///
    /// # Errors
    ///
    /// `NowOutOfRange`, `PathExists`, or `Failed` with its step for any other failure. A failed call leaves
    /// what it made in place.
    pub fn create(dir: &Path, now: Timestamp) -> Result<Self, OpenError> {
        const WAL: &str = "switch to the write-ahead log";
        const LAYOUT: &str = "write the first layout";
        let millis = now.as_millis();
        if millis == 0 || millis >= NOW_LIMIT {
            return Err(OpenError::NowOutOfRange);
        }
        let dir = &std::path::absolute(dir).map_err(OpenError::io("resolve the spool path"))?;
        DirBuilder::new()
            .mode(OWNER_DIR)
            .create(dir)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => OpenError::PathExists,
                _ => OpenError::io("make the spool directory")(error),
            })?;
        fs::set_permissions(dir, Permissions::from_mode(OWNER_DIR))
            .map_err(OpenError::io("set the spool directory's mode"))?;
        let path = dir.join(FILE_NAME);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(OWNER_FILE)
            .open(&path)
            .map_err(OpenError::io("create the spool file"))?;
        file.set_permissions(Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the spool file's mode"))?;
        file.sync_all()
            .map_err(OpenError::io("sync the spool file"))?;
        drop(file);
        let connection = connect(&path)?;
        full(&connection)?;
        let mode: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(OpenError::engine(WAL))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(OpenError::Failed { step: WAL, code: 0 });
        }
        let base = i64::try_from(millis << BASE_SHIFT).expect("a base below 2^63");
        let layout = Transaction::new_unchecked(&connection, TransactionBehavior::Immediate)
            .map_err(OpenError::engine(LAYOUT))?;
        layout
            .execute_batch(&format!(
                "PRAGMA main.application_id = {};\n{}PRAGMA main.user_version = {};",
                layout::APPLICATION_ID,
                layout::STEP_1,
                layout::LAYOUT
            ))
            .and_then(|()| layout.execute("INSERT INTO base (id, position) VALUES (1, ?1)", [base]))
            .map_err(OpenError::engine(LAYOUT))?;
        layout.commit().map_err(OpenError::engine(LAYOUT))?;
        // The directory's sync also covers the engine's unlink of the journal that the switch to the log used.
        sync_dir(dir, "sync the spool directory")?;
        sync_dir(
            dir.parent().unwrap_or(dir),
            "sync the spool directory's parent",
        )?;
        Self::adopt(connection)
    }

    /// `open` opens the spool at `dir` and creates nothing. Before the engine opens the file it refuses a path
    /// that holds no directory with a regular file `spool.db`, and a group or other mode bit on either. The
    /// engine's first read checks the application id and the layout number and reads the base, in one read
    /// transaction, before any statement that writes.
    ///
    /// # Errors
    ///
    /// `NoSpoolFile`, `ModeBits`, `ApplicationId`, `Layout`, or `Failed` with its step for any other failure,
    /// a file without a base row among them.
    pub fn open(dir: &Path) -> Result<Self, OpenError> {
        // An absolute path keeps a relative `file:` name from reaching the engine as a URI.
        let dir = &std::path::absolute(dir).map_err(OpenError::io("resolve the spool path"))?;
        // `components` drops a trailing separator, which would make the metadata read follow a final link.
        let directory = entry(dir.components().as_path(), fs::Metadata::is_dir)?;
        let path = dir.join(FILE_NAME);
        let file = entry(&path, fs::Metadata::is_file)?;
        if (directory.permissions().mode() | file.permissions().mode()) & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        Self::adopt(connect(&path)?)
    }

    /// `adopt` ends both `create` and `open`. It keeps the connection's busy timeout and hooks, sets and reads
    /// back `synchronous=FULL`, and reads the application id, the layout number and the base in one read
    /// transaction. The close checkpoint stays off through the checks, so a refused file keeps its bytes and its
    /// log's frames; where the log reads empty at the refusal, the close folds nothing and removes the empty log
    /// and index that the read opened.
    fn adopt(connection: Connection) -> Result<Self, OpenError> {
        let checked = connection
            .set_db_config(HOLD, true)
            .map_err(OpenError::engine(CHECK))
            .and_then(|_| full(&connection))
            .and_then(|()| check(&connection));
        let empty = || {
            let log = connection.path().map(|main| format!("{main}-wal"));
            log.is_some_and(|log| fs::symlink_metadata(log).map_or(true, |found| found.len() == 0))
        };
        if checked.is_err() && empty() {
            let _ = connection.set_db_config(HOLD, false);
        }
        let base = checked?;
        connection
            .set_db_config(HOLD, false)
            .map_err(OpenError::engine(CHECK))?;
        Ok(Self {
            base,
            connection: Mutex::new(Some(connection)),
        })
    }

    /// `append` stores `arrival` as a new delivery of `source` and returns its position once the commit is
    /// synced. A source's k-th append takes B + k, also when its key repeats.
    ///
    /// # Errors
    ///
    /// `Refused` for a payload longer than 1,048,576 bytes or more than 65,280 subjects, with nothing written.
    /// `Unavailable` for a write lock that stays held past the busy timeout, which leaves the handle usable,
    /// for another engine error before the commit, and on a failed handle. `OutcomeUnknown` for an error of the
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
            let write = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
                .map_err(Fault::engine(WRITE))?;
            let name = source.as_str().as_bytes();
            let last: i64 = write
                .query_row(
                    "INSERT INTO source (name, last, acked) VALUES (?1, ?2 + 1, ?2)
                     ON CONFLICT (name) DO UPDATE SET last = last + 1
                     WHERE last < 9223372036854775807 RETURNING last",
                    params![name, self.base],
                    |row| row.get(0),
                )
                .optional()
                .map_err(Fault::engine(RAISE))?
                .ok_or(Fault::Refused("the source's last position is 2^63 - 1"))?;
            let subjects: Vec<u8> = arrival.subjects().iter().flat_map(|id| id.to_bytes()).collect();
            write
                .execute(
                    "INSERT INTO delivery (source, position, key, kind, subjects, payload, correlation, task)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        name,
                        last,
                        arrival.key().as_str().as_bytes(),
                        arrival.kind().as_str().as_bytes(),
                        subjects,
                        arrival.payload(),
                        arrival.correlation_id().map(|id| id.to_bytes().to_vec()),
                        arrival.task().map(|id| id.to_bytes().to_vec()),
                    ],
                )
                .map_err(Fault::engine(INSERT))?;
            write.commit().map_err(Fault::Commit)?;
            position(last)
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
            position(acked)
        })
    }

    /// `last` returns the source's last position, B for a source with no append.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed read or a failed handle.
    pub fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.run(|connection| {
            let (last, _) = self.range(connection, source)?;
            position(last)
        })
    }

    /// `run` answers `Unavailable` on a failed handle before `body` runs, and settles `body`'s fault.
    fn run<T>(&self, body: impl FnOnce(&Connection) -> Result<T, Fault>) -> Result<T, PortError> {
        let mut slot = self.lock();
        let Some(connection) = slot.as_ref() else {
            let detail = "the spool handle closed after an engine error";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        };
        body(connection).map_err(|fault| fault.settle(&mut slot))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The source's `(last, acked)`, `(B, B)` for a source with no row.
    fn range(&self, connection: &Connection, source: &SourceId) -> Result<(i64, i64), Fault> {
        connection
            .query_row(
                "SELECT last, acked FROM source WHERE name = ?1",
                [source.as_str().as_bytes()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map(|row| row.unwrap_or((self.base, self.base)))
            .map_err(Fault::engine(RANGE))
    }
}

impl Intake for IntakeSpool {
    /// `read` runs in one read transaction, so the source's positions and its rows come from one snapshot. The
    /// rows must be exactly the positions `start + 1` to `start + n`, with `start` the greater of `after` and
    /// the acknowledged position and `n` the lesser of `max` and the count after `start`; any other rows, and a
    /// stored text or id that the core's constructors refuse, are damage, which fails the handle.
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
            let mut statement = read
                .prepare(
                    "SELECT position, key, kind, subjects, payload, correlation, task FROM delivery
                     WHERE source = ?1 AND position > ?2 ORDER BY position LIMIT ?3",
                )
                .map_err(Fault::engine(ROWS))?;
            let rows = statement
                .query_map(params![source.as_str().as_bytes(), start, count], stored)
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
            Batch::new(position(start)?, entries).ok_or(Fault::Damage)
        })
    }

    /// `ack` reads the acknowledged position without a transaction and returns at once where `through` stands
    /// at or below it, so a repeat takes no write lock. Otherwise one write transaction reads the positions
    /// again, refuses a `through` past the last position, and sets the acknowledged position and deletes the
    /// deliveries at or below it.
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        const SET: &str = "set the acknowledged position";
        const UNDO: &str = "roll the acknowledgement back";
        self.run(|connection| {
            let through = signed(through)?;
            if through <= self.range(connection, source)?.1 {
                return Ok(());
            }
            let write = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
                .map_err(Fault::engine(WRITE))?;
            let (last, acked) = self.range(&write, source)?;
            if through > last || through <= acked {
                write.rollback().map_err(Fault::engine(UNDO))?;
                if through > last {
                    let detail = "the acknowledgement passes the source's last position";
                    return Err(Fault::Refused(detail));
                }
                return Ok(());
            }
            let name = source.as_str().as_bytes();
            write
                .execute(
                    "UPDATE source SET acked = ?2 WHERE name = ?1",
                    params![name, through],
                )
                .and_then(|_| {
                    write.execute(
                        "DELETE FROM delivery WHERE source = ?1 AND position <= ?2",
                        params![name, through],
                    )
                })
                .map_err(Fault::engine(SET))?;
            write.commit().map_err(Fault::Commit)
        })
    }
}

/// `stored` reads one delivery row: its position and the arrival, `None` where a stored text or id fails the
/// core's constructors.
fn stored(row: &Row<'_>) -> rusqlite::Result<(i64, Option<Arrival>)> {
    let text = |at| {
        row.get::<_, Vec<u8>>(at)
            .map(|bytes| String::from_utf8(bytes).ok())
    };
    let (key, kind, subjects) = (text(1)?, text(2)?, row.get::<_, Vec<u8>>(3)?);
    let (payload, correlation) = (row.get(4)?, row.get::<_, Option<Vec<u8>>>(5)?);
    let task = row.get::<_, Option<Vec<u8>>>(6)?;
    let arrival = (|| {
        let key = DeliveryKey::new(&key?).ok()?;
        let kind = EventKind::new(&kind?).ok()?;
        let subjects = subjects
            .chunks(16)
            .map(|bytes| match Key::from_bytes(RecordKind::Subject, bytes) {
                Ok(Key::Subject(id)) => Some(id),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let mut arrival = Arrival::new(key, kind, subjects, payload);
        if let Some(bytes) = correlation {
            let Ok(Key::Wait(id)) = Key::from_bytes(RecordKind::Wait, &bytes) else {
                return None;
            };
            arrival = arrival.with_correlation_id(id);
        }
        if let Some(bytes) = task {
            let Ok(Key::Task(id)) = Key::from_bytes(RecordKind::Task, &bytes) else {
                return None;
            };
            arrival = arrival.with_task(id);
        }
        Some(arrival)
    })();
    Ok((row.get(0)?, arrival))
}

/// `check` reads the application id, then the layout number, then the base, in one read transaction, and
/// returns the base.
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
    let base =
        number("SELECT position FROM base WHERE id = 1").map_err(OpenError::engine(CHECK))?;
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
/// timeout.
fn connect(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = Connection::open_with_flags(path, flags)
        .map_err(OpenError::engine("open the spool file"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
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
    match fs::symlink_metadata(path) {
        Ok(found) if kind(&found) => Ok(found),
        Ok(_) => Err(OpenError::NoSpoolFile),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Err(OpenError::NoSpoolFile)
        }
        Err(error) => Err(OpenError::io("read the spool's metadata")(error)),
    }
}

fn sync_dir(dir: &Path, step: &'static str) -> Result<(), OpenError> {
    File::open(dir)
        .and_then(|handle| handle.sync_all())
        .map_err(OpenError::io(step))
}
