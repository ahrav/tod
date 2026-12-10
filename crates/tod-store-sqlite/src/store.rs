//! `commit` executes each `Transaction` as one SQL transaction. `get`, `scan` and the three indexed reads that
//! return records decode each stored body, check its key and version and, for an indexed read, that the record
//! holds the entry the read selected it by. The pending summary uses the index alone to count matching rows and
//! find the earliest `pending_since`. A busy `BEGIN IMMEDIATE` leaves the handle usable. Any other engine error
//! of a commit, a transaction-control statement that leaves the transaction state as it was, or damage a read
//! meets, makes the handle refuse every later commit. A last clock reading above `i64::MAX` makes every later
//! commit on the handle return `Unavailable`; `fault()` returns `None`. `docs/DECISIONS.md` records the rules
//! under "SQLite record store".

use rusqlite::types::ValueRef;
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
use crate::{Inner, META, Meta, SCHEMA_VERSION, SqliteStore};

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
const MARK: &str = "SELECT clock_mark FROM main.meta WHERE id = 1";

/// The five index columns of a row, each set or null.
#[derive(Default)]
struct Columns {
    delivery: Option<Vec<u8>>,
    pending_source: Option<Vec<u8>>,
    pending_since: Option<i64>,
    pending_correlation: Option<Vec<u8>>,
    open_wait_task: Option<Vec<u8>>,
}

/// `commit` prepares each `Encoded` before `BEGIN IMMEDIATE`.
struct Encoded {
    key: Key,
    expect: Expect,
    bytes: Vec<u8>,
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
            bytes: key.to_bytes(),
            key,
            expect: put.expect(),
            body,
            columns,
        })
    }
}

/// After `BEGIN IMMEDIATE`, a transaction refusal leaves the handle usable; an engine fault quarantines it.
enum Stop {
    Refused(CommitError),
    Fault(Fault),
}

fn engine_stop(phase: Phase) -> impl Fn(rusqlite::Error) -> Stop {
    move |error| Stop::Fault(Fault::engine(phase, &error))
}

/// `BEGIN` and `COMMIT` fault at their respective phases if SQLite reports success but leaves autocommit
/// unchanged, as an authorizer that answers `Ignore` does.
fn boundary(connection: &Connection, idle: bool, phase: Phase) -> Result<(), Stop> {
    if connection.is_autocommit() == idle {
        Ok(())
    } else {
        Err(Stop::Fault(Fault::unchanged(phase)))
    }
}

/// A read refuses a body version newer than the binary supports; stored-row damage quarantines the handle.
enum Bad {
    Refused(PortError),
    Damaged,
}

impl SqliteStore {
    /// `fault()` returns the first fault that quarantined the handle. A busy `BEGIN IMMEDIATE` leaves the handle
    /// usable only if SQLite remains in autocommit mode; any other engine error of a commit, or damage a read
    /// meets, sets the fault for good.
    #[must_use]
    pub fn fault(&self) -> Option<Fault> {
        self.raw().fault
    }
}

impl Inner {
    fn quarantine(&mut self, fault: Fault) {
        self.fault.get_or_insert(fault);
    }

    /// Each read and each commit on an unquarantined handle calls `settle` to roll back a transaction left open
    /// by a panic. `settle` quarantines the handle even when rollback succeeds.
    pub(crate) fn settle(&mut self) {
        if !self.connection.is_autocommit() {
            let found = self.roll_back().err().unwrap_or(Fault::left_open());
            self.quarantine(found);
        }
    }

    /// Ends an open transaction. Where `ROLLBACK` leaves it open, the handle replaces its connection with an commentlint: allow(JUDGE)
    /// empty in-memory one: the drop ends the transaction and frees the write lock, and every later read fails. commentlint: allow(JUDGE)
    fn roll_back(&mut self) -> Result<(), Fault> {
        if self.connection.is_autocommit() {
            return Ok(());
        }
        let found = match self.connection.execute_batch("ROLLBACK") {
            Ok(()) if self.connection.is_autocommit() => return Ok(()),
            Ok(()) => Fault::unchanged(Phase::Rollback),
            Err(error) => Fault::engine(Phase::Rollback, &error),
        };
        if !self.connection.is_autocommit()
            && let Ok(spare) = Connection::open_in_memory()
        {
            drop(std::mem::replace(&mut self.connection, spare));
        }
        Err(found)
    }

    /// A read through a connection whose transaction stays open would see that transaction's own writes. commentlint: allow(JUDGE)
    fn idle(&self) -> Result<(), PortError> {
        if self.connection.is_autocommit() {
            Ok(())
        } else {
            let detail = "a transaction of this handle stays open";
            Err(PortError::new(PortErrorKind::Unavailable, detail))
        }
    }

    /// `commit` validates the transaction and encodes its puts before `apply` takes the write lock.
    fn apply(
        &mut self,
        transaction: &Transaction,
        puts: &[Encoded],
        mark: i64,
    ) -> Result<(), CommitError> {
        if let Err(error) = self.connection.execute_batch("BEGIN IMMEDIATE") {
            let found = Fault::engine(Phase::Begin, &error);
            if found.class() == ErrorClass::Busy && self.connection.is_autocommit() {
                return Err(CommitError::Unavailable);
            }
            return Err(self.stop(Stop::Fault(found)));
        }
        let connection = &self.connection;
        let judged = boundary(connection, false, Phase::Begin)
            .and_then(|()| judge(connection, transaction.guards(), puts, self.meta))
            .and_then(|()| {
                connection
                    .execute(RAISE_MARK, [mark])
                    .map_err(engine_stop(Phase::ClockMark))?;
                connection
                    .execute_batch("COMMIT")
                    .map_err(engine_stop(Phase::Commit))?;
                boundary(connection, true, Phase::Commit)
            });
        judged.map_err(|stop| self.stop(stop))
    }

    /// Rolls back an open transaction, keeps the first fault, and returns the caller's result. A refusal stands commentlint: allow(JUDGE)
    /// once the transaction has ended. commentlint: allow(JUDGE)
    fn stop(&mut self, stop: Stop) -> CommitError {
        let rolled = self.roll_back();
        match (stop, rolled) {
            (Stop::Refused(refusal), Ok(())) => refusal,
            (Stop::Refused(_), Err(found)) | (Stop::Fault(found), _) => {
                self.quarantine(found);
                CommitError::Unavailable
            }
        }
    }

    /// A busy read leaves the handle usable. The engine's corruption error, a missing required row and a cell of
    /// another storage class quarantine it.
    fn read_error(&mut self, error: &rusqlite::Error) -> PortError {
        use rusqlite::Error::{
            FromSqlConversionFailure, IntegralValueOutOfRange, InvalidColumnType,
            QueryReturnedNoRows,
        };
        if matches!(
            error,
            FromSqlConversionFailure(..)
                | IntegralValueOutOfRange(..)
                | InvalidColumnType(..)
                | QueryReturnedNoRows
        ) {
            return self.damaged();
        }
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

    /// The `meta` row's clock mark, read under the rules of the other reads. A mark that is no integer of 0 or
    /// more is damage.
    pub(crate) fn mark(&mut self) -> Result<u64, PortError> {
        self.idle()?;
        let read = self.connection.query_row(MARK, [], |row| {
            Ok(match row.get_ref(0)? {
                ValueRef::Integer(mark) => u64::try_from(mark).ok(),
                _ => None,
            })
        });
        match read {
            Ok(Some(mark)) => Ok(mark),
            Ok(None) => Err(self.damaged()),
            Err(error) => Err(self.read_error(&error)),
        }
    }

    /// One statement reads one committed state; a failure returns no row. Each row is decoded as the cursor
    /// reaches it, and the read stops at the first row it refuses.
    fn rows(
        &mut self,
        kind: RecordKind,
        sql: &str,
        bound: &[&dyn ToSql],
        wanted: Option<&IndexEntry>,
    ) -> Result<Vec<Versioned>, PortError> {
        self.idle()?;
        let read = (|| -> rusqlite::Result<Result<Vec<Versioned>, Bad>> {
            let mut statement = self.connection.prepare(sql)?;
            let mut rows = statement.query(bound)?;
            let mut found = Vec::new();
            while let Some(row) = rows.next()? {
                match checked(kind, row, wanted) {
                    Ok(versioned) => found.push(versioned),
                    Err(refused) => return Ok(Err(refused)),
                }
            }
            Ok(Ok(found))
        })();
        match read {
            Ok(Ok(found)) => Ok(found),
            Ok(Err(Bad::Refused(refusal))) => Err(refusal),
            Ok(Err(Bad::Damaged)) => Err(self.damaged()),
            Err(error) => Err(self.read_error(&error)),
        }
    }
}

/// Decodes a row's body as `kind` from the engine's bytes and checks that the record's key equals the row's key,
/// that its version is 1 or more and that it holds the `wanted` entry. A body above the binary's level is
/// `Refused` with both numbers.
fn checked(kind: RecordKind, row: &Row<'_>, wanted: Option<&IndexEntry>) -> Result<Versioned, Bad> {
    let cells = (row.get_ref(0), row.get_ref(1), row.get_ref(2));
    let (Ok(ValueRef::Blob(key)), Ok(ValueRef::Integer(version)), Ok(ValueRef::Blob(body))) = cells
    else {
        return Err(Bad::Damaged);
    };
    let record = match decode(kind, body) {
        Ok(record) => record,
        Err(FormError::NewerThanReader { stored, reader, .. }) => {
            let detail = format!(
                "a stored {kind:?} body is at form level {stored}, above this binary's {reader}"
            );
            return Err(Bad::Refused(PortError::new(
                PortErrorKind::Refused,
                &detail,
            )));
        }
        Err(_) => return Err(Bad::Damaged),
    };
    let version = u64::try_from(version).ok().filter(|&version| version >= 1);
    let held = wanted.is_none_or(|entry| index_entries(&record).contains(entry));
    match (Key::from_bytes(kind, key), version) {
        (Ok(key), Some(version)) if key == record.key() && held => {
            Ok(Versioned::new(record, version))
        }
        _ => Err(Bad::Damaged),
    }
}

/// A fence counts a task body above the binary's level as damage: step 3 found the `meta` row's level equal to commentlint: allow(JUDGE)
/// the binary's in the same transaction. commentlint: allow(JUDGE)
fn judge(
    connection: &Connection,
    guards: &[Guard],
    puts: &[Encoded],
    handle: Meta,
) -> Result<(), Stop> {
    let read = (|| {
        let schema = connection.query_row(SCHEMA_VERSION, [], |row| row.get(0))?;
        let meta = |row: &Row<'_>| {
            let mark = matches!(row.get_ref(2)?, ValueRef::Integer(mark) if mark >= 0);
            let (layout, level) = (row.get(0)?, row.get(1)?);
            Ok((
                Meta {
                    layout,
                    level,
                    schema,
                },
                mark,
            ))
        };
        connection.query_row(META, [], meta).optional()
    })();
    let read = read.map_err(engine_stop(Phase::Meta))?;
    let Some((_, mark)) = read.filter(|(meta, _)| *meta == handle) else {
        return Err(Stop::Fault(Fault::moved()));
    };
    let damage = |phase| Stop::Fault(Fault::damage(phase));
    if !mark {
        return Err(damage(Phase::Meta));
    }
    for guard in guards {
        match guard {
            Guard::Check(key, expect) => {
                let bound = params![key.kind().code(), key.to_bytes()];
                let version: Option<i64> = connection
                    .query_row(VERSION, bound, |row| row.get(0))
                    .optional()
                    .map_err(engine_stop(Phase::Guard))?;
                let version = version
                    .map(|held| u64::try_from(held).ok().filter(|&held| held >= 1))
                    .map(|held| held.ok_or_else(|| damage(Phase::Guard)))
                    .transpose()?;
                if !expect.holds(version) {
                    return Err(Stop::Refused(CommitError::Conflict(key.clone())));
                }
            }
            Guard::Fence(task, token) => {
                let bound = params![RecordKind::Task.code(), Key::Task(*task).to_bytes()];
                let body = |row: &Row<'_>| {
                    let body = row.get_ref(2)?.as_blob().ok();
                    Ok(body.map(|body| decode(RecordKind::Task, body)))
                };
                let held = connection
                    .query_row(ROW, bound, body)
                    .optional()
                    .map_err(engine_stop(Phase::Guard))?;
                match held {
                    None => return Err(Stop::Refused(CommitError::Fenced(*task))),
                    Some(Some(Ok(Record::Task(held)))) if held.id == *task => {
                        if held.fencing_token != *token {
                            return Err(Stop::Refused(CommitError::Fenced(*task)));
                        }
                    }
                    Some(_) => return Err(damage(Phase::Guard)),
                }
            }
        }
    }
    puts.iter().try_for_each(|put| put_row(connection, put))
}

/// Under `Absent` an insert that changes no row on a held key conflicts. Under `Version(n)` an update of the commentlint: allow(JUDGE)
/// row at version `n` stores `n + 1`; an expected version of 0, or versions past the engine's integer, match commentlint: allow(JUDGE)
/// no stored row and conflict. commentlint: allow(JUDGE)
fn put_row(connection: &Connection, put: &Encoded) -> Result<(), Stop> {
    let conflict = || Stop::Refused(CommitError::Conflict(put.key.clone()));
    let (kind, columns) = (put.key.kind().code(), &put.columns);
    let row = named_params! {
        ":kind": kind,
        ":key": put.bytes,
        ":body": put.body,
        ":delivery": columns.delivery,
        ":pending_source": columns.pending_source,
        ":pending_since": columns.pending_since,
        ":pending_correlation": columns.pending_correlation,
        ":open_wait_task": columns.open_wait_task,
    };
    let changed = match put.expect {
        Expect::Absent => connection.execute(INSERT, row),
        Expect::Version(held) => {
            let versions = i64::try_from(held)
                .ok()
                .filter(|&held| held >= 1)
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

/// The `after` bound of a paged read: the key's bytes, or a zero-length value, since a null matches no row. commentlint: allow(JUDGE)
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
        let bound = params![kind.code(), key.to_bytes()];
        let rows = self.lock().rows(kind, ROW, bound, None)?;
        Ok(rows.into_iter().next())
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.lock().rows(kind, SCAN, params![kind.code()], None)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let kind = RecordKind::Event;
        let bound = params![delivery.to_bytes(), kind.code()];
        let wanted = IndexEntry::Delivery(delivery.clone());
        let rows = self.lock().rows(kind, BY_DELIVERY, bound, Some(&wanted))?;
        Ok(rows.into_iter().next())
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let mut inner = self.lock();
        inner.idle()?;
        let bound = params![source.as_str().as_bytes(), RecordKind::Event.code()];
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
        let bound = params![correlation.to_bytes(), kind.code(), after, limit(page)];
        let wanted = IndexEntry::PendingCorrelation(correlation);
        self.lock().rows(kind, BY_CORRELATION, bound, Some(&wanted))
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let kind = RecordKind::Wait;
        let after = after_bytes(after.map(Key::Wait));
        let bound = params![task.to_bytes(), kind.code(), after, limit(page)];
        self.lock().rows(
            kind,
            OPEN_WAITS,
            bound,
            Some(&IndexEntry::OpenWaitTask(task)),
        )
    }

    /// `CommitError::Unavailable` takes precedence over transaction validation when the handle is quarantined.
    /// An invalid transaction or a put that `encode` refuses yields `CommitError::Invalid`, which takes commentlint: allow(JUDGE)
    /// precedence over an out-of-range last reading. commentlint: allow(JUDGE)
    /// A last reading above `i64::MAX` makes every later commit on the handle `Unavailable` with no fault, since commentlint: allow(JUDGE)
    /// the handle's readings never decrease. commentlint: allow(JUDGE)
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let mut inner = self.raw();
        if inner.fault.is_none() {
            inner.settle();
        }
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
