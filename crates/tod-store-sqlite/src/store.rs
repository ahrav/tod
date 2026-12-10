//! `commit` executes each `Transaction` as one SQL transaction. A read decodes each stored body and checks its
//! key. A busy `BEGIN IMMEDIATE` leaves the handle usable. Any other engine error of a commit, or damage a read
//! meets, makes the handle refuse every later commit. `docs/DECISIONS.md` records the rules under "SQLite record
//! store".

use rusqlite::{Connection, OptionalExtension, Row, ToSql, named_params, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record, RecordKind,
    RecordStore, Transaction, Versioned, index_entries,
};
use tod_core::records::{
    CorrelationId, DeliveryId, EventId, FormError, Key, SourceId, TaskId, Timestamp, decode, encode,
};

use crate::error::{ErrorClass, Fault, Phase};
use crate::{Inner, META, Meta, SqliteStore};

const INSERT: &str = "INSERT INTO main.record (kind, key, version, body, delivery, pending_source, \
    pending_since, pending_correlation, open_wait_task) VALUES (:kind, :key, 1, :body, :delivery, \
    :pending_source, :pending_since, :pending_correlation, :open_wait_task) ON CONFLICT (kind, key) DO NOTHING";
const UPDATE: &str = "UPDATE main.record SET version = :version, body = :body, delivery = :delivery, \
    pending_source = :pending_source, pending_since = :pending_since, pending_correlation = :pending_correlation, \
    open_wait_task = :open_wait_task WHERE kind = :kind AND key = :key AND version = :held";
const VERSION: &str = "SELECT version FROM main.record WHERE kind = ?1 AND key = ?2";
const ROW: &str = "SELECT key, version, body FROM main.record WHERE kind = ?1 AND key = ?2";
const SCAN: &str = "SELECT key, version, body FROM main.record WHERE kind = ?1 ORDER BY key";
const BY_DELIVERY: &str = "SELECT key, version, body FROM main.record INDEXED BY record_delivery \
    WHERE delivery = ?1 AND kind = ?2 ORDER BY key LIMIT 1";
/// `pending_since` holds a time above `i64::MAX` as its two's-complement value, so the least time is the least
/// value of 0 or more where one exists, and the least value otherwise.
const SUMMARY: &str = "SELECT count(*), min(CASE WHEN pending_since >= 0 THEN pending_since END), \
    min(pending_since) FROM main.record INDEXED BY record_pending_source \
    WHERE pending_source = ?1 AND kind = ?2";
const BY_CORRELATION: &str = "SELECT key, version, body FROM main.record INDEXED BY \
    record_pending_correlation WHERE pending_correlation = ?1 AND kind = ?2 AND key > ?3 \
    ORDER BY key LIMIT ?4";
const OPEN_WAITS: &str = "SELECT key, version, body FROM main.record INDEXED BY record_open_wait_task \
    WHERE open_wait_task = ?1 AND kind = ?2 AND key > ?3 ORDER BY key LIMIT ?4";
const RAISE_MARK: &str = "UPDATE main.meta SET clock_mark = ?1 WHERE id = 1 AND clock_mark < ?1";
/// The engine's primary code for a lost race on the log's index at the start of a transaction, which begins
/// nothing, as busy does.
const PROTOCOL: i32 = 15;

/// The five index columns of a row, each set or null.
#[derive(Default)]
struct Columns {
    delivery: Option<Vec<u8>>,
    pending_source: Option<Vec<u8>>,
    pending_since: Option<i64>,
    pending_correlation: Option<Vec<u8>>,
    open_wait_task: Option<Vec<u8>>,
}

/// `commit` prepares every `Encoded` put before `BEGIN IMMEDIATE`.
struct Encoded {
    kind: i64,
    key: Vec<u8>,
    body: Vec<u8>,
    columns: Columns,
}

impl Encoded {
    /// `of` returns `Err(Invalid)` if `encode` fails.
    fn of(put: &Put) -> Result<Self, CommitError> {
        let record = put.record();
        let body = encode(record).map_err(|_| CommitError::Invalid)?;
        let mut columns = Columns::default();
        for entry in index_entries(record) {
            match entry {
                IndexEntry::Delivery(delivery) => columns.delivery = Some(delivery.to_bytes()),
                IndexEntry::PendingSource(source) => {
                    columns.pending_source = Some(source.as_str().as_bytes().to_vec());
                }
                IndexEntry::PendingCorrelation(id) => {
                    columns.pending_correlation = Some(id.to_bytes().into());
                }
                IndexEntry::OpenWaitTask(task) => {
                    columns.open_wait_task = Some(task.to_bytes().into())
                }
            }
        }
        if let Record::Event(event) = record
            && columns.pending_source.is_some()
        {
            columns.pending_since = Some(event.created_at.as_millis().cast_signed());
        }
        let key = put.key();
        Ok(Self {
            kind: code(key.kind()),
            key: key.to_bytes(),
            body,
            columns,
        })
    }
}

fn code(kind: RecordKind) -> i64 {
    i64::from(kind.code())
}

/// After `BEGIN IMMEDIATE`, a transaction refusal leaves the handle usable; an engine fault quarantines it.
enum Stop {
    Refused(CommitError),
    Fault(Fault),
}

fn engine_stop(phase: Phase) -> impl Fn(rusqlite::Error) -> Stop {
    move |error| Stop::Fault(Fault::engine(phase, &error))
}

impl SqliteStore {
    /// The first fault that quarantined this handle. A busy `BEGIN IMMEDIATE` leaves the handle usable; any other
    /// engine error of a commit, or damage a read meets, sets the fault for good.
    #[must_use]
    pub fn fault(&self) -> Option<Fault> {
        self.lock().fault
    }
}

impl Inner {
    fn quarantine(&mut self, fault: Fault) {
        self.fault.get_or_insert(fault);
    }

    /// Before each call on the handle, a transaction that a panic or a failed `ROLLBACK` left open is rolled
    /// back, and the handle is quarantined.
    pub(crate) fn settle(&mut self) {
        if self.connection.is_autocommit() {
            return;
        }
        let found = match self.connection.execute_batch("ROLLBACK") {
            Ok(()) => Fault::left_open(),
            Err(error) => Fault::engine(Phase::Rollback, &error),
        };
        self.quarantine(found);
    }

    /// A read through a connection whose transaction stays open would see that transaction's own writes.
    fn idle(&self) -> Result<(), PortError> {
        if self.connection.is_autocommit() {
            Ok(())
        } else {
            let detail = "a transaction of this handle stays open";
            Err(PortError::new(PortErrorKind::Unavailable, detail))
        }
    }

    /// Steps 2 to 7 of the commit, on a transaction that step 1 found valid and encoded, with the handle's last
    /// reading already converted to the engine's integer.
    fn apply(
        &mut self,
        transaction: &Transaction,
        puts: &[Encoded],
        mark: i64,
    ) -> Result<(), CommitError> {
        if let Err(error) = self.connection.execute_batch("BEGIN IMMEDIATE") {
            let found = Fault::engine(Phase::Begin, &error);
            let contended = found.class() == ErrorClass::Busy || found.code() & 0xff == PROTOCOL;
            if contended && self.connection.is_autocommit() {
                return Err(CommitError::Unavailable);
            }
            return Err(self.stop(Stop::Fault(found)));
        }
        let judged = judge(&self.connection, transaction, puts, self.meta).and_then(|()| {
            self.connection
                .execute(RAISE_MARK, [mark])
                .map_err(engine_stop(Phase::ClockMark))?;
            self.connection
                .execute_batch("COMMIT")
                .map_err(engine_stop(Phase::Commit))
        });
        judged.map_err(|stop| self.stop(stop))
    }

    /// Rolls back only while the engine still holds the transaction open, keeps the first fault, and returns
    /// the result the caller sees.
    fn stop(&mut self, stop: Stop) -> CommitError {
        let rolled = if self.connection.is_autocommit() {
            Ok(())
        } else {
            self.connection.execute_batch("ROLLBACK")
        };
        match (stop, rolled) {
            (Stop::Refused(refusal), Ok(())) => refusal,
            (Stop::Refused(_), Err(error)) => {
                self.quarantine(Fault::engine(Phase::Rollback, &error));
                CommitError::Unavailable
            }
            (Stop::Fault(found), _) => {
                self.quarantine(found);
                CommitError::Unavailable
            }
        }
    }

    /// A busy read leaves the handle usable; the engine's corruption error quarantines it.
    fn read_error(&mut self, error: &rusqlite::Error) -> PortError {
        let found = Fault::engine(Phase::Read, error);
        if found.class() == ErrorClass::Corrupt {
            self.quarantine(found);
        }
        PortError::new(PortErrorKind::Unavailable, &found.to_string())
    }

    fn damaged(&mut self) -> PortError {
        self.quarantine(Fault::damage(Phase::Read));
        PortError::new(PortErrorKind::Unavailable, "a stored record is damaged")
    }

    /// Decodes a row's body as `kind` and checks that the record's key equals the row's key. A body above the
    /// binary's level is `Refused` with both numbers; any other damage quarantines the handle.
    fn versioned(&mut self, kind: RecordKind, row: Stored) -> Result<Versioned, PortError> {
        let record = match decode(kind, &row.body) {
            Ok(record) => record,
            Err(FormError::NewerThanReader { stored, reader, .. }) => {
                let detail = format!(
                    "a stored {kind:?} body is at form level {stored}, above this binary's {reader}"
                );
                return Err(PortError::new(PortErrorKind::Refused, &detail));
            }
            Err(_) => return Err(self.damaged()),
        };
        let version = u64::try_from(row.version)
            .ok()
            .filter(|&version| version >= 1);
        match (Key::from_bytes(kind, &row.key), version) {
            (Ok(key), Some(version)) if key == record.key() => Ok(Versioned::new(record, version)),
            _ => Err(self.damaged()),
        }
    }

    /// One statement reads one committed state; a failure returns no row.
    fn rows(
        &mut self,
        kind: RecordKind,
        sql: &str,
        bound: &[&dyn ToSql],
    ) -> Result<Vec<Versioned>, PortError> {
        self.idle()?;
        let fetched = (|| {
            let mut statement = self.connection.prepare(sql)?;
            let rows = statement.query_map(bound, Stored::of)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })();
        let rows = fetched.map_err(|error| self.read_error(&error))?;
        rows.into_iter()
            .map(|row| self.versioned(kind, row))
            .collect()
    }
}

/// Steps 3 to 5 of the commit: the `meta` row, the guards in list order, then the puts in list order. A fence
/// counts a task body above the binary's level as damage, since step 3 found the `meta` row's level equal to
/// the binary's in the same transaction.
fn judge(
    connection: &Connection,
    transaction: &Transaction,
    puts: &[Encoded],
    handle: Meta,
) -> Result<(), Stop> {
    let meta = connection
        .query_row(META, [], |row| {
            Ok(Meta {
                layout: row.get(0)?,
                level: row.get(1)?,
            })
        })
        .optional()
        .map_err(engine_stop(Phase::Meta))?;
    if meta != Some(handle) {
        return Err(Stop::Fault(Fault::moved()));
    }
    for guard in transaction.guards() {
        match guard {
            Guard::Check(key, expect) => {
                let version: Option<i64> = connection
                    .query_row(VERSION, params![code(key.kind()), key.to_bytes()], |row| {
                        row.get(0)
                    })
                    .optional()
                    .map_err(engine_stop(Phase::Guard))?;
                let version = version.map(|version| u64::try_from(version).unwrap_or(0));
                if !expect.holds(version) {
                    return Err(Stop::Refused(CommitError::Conflict(key.clone())));
                }
            }
            Guard::Fence(task, token) => {
                let key = Key::Task(*task).to_bytes();
                let body: Option<Vec<u8>> = connection
                    .query_row(ROW, params![code(RecordKind::Task), key], |row| row.get(2))
                    .optional()
                    .map_err(engine_stop(Phase::Guard))?;
                let Some(body) = body else {
                    return Err(Stop::Refused(CommitError::Fenced(*task)));
                };
                match decode(RecordKind::Task, &body) {
                    Ok(Record::Task(held)) if held.id == *task && held.fencing_token == *token => {}
                    Ok(Record::Task(held)) if held.id == *task => {
                        return Err(Stop::Refused(CommitError::Fenced(*task)));
                    }
                    _ => return Err(Stop::Fault(Fault::damage(Phase::Guard))),
                }
            }
        }
    }
    for (put, encoded) in transaction.puts().iter().zip(puts) {
        put_row(connection, put, encoded)?;
    }
    Ok(())
}

/// Step 5 for one put: under `Absent` an insert that changes no row on a held key, under `Version(n)` an update
/// of the row at version `n` that stores `n + 1`. A put that changes no row, or whose versions do not fit the
/// engine's integer, conflicts.
fn put_row(connection: &Connection, put: &Put, encoded: &Encoded) -> Result<(), Stop> {
    let conflict = || Stop::Refused(CommitError::Conflict(put.key()));
    let columns = &encoded.columns;
    let row = named_params! {
        ":kind": encoded.kind,
        ":key": encoded.key,
        ":body": encoded.body,
        ":delivery": columns.delivery,
        ":pending_source": columns.pending_source,
        ":pending_since": columns.pending_since,
        ":pending_correlation": columns.pending_correlation,
        ":open_wait_task": columns.open_wait_task,
    };
    let changed = match put.expect() {
        Expect::Absent => connection.execute(INSERT, row),
        Expect::Version(held) => {
            let versions = i64::try_from(held)
                .ok()
                .and_then(|held| Some((held, held.checked_add(1)?)));
            let Some((held, next)) = versions else {
                return Err(conflict());
            };
            let mut all = row.to_vec();
            all.extend_from_slice(named_params! { ":version": next, ":held": held });
            connection.execute(UPDATE, all.as_slice())
        }
    }
    .map_err(engine_stop(Phase::Put))?;
    if changed == 0 {
        return Err(conflict());
    }
    Ok(())
}

/// A row as the engine holds it, before its body is decoded.
struct Stored {
    key: Vec<u8>,
    version: i64,
    body: Vec<u8>,
}

impl Stored {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: row.get(0)?,
            version: row.get(1)?,
            body: row.get(2)?,
        })
    }
}

/// The `after` bound of a paged read: the key's bytes, or a zero-length value, since a null matches no row.
fn after_bytes(after: Option<Key>) -> Vec<u8> {
    after.map(|key| key.to_bytes()).unwrap_or_default()
}

fn limit(limit: PageLimit) -> i64 {
    i64::try_from(limit.get()).unwrap_or(i64::MAX)
}

impl RecordStore for SqliteStore {
    fn now(&self) -> Result<Timestamp, PortError> {
        Self::now(self)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let kind = key.kind();
        let mut inner = self.lock();
        let rows = inner.rows(kind, ROW, params![code(kind), key.to_bytes()])?;
        Ok(rows.into_iter().next())
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.lock().rows(kind, SCAN, params![code(kind)])
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let kind = RecordKind::Event;
        let mut inner = self.lock();
        let rows = inner.rows(kind, BY_DELIVERY, params![delivery.to_bytes(), code(kind)])?;
        Ok(rows.into_iter().next())
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let mut inner = self.lock();
        inner.idle()?;
        let bound = params![source.as_str().as_bytes(), code(RecordKind::Event)];
        let read = inner.connection.query_row(SUMMARY, bound, |row| {
            let low = row.get::<_, Option<i64>>(1)?;
            Ok((row.get::<_, i64>(0)?, low.or(row.get(2)?)))
        });
        let (count, oldest) = read.map_err(|error| inner.read_error(&error))?;
        let oldest = oldest.map(|at| Timestamp::from_millis(at.cast_unsigned()));
        let summary = usize::try_from(count)
            .ok()
            .and_then(|count| PendingSummary::new(count, oldest));
        summary.ok_or_else(|| inner.damaged())
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let kind = RecordKind::Event;
        let after = after_bytes(after.map(Key::Event));
        let bound = params![correlation.to_bytes(), code(kind), after, limit(page)];
        self.lock().rows(kind, BY_CORRELATION, bound)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let kind = RecordKind::Wait;
        let after = after_bytes(after.map(Key::Wait));
        let bound = params![task.to_bytes(), code(kind), after, limit(page)];
        self.lock().rows(kind, OPEN_WAITS, bound)
    }

    /// Step 1 takes no engine lock and runs no engine operation; it holds the handle's mutex, so a quarantined
    /// handle is `Unavailable` before any validation, then an invalid transaction or a put whose record
    /// `encode` refuses is `Invalid`, and a last reading above `i64::MAX` is `Unavailable`.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let mut inner = self.lock();
        if inner.fault.is_some() {
            return Err(CommitError::Unavailable);
        }
        if !transaction.is_valid() {
            return Err(CommitError::Invalid);
        }
        let encoded = transaction.puts().iter().map(Encoded::of);
        let encoded = encoded.collect::<Result<Vec<_>, _>>()?;
        let mark = i64::try_from(inner.last).map_err(|_| CommitError::Unavailable)?;
        inner.apply(&transaction, &encoded, mark)
    }
}
