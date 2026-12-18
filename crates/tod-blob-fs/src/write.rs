use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, ffi, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{ErrorClass, Failure, Fault, extended_code, settle, write_failure};
use crate::file::{Share, sidecar};
use crate::{Compartment, Durability, FsBlobStore, State};

pub(crate) type SyncLog<'a> = &'a dyn Fn(&File) -> std::io::Result<()>;

/// The probe answers only for a row whose own stored hash is the payload's. Unary `+` disqualifies
/// `+b.hash=?1` as an index lookup constraint.
const PROBE: &str =
    "SELECT b.data=?2 FROM blob a, blob b WHERE a.hash=?1 AND b.id=a.id AND +b.hash=?1;";
/// The stored-hash check protects a row of another hash that the hash index names as the conflict.
const UPSERT: &str = "INSERT INTO blob(hash,data) VALUES(?1,?2) ON CONFLICT(hash) DO UPDATE SET data=?2 WHERE hash=excluded.hash AND data IS NOT excluded.data;";
const BEGIN: &str = "begin the write";
const COMMIT: &str = "commit the payload";
const CHECK: &str = "check the written payload";
const RETIRE: &str = "close a connection left inside its transaction";
const EMPTY: &str = "empty the compartment's log";
const SYNC: &str = "sync the compartment's log";
const COMPARE: &str = "compare the log with the engine's index";
pub(crate) const STEPS: [&str; 3] = [SYNC, EMPTY, COMPARE];
const COPY: &str = "copy the compartment's log";
const FULL: &str = "PRAGMA main.wal_checkpoint(FULL)";
const TRUNCATE: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";
const NOOP: &str = "PRAGMA main.wal_checkpoint(NOOP)";
pub(crate) const THRESHOLD: u64 = 1_000;
pub(crate) const LOG_BOUND: u64 = 1 << 28;
/// Multiplying the frame-count threshold by `SMALLEST_FRAME` gives the byte threshold.
const SMALLEST_FRAME: u64 = 536;
const PAUSE: Duration = Duration::from_millis(1);
const UNCOUNTED: (i64, i64, i64) = (1, -1, -1);
const NO_CHECKPOINT_ON_CLOSE: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const PIECE: usize = 1 << 20;

impl FsBlobStore {
    pub(crate) fn put_bytes(
        &self,
        compartment: CompartmentId,
        bytes: &[u8],
    ) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        self.put_rows(compartment, &[(hash, bytes)]).map(|()| hash)
    }

    pub(crate) fn put_batch_bytes(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        if payloads.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(fault) = self.lock().fault {
            return Err(quarantined(fault));
        }
        let rows: Vec<(ContentHash, &[u8])> = payloads
            .iter()
            .map(|bytes| (ContentHash::of(bytes), *bytes))
            .collect();
        self.put_rows(compartment, &rows)?;
        Ok(rows.into_iter().map(|(hash, _)| hash).collect())
    }

    /// The write path of `put` and of a batch: the rows that the probe finds unstored go into one transaction
    /// with one commit, and each failure takes the class, quarantine and fault of its step.
    fn put_rows(
        &self,
        compartment: CompartmentId,
        rows: &[(ContentHash, &[u8])],
    ) -> Result<(), PortError> {
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(quarantined(fault));
        }
        let mut written = self.write(&mut state, compartment, rows);
        if let Err(failure) = &mut written
            && retire(&mut state, compartment)
        {
            failure.fault.get_or_insert(Fault::other(RETIRE));
        }
        settle(&mut state, written)
    }

    fn write(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        rows: &[(ContentHash, &[u8])],
    ) -> Result<(), Failure> {
        let (threshold, bound) = (state.threshold, state.bound);
        if self.opened(state, compartment)?.is_none() {
            self.build(compartment)?;
        }
        let entry = self
            .opened(state, compartment)?
            .ok_or_else(|| Fault::other("find the built compartment's file").usable())?;
        if !entry.synced {
            self.sync_root()
                .map_err(|fault| fault.quarantine(PortErrorKind::Unavailable))?;
            if self.durability == Durability::Full && !entry.used {
                self.first_use(entry, compartment, &File::sync_all)?;
            }
            entry.synced = true;
        }
        let connection = &entry.connection;
        let mut unstored = Vec::new();
        for row @ (hash, bytes) in rows {
            let held = holds(connection, hash, bytes)
                .map_err(|error| write_failure("probe for the payload", &error, true))?;
            if !held {
                unstored.push(row);
            }
        }
        if unstored.is_empty() {
            return Ok(());
        }
        let length = fs::symlink_metadata(sidecar(&self.path(compartment), "-wal"))
            .map_or(0, |found| found.len());
        if length >= bound {
            match pass(&mut entry.connection, TRUNCATE, true) {
                Ok(Pass::Whole(..)) => {}
                Ok(Pass::Held) => return Err(busy(COPY).usable()),
                Err(error) if busy_class(&error) => {
                    return Err(Fault::engine(COPY, &error).usable());
                }
                Err(error) => {
                    return Err(failed(
                        &entry.connection,
                        &error,
                        PortErrorKind::Unavailable,
                    ));
                }
            }
        }
        let connection = &entry.connection;
        let guard = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
            .map_err(|error| write_failure(BEGIN, &error, true))?;
        if connection.is_autocommit() {
            return Err(Fault::other(BEGIN).quarantine(PortErrorKind::Unavailable));
        }
        for (hash, bytes) in &unstored {
            guard
                .execute(UPSERT, params![&hash.as_bytes()[..], bytes])
                .map_err(|error| write_failure("write the payload", &error, false))?;
            check(holds(connection, hash, bytes))?;
        }
        // A row's write can change another row of the call through a trigger.
        if let ([_, _, ..], Some(last)) = (rows, unstored.last()) {
            let mut probe = connection
                .prepare(PROBE)
                .map_err(|error| write_failure(CHECK, &error, false))?;
            for row @ (hash, bytes) in rows {
                if !std::ptr::eq(row, *last) {
                    check(probed(&mut probe, hash, bytes))?;
                }
            }
        }
        connection.execute_batch("COMMIT").map_err(|error| {
            Fault::engine(COMMIT, &error).quarantine(PortErrorKind::OutcomeUnknown)
        })?;
        if !connection.is_autocommit() {
            return Err(Fault::other(COMMIT).quarantine(PortErrorKind::OutcomeUnknown));
        }
        drop(guard);
        let payload = unstored.iter().fold(0_u64, |sum, (_, bytes)| {
            sum.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
        });
        if length.saturating_add(payload) >= threshold.saturating_mul(SMALLEST_FRAME) {
            let connection = &mut entry.connection;
            let copied = copy(connection, threshold);
            copied.map_err(|error| failed(connection, &error, PortErrorKind::OutcomeUnknown))?;
        }
        Ok(())
    }

    pub(crate) fn first_use(
        &self,
        entry: &mut Compartment,
        compartment: CompartmentId,
        sync: SyncLog<'_>,
    ) -> Result<(), Failure> {
        let failed =
            |error: std::io::Error| Fault::io(SYNC, &error).quarantine(PortErrorKind::Unavailable);
        let path = sidecar(&self.path(compartment), "-wal");
        let log = File::options().read(true).write(true).open(path);
        let log = log.map_err(failed)?;
        let held = log.read_at(&mut [0; 1], 0).map_err(failed)? > 0;
        let step = if held {
            rewrite(&entry.connection, &log, entry.share.as_ref(), sync, failed)
                .and_then(|()| empty(&mut entry.connection))
        } else {
            Ok(())
        };
        let step = step.and_then(|()| sync(&log).map_err(failed));
        if held && step.as_ref().is_err_and(|failure| failure.fault.is_some()) {
            drop(entry.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        }
        step?;
        if let Some(close) = entry.close {
            let connection = &entry.connection;
            let restored = connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, close);
            restored.map_err(|error| write_failure(EMPTY, &error, false))?;
        }
        entry.used = true;
        Ok(())
    }
}

/// Whether the file holds a row of `hash` whose bytes equal `bytes`.
fn holds(
    connection: &rusqlite::Connection,
    hash: &ContentHash,
    bytes: &[u8],
) -> rusqlite::Result<bool> {
    connection
        .prepare(PROBE)
        .and_then(|mut probe| probed(&mut probe, hash, bytes))
}

fn probed(
    probe: &mut rusqlite::Statement<'_>,
    hash: &ContentHash,
    bytes: &[u8],
) -> rusqlite::Result<bool> {
    probe
        .query_row(params![&hash.as_bytes()[..], bytes], |row| {
            row.get::<_, Option<bool>>(0)
        })
        .optional()
        .map(|found| found == Some(Some(true)))
}

/// A probe that finds the row missing or unequal fails at `CHECK` and quarantines the handle.
fn check(held: rusqlite::Result<bool>) -> Result<(), Failure> {
    if held.map_err(|error| write_failure(CHECK, &error, false))? {
        Ok(())
    } else {
        Err(Fault::other(CHECK).quarantine(PortErrorKind::Unavailable))
    }
}

pub(crate) fn quarantined(fault: Fault) -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        &format!("the handle is quarantined by its first fault: {fault}"),
    )
}

fn copy(connection: &mut Connection, threshold: u64) -> rusqlite::Result<()> {
    let copied = match answer(connection, NOOP) {
        Ok((0, frames, mark)) if due(frames, mark, threshold) => {
            pass(connection, FULL, false).map(drop)
        }
        reading => reading.map(drop),
    };
    copied.or_else(|error| {
        if busy_class(&error) {
            Ok(())
        } else {
            Err(error)
        }
    })
}

fn busy_class(error: &rusqlite::Error) -> bool {
    ErrorClass::of_code(extended_code(error)) == ErrorClass::Busy
}

enum Pass {
    Whole(i64, i64),
    Held,
}

/// A non-busy `statement` error takes precedence over an error restoring or reading back the busy timeout.
fn pass(connection: &mut Connection, statement: &str, patient: bool) -> rusqlite::Result<Pass> {
    let wait = timeout(connection)?;
    let began = Instant::now();
    let interrupt = connection.get_interrupt_handle();
    let handler = move |_| {
        if patient && began.elapsed() < wait {
            thread::sleep(PAUSE);
            return true;
        }
        interrupt.interrupt();
        false
    };
    let installed = connection.busy_handler(Some(handler));
    let answered = installed.and_then(|()| {
        loop {
            match answer(connection, statement) {
                Ok((0, log, copied)) => break Ok(Pass::Whole(log, copied)),
                Ok(UNCOUNTED) if patient => {
                    thread::sleep(PAUSE.min(wait.saturating_sub(began.elapsed())));
                    if began.elapsed() >= wait {
                        break Ok(Pass::Held);
                    }
                }
                Ok(_) => break Ok(Pass::Held),
                Err(error)
                    if matches!(
                        extended_code(&error) & 0xff,
                        ffi::SQLITE_BUSY | ffi::SQLITE_INTERRUPT
                    ) =>
                {
                    break Ok(Pass::Held);
                }
                Err(error) => break Err(error),
            }
        }
    });
    let restored = connection
        .busy_timeout(wait)
        .and_then(|()| timeout(connection));
    match answered {
        Err(error) if !busy_class(&error) => Err(error),
        answered => restored.and(answered),
    }
}

fn answer(connection: &Connection, statement: &str) -> rusqlite::Result<(i64, i64, i64)> {
    connection.query_one(statement, [], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
}

/// A `-1` in `frames` or `mark` denotes a missing count and suppresses the pass; masking it would yield
/// `u32::MAX`.
pub(crate) fn due(frames: i64, mark: i64, threshold: u64) -> bool {
    let count = |count: i64| (count != -1).then_some(count.cast_unsigned() & u64::from(u32::MAX));
    let counts = count(frames).zip(count(mark));
    counts.is_some_and(|(log, copied)| log >= threshold && log > copied)
}

fn timeout(connection: &Connection) -> rusqlite::Result<Duration> {
    let millis: u32 = connection.query_one("PRAGMA busy_timeout", [], |row| row.get(0))?;
    Ok(Duration::from_millis(millis.into()))
}

fn failed(connection: &Connection, error: &rusqlite::Error, kind: PortErrorKind) -> Failure {
    drop(connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
    Fault::engine(COPY, error).quarantine(kind)
}

const fn busy(step: &'static str) -> Fault {
    Fault {
        step,
        class: ErrorClass::Busy,
        code: ffi::SQLITE_BUSY,
    }
}

/// A write of the same bytes marks the log's pages dirty, so the sync writes the pages that an earlier failed
/// sync left clean. The write lock keeps a writer or a peer's checkpoint from starting the log again under the
/// write. `end` covers the log's 32-byte header and `frames` frames of a 24-byte header and one page each.
/// A peer's truncating checkpoint can shorten the log after `rewrite` reads `frames` and before it acquires
/// the write lock, so the write clamps `end` to `found.len()`, the log's length under the lock.
fn rewrite(
    connection: &Connection,
    log: &File,
    share: Option<&Share>,
    sync: SyncLog<'_>,
    failed: impl Fn(std::io::Error) -> Failure,
) -> Result<(), Failure> {
    let engine = |error: rusqlite::Error| {
        if busy_class(&error) {
            drop(connection.release_memory());
        }
        write_failure(EMPTY, &error, true)
    };
    let page: u32 = connection
        .query_one("PRAGMA main.page_size", [], |row| row.get(0))
        .map_err(engine)?;
    connection
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(engine)?;
    if connection.is_autocommit() {
        return Err(Fault::other(EMPTY).quarantine(PortErrorKind::Unavailable));
    }
    let compared = compare(log, share, u64::from(page) + 24, sync, failed);
    let rolled = connection.execute_batch("ROLLBACK").map_err(engine);
    compared.and(rolled)
}

fn compare(
    log: &File,
    share: Option<&Share>,
    frame: u64,
    sync: SyncLog<'_>,
    failed: impl Fn(std::io::Error) -> Failure,
) -> Result<(), Failure> {
    let refused = || Fault::other(COMPARE).quarantine(PortErrorKind::Unavailable);
    let index = share.and_then(Share::header).ok_or_else(refused)?;
    let word = |at: usize| u32::from_ne_bytes([index[at], index[at + 1], index[at + 2], index[at + 3]]);
    let (frames, copied) = (word(16), word(96));
    if index[..48] != index[48..96] {
        return Err(refused());
    }
    if frames == 0 {
        return Ok(());
    }
    let end = u64::from(frames) * frame + 32;
    if copied > frames || log.metadata().map_err(&failed)?.len() < end {
        return Err(refused());
    }
    let mut head = [0; 32];
    log.read_exact_at(&mut head, 0).map_err(&failed)?;
    if head[16..24] != index[32..40] {
        return Err(refused());
    }
    log.write_all_at(&head, 0).map_err(&failed)?;
    let big = head[3] & 1 == 1;
    let mut sum = summed(big, &head[..24], (0, 0));
    let whole = usize::try_from(frame).map_err(|_| refused())?;
    let mut buffer = vec![0; (PIECE / whole).max(1) * whole];
    let mut at = 32;
    while at < end {
        let left = usize::try_from(end - at).map_or(buffer.len(), |left| left.min(buffer.len()));
        let piece = &mut buffer[..left];
        log.read_exact_at(piece, at).map_err(&failed)?;
        for frame in piece.chunks(whole) {
            sum = summed(big, &frame[24..], summed(big, &frame[..8], sum));
        }
        log.write_all_at(piece, at).map_err(&failed)?;
        at += u64::try_from(left).map_err(|_| refused())?;
    }
    if sum != (word(24), word(28)) {
        return Err(refused());
    }
    sync(log).map_err(failed)
}

fn summed(big: bool, bytes: &[u8], (mut first, mut second): (u32, u32)) -> (u32, u32) {
    let word = |bytes: &[u8]| {
        let bytes = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if big { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) }
    };
    for pair in bytes.as_chunks::<8>().0 {
        first = first.wrapping_add(word(&pair[..4])).wrapping_add(second);
        second = second.wrapping_add(word(&pair[4..])).wrapping_add(first);
    }
    (first, second)
}

/// `(0, 0, 0)` confirms that the checkpoint truncated the WAL.
fn empty(connection: &mut Connection) -> Result<(), Failure> {
    let passed = pass(connection, TRUNCATE, true);
    let released = || {
        connection
            .release_memory()
            .map_err(|error| Fault::engine(EMPTY, &error).quarantine(PortErrorKind::Unavailable))
    };
    match passed {
        Ok(Pass::Whole(0, 0)) => released(),
        Ok(Pass::Whole(..)) => Err(Fault::other(EMPTY).quarantine(PortErrorKind::Unavailable)),
        Ok(Pass::Held) => released().and(Err(busy(EMPTY).usable())),
        Err(error) if busy_class(&error) => released().and(Err(write_failure(EMPTY, &error, true))),
        Err(error) => Err(write_failure(EMPTY, &error, true)),
    }
}

fn retire(state: &mut State, compartment: CompartmentId) -> bool {
    let Some(entry) = state.open.get(&compartment) else {
        return false;
    };
    if !entry.connection.is_autocommit() {
        let _ = entry.connection.execute_batch("ROLLBACK");
    }
    let stuck = !entry.connection.is_autocommit();
    if stuck {
        state.open.remove(&compartment);
    }
    stuck
}
