use std::borrow::Borrow;
use std::fs::File;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, ffi, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{ErrorClass, Failure, Fault, extended_code, settle, write_failure};
use crate::file::{log_entry, sidecar};
use crate::root::SyncDir;
use crate::slices::{AGAIN, LONG};
use crate::{Compartment, Durability, FsBlobStore, State};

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
const LOG_SYNC: &str = "sync the compartment's log";
const COMPARE: &str = "compare the log with the engine's index";
const FIRST_BLOCK: &str = "find the log's first block as it was written";
const BEHIND: &str = "find no whole commit behind a frame that fails";
pub(crate) const FIRST_USE: [&str; 5] = [EMPTY, LOG_SYNC, COMPARE, FIRST_BLOCK, BEHIND];
const NOT_AS_WRITTEN: &str = "the first block of this compartment's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root";
const LATER_COMMIT: &str = "whole commits stand in this compartment's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root";
pub(crate) const COPY: &str = "copy the compartment's log";
pub(crate) const FULL: &str = "PRAGMA main.wal_checkpoint(FULL)";
const TRUNCATE: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";
const NOOP: &str = "PRAGMA main.wal_checkpoint(NOOP)";
/// A handle's starting threshold: 1,000 frames of 1,024-byte pages, 1,024,000 bytes counted in pages.
pub(crate) const THRESHOLD: u64 = 1_000;
/// `PUT_OFF` limits how long `copy` can defer a due pass after the handle's `noted` instant.
const PUT_OFF: Duration = Duration::from_millis(250);
/// The page size in whose frames a handle counts its threshold.
const THRESHOLD_PAGE: u64 = 1_024;
/// When `bound == LOG_BOUND`, a put uses a log-length cutoff of 256 MiB if `catching_up` is `false` and 448 MiB if
/// `catching_up` is `true`.
pub(crate) const LOG_BOUND: u64 = 1 << 28;
/// Multiplying the handle's threshold by `SMALLEST_FRAME` gives the byte gate of the reading behind a commit; at the
/// starting threshold a log that holds a compartment's `pass_at` frames is longer than the gate at every page size the
/// engine takes, so the first put that reads the log's length after the crossing opens the gate.
pub(crate) const SMALLEST_FRAME: u64 = 536;
const PAUSE: Duration = Duration::from_millis(1);

pub(crate) fn poll(connection: &mut Connection, wait: Duration) -> rusqlite::Result<()> {
    let mut began = Instant::now();
    connection.busy_handler(Some(move |count| {
        if count == 0 {
            began = Instant::now();
        }
        let waiting = began.elapsed() < wait;
        if waiting {
            thread::sleep(PAUSE);
        }
        waiting
    }))
}

const UNCOUNTED: (i64, i64, i64) = (1, -1, -1);
pub(crate) const NO_CHECKPOINT_ON_CLOSE: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const PIECE: usize = 1 << 20;
const ZERO_RUN: usize = PIECE / 4_096;

impl FsBlobStore {
    pub(crate) fn put_bytes(
        &self,
        compartment: CompartmentId,
        bytes: &[u8],
    ) -> Result<ContentHash, PortError> {
        self.puts.fetch_add(1, Ordering::Relaxed);
        let hash = ContentHash::of(bytes);
        self.put_rows(compartment, &[(hash, bytes)]).map(|()| hash)
    }

    pub(crate) fn put_batch_bytes(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        self.puts.fetch_add(1, Ordering::Relaxed);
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
        if state.holding.is_some() {
            let detail = "a held store puts nothing ahead of its release";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        let written = self.write(&mut state, compartment, rows);
        finish(&mut state, compartment, written)
    }

    fn write(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        rows: &[(ContentHash, &[u8])],
    ) -> Result<(), Failure> {
        let (threshold, bound, noted) = (state.threshold, state.bound, state.noted);
        if self.opened(state, compartment)?.is_none() {
            self.build(compartment)?;
            self.opened(state, compartment)?;
        }
        let (open, pass_held) = (&mut state.open, &mut state.pass_held);
        let entry = open
            .get_mut(&compartment)
            .ok_or_else(|| Fault::other("find the built compartment's file").usable())?;
        if !entry.synced {
            self.sync_root()
                .map_err(|fault| fault.quarantine(PortErrorKind::Unavailable))?;
            if self.durability == Durability::Full && !entry.used {
                self.first_use(compartment, entry, &self.sync)?;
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
        let length = entry.share.as_ref().map_or(0, |share| share.log_length());
        let cut = bound + u64::from(entry.catching_up) * (bound / 4 * 3);
        if length >= cut {
            entry.named = None;
            entry.settled(PortErrorKind::Unavailable)?;
            match pass(&mut entry.connection, TRUNCATE, true, entry.wait) {
                Ok(Pass::Whole(..)) => entry.catching_up = false,
                Ok(Pass::Held) => {
                    pass_held.insert(compartment);
                    return Err(busy(COPY).usable());
                }
                Err(error) if busy_class(&error) => {
                    pass_held.insert(compartment);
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
                .prepare_cached(UPSERT)
                .and_then(|mut upsert| upsert.execute(params![&hash.as_bytes()[..], bytes]))
                .map_err(|error| write_failure("write the payload", &error, false))?;
            check(holds(connection, hash, bytes))?;
        }
        // A row's write can change another row of the call through a trigger.
        if let ([_, _, ..], Some(last)) = (rows, unstored.last()) {
            let mut probe = connection
                .prepare_cached(PROBE)
                .map_err(|error| write_failure(CHECK, &error, false))?;
            for row @ (hash, bytes) in rows {
                if !std::ptr::eq(row, *last) {
                    check(probed(&mut probe, hash, bytes))?;
                }
            }
        }
        self.intact(entry)?;
        connection.execute_batch("COMMIT").map_err(|error| {
            Fault::engine(COMMIT, &error).quarantine(PortErrorKind::OutcomeUnknown)
        })?;
        if !connection.is_autocommit() {
            return Err(Fault::other(COMMIT).quarantine(PortErrorKind::OutcomeUnknown));
        }
        drop(guard);
        pass_held.remove(&compartment);
        let payload = unstored.iter().fold(0_u64, |sum, (_, bytes)| {
            sum.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
        });
        let ended = entry.slices.is_some();
        if (ended && self.slice(entry)?) || self.pieces_left(entry) {
            return Ok(());
        }
        let full = self.durability == Durability::Full;
        let standing = if length < cut { length } else { 0 };
        let half = full && standing >= bound.div_ceil(2);
        let statement = if half { TRUNCATE } else { FULL };
        if ended || length.saturating_add(payload) >= threshold.saturating_mul(SMALLEST_FRAME) {
            let pass_at = if ended { 0 } else { entry.pass_at(threshold) };
            let long = full.then_some(if ended { AGAIN } else { LONG });
            let age = |at| (self.clock)().saturating_duration_since(at);
            let put_off = || !ended && !half && noted.is_some_and(|at| age(at) < PUT_OFF);
            let long_due = |entry: &mut Compartment, long| {
                let (connection, own) = (&mut entry.connection, entry.wait);
                copy(connection, pass_at, long, statement, own, put_off)
                    .map_err(|error| failed(connection, &error, PortErrorKind::OutcomeUnknown))
            };
            if long_due(entry, long)? && !self.copy_unsynced(entry)? {
                long_due(entry, None)?;
            }
            if entry.catching_up && entry.slices.is_none() {
                let counts = answer(&entry.connection, NOOP);
                entry.catching_up = !matches!(counts, Ok((0, log, mark)) if log == mark);
            }
        }
        Ok(())
    }

    pub(crate) fn first_use(
        &self,
        compartment: CompartmentId,
        entry: &mut Compartment,
        sync: &dyn Fn(&File) -> std::io::Result<()>,
    ) -> Result<(), Failure> {
        let failed = |error: std::io::Error| {
            Fault::io(LOG_SYNC, &error).quarantine(PortErrorKind::Unavailable)
        };
        let path = self.path(compartment);
        let log = log_entry(&sidecar(&path, "-wal"), |path| {
            File::options().read(true).write(true).open(path)
        })?;
        let log = log.map_err(failed)?;
        let held = log.read_at(&mut [0; 1], 0).map_err(failed)? > 0;
        let index = Compartment::unmarked;
        let step = if held {
            let ahead = index(entry);
            if !matches!(ahead, Ok(Some(_))) {
                entry.hold();
            }
            let again = |ahead: Option<[u8; 100]>| {
                let header = ahead.and_then(|_| entry.header())?;
                header.first_chunk().copied()
            };
            ahead
                .and_then(|ahead| {
                    rewrite(&entry.connection, &log, || again(ahead), Some(sync), failed)
                })
                .and_then(|uncopied| match index(entry)? {
                    None => Err(busy(EMPTY).usable()),
                    Some(_) if uncopied < LONG => {
                        empty(&mut entry.connection, entry.wait).map(|()| false)
                    }
                    Some(_) if entry.connection.is_autocommit() => Ok(true),
                    Some(_) => {
                        let mut locked = busy(EMPTY);
                        locked.code = ffi::SQLITE_LOCKED;
                        Err(locked.usable())
                    }
                })
        } else {
            Ok(false)
        };
        let step = step.and_then(|long| sync(&log).map(|()| long).map_err(failed));
        if held && step.is_err() && !matches!(index(entry), Ok(Some(_))) {
            entry.hold();
        }
        if held && step.as_ref().is_err_and(|failure| failure.fault.is_some()) {
            drop(entry.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        }
        let long = step?;
        if let Some(close) = entry.close {
            let restored = entry
                .connection
                .set_db_config(NO_CHECKPOINT_ON_CLOSE, close);
            restored.map_err(|error| write_failure(EMPTY, &error, false))?;
        }
        entry.catching_up = long;
        entry.used = true;
        Ok(())
    }

    /// `compare_held` makes the comparison of `first_use` read-only and leaves the first use owed.
    pub(crate) fn compare_held(
        &self,
        compartment: CompartmentId,
        entry: &Compartment,
    ) -> Result<(), Failure> {
        let failed = |error| Fault::io(LOG_SYNC, &error).quarantine(PortErrorKind::Unavailable);
        let path = self.path(compartment);
        let log = log_entry(&sidecar(&path, "-wal"), |path| File::open(path))?.map_err(failed)?;
        if log.read_at(&mut [0; 1], 0).map_err(failed)? == 0 {
            return (self.sync)(&log).map_err(failed);
        }
        let ahead = entry.unmarked()?;
        let again = || ahead.and_then(|_| entry.header())?.first_chunk().copied();
        let step = rewrite(&entry.connection, &log, again, None, failed);
        let step = step.and_then(|_| entry.unmarked()?.ok_or_else(|| busy(EMPTY).usable()));
        if step.as_ref().is_err_and(|failure| failure.fault.is_some()) {
            drop(entry.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        }
        step.map(drop)
    }
}

impl Compartment {
    /// The frame count from which the handle's pass on this compartment is due, as [`pass_at`] gives it for
    /// the file's page size.
    pub(crate) const fn pass_at(&self, threshold: u64) -> u64 {
        pass_at(threshold, self.page)
    }

    fn unmarked(&self) -> Result<Option<[u8; 100]>, Failure> {
        match self.header() {
            Some(index) if index[132..] != [0; 4] => Err(busy(EMPTY).usable()),
            index => Ok(index.and_then(|index| index.first_chunk().copied())),
        }
    }

    fn hold(&mut self) {
        let setting = self.connection.db_config(NO_CHECKPOINT_ON_CLOSE);
        self.close = self.close.or(setting.ok());
        drop(self.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
    }
}

/// The bytes of `threshold` frames of 1,024-byte pages counted in pages of `page` bytes, rounded down.
pub(crate) const fn pass_at(threshold: u64, page: u64) -> u64 {
    threshold.saturating_mul(THRESHOLD_PAGE) / page
}

/// Whether the file holds a row of `hash` whose bytes equal `bytes`.
fn holds(
    connection: &rusqlite::Connection,
    hash: &ContentHash,
    bytes: &[u8],
) -> rusqlite::Result<bool> {
    connection
        .prepare_cached(PROBE)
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

/// `pass_at` counts frames of the file's own pages, the value [`Compartment::pass_at`] gives.
fn copy(
    connection: &mut Connection,
    pass_at: u64,
    long: Option<i64>,
    statement: &str,
    own: Option<Duration>,
    put_off: impl FnOnce() -> bool,
) -> rusqlite::Result<bool> {
    let copied = match answer(connection, NOOP) {
        Ok((0, frames, mark)) if due(frames, mark, pass_at) && !put_off() => {
            if long.is_some_and(|long| frames - mark >= long) {
                return Ok(true);
            }
            pass(connection, statement, false, own).map(drop)
        }
        reading => reading.map(drop),
    };
    copied.map(|()| false).or_else(|error| {
        if busy_class(&error) {
            Ok(false)
        } else {
            Err(error)
        }
    })
}

/// `is_long` treats the log as long when `answer(connection, NOOP)` returns an error or a nonzero status.
pub(crate) fn is_long(connection: &Connection) -> bool {
    !matches!(answer(connection, NOOP), Ok((0, frames, mark)) if frames - mark < LONG)
}

pub(crate) fn busy_class(error: &rusqlite::Error) -> bool {
    ErrorClass::of_code(extended_code(error)) == ErrorClass::Busy
}

pub(crate) enum Pass {
    Whole(i64, i64),
    Held,
}

/// A non-busy `statement` error takes precedence over an error restoring or reading back the busy timeout.
pub(crate) fn pass(
    connection: &mut Connection,
    statement: &str,
    patient: bool,
    own: Option<Duration>,
) -> rusqlite::Result<Pass> {
    let read = timeout(connection)?;
    let wait = own.unwrap_or(read);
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
    let restored = match own {
        Some(wait) => poll(connection, wait),
        None => connection.busy_timeout(read),
    };
    let restored = restored.and_then(|()| timeout(connection));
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

/// At `status == 0`, `counted` treats `frames == -1` as a missing count; masking that sentinel would yield
/// `u32::MAX`.
pub(crate) fn counted((status, frames, _): (i64, i64, i64)) -> Option<u64> {
    (status == 0 && frames != -1).then_some(frames.cast_unsigned() & u64::from(u32::MAX))
}

/// A `-1` in `frames` or `mark` denotes a missing count and suppresses the pass; masking it would yield
/// `u32::MAX`.
pub(crate) fn due(frames: i64, mark: i64, threshold: u64) -> bool {
    let counts = counted((0, frames, 0)).zip(counted((0, mark, 0)));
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
/// write.
fn rewrite(
    connection: &Connection,
    log: &File,
    index: impl FnOnce() -> Option<[u8; 100]>,
    back: Option<SyncDir<'_>>,
    failed: impl Fn(std::io::Error) -> Failure,
) -> Result<i64, Failure> {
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
    let index = index();
    let uncopied = index.map_or(0, |index| {
        let count = |at: usize| i64::from(u32::from_ne_bytes(index.as_chunks().0[at / 4]));
        count(16) - count(96)
    });
    let written = match back {
        Some(sync) => compare(log, index, page, sync, &failed),
        None => prefix(log, index, page, |_, _| Ok(()), &failed).map(drop),
    };
    let rolled = connection.execute_batch("ROLLBACK").map_err(engine);
    written.and(rolled).map(|()| uncopied)
}

/// `compare` refuses at `COMPARE` where `index` is `None`, the index header's two copies differ, its `isInit` byte
/// is 0, or its checksum over its first 40 bytes in the host's byte order differs from its stored checksum, and, at an admitted frame count
/// above 0, where the copied count exceeds the admitted frame count, the log is shorter than its admitted frames,
/// the log and index headers have different salts, `whole_header` rejects the log header, or the running checksum
/// over the admitted frames differs from `aFrameCksum`, and, at an admitted frame count of 0, where the log holds
/// at least 32 bytes and `whole_header` rejects its first 32. `compare` writes each piece from the buffer it
/// checksummed and calls `sync` after verifying `aFrameCksum`.
/// Where `later_commit` returns true, `compare` returns the detail `LATER_COMMIT` and a fault at `BEHIND` ahead of
/// `write_all_at`. After `whole_header` accepts `head`, `compare` returns `Ok(())` before `later_commit` if
/// `admitted == 0` and either `same_salts` is false or `magic` differs from `0x377f_0682`.
/// For any `admitted` value, `compare` checks `not_as_written` after validating `head` and before `later_commit`.
pub(crate) fn compare<L: Log + Borrow<File>>(
    log: &L,
    index: Option<[u8; 100]>,
    page: u32,
    sync: &dyn Fn(&File) -> std::io::Result<()>,
    failed: impl Fn(std::io::Error) -> Failure,
) -> Result<(), Failure> {
    let back = |bytes: &[u8], at| log.write_all_at(bytes, at);
    if prefix(log, index, page, back, &failed)? {
        sync(log.borrow()).map_err(failed)?;
    }
    Ok(())
}

fn prefix<L: Log + Borrow<File>>(
    log: &L,
    index: Option<[u8; 100]>,
    page: u32,
    back: impl Fn(&[u8], u64) -> std::io::Result<()>,
    failed: impl Fn(std::io::Error) -> Failure,
) -> Result<bool, Failure> {
    let refused = || Fault::other(COMPARE).quarantine(PortErrorKind::Unavailable);
    let index = index.ok_or_else(refused)?;
    let word =
        |at: usize| u32::from_ne_bytes([index[at], index[at + 1], index[at + 2], index[at + 3]]);
    let (admitted, copied, salts) = (word(16), word(96), &index[32..40]);
    let (frame_cksum, header_cksum) = ((word(24), word(28)), (word(40), word(44)));
    if index[..48] != index[48..96]
        || index[12] == 0
        || checksum(cfg!(target_endian = "big"), (0, 0), &index[..40]) != header_cksum
    {
        return Err(refused());
    }
    let frame = page as usize + 24;
    let end = u64::from(admitted) * frame as u64 + 32;
    let length = log.borrow().metadata().map_err(&failed)?.len();
    let walked = |head: &[u8; 32], sum| {
        if later_commit(log, end..length, frame, head, sum).map_err(&failed)? {
            return Err(Failure {
                error: PortError::new(PortErrorKind::Unavailable, LATER_COMMIT),
                fault: Some(Fault::other(BEHIND)),
            });
        }
        Ok(())
    };
    if admitted == 0 && length < 32 {
        return Ok(false);
    }
    if admitted > 0 && (copied > admitted || length < end) {
        return Err(refused());
    }
    let mut head = [0; 32];
    log.read_exact_at(&mut head, 0).map_err(&failed)?;
    if !whole_header(&head) || (admitted > 0 && head[16..24] != *salts) {
        return Err(refused());
    }
    if not_as_written(log, end..length, frame, &head).map_err(&failed)? {
        return Err(Failure {
            error: PortError::new(PortErrorKind::Unavailable, NOT_AS_WRITTEN),
            fault: Some(Fault::other(FIRST_BLOCK)),
        });
    }
    if admitted == 0 {
        // Recovery ignores an unrecognized WAL magic and leaves the index salts at zero. An all-zero header therefore
        // satisfies `same_salts`; checking `magic` avoids scanning a potentially large sparse log.
        let same_salts = head[16..24] == *salts;
        let magic = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) & !1;
        if !same_salts || magic != 0x377f_0682 {
            return Ok(false);
        }
        let sum = checksum(head[3] & 1 == 1, (0, 0), &head[..24]);
        return walked(&head, sum).map(|()| false);
    }
    walked(&head, frame_cksum)?;
    back(&head, 0).map_err(&failed)?;
    let big = head[3] & 1 == 1;
    let mut sum = checksum(big, (0, 0), &head[..24]);
    let piece = PIECE / frame * frame;
    let mut buffer = vec![0; piece];
    for at in (32..end).step_by(piece) {
        let left = usize::try_from(end - at).map_or(piece, |left| left.min(piece));
        let read = &mut buffer[..left];
        log.read_exact_at(read, at).map_err(&failed)?;
        for frame in read.chunks_exact(frame) {
            sum = frame_sum(big, sum, frame);
        }
        back(read, at).map_err(&failed)?;
    }
    if sum != frame_cksum {
        return Err(refused());
    }
    Ok(true)
}

enum OnMark {
    Ignore,
    OwnCommit,
    LaterCommit,
}

/// `later_commit` judges the whole frames of `behind` and returns true when a chained frame has a nonzero commit mark
/// in bytes 4 through 7 after the most recent failing frame's own commit has ended. That commit ends at the failing
/// frame where it holds a mark, and otherwise at the first chained mark behind it.
///
/// `behind` starts at a frame boundary after the admitted frames, and `frame` is the page size plus 24 header bytes.
/// `sum` is the running checksum of the last admitted frame, or the log header's own at an admitted count of 0.
///
/// A frame chains where its page number is above 0, it holds the log header's salts and its stored checksum equals one
/// of three seeds continued over it. The third seed chains a frame behind two adjacent frames with damaged stored
/// checksums.
///
/// After a zero piece, `later_commit` resumes at the offset returned by `next_piece` and can skip whole pieces within a
/// file-system-reported hole.
///
/// See `docs/decisions/588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md` and
/// `docs/decisions/657-an-open-of-each-store-passes-a-hole-of-its-log-by-the-file-s.md`.
pub(crate) fn later_commit(
    log: &impl Log,
    behind: Range<u64>,
    frame: usize,
    head: &[u8; 32],
    sum: (u32, u32),
) -> std::io::Result<bool> {
    let big = head[3] & 1 == 1;
    let word = |at: &[u8]| u32::from_be_bytes([at[0], at[1], at[2], at[3]]);
    let piece = PIECE / frame * frame;
    let mut buffer = vec![0; piece];
    let mut held = [sum; 3];
    let mut on_mark = OnMark::Ignore;
    let (blank, mut at) = (vec![0; piece], behind.start);
    while at + frame as u64 <= behind.end {
        let left = usize::try_from(behind.end - at).map_or(piece, |left| left.min(piece));
        let read = &mut buffer[..left / frame * frame];
        log.read_exact_at(read, at)?;
        for frame in read.chunks_exact(frame) {
            let sums = if held == [held[0]; 3] {
                [frame_sum(big, held[0], frame); 3]
            } else {
                held.map(|sum| frame_sum(big, sum, frame))
            };
            let mark = word(&frame[4..]) > 0;
            let stored = (word(&frame[16..]), word(&frame[20..]));
            if word(frame) == 0 || frame[8..16] != head[16..24] || !sums.contains(&stored) {
                held = [stored, sums[0], sums[1]];
                on_mark = if mark {
                    OnMark::LaterCommit
                } else {
                    OnMark::OwnCommit
                };
                continue;
            }
            held = [stored; 3];
            match on_mark {
                OnMark::OwnCommit if mark => on_mark = OnMark::LaterCommit,
                OnMark::LaterCommit if mark => return Ok(true),
                _ => {}
            }
        }
        at += piece as u64;
        if piece / frame >= 3 && *read == blank[..read.len()] {
            at = next_piece(log, at, behind.end, piece as u64);
        }
    }
    Ok(false)
}

fn frame_sum(big: bool, sum: (u32, u32), frame: &[u8]) -> (u32, u32) {
    checksum(big, checksum(big, sum, &frame[..8]), &frame[24..])
}

/// `next_data` returns the first data offset at or after the requested offset, or `Errno::NXIO` if the search reaches
/// EOF. When the default `next_data` returns `Errno::NOSYS`, `next_piece` returns the offset `next`.
/// When `next_data` returns an offset, `read_at` must return zeros from the requested offset up to the returned offset.
/// When `next_data` returns `Errno::NXIO`, `read_at` must return zeros from the requested offset to EOF.
/// For `File`, `next_data` relies on the file system's report of holes, and its `seek` moves the file position that
/// `try_clone` handles share. `past_zeros` and `later_commit` read at explicit offsets.
pub(crate) trait Log: FileExt {
    fn next_data(&self, _: u64) -> rustix::io::Result<u64> {
        Err(rustix::io::Errno::NOSYS)
    }
}

impl Log for File {
    #[cfg(any(
        target_vendor = "apple",
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "illumos",
        target_os = "solaris"
    ))]
    fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
        rustix::fs::seek(self, rustix::fs::SeekFrom::Data(from))
    }
}

/// When `next_data(next)` finds data before `end`, `next_piece` returns the start of the piece containing that data.
/// Piece boundaries occur every `each` bytes starting at `next`. If that data starts at or after `end`, or `next_data`
/// returns `Errno::NXIO`, `next_piece` returns `end`. After any other error, it returns `next`.
fn next_piece(log: &impl Log, next: u64, end: u64, each: u64) -> u64 {
    match log.next_data(next) {
        Ok(data) if data < end => next + data.saturating_sub(next) / each * each,
        Ok(_) | Err(rustix::io::Errno::NXIO) => end,
        Err(_) => next,
    }
}

/// `not_as_written` reads bytes 0 to 11 of each whole frame of `behind`, `frame` bytes each, and returns `Ok(true)` at the
/// first whose page number is above 0 where either `ignored` holds or its nonzero first salt, bytes 8 to 11, is 1 to
/// 65,536 above the header's. `behind` starts at byte offset 32 only when the engine admits zero frames.
/// After `ZERO_RUN` consecutive frames with all-zero 12-byte prefixes, `not_as_written` skips to the frame containing the
/// next nonzero byte. If the remaining bytes are all zero, the scan ends.
pub(crate) fn not_as_written(
    log: &impl Log,
    behind: Range<u64>,
    frame: usize,
    header: &[u8; 32],
) -> std::io::Result<bool> {
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes.as_chunks::<4>().0[at / 4]);
    let [magic, size, salt] = [0, 8, 16].map(|at| word(header, at));
    let sized = (512..=65_536).contains(&size) && size.is_power_of_two();
    let none_admitted = behind.start == 32;
    let ignored = none_admitted && (magic & !1 != 0x377f_0682 || !sized);
    let (mut at, mut zeros, mut first) = (behind.start, 0, [0; 12]);
    while at + frame as u64 <= behind.end {
        log.read_exact_at(&mut first, at)?;
        let (number, frame_salt) = (word(&first, 0), word(&first, 8));
        let newer = frame_salt > 0 && (1..=65_536).contains(&frame_salt.wrapping_sub(salt));
        if number > 0 && (ignored || newer) {
            return Ok(true);
        }
        at += frame as u64;
        zeros = if first == [0; 12] { zeros + 1 } else { 0 };
        if zeros == ZERO_RUN {
            let end = behind.end - (behind.end - at) % frame as u64;
            if at == end {
                break;
            }
            let byte = past_zeros(log, at..end)?;
            at = byte - (byte - behind.start) % frame as u64;
            zeros = 0;
        }
    }
    Ok(false)
}

/// `past_zeros` reads `within` in pieces of at most `PIECE` bytes and returns the offset of the first byte above 0, or
/// the end of `within` where every byte is 0.
/// `past_zeros` skips whole pieces within file-system-reported holes because reads from holes return zeros.
pub(crate) fn past_zeros(log: &impl Log, within: Range<u64>) -> std::io::Result<u64> {
    let mut piece = vec![0; PIECE];
    let (blank, mut at) = (piece.clone(), within.start);
    while at < within.end {
        let left = usize::try_from(within.end - at).map_or(PIECE, |left| left.min(PIECE));
        let read = &mut piece[..left];
        log.read_exact_at(read, at)?;
        if *read != blank[..left] {
            let zeros = read.iter().take_while(|byte| **byte == 0).count();
            return Ok(at + zeros as u64);
        }
        at = next_piece(log, at + PIECE as u64, within.end, PIECE as u64);
    }
    Ok(within.end)
}

/// `whole_header` returns true where bytes 24 to 31 of the log header hold, as two big-endian words, the checksum
/// of bytes 0 to 23 in the byte order that the low bit of byte 3 names.
fn whole_header(head: &[u8; 32]) -> bool {
    let stored =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    checksum(head[3] & 1 == 1, (0, 0), &head[..24]) == (stored(24), stored(28))
}

/// `checksum` implements SQLite's `walChecksumBytes`.
pub(crate) fn checksum(big: bool, (mut first, mut second): (u32, u32), bytes: &[u8]) -> (u32, u32) {
    let word = |at: &[u8]| {
        let at = [at[0], at[1], at[2], at[3]];
        if big {
            u32::from_be_bytes(at)
        } else {
            u32::from_le_bytes(at)
        }
    };
    for pair in bytes.as_chunks::<8>().0 {
        first = first.wrapping_add(word(&pair[..4])).wrapping_add(second);
        second = second.wrapping_add(word(&pair[4..])).wrapping_add(first);
    }
    (first, second)
}

/// `(0, 0, 0)` confirms that the checkpoint truncated the WAL.
fn empty(connection: &mut Connection, own: Option<Duration>) -> Result<(), Failure> {
    let passed = pass(connection, TRUNCATE, true, own);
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

pub(crate) fn finish<T>(
    state: &mut State,
    compartment: CompartmentId,
    mut result: Result<T, Failure>,
) -> Result<T, PortError> {
    if let Err(failure) = &mut result
        && retire(state, compartment)
    {
        failure.fault.get_or_insert(Fault::other(RETIRE));
    }
    settle(state, result)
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
        if state.holding.is_some() {
            entry.connection.get_interrupt_handle().interrupt();
        }
        state.open.remove(&compartment);
    }
    stuck
}
