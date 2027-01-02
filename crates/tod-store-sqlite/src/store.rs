//! `commit` executes each `Transaction` as one SQL transaction. `get`, `scan` and the five indexed reads that
//! return records decode each stored body, check its key and version and, for an indexed read, that the record
//! holds the entry the read selected it by. The pending summary caches the count and earliest `pending_since`
//! in `counted` and rereads the pending index when the version returned by `DATA_VERSION` differs from the cached
//! stamp. A busy `BEGIN IMMEDIATE`, a `Pass::Held` of `checkpoint` and a busy NOOP
//! reading leave the handle usable. Any other engine error
//! of a commit, a transaction-control statement that leaves the transaction state as it was, or damage a read
//! meets, makes the handle refuse every later commit, as does a failed directory sync at `open` or
//! `from_connection`. A last clock reading above `i64::MAX` makes every later valid commit on the handle return
//! `Unavailable`, with `Invalid` still ahead of it; `fault()` returns `None`. `docs/decisions/` records the rules
//! under "SQLite record store", and the SQLite shapes of `records_with` and `records_due` under "Tasks, ledger and gate"
//! and "Ports".
//!
//! When `log_length` returns at least `bound` bytes before the write, `commit` requires a complete `TRUNCATE` checkpoint; on `Pass::Held` it returns `CommitError::Unavailable` before `apply` starts the write, and the handle stays usable.

use std::collections::btree_map::Entry;
use std::io::{Seek, SeekFrom};
use std::time::{Duration, Instant};

use rusqlite::ffi::{SQLITE_BUSY, SQLITE_INTERRUPT};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Params, Row, ToSql, named_params, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingEvent, PendingSummary, Put,
    Record, RecordKind, RecordStore, TaskRow, Transaction, Versioned, index_entries,
};
use tod_core::records::{
    CompartmentId, CorrelationId, DeliveryId, EventId, FormError, Key, SourceId, TaskId, Timestamp,
    decode, encode,
};

use crate::error::{ErrorClass, Fault, Phase, extended_code};
use crate::{Counted, Inner, META, Meta, NO_CHECKPOINT, SqliteStore, layout};

const INSERT: &str = "INSERT INTO main.record (kind, key, version, body, delivery, pending_source, \
    pending_since, pending_correlation, open_wait_task, operation_task, owner_link_to, result_of, child_of, \
    pending_event_task, wait_task, claimable_from, open_wait_deadline, pending_compartment, at_restart_bound) \
    VALUES (:kind, :key, 1, \
    :body, :delivery, :pending_source, :pending_since, :pending_correlation, :open_wait_task, :operation_task, \
    :owner_link_to, :result_of, :child_of, :pending_event_task, :wait_task, :claimable_from, :open_wait_deadline, \
    :pending_compartment, :at_restart_bound) ON CONFLICT (kind, key) DO NOTHING";
const UPDATE: &str = "UPDATE main.record SET version = :version, body = :body, delivery = :delivery, \
    pending_source = :pending_source, pending_since = :pending_since, pending_correlation = :pending_correlation, \
    open_wait_task = :open_wait_task, operation_task = :operation_task, owner_link_to = :owner_link_to, \
    result_of = :result_of, child_of = :child_of, pending_event_task = :pending_event_task, \
    wait_task = :wait_task, claimable_from = :claimable_from, open_wait_deadline = :open_wait_deadline, \
    pending_compartment = :pending_compartment, at_restart_bound = :at_restart_bound \
    WHERE kind = :kind AND key = :key AND version = :held AND typeof(version) = 'integer'";
const UPDATE_KEPT: &str = "UPDATE main.record SET version = :version, body = :body, \
    pending_source = :pending_source, pending_since = :pending_since, pending_correlation = :pending_correlation, \
    open_wait_task = :open_wait_task, operation_task = :operation_task, owner_link_to = :owner_link_to, \
    result_of = :result_of, child_of = :child_of, pending_event_task = :pending_event_task, \
    wait_task = :wait_task, claimable_from = :claimable_from, open_wait_deadline = :open_wait_deadline, \
    pending_compartment = :pending_compartment, at_restart_bound = :at_restart_bound \
    WHERE kind = :kind AND key = :key AND version = :held AND typeof(version) = 'integer' \
    AND delivery IS :delivery AND pending_source IS :was_source AND pending_since IS :was_since";
const VERSION: &str = "SELECT version FROM main.record WHERE kind = ?1 AND key = ?2";
const ROW: &str = "SELECT key, version, body FROM main.record WHERE kind = ?1 AND key = ?2";
/// The five cells that `task_of` reads. A blob above `MAX_BODY_LEN` comes as an empty one, so no read holds it whole.
const TASK_ROW: &str = "SELECT key, version, CASE WHEN typeof(body) <> 'blob' THEN NULL \
    WHEN length(body) > 1048576 THEN X'' ELSE body END, claimable_from, at_restart_bound \
    FROM main.record WHERE kind = ?1 AND key = ?2";
const _: () = assert!(tod_core::records::MAX_BODY_LEN == 1_048_576);
const SCAN: &str = "SELECT key, version, body FROM main.record WHERE kind = ?1 ORDER BY key";
const BY_DELIVERY: &str = "SELECT key, version, body FROM main.record INDEXED BY record_delivery \
    WHERE delivery = ?1 AND kind = ?2 ORDER BY key LIMIT 1";
/// `pending_event_summary` reinterprets each integer `pending_since` as `u64`; a `pending_since` of another
/// storage class reaches `damaged`, which quarantines the handle and answers `Unavailable`.
const PENDING_TIMES: &str = "SELECT pending_since FROM main.record INDEXED BY record_pending_source \
    WHERE pending_source = ?1 AND kind = ?2";
const DATA_VERSION: &str = "PRAGMA main.data_version";
/// Each paged statement stands as a pair, chosen by `paged`: the first page, with no key predicate, and the
/// continuation, with an exclusive key bound. Both bind the same values, so the first form leaves its key
/// parameter unused and keeps the limit as its largest index.
const BY_CORRELATION: [&str; 2] = [
    "SELECT key, version, body FROM main.record INDEXED BY record_pending_correlation \
     WHERE pending_correlation = ?1 AND kind = ?2 ORDER BY key LIMIT ?4",
    "SELECT key, version, body FROM main.record INDEXED BY record_pending_correlation \
     WHERE pending_correlation = ?1 AND kind = ?2 AND key > ?3 ORDER BY key LIMIT ?4",
];
const OPEN_WAITS: [&str; 2] = [
    "SELECT key, version, body FROM main.record INDEXED BY record_open_wait_task \
     WHERE open_wait_task = ?1 AND kind = ?2 ORDER BY key LIMIT ?4",
    "SELECT key, version, body FROM main.record INDEXED BY record_open_wait_task \
     WHERE open_wait_task = ?1 AND kind = ?2 AND key > ?3 ORDER BY key LIMIT ?4",
];
/// Each result row supplies the four fields of `PendingEvent`.
const PENDING_OF: [&str; 2] = [
    "SELECT key, pending_event_task, pending_correlation, pending_compartment FROM main.record \
     INDEXED BY record_pending_source WHERE pending_source = ?1 AND kind = ?2 ORDER BY key LIMIT ?4",
    "SELECT key, pending_event_task, pending_correlation, pending_compartment FROM main.record \
     INDEXED BY record_pending_source WHERE pending_source = ?1 AND kind = ?2 AND key > ?3 \
     ORDER BY key LIMIT ?4",
];
/// `ENTRY_PARAMS` follows `IndexEntry` order. Each `:column` names the `record_column` index. A put binds SQL
/// `NULL` for each missing entry.
const ENTRY_PARAMS: [&str; 13] = [
    ":delivery",
    ":pending_source",
    ":pending_correlation",
    ":open_wait_task",
    ":operation_task",
    ":owner_link_to",
    ":result_of",
    ":child_of",
    ":pending_event_task",
    ":wait_task",
    ":claimable_from",
    ":open_wait_deadline",
    ":at_restart_bound",
];
/// The page of `IndexEntry::Source`, which every cursor holds, answered from the primary key. It binds the same
/// five values as a column's page, so `?1` stands unused and `?2` to `?5` keep their roles.
const SOURCES: [&str; 2] = [
    "SELECT key, version, body FROM main.record WHERE kind = ?2 AND ?3 <= ?2 ORDER BY key LIMIT ?5",
    "SELECT key, version, body FROM main.record WHERE kind = ?2 AND ?3 <= ?2 AND key > ?4 \
     ORDER BY key LIMIT ?5",
];
const RAISE_MARK: &str = "UPDATE main.meta SET clock_mark = ?1 WHERE id = 1 AND clock_mark < ?1";
const MARK: &str = "SELECT clock_mark FROM main.meta WHERE id = 1";
const SCHEMA_VERSION: &str = "PRAGMA main.schema_version";
pub(crate) const TRUNCATE: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";
const FULL: &str = "PRAGMA main.wal_checkpoint(FULL)";
const NOOP: &str = "PRAGMA main.wal_checkpoint(NOOP)";
pub(crate) const THRESHOLD: i64 = 1_000;
pub(crate) const BOUND: u64 = 256 << 20;
/// `judge` reuses a passed `layout::holds_kept` result for up to this many later commits with the same pair.
const PASSES: u16 = 1_023;
/// `LONG` counts WAL frame bytes at SQLite's default autocheckpoint threshold of 1,000 frames with 512-byte pages.
/// Each frame includes a `WAL_FRAME_HDRSIZE`-byte header.
const LONG: u64 = THRESHOLD.unsigned_abs() * (24 + 512);
const PAUSE: Duration = Duration::from_millis(1);

pub(crate) fn remains(elapsed: Duration, wait: Duration) -> bool {
    elapsed < wait
}

pub(crate) fn poll(connection: &mut Connection, wait: Duration) -> rusqlite::Result<()> {
    let mut began = Instant::now();
    connection.busy_handler(Some(move |count| {
        if count == 0 {
            began = Instant::now();
        }
        let waiting = remains(began.elapsed(), wait);
        if waiting {
            std::thread::sleep(PAUSE);
        }
        waiting
    }))
}

/// When another connection holds the checkpoint lock, the engine reports busy with `-1` for both frame counts.
const UNCOUNTED: (i64, i64, i64) = (1, -1, -1);
const HELD: [i32; 2] = [SQLITE_BUSY, SQLITE_INTERRUPT];

/// `entries` follows `ENTRY_PARAMS` order.
struct Columns {
    entries: [Option<Vec<u8>>; 13],
    pending_since: Option<i64>,
    pending_compartment: Option<[u8; 16]>,
}

/// The named parameter of `entry`'s column and the value it stores. A time column holds the 8 big-endian bytes
/// of its milliseconds, so byte order is time order. `None` names an entry that every record of its kind holds,
/// `IndexEntry::Source`: a put stores no column for it, and a read pages the primary key of the kind, since
/// `checked` answers a returned row that lacks the entry as damage.
fn column(entry: &IndexEntry) -> Option<(&'static str, Vec<u8>)> {
    Some(match entry {
        IndexEntry::Delivery(delivery) => (":delivery", delivery.to_bytes()),
        IndexEntry::PendingSource(source) => {
            (":pending_source", source.as_str().as_bytes().to_vec())
        }
        IndexEntry::PendingCorrelation(id) => (":pending_correlation", id.to_bytes().into()),
        IndexEntry::OpenWaitTask(task) => (":open_wait_task", task.to_bytes().into()),
        IndexEntry::OperationTask(task) => (":operation_task", task.to_bytes().into()),
        IndexEntry::OwnerLinkTo(subject) => (":owner_link_to", subject.to_bytes().into()),
        IndexEntry::ResultOf(subject) => (":result_of", subject.to_bytes().into()),
        IndexEntry::ChildOf(task) => (":child_of", task.to_bytes().into()),
        IndexEntry::PendingEventTask(task) => (":pending_event_task", task.to_bytes().into()),
        IndexEntry::WaitTask(task) => (":wait_task", task.to_bytes().into()),
        IndexEntry::ClaimableFrom(at) => (DUE_CLAIMABLE, time(*at)),
        IndexEntry::OpenWaitDeadline(at) => (DUE_DEADLINE, time(*at)),
        IndexEntry::AtRestartBound(at) => (DUE_RESTART, time(*at)),
        IndexEntry::Source => return None,
    })
}

const DUE_CLAIMABLE: &str = ":claimable_from";
const DUE_DEADLINE: &str = ":open_wait_deadline";
const DUE_RESTART: &str = ":at_restart_bound";

/// The named parameter of `index`'s time column.
const fn due_column(index: DueIndex) -> &'static str {
    match index {
        DueIndex::ClaimableFrom => DUE_CLAIMABLE,
        DueIndex::OpenWaitDeadline => DUE_DEADLINE,
        DueIndex::AtRestartBound => DUE_RESTART,
    }
}

fn time(at: Timestamp) -> Vec<u8> {
    at.as_millis().to_be_bytes().to_vec()
}

/// The time a cell of a time column holds: 8 big-endian bytes of milliseconds.
fn due_time(cell: rusqlite::Result<ValueRef<'_>>) -> Option<Timestamp> {
    match cell {
        Ok(ValueRef::Blob(bytes)) => {
            let millis = <[u8; 8]>::try_from(bytes).ok()?;
            Some(Timestamp::from_millis(u64::from_be_bytes(millis)))
        }
        _ => None,
    }
}

/// The column a named parameter binds: the name past its colon.
fn column_name(param: &'static str) -> &'static str {
    param.trim_start_matches(':')
}

/// `commit` prepares each `Encoded` before `BEGIN IMMEDIATE`.
struct Encoded {
    key: Key,
    expect: Expect,
    bytes: Vec<u8>,
    body: Vec<u8>,
    columns: Columns,
    /// `was` holds the pending row's `(pending_source, pending_since)` pair.
    was: Option<(Vec<u8>, i64)>,
}

impl Encoded {
    /// `of` returns `Err(Invalid)` if `encode` fails.
    fn of(put: &Put) -> Result<Self, CommitError> {
        let record = put.record();
        let body = encode(record).map_err(|_| CommitError::Invalid)?;
        let mut pending_since = None;
        let mut pending_compartment = None;
        let mut held = Vec::new();
        for entry in index_entries(record) {
            if let (IndexEntry::PendingSource(_), Record::Event(event)) = (&entry, record) {
                pending_since = Some(event.created_at.as_millis().cast_signed());
                pending_compartment = Some(event.compartment.scope().to_bytes());
            }
            held.extend(column(&entry));
        }
        let entries = ENTRY_PARAMS.map(|param| {
            let at = held.iter().position(|(name, _)| *name == param)?;
            Some(held.swap_remove(at).1)
        });
        let columns = Columns {
            entries,
            pending_since,
            pending_compartment,
        };
        let key = put.key();
        let was = match record {
            Record::Event(event) => {
                let source = event.delivery_id.source().as_str().as_bytes().to_vec();
                Some((source, event.created_at.as_millis().cast_signed()))
            }
            _ => None,
        };
        Ok(Self {
            bytes: key.to_bytes(),
            key,
            expect: put.expect(),
            body,
            columns,
            was,
        })
    }
}

enum Change<'a> {
    Added(&'a [u8], u64),
    Handled(&'a [u8], u64),
    Unknown,
}

/// After `BEGIN IMMEDIATE`, a transaction refusal leaves the handle usable; an engine fault quarantines it.
enum Stop {
    Refused(CommitError),
    Fault(Fault),
}

fn engine_stop(phase: Phase) -> impl Fn(rusqlite::Error) -> Stop {
    move |error| Stop::Fault(Fault::engine(phase, &error))
}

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

/// `BEGIN` and `COMMIT` fault at their respective phases if SQLite reports success but leaves autocommit
/// unchanged, as an authorizer that answers `Ignore` does.
fn boundary(connection: &Connection, idle: bool, phase: Phase) -> Result<(), Stop> {
    if connection.is_autocommit() == idle {
        Ok(())
    } else {
        Err(Stop::Fault(Fault::other(phase)))
    }
}

/// A `BEGIN IMMEDIATE` that failed busy and began nothing leaves the handle usable; every other failed start
/// quarantines it.
pub(crate) fn busy_start(found: Fault, idle: bool) -> bool {
    found.class() == ErrorClass::Busy && idle
}

pub(crate) enum Pass {
    Whole(i64, i64),
    Held,
}

/// `handler` interrupts the connection before returning `false`: in SQLite 3.54.1 the engine tests the interrupt ahead of each frame of the copy loop, so a pass behind that give-up copies zero frames.
/// `checkpoint` retries a busy lock only while `patient` is true and elapsed time since entry is below `own.unwrap_or(read)`. After the pass, `checkpoint` reinstalls `poll` for `Some(wait)` or restores the original busy timeout for `None`.
pub(crate) fn checkpoint(
    connection: &mut Connection,
    sql: &str,
    patient: bool,
    own: Option<Duration>,
) -> rusqlite::Result<Pass> {
    let began = Instant::now();
    let read = timeout(connection)?;
    let wait = own.unwrap_or(read);
    let waiting = move || patient && remains(began.elapsed(), wait);
    let interrupt = connection.get_interrupt_handle();
    let handler = move |_| {
        if waiting() {
            std::thread::sleep(PAUSE);
            return true;
        }
        interrupt.interrupt();
        false
    };
    let answer = connection.busy_handler(Some(handler)).and_then(|()| {
        loop {
            match row(connection, sql) {
                Ok(UNCOUNTED) if waiting() => std::thread::sleep(PAUSE),
                Ok((0, log, copied)) => break Ok(Pass::Whole(log, copied)),
                Ok(_) => break Ok(Pass::Held),
                Err(error) if HELD.contains(&primary(&error)) => break Ok(Pass::Held),
                Err(error) => break Err(error),
            }
        }
    });
    // SQLite stores 0 in `isInterrupted` when `nVdbeActive` is 0, so the `PRAGMA busy_timeout` that `timeout` runs
    // clears `isInterrupted` if the connection has zero active statements when the PRAGMA starts.
    let restored = match own {
        Some(wait) => poll(connection, wait),
        None => connection.busy_timeout(read),
    };
    let restored = restored.and(timeout(connection));
    answer.and_then(|pass| restored.map(|_| pass))
}

fn primary(error: &rusqlite::Error) -> i32 {
    extended_code(error) & 0xff
}

fn row(connection: &Connection, sql: &str) -> rusqlite::Result<(i64, i64, i64)> {
    connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
}

fn timeout(connection: &Connection) -> rusqlite::Result<Duration> {
    let millis: i64 = connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    Ok(Duration::from_millis(u64::try_from(millis).unwrap_or(0)))
}

enum Bad {
    Refused(PortError),
    Damaged,
}

impl SqliteStore {
    /// `fault()` returns the first fault that quarantined the handle. A busy `BEGIN IMMEDIATE` leaves the handle
    /// usable only if SQLite remains in autocommit mode. Both `Pass::Held` from `checkpoint` and `SQLITE_BUSY` from
    /// the NOOP read leave the handle usable. Any other commit engine error, corruption detected during a read, or an
    /// error in `synced` from opening or syncing the directory's handle permanently sets the fault. The crate's
    /// documentation lists every cause and the reads a quarantined handle still answers.
    #[must_use]
    pub fn fault(&self) -> Option<Fault> {
        self.raw().fault
    }

    /// The index's time column answers the read, in the order of that column and the key. A first page has no
    /// bound on the pair, and a continuation behind a key of the index's kind an exclusive one. A cursor key of an
    /// earlier kind than the index's stands below every key at its time, so the page starts at the first row of
    /// that time; one of a later kind stands above every key at its time, so the page starts at the first row of
    /// the next millisecond, and past the largest time no record remains. Each start compares the time alone, so
    /// a stored key of any length reaches `checked`.
    fn due<T>(
        &self,
        index: DueIndex,
        select: &str,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        page: PageLimit,
        each: impl Fn(&Row<'_>) -> Result<T, Bad>,
    ) -> Result<Vec<T>, PortError> {
        let kind = index.kind();
        let name = column_name(due_column(index));
        let (start, from, key) = match after {
            None => (String::new(), Vec::new(), Vec::new()),
            Some((at, key)) if key.kind() == kind => (
                format!(" AND ({name}, key) > (?3, ?4)"),
                time(*at),
                key.to_bytes(),
            ),
            Some((at, key)) if key.kind() < kind => {
                (format!(" AND {name} >= ?3"), time(*at), Vec::new())
            }
            Some((at, _)) => match at.as_millis().checked_add(1) {
                Some(next) => (
                    format!(" AND {name} >= ?3"),
                    time(Timestamp::from_millis(next)),
                    Vec::new(),
                ),
                None => {
                    // The handle's checks run as for every other read before the empty page returns.
                    self.settled().idle()?;
                    return Ok(Vec::new());
                }
            },
        };
        let sql = format!(
            "{select} FROM main.record INDEXED BY record_{name} \
             WHERE kind = ?1 AND {name} <= ?2{start} ORDER BY {name}, key LIMIT ?5"
        );
        let bound = params![kind.code(), time(through), from, key, limit(page)];
        self.settled().read(&sql, bound, each)
    }
}

impl Inner {
    fn quarantine(&mut self, fault: Fault) {
        self.fault.get_or_insert(fault);
        self.counted.clear();
        if let Some(connection) = &self.connection {
            connection.set_prepared_statement_cache_capacity(0);
        }
    }

    /// `log_length` returns 0 where the handle holds no log or the seek fails.
    fn log_length(&self) -> u64 {
        let end = self.log.as_ref().map(|mut log| log.seek(SeekFrom::End(0)));
        end.and_then(Result::ok).unwrap_or(0)
    }

    fn room(&mut self) -> Result<(), CommitError> {
        let connection = self.connection.as_mut().ok_or(CommitError::Unavailable)?;
        match checkpoint(connection, TRUNCATE, true, self.wait) {
            Ok(Pass::Whole(..)) => Ok(()),
            Ok(Pass::Held) => Err(CommitError::Unavailable),
            Err(error) => Err(self.failed(&error)),
        }
    }

    fn copy(&mut self) -> Result<(), CommitError> {
        let connection = self.connection.as_mut().ok_or(CommitError::Unavailable)?;
        let answer = match row(connection, NOOP) {
            Ok((0, log, copied)) if log >= self.threshold && log > copied => {
                checkpoint(connection, FULL, false, self.wait).map(drop)
            }
            Err(error) if primary(&error) == SQLITE_BUSY => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Ok(()),
        };
        answer.map_err(|error| self.failed(&error))
    }

    fn failed(&mut self, error: &rusqlite::Error) -> CommitError {
        self.quarantine(Fault::engine(Phase::Checkpoint, error));
        if let Some(connection) = &self.connection {
            let _ = connection.set_db_config(NO_CHECKPOINT, true);
        }
        CommitError::Unavailable
    }

    /// Each read and each commit on an unquarantined handle calls `settle` to roll back a transaction left open
    /// by a panic. `settle` quarantines the handle even when rollback succeeds.
    pub(crate) fn settle(&mut self) {
        if self
            .connection
            .as_ref()
            .is_some_and(|connection| !connection.is_autocommit())
        {
            let found = self
                .roll_back()
                .err()
                .unwrap_or(Fault::other(Phase::Rollback));
            self.quarantine(found);
        }
    }

    /// Ends an open transaction. Where `ROLLBACK` leaves it open, the handle closes its connection, which ends the
    /// transaction and frees the write lock in this call, and holds none from then on, whatever the close
    /// returns; every later call then refuses. Where a caller broke one of `from_connection`'s duties for the
    /// connection (no unfinalized statement, no unfinished backup with it as the source) and the native close
    /// fails, the engine's writer lock can stay held until the process ends.
    fn roll_back(&mut self) -> Result<(), Fault> {
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        if connection.is_autocommit() {
            return Ok(());
        }
        let found = match connection.execute_batch("ROLLBACK") {
            Ok(()) if connection.is_autocommit() => return Ok(()),
            Ok(()) => Fault::other(Phase::Rollback),
            Err(error) => Fault::engine(Phase::Rollback, &error),
        };
        if !connection.is_autocommit() {
            let closed = self.connection.take().map(Connection::close);
            self.log = None;
            // If `Connection::close` returns `Err`, `_share` stays until `Inner` drops.
            if closed.is_some_and(|closed| closed.is_ok()) {
                self._share = None;
            }
        }
        Err(found)
    }

    /// A read through a connection whose transaction stays open would see that transaction's own writes.
    fn idle(&self) -> Result<&Connection, PortError> {
        let detail = match &self.connection {
            Some(connection) if connection.is_autocommit() => return Ok(connection),
            Some(_) => "a transaction of this handle stays open",
            None if self.holding.is_some() => "this handle closed its connection at a failed fold",
            None => "this handle closed its connection after a rollback left its transaction open",
        };
        Err(PortError::new(PortErrorKind::Unavailable, detail))
    }

    /// `commit` validates the transaction and encodes its puts before `apply` takes the write lock.
    fn apply<'a>(
        &mut self,
        transaction: &Transaction,
        puts: &'a [Encoded],
        mark: i64,
    ) -> Result<Vec<Change<'a>>, CommitError> {
        let Some(connection) = &self.connection else {
            return Err(CommitError::Unavailable);
        };
        let judged = match connection.execute_batch("BEGIN IMMEDIATE") {
            Err(error) => {
                let found = Fault::engine(Phase::Begin, &error);
                if busy_start(found, connection.is_autocommit()) {
                    return Err(CommitError::Unavailable);
                }
                Err(Stop::Fault(found))
            }
            Ok(()) => boundary(connection, false, Phase::Begin)
                .and_then(|()| {
                    judge(
                        connection,
                        transaction.guards(),
                        puts,
                        self.meta,
                        &self.schema,
                        &mut self.passed,
                    )
                })
                .and_then(|changes| {
                    connection
                        .execute_kept(RAISE_MARK, [mark])
                        .map_err(engine_stop(Phase::ClockMark))?;
                    connection
                        .execute_batch("COMMIT")
                        .map_err(engine_stop(Phase::Commit))?;
                    boundary(connection, true, Phase::Commit).map(|()| changes)
                }),
        };
        judged.map_err(|stop| self.stop(stop))
    }

    fn adjust(&mut self, changes: Vec<Change<'_>>) {
        for change in changes {
            match change {
                Change::Unknown => self.counted.clear(),
                Change::Added(source, at) => {
                    if let Some(counted) = self.counted.get_mut(source) {
                        *counted.times.entry(at).or_default() += 1;
                        counted.total += 1;
                    }
                }
                Change::Handled(source, at) => {
                    let counted = self.counted.get_mut(source);
                    if let Some(counted) = counted
                        && let Entry::Occupied(mut held) = counted.times.entry(at)
                    {
                        *held.get_mut() -= 1;
                        if *held.get() == 0 {
                            held.remove();
                        }
                        counted.total -= 1;
                    }
                }
            }
        }
    }

    /// Rolls back an open transaction, keeps the first fault, and returns the caller's result. A refusal stands
    /// once the transaction has ended.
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
        use rusqlite::Error::{InvalidColumnType, QueryReturnedNoRows};
        if matches!(error, InvalidColumnType(..) | QueryReturnedNoRows) {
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

    /// The `meta` row's clock mark, read under the rules of the other reads. A negative mark is damage.
    pub(crate) fn mark(&mut self) -> Result<u64, PortError> {
        let read = self
            .idle()?
            .query_row_kept(MARK, [], |row| row.get::<_, i64>(0));
        match read.map(u64::try_from) {
            Ok(Ok(mark)) => Ok(mark),
            Ok(Err(_)) => Err(self.damaged()),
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
        wanted: Wanted<'_>,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(sql, bound, |row| checked(kind, row, wanted))
    }

    fn read<T>(
        &mut self,
        sql: &str,
        bound: &[&dyn ToSql],
        each: impl Fn(&Row<'_>) -> Result<T, Bad>,
    ) -> Result<Vec<T>, PortError> {
        let connection = self.idle()?;
        let read = (|| -> rusqlite::Result<Result<Vec<T>, Bad>> {
            let mut statement = connection.prepare_cached(sql)?;
            let mut rows = statement.query(bound)?;
            let mut found = Vec::new();
            while let Some(row) = rows.next()? {
                match each(row) {
                    Ok(item) => found.push(item),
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

/// The entry a read selected its rows by.
#[derive(Clone, Copy)]
enum Wanted<'a> {
    /// `get`, `scan` and a fence select by key alone.
    Any,
    /// An equality read selects by one entry.
    Entry(&'a IndexEntry),
    /// A due read selects by the entry of its index at the time the row's fourth cell holds.
    Due(DueIndex),
}

/// The reader classifies a malformed key as damage at any body level. With a valid key, the reader refuses a
/// body whose tag stands in its shortest form above its kind's level, and reports both levels. A padded tag is no
/// canonical form, so it is damage. A decoded record
/// must match the key and the selected entry, and its row version must be positive.
fn checked(kind: RecordKind, row: &Row<'_>, wanted: Wanted<'_>) -> Result<Versioned, Bad> {
    let (key, version, body) = cells(kind, row)?;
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
    let version = positive(version).ok_or(Bad::Damaged)?;
    let held = match wanted {
        Wanted::Any => true,
        Wanted::Entry(entry) => index_entries(&record).contains(entry),
        Wanted::Due(index) => {
            let at = due_time(row.get_ref(3)).ok_or(Bad::Damaged)?;
            index.time_of(&record) == Some(at)
        }
    };
    if key == record.key() && held {
        Ok(Versioned::new(record, version))
    } else {
        Err(Bad::Damaged)
    }
}

fn cells<'a>(kind: RecordKind, row: &'a Row<'_>) -> Result<(Key, i64, &'a [u8]), Bad> {
    let cells = (row.get_ref(0), row.get_ref(1), row.get_ref(2));
    let (Ok(ValueRef::Blob(key)), Ok(ValueRef::Integer(version)), Ok(ValueRef::Blob(body))) = cells
    else {
        return Err(Bad::Damaged);
    };
    let key = Key::from_bytes(kind, key).map_err(|_| Bad::Damaged)?;
    Ok((key, version, body))
}

/// `task_of` judges the key, the version and both time cells of `TASK_ROW` ahead of the body, which it decodes once. The
/// times are those of `ClaimableFrom` and `AtRestartBound`.
fn task_of(row: &Row<'_>) -> Result<([Option<Timestamp>; 2], TaskRow), Bad> {
    let (key, version, body) = cells(RecordKind::Task, row)?;
    let time = |at| match row.get_ref(at) {
        Ok(ValueRef::Null) => Ok(None),
        cell => due_time(cell).map(Some).ok_or(Bad::Damaged),
    };
    let times = [time(3)?, time(4)?];
    let (Key::Task(id), Some(version)) = (key, positive(version)) else {
        return Err(Bad::Damaged);
    };
    let row = match decode(RecordKind::Task, body) {
        Err(_) => TaskRow::Undecoded { id, version },
        Ok(record) if record.key() == Key::Task(id) => {
            TaskRow::Sound(Versioned::new(record, version))
        }
        Ok(_) => return Err(Bad::Damaged),
    };
    Ok((times, row))
}

/// A stored version is an integer of 1 or more.
fn positive(version: i64) -> Option<u64> {
    u64::try_from(version).ok().filter(|&version| version >= 1)
}

fn listed(row: &Row<'_>) -> Result<PendingEvent, Bad> {
    let key = |index: usize, kind: RecordKind| match row.get_ref(index) {
        Ok(ValueRef::Blob(bytes)) => Key::from_bytes(kind, bytes).ok(),
        _ => None,
    };
    let null = |index: usize| matches!(row.get_ref(index), Ok(ValueRef::Null));
    let task = match key(1, RecordKind::Task) {
        Some(Key::Task(task)) => Some(task),
        _ if null(1) => None,
        _ => return Err(Bad::Damaged),
    };
    let correlation_id = match key(2, RecordKind::Wait) {
        Some(Key::Wait(id)) => Some(id),
        _ if null(2) => None,
        _ => return Err(Bad::Damaged),
    };
    match (key(0, RecordKind::Event), key(3, RecordKind::Scope)) {
        (Some(Key::Event(id)), Some(Key::Scope(scope))) => Ok(PendingEvent {
            id,
            task,
            correlation_id,
            compartment: CompartmentId::of(scope),
        }),
        _ => Err(Bad::Damaged),
    }
}

/// The version a key holds: `None` for a missing row, and damage at `phase` for a cell that holds no valid
/// version.
fn version_of(connection: &Connection, key: &Key, phase: Phase) -> Result<Option<u64>, Stop> {
    let bound = params![key.kind().code(), key.to_bytes()];
    let cell = connection
        .query_row_kept(VERSION, bound, |row| {
            Ok(match row.get_ref(0)? {
                ValueRef::Integer(version) => positive(version),
                _ => None,
            })
        })
        .optional()
        .map_err(engine_stop(phase))?;
    match cell {
        None => Ok(None),
        Some(Some(version)) => Ok(Some(version)),
        Some(None) => Err(Stop::Fault(Fault::damage(phase))),
    }
}

/// Reads the `meta` row and compares the schema's rows, requiring what the handle's checks found and a clock
/// mark of 0 or more, then judges the guards in list order and runs the puts in list order. A fence counts a
/// task row that `checked` refuses as damage, also a body above its kind's level, since the `meta` row read
/// in this transaction holds the handle's form level. A schema change made through `connection` that leaves
/// `DATA_VERSION` and `SCHEMA_VERSION` equal to the pair in `passed` reaches `layout::holds_kept` within
/// `PASSES + 1` later commits.
fn judge<'a>(
    connection: &Connection,
    guards: &[Guard],
    puts: &'a [Encoded],
    handle: Meta,
    schema: &[layout::SchemaRow],
    passed: &mut Option<([i64; 2], u16)>,
) -> Result<Vec<Change<'a>>, Stop> {
    let meta = |row: &Row<'_>| {
        let mark = matches!(row.get_ref(2)?, ValueRef::Integer(mark) if mark >= 0);
        Ok((
            Meta {
                layout: row.get(0)?,
                level: row.get(1)?,
            },
            mark,
        ))
    };
    let read = connection.query_row_kept(META, [], meta).optional();
    let read = read.map_err(engine_stop(Phase::Meta))?;
    let value = |sql: &str| {
        connection
            .query_row_kept(sql, [], |row| row.get::<_, i64>(0))
            .map_err(engine_stop(Phase::Meta))
    };
    let pair = [value(DATA_VERSION)?, value(SCHEMA_VERSION)?];
    let same = match passed {
        Some((held, count)) if *held == pair && *count < PASSES => {
            *count += 1;
            true
        }
        _ => {
            let same = layout::holds_kept(connection, schema).map_err(engine_stop(Phase::Meta))?;
            if same {
                *passed = Some((pair, 0));
            }
            same
        }
    };
    let Some((_, mark)) = read.filter(|(meta, _)| *meta == handle && same) else {
        return Err(Stop::Fault(Fault::other(Phase::Meta)));
    };
    if !mark {
        return Err(Stop::Fault(Fault::damage(Phase::Meta)));
    }
    for guard in guards {
        match guard {
            Guard::Check(key @ Key::Task(_), Expect::Undecoded(version)) => {
                let bound = params![RecordKind::Task.code(), key.to_bytes()];
                let held = connection.query_row_kept(TASK_ROW, bound, |row| Ok(task_of(row).ok()));
                match held.optional().map_err(engine_stop(Phase::Guard))? {
                    Some(Some((_, TaskRow::Undecoded { version: at, .. }))) if at == *version => {}
                    Some(None) => return Err(Stop::Fault(Fault::damage(Phase::Guard))),
                    _ => return Err(Stop::Refused(CommitError::Conflict(key.clone()))),
                }
            }
            Guard::Check(key, expect) => {
                if !expect.holds(version_of(connection, key, Phase::Guard)?) {
                    return Err(Stop::Refused(CommitError::Conflict(key.clone())));
                }
            }
            Guard::Fence(task, token) => {
                let bound = params![RecordKind::Task.code(), Key::Task(*task).to_bytes()];
                let held = connection
                    .query_row_kept(ROW, bound, |row| {
                        Ok(checked(RecordKind::Task, row, Wanted::Any))
                    })
                    .optional()
                    .map_err(engine_stop(Phase::Guard))?;
                match held {
                    None => return Err(Stop::Refused(CommitError::Fenced(*task))),
                    Some(Ok(held)) => match held.record() {
                        Record::Task(held) if token.passes(Some(held.fencing_token)) => {}
                        _ => return Err(Stop::Refused(CommitError::Fenced(*task))),
                    },
                    Some(Err(_)) => return Err(Stop::Fault(Fault::damage(Phase::Guard))),
                }
            }
        }
    }
    let changes = puts.iter().map(|put| put_row(connection, put));
    changes.filter_map(Result::transpose).collect()
}

/// Under `Absent` an insert that changes no row on a held key conflicts. Under `Version(n)` an update of the
/// row at version `n` stores `n + 1`; an expected version of 0 or one above `i64::MAX` matches no stored row,
/// and conflicts. The layout's exception to the port's successor rule: a matching put on a row whose stored
/// version is `i64::MAX`, the largest the layout's signed column holds, answers `Conflict`, though the port's
/// unsigned range has a successor. A held row whose version is damaged is damage at the put.
fn put_row<'a>(connection: &Connection, put: &'a Encoded) -> Result<Option<Change<'a>>, Stop> {
    let conflict = || Stop::Refused(CommitError::Conflict(put.key.clone()));
    let (kind, columns) = (put.key.kind().code(), &put.columns);
    let mut row: Vec<(&str, &dyn ToSql)> = named_params! {
        ":kind": kind,
        ":key": put.bytes,
        ":body": put.body,
        ":pending_since": columns.pending_since,
        ":pending_compartment": columns.pending_compartment,
    }
    .to_vec();
    row.extend(
        ENTRY_PARAMS
            .iter()
            .zip(&columns.entries)
            .map(|(name, value)| (*name, value as &dyn ToSql)),
    );
    let pair = put
        .was
        .as_ref()
        .map(|(source, at)| (source.as_slice(), at.cast_unsigned()));
    let pending = columns.pending_since.is_some();
    let (changed, change) = match put.expect {
        Expect::Undecoded(_) => return Err(conflict()),
        Expect::Absent => {
            let added = pair
                .filter(|_| pending)
                .map(|(source, at)| Change::Added(source, at));
            (connection.execute_kept(INSERT, row.as_slice()), added)
        }
        Expect::Version(held) => {
            let versions = i64::try_from(held)
                .ok()
                .filter(|&held| held >= 1)
                .and_then(|held| Some((held, held.checked_add(1)?)));
            let Some((held, next)) = versions else {
                return Err(conflict());
            };
            row.extend_from_slice(named_params! { ":version": next, ":held": held });
            let was_source = put.was.as_ref().map(|(source, _)| source);
            let was_since = put.was.as_ref().map(|(_, at)| at);
            let was = named_params! { ":was_source": was_source, ":was_since": was_since };
            let named = row.len();
            row.extend_from_slice(was);
            let kept = connection
                .execute_kept(UPDATE_KEPT, row.as_slice())
                .map_err(engine_stop(Phase::Put))?;
            if kept > 0 {
                let handled = pair.filter(|_| !pending);
                return Ok(handled.map(|(source, at)| Change::Handled(source, at)));
            }
            if !put
                .expect
                .holds(version_of(connection, &put.key, Phase::Put)?)
            {
                return Err(conflict());
            }
            row.truncate(named);
            let full = connection.execute_kept(UPDATE, row.as_slice());
            (full, Some(Change::Unknown))
        }
    };
    let changed = changed.map_err(engine_stop(Phase::Put))?;
    if changed == 0 {
        // A held row whose version cell is damaged is damage, never a conflict.
        version_of(connection, &put.key, Phase::Put)?;
        return Err(conflict());
    }
    Ok(change)
}

/// The `after` bound of a paged read: the key's bytes, or a zero-length value, since a null matches no row.
fn after_bytes(after: Option<Key>) -> Vec<u8> {
    after.map(|key| key.to_bytes()).unwrap_or_default()
}

/// The continuation form of a paged statement pair where the read continues behind a key of its own kind, and
/// the first form otherwise, so a first page reaches every row of its match, a stored key of any length or
/// class included, and `checked` answers a damaged key as damage.
const fn paged(statements: [&'static str; 2], continued: bool) -> &'static str {
    statements[continued as usize]
}

fn limit(limit: PageLimit) -> i64 {
    i64::try_from(limit.get()).unwrap_or(i64::MAX)
}

impl RecordStore for SqliteStore {
    fn max_version(&self) -> u64 {
        i64::MAX as u64
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        Self::now(self)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let kind = key.kind();
        let bound = params![kind.code(), key.to_bytes()];
        let rows = self.settled().rows(kind, ROW, bound, Wanted::Any)?;
        Ok(rows.into_iter().next())
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.settled()
            .rows(kind, SCAN, params![kind.code()], Wanted::Any)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let kind = RecordKind::Event;
        let bound = params![delivery.to_bytes(), kind.code()];
        let wanted = IndexEntry::Delivery(delivery.clone());
        let rows = self
            .settled()
            .rows(kind, BY_DELIVERY, bound, Wanted::Entry(&wanted))?;
        Ok(rows.into_iter().next())
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let mut inner = self.settled();
        let version = inner
            .idle()?
            .query_row_kept(DATA_VERSION, [], |row| row.get::<_, i64>(0));
        let version = version.map_err(|error| inner.read_error(&error))?;
        if inner.stamp != Some(version) {
            inner.counted.clear();
        }
        let source = source.as_str().as_bytes();
        if !inner.counted.contains_key(source) {
            let bound = params![source, RecordKind::Event.code()];
            let mut times = inner.read(PENDING_TIMES, bound, |row| match row.get_ref(0) {
                Ok(ValueRef::Integer(at)) => Ok(at.cast_unsigned()),
                _ => Err(Bad::Damaged),
            })?;
            times.sort_unstable();
            let total = times.len() as u64;
            let runs = times
                .chunk_by(u64::eq)
                .map(|run| (run[0], run.len() as u64));
            let times = runs.collect();
            inner.stamp = Some(version);
            inner
                .counted
                .insert(source.to_vec(), Counted { times, total });
        }
        let counted = &inner.counted[source];
        let oldest = counted.times.keys().next().copied();
        let summary = usize::try_from(counted.total)
            .ok()
            .and_then(|count| PendingSummary::new(count, oldest.map(Timestamp::from_millis)));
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
        let sql = paged(BY_CORRELATION, !after.is_empty());
        self.settled()
            .rows(kind, sql, bound, Wanted::Entry(&wanted))
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let kind = RecordKind::Wait;
        let after = after_bytes(after.map(Key::Wait));
        let sql = paged(OPEN_WAITS, !after.is_empty());
        let bound = params![task.to_bytes(), kind.code(), after, limit(page)];
        self.settled().rows(
            kind,
            sql,
            bound,
            Wanted::Entry(&IndexEntry::OpenWaitTask(task)),
        )
    }

    fn pending_of(
        &self,
        source: &SourceId,
        after: Option<EventId>,
        page: PageLimit,
    ) -> Result<Vec<PendingEvent>, PortError> {
        let after = after_bytes(after.map(Key::Event));
        let sql = paged(PENDING_OF, !after.is_empty());
        let source = source.as_str().as_bytes();
        let bound = params![source, RecordKind::Event.code(), after, limit(page)];
        self.settled().read(sql, bound, listed)
    }

    /// `entry`'s column and index answer the read, and the primary key answers `IndexEntry::Source`, which has
    /// no column. The cursor compares by kind first: one of an earlier kind takes the first form, with no key
    /// predicate, and one of a later kind fails `?3 <= ?2`.
    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let kind = entry.kind();
        let (after_kind, after_key) = match after {
            Some(key) if key.kind() == kind => (kind.code(), key.to_bytes()),
            Some(key) => (key.kind().code(), Vec::new()),
            None => (kind.code(), Vec::new()),
        };
        let continued = after.is_some_and(|key| key.kind() == kind);
        let (sql, value) = match column(entry) {
            Some((param, value)) => {
                let name = column_name(param);
                let bound = if continued { " AND key > ?4" } else { "" };
                let sql = format!(
                    "SELECT key, version, body FROM main.record INDEXED BY record_{name} WHERE {name} = ?1 \
                     AND kind = ?2 AND ?3 <= ?2{bound} ORDER BY key LIMIT ?5"
                );
                (sql, Some(value))
            }
            None => (paged(SOURCES, continued).to_owned(), None),
        };
        let bound = params![value, kind.code(), after_kind, after_key, limit(page)];
        self.settled().rows(kind, &sql, bound, Wanted::Entry(entry))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        page: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let (wanted, name) = (Wanted::Due(index), column_name(due_column(index)));
        let select = format!("SELECT key, version, body, {name}");
        self.due(index, &select, through, after, page, |row| {
            checked(index.kind(), row, wanted)
        })
    }

    fn takes(&self, kind: RecordKind) -> bool {
        kind.level().get() <= self.form_level()
    }

    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        let bound = params![RecordKind::Task.code(), Key::Task(task).to_bytes()];
        let rows = self.settled().read(TASK_ROW, bound, task_of)?;
        Ok(rows.into_iter().next().map(|(_, row)| row))
    }

    fn due_tasks(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        page: PageLimit,
    ) -> Result<Vec<(Timestamp, TaskRow)>, PortError> {
        index.holds_tasks()?;
        let select = TASK_ROW.split_once(" FROM ").map_or("", |(cells, _)| cells);
        self.due(index, select, through, after, page, |row| {
            let (times, row) = task_of(row)?;
            let at = times[usize::from(index == DueIndex::AtRestartBound)];
            let strays = matches!(&row, TaskRow::Sound(row) if index.time_of(row.record()) != at);
            Ok((at.filter(|_| !strays).ok_or(Bad::Damaged)?, row))
        })
    }

    /// `CommitError::Unavailable` takes precedence over transaction validation when the handle is quarantined.
    /// An invalid transaction, a put that `encode` refuses, or a put whose kind exceeds the handle's form level
    /// yields `CommitError::Invalid`. After these checks, a last reading above `i64::MAX` yields
    /// `CommitError::Unavailable` and leaves the handle's fault state unchanged.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let mut inner = self.raw();
        if inner.fault.is_none() {
            inner.settle();
        }
        if inner.fault.is_some() || inner.holding.is_some() {
            return Err(CommitError::Unavailable);
        }
        if !transaction.is_valid() {
            return Err(CommitError::Invalid);
        }
        let encoded = transaction.puts().iter().map(Encoded::of);
        let encoded = encoded.collect::<Result<Vec<_>, _>>()?;
        let level = inner.meta.level.cast_unsigned();
        let above = |put: &Encoded| put.key.kind().level().get() > level;
        if encoded.iter().any(above) {
            return Err(CommitError::Invalid);
        }
        let mark = i64::try_from(inner.last).map_err(|_| CommitError::Unavailable)?;
        let length = inner.log_length();
        if length >= inner.bound {
            inner.room()?;
        }
        let changes = inner.apply(&transaction, &encoded, mark)?;
        inner.adjust(changes);
        if length >= LONG {
            inner.copy()?;
        }
        Ok(())
    }
}
