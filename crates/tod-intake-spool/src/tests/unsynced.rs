use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, Authorization, TransactionOperation};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN, Position, Timestamp};

use super::scratch::Scratch;
use super::{
    AFTER_METADATA, BASE, NOW, arrival, at, case, hooked, log_length, log_of, other, overwrite,
    pieces, positioned, pragma, short, source, spool, unlaid_at, watching,
};
use crate::{
    CLOSED, FILE_FULL, FILE_NAME, HOLD, IntakeSpool, LIVE, LOCK_FILE, LOG_FULL, Lock, MARKED,
    MAX_FRAMES, OpenError, Owed, Share, connect, index_header, sidecar,
};

const LOWER: &str = "synchronous NORMAL";
const SET: &str = "synchronous FULL";
const READ: &str = "synchronous";
const BEGIN: &str = "BEGIN";
const COMMIT: &str = "COMMIT";
const ROLLBACK: &str = "ROLLBACK";
const PAST: &str = "the acknowledgement passes the source's last position";

/// `Levels` records, in the order the engine prepared them, the statements of one connection that set or read
/// the synchronous level, begin or end a transaction, or run a checkpoint.
#[derive(Default)]
struct Levels {
    seen: Mutex<Vec<String>>,
    armed: Mutex<Option<(&'static str, Authorization)>>,
    // The authorizer runs `before_begin` once, at the next `BEGIN` the connection prepares, and records its text
    // ahead of that `BEGIN`.
    before_begin: Mutex<Option<Box<dyn FnOnce() -> String + Send>>>,
}

impl Levels {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().expect("the record's lock"))
    }
}

fn texts<const N: usize>(list: [&str; N]) -> Vec<String> {
    list.map(String::from).to_vec()
}

/// `level` reads the synchronous level on the handle's connection: 2 is `FULL`.
fn level(handle: &IntakeSpool) -> u64 {
    pragma(handle, "synchronous")
}

pub(super) fn owned(case: &mut Scratch) -> (PathBuf, IntakeSpool) {
    let dir = case.spool("spool");
    let owner = IntakeSpool::create_sole(&dir, Timestamp::from_millis(NOW)).expect("create");
    (dir, owner)
}

fn kept(handle: &IntakeSpool) -> Option<u64> {
    let slot = handle
        .connection
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    slot.as_ref().map(|connection| {
        let found: i64 = connection
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .expect("read the level");
        u64::try_from(found).expect("a level")
    })
}

/// `recorded` admits a connection whose authorizer records into the returned `Levels`. After `admit_as` returns,
/// `recorded` clears the record and stores `armed`. The authorizer returns the stored answer for the statement that
/// `armed` names and `Authorization::Allow` for every other statement.
fn recorded(
    dir: &Path,
    armed: Option<(&'static str, Authorization)>,
    lock: Lock,
) -> (IntakeSpool, Arc<Levels>) {
    let levels = Arc::new(Levels::default());
    let seen = Arc::clone(&levels);
    let path = dir.join(FILE_NAME);
    let connection = watching(&path, move |action| {
        let statement = match action {
            AuthAction::Pragma {
                pragma_name,
                pragma_value,
            } if ["synchronous", "wal_checkpoint"]
                .iter()
                .any(|name| pragma_name.eq_ignore_ascii_case(name)) =>
            {
                let words = [Some(pragma_name), pragma_value].into_iter().flatten();
                words.collect::<Vec<_>>().join(" ")
            }
            AuthAction::Transaction { operation } => match operation {
                TransactionOperation::Begin => BEGIN.to_owned(),
                TransactionOperation::Rollback => ROLLBACK.to_owned(),
                // The wrapper reads the engine's `COMMIT` as `Unknown`.
                _ => COMMIT.to_owned(),
            },
            _ => return Authorization::Allow,
        };
        if statement == BEGIN {
            let hook = seen.before_begin.lock().expect("the hook's lock").take();
            if let Some(hook) = hook {
                seen.seen.lock().expect("the record's lock").push(hook());
            }
        }
        let answer = match *seen.armed.lock().expect("the arming's lock") {
            Some((named, answer)) if statement == named => answer,
            _ => Authorization::Allow,
        };
        seen.seen.lock().expect("the record's lock").push(statement);
        answer
    })
    .expect("connect");
    let live = File::open(dir).expect("open the spool directory");
    let mut held = live.try_lock().ok().map(|()| live);
    let sync = &File::sync_all;
    let handle = IntakeSpool::admit_as(
        connection,
        &path,
        &mut held,
        None,
        sync,
        lock,
        Owed::Nothing,
    )
    .expect("admit the connection");
    levels.take();
    *levels.armed.lock().expect("the arming's lock") = armed;
    (handle, levels)
}

fn levels(dir: &Path, armed: Option<(&'static str, Authorization)>) -> (IntakeSpool, Arc<Levels>) {
    recorded(dir, armed, Lock::Sole)
}

#[test]
fn an_ack_that_keeps_its_handle_leaves_the_level_at_full() {
    let mut case = case("kept-level");
    let (dir, owner) = owned(&mut case);
    let mut handle = short(&dir);
    let name = source("producer");
    for key in ["a", "b"] {
        handle.append(&name, &arrival(key)).expect("append");
    }
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), level(&handle)),
        (Ok(()), 2),
        "an acknowledgement that passed leaves the level at FULL"
    );
    let refused = PortError::new(PortErrorKind::Refused, PAST);
    assert_eq!(
        (handle.ack(&name, at(BASE + 3)), level(&handle)),
        (Err(refused), 2),
        "an acknowledgement refused past the last position leaves the level at FULL"
    );
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let busy = PortError::new(
        PortErrorKind::Unavailable,
        "begin the write failed with code 5",
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 2)), level(&handle)),
        (Err(busy), 2),
        "an acknowledgement that met a busy lock leaves the level at FULL"
    );
    lock.execute_batch("COMMIT").expect("release the lock");
    drop(lock);
    handle.frames = 0;
    let full = PortError::new(PortErrorKind::Unavailable, LOG_FULL);
    assert_eq!(
        (handle.ack(&name, at(BASE + 2)), level(&handle)),
        (Err(full), 2),
        "an acknowledgement that found no room behind the truncating checkpoint leaves the level at FULL"
    );
    drop((handle, owner));
    case.remove();
}

#[test]
fn an_ack_whose_level_does_not_read_back_as_full_closes_its_handle() {
    let rows = [
        (
            "denied-after-a-write",
            Authorization::Deny,
            BASE + 1,
            PortError::new(
                PortErrorKind::OutcomeUnknown,
                "set synchronous to FULL failed with code 23",
            ),
            texts([LOWER, BEGIN, COMMIT, SET]),
            BASE + 1,
        ),
        (
            "denied-after-a-refusal",
            Authorization::Deny,
            BASE + 2,
            PortError::new(PortErrorKind::Refused, PAST),
            texts([LOWER, BEGIN, ROLLBACK, SET]),
            BASE,
        ),
        (
            "ignored-after-a-write",
            Authorization::Ignore,
            BASE + 1,
            PortError::new(
                PortErrorKind::OutcomeUnknown,
                "set synchronous to FULL failed with code 0",
            ),
            texts([LOWER, BEGIN, COMMIT, SET, READ]),
            BASE + 1,
        ),
    ];
    for (row, answer, through, denied, statements, acked) in rows {
        let mut case = case(row);
        let (dir, created) = spool(&mut case);
        drop(created);
        let (handle, levels) = levels(&dir, Some((SET, answer)));
        let name = source("producer");
        handle.append(&name, &arrival("a")).expect("append");
        levels.take();
        let closed = || handle.connection.lock().map(|slot| slot.is_none());
        assert_eq!(
            (
                handle.ack(&name, at(through)),
                closed().ok(),
                handle.is_dead()
            ),
            (Err(denied), Some(true), true),
            "{row}: the answer, the connection closed when the call returns, and the handle closed"
        );
        assert_eq!(
            levels.take(),
            statements,
            "{row}: the statements of the acknowledgement"
        );
        drop(handle);
        let opened = IntakeSpool::open(&dir).expect("open again");
        assert_eq!(
            opened.acked(&name),
            Ok(at(acked)),
            "{row}: the acknowledged position a new handle reads"
        );
        drop(opened);
        case.remove();
    }
}

#[test]
fn an_advancing_ack_lowers_the_level_around_its_write_and_sets_full_before_a_checkpoint() {
    let mut case = case("lowered-order");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b", "c", "d"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let (mut handle, levels) = levels(&dir, None);
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Ok(()), texts([BEGIN, COMMIT])),
        "the first advancing acknowledgement of a handle that has synced nothing commits at FULL"
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 2)), levels.take()),
        (Ok(()), texts([LOWER, BEGIN, COMMIT, SET, READ])),
        "the next advancing acknowledgement lowers the level around its write"
    );
    assert_eq!(
        (handle.append(&name, &arrival("e")), levels.take()),
        (Ok(at(BASE + 5)), texts([BEGIN, COMMIT])),
        "an append commits at FULL"
    );
    handle.threshold = 1;
    let order = [
        LOWER,
        BEGIN,
        COMMIT,
        SET,
        READ,
        "wal_checkpoint NOOP",
        "wal_checkpoint FULL",
    ];
    assert_eq!(
        (handle.ack(&name, at(BASE + 3)), levels.take()),
        (Ok(()), texts(order)),
        "the level reads back as FULL ahead of the threshold reading and its checkpoint"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_handle_that_a_call_left_lowered_closes_at_its_next_call() {
    let mut case = case("left-lowered");
    let (_, handle) = owned(&mut case);
    handle.lowered.store(true, Ordering::Relaxed);
    let name = source("producer");
    let closed = Err(PortError::new(
        PortErrorKind::Unavailable,
        "the spool handle closed after an engine error",
    ));
    assert_eq!(
        (
            handle.append(&name, &arrival("a")).map(drop),
            handle.ack(&name, at(BASE + 1)),
            handle.is_dead()
        ),
        (closed.clone(), closed, true),
        "each call answers the closed handle's text, and the handle closed"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_handle_left_lowered_reads_as_closed_behind_its_first_call_which_changes_nothing_stored() {
    let name = source("producer");
    let closed = Err(PortError::new(
        PortErrorKind::Unavailable,
        "the spool handle closed after an engine error",
    ));
    for row in ["poll-first", "append-first", "ack-first"] {
        let mut case = case(row);
        let (dir, created) = spool(&mut case);
        created.append(&name, &arrival("a")).expect("append");
        drop(created);
        let handle = IntakeSpool::open_sole(&dir).expect("open");
        handle.lowered.store(true, Ordering::Relaxed);
        let first = match row {
            "append-first" => handle.append(&name, &arrival("b")).map(drop),
            "ack-first" => handle.ack(&name, at(BASE + 1)),
            _ => {
                assert_eq!(
                    (handle.is_dead(), kept(&handle)),
                    (false, Some(2)),
                    "{row}: ahead of the next call the question reads false and closes no connection"
                );
                handle.last(&name).map(drop)
            }
        };
        assert_eq!(
            (first, handle.is_dead()),
            (closed.clone(), true),
            "{row}: the first call answers the closed handle's text, and the handle reads as closed"
        );
        drop(handle);
        let opened = IntakeSpool::open(&dir).expect("open again");
        assert_eq!(
            (opened.last(&name), opened.acked(&name)),
            (Ok(at(BASE + 1)), Ok(at(BASE))),
            "{row}: a new handle reads the positions that stood before the mark"
        );
        drop(opened);
        case.remove();
    }
}

#[test]
fn a_call_that_unwinds_inside_its_lowered_section_closes_its_handle_at_the_next_call() {
    const CUT: &str = "planted inside the lowered section";
    let mut case = case("unwound-lowered");
    let (dir, handle) = owned(&mut case);
    let name = source("producer");
    let end = handle.append(&name, &arrival("a")).expect("append");
    let log = sidecar(&handle.path, "-wal");
    AFTER_METADATA.set(Some((log, Box::new(|| resume_unwind(Box::new(CUT))))));
    let unwound = catch_unwind(AssertUnwindSafe(|| handle.ack(&name, end)));
    assert_eq!(
        (
            unwound.map_err(|fault| fault.downcast_ref::<&str>().copied()),
            AFTER_METADATA.take().is_none()
        ),
        (Err(Some(CUT)), true),
        "the acknowledgement unwinds at the panic planted at its read of the log's metadata"
    );
    assert_eq!(
        (
            handle.lowered.load(Ordering::Relaxed),
            handle.connection.is_poisoned(),
            kept(&handle)
        ),
        (true, true, Some(1)),
        "behind the unwind the mark stands, the lock is poisoned, and the connection in the slot reads NORMAL"
    );
    let closed = Err(PortError::new(
        PortErrorKind::Unavailable,
        "the spool handle closed after an engine error",
    ));
    assert_eq!(
        (handle.ack(&name, end), kept(&handle), handle.is_dead()),
        (closed, None, true),
        "the next call answers the closed handle's text and leaves the slot empty, and the handle reads as closed"
    );
    drop(handle);
    let opened = IntakeSpool::open(&dir).expect("open again");
    assert_eq!(
        (opened.last(&name), opened.acked(&name)),
        (Ok(end), Ok(at(BASE))),
        "a new handle reads the positions that stood before the unwound call"
    );
    drop(opened);
    case.remove();
}

#[test]
fn an_ack_that_commits_nothing_leaves_its_handle_unsynced_and_a_repeat_runs_no_statement() {
    let mut case = case("unsynced-marks");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let (handle, levels) = levels(&dir, None);
    let refused = || Err(PortError::new(PortErrorKind::Refused, PAST));
    assert_eq!(
        (handle.ack(&name, at(BASE)), levels.take()),
        (Ok(()), texts([])),
        "a repeat on a handle that has synced nothing runs no statement"
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 3)), levels.take()),
        (refused(), texts([BEGIN, ROLLBACK])),
        "a refusal on a handle that has synced nothing runs no statement on the level"
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Ok(()), texts([BEGIN, COMMIT])),
        "behind a repeat and a refusal the handle's first advancing acknowledgement commits at FULL"
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Ok(()), texts([])),
        "a repeat on a handle that has synced runs no statement"
    );
    assert_eq!(
        (handle.ack(&name, at(BASE + 3)), levels.take()),
        (refused(), texts([LOWER, BEGIN, ROLLBACK, SET, READ])),
        "a refusal on a handle that has synced sets the level back behind its rollback"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_lowered_ack_at_a_full_log_sets_full_before_the_truncating_checkpoint() {
    let mut case = case("lowered-full-log");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, levels) = levels(&dir, None);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    levels.take();
    handle.frames = 0;
    let order = [
        LOWER,
        BEGIN,
        ROLLBACK,
        SET,
        READ,
        "wal_checkpoint TRUNCATE",
        LOWER,
        BEGIN,
        ROLLBACK,
        SET,
        READ,
    ];
    let full = PortError::new(PortErrorKind::Unavailable, LOG_FULL);
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Err(full), texts(order)),
        "the level reads back as FULL ahead of the truncating checkpoint and behind the second run"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_ack_whose_lowering_is_denied_sets_full_back_and_closes_its_handle() {
    let mut case = case("denied-lowering");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (handle, levels) = levels(&dir, Some((LOWER, Authorization::Deny)));
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    levels.take();
    let denied = PortError::new(
        PortErrorKind::Unavailable,
        "lower the sync level failed with code 23",
    );
    assert_eq!(
        (
            handle.ack(&name, at(BASE + 1)),
            levels.take(),
            handle.is_dead()
        ),
        (Err(denied), texts([LOWER, SET, READ]), true),
        "the answer, the set-back behind the denied lowering, and the handle closed"
    );
    drop(handle);
    let opened = IntakeSpool::open(&dir).expect("open again");
    assert_eq!(
        opened.acked(&name),
        Ok(at(BASE)),
        "the acknowledged position a new handle reads"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_call_that_commits_nothing_leaves_its_handle_unsynced() {
    let mut case = case("uncommitted-calls");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let (mut handle, levels) = levels(&dir, None);
    assert_eq!(
        (handle.acked(&name), levels.take()),
        (Ok(at(BASE)), texts([])),
        "a reading of the acknowledged position runs no statement on the level"
    );
    let read = handle.read(&name, at(BASE), 4);
    assert_eq!(
        (read.map(|batch| batch.arrivals().len()), levels.take()),
        (Ok(1), texts([BEGIN, COMMIT])),
        "a read of one delivery runs no statement on the level"
    );
    let key = DeliveryKey::new("big").expect("a key");
    let kind = EventKind::new("failure-bundle").expect("a kind");
    let big = Arrival::new(key, kind, Vec::new(), vec![0; MAX_BODY_LEN + 1]);
    let long = PortError::new(
        PortErrorKind::Refused,
        "the payload is longer than 1,048,576 bytes",
    );
    assert_eq!(
        (handle.append(&name, &big), levels.take()),
        (Err(long), texts([])),
        "an append refused for its payload's length runs no statement"
    );
    handle.frames = 0;
    let room = PortError::new(PortErrorKind::Unavailable, FILE_FULL);
    assert_eq!(
        (handle.append(&name, &arrival("b")), levels.take()),
        (Err(room), texts([BEGIN, ROLLBACK])),
        "an append that finds no room rolls back"
    );
    let full = PortError::new(PortErrorKind::Unavailable, LOG_FULL);
    let order = [BEGIN, ROLLBACK, "wal_checkpoint TRUNCATE", BEGIN, ROLLBACK];
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Err(full), texts(order)),
        "an acknowledgement that finds no room on a handle that has synced nothing runs at FULL"
    );
    handle.frames = MAX_FRAMES;
    assert_eq!(
        (handle.ack(&name, at(BASE + 1)), levels.take()),
        (Ok(()), texts([BEGIN, COMMIT])),
        "behind five calls that committed nothing the first advancing acknowledgement commits at FULL"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_ack_found_old_under_the_write_lock_on_a_synced_handle_sets_full_back_or_closes_its_handle() {
    const PEER: &str = "the peer acknowledged";
    let rows = [
        (
            "set-back-passes",
            None,
            Ok(()),
            texts([LOWER, PEER, BEGIN, ROLLBACK, SET, READ]),
            (Some(2), false, false),
        ),
        (
            "set-back-denied",
            Some((SET, Authorization::Deny)),
            Err(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "set synchronous to FULL failed with code 23",
            )),
            texts([LOWER, PEER, BEGIN, ROLLBACK, SET]),
            (None, true, true),
        ),
    ];
    let name = source("producer");
    for (row, armed, answer, statements, state) in rows {
        let mut case = case(row);
        let (dir, created) = spool(&mut case);
        drop(created);
        let peer = Arc::new(IntakeSpool::open_sole(&dir).expect("a peer opens"));
        let (handle, levels) = levels(&dir, armed);
        for key in ["a", "b"] {
            handle.append(&name, &arrival(key)).expect("append");
        }
        let (first, producer) = (Arc::clone(&peer), name.clone());
        *levels.before_begin.lock().expect("the hook's lock") =
            Some(Box::new(move || match first.ack(&producer, at(BASE + 2)) {
                Ok(()) => PEER.to_owned(),
                Err(error) => format!("the peer's acknowledgement failed: {error:?}"),
            }));
        levels.take();
        assert_eq!(
            (handle.ack(&name, at(BASE + 2)), levels.take()),
            (answer, statements),
            "{row}: the answer, and the peer's acknowledgement between the lowering and the write's BEGIN"
        );
        assert_eq!(
            (
                kept(&handle),
                handle.lowered.load(Ordering::Relaxed),
                handle.is_dead()
            ),
            state,
            "{row}: the level on the connection in the slot, the mark, and the handle closed or kept"
        );
        drop(handle);
        drop(peer);
        let opened = IntakeSpool::open(&dir).expect("open again");
        assert_eq!(
            (opened.last(&name), opened.acked(&name)),
            (Ok(at(BASE + 2)), Ok(at(BASE + 2))),
            "{row}: a new handle reads the last position and the peer's acknowledgement"
        );
        drop(opened);
        case.remove();
    }
}

/// A call on a handle that observes the mark returns `Unavailable` with detail `CLOSED`.
fn closed<T>() -> Result<T, PortError> {
    Err(PortError::new(PortErrorKind::Unavailable, CLOSED))
}

/// Both handles share one spool file in the same process.
fn pair(case: &mut Scratch) -> (PathBuf, IntakeSpool, IntakeSpool) {
    let (dir, created) = spool(case);
    drop(created);
    let first = IntakeSpool::open_sole(&dir).expect("the first handle opens");
    let second = IntakeSpool::open_sole(&dir).expect("the second handle joins");
    (dir, first, second)
}

fn failing(handle: &IntakeSpool) -> &'static str {
    let kept = handle.lock();
    let connection = kept.as_ref().expect("a live connection");
    let error = || rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_FSYNC);
    connection
        .create_scalar_function("spool_fail", 0, FunctionFlags::SQLITE_UTF8, move |_| {
            Err::<i64, _>(rusqlite::Error::SqliteFailure(error(), None))
        })
        .expect("register the failing function");
    "SELECT spool_fail()"
}

fn lower(handle: &IntakeSpool) {
    let name = source("producer");
    for key in ["a", "b"] {
        handle.append(&name, &arrival(key)).expect("append");
    }
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "the lowered acknowledgement"
    );
}

/// When the threshold checkpoint fails, `ack` returns `Ok(())` and `first.is_dead()` returns `true`.
fn mark(first: &mut IntakeSpool) {
    let name = source("producer");
    for key in ["a", "b"] {
        first.append(&name, &arrival(key)).expect("append");
    }
    first.threshold = 1;
    first.threshold_sql = failing(first);
    assert_eq!(
        (first.ack(&name, at(BASE + 1)), kept(first), first.is_dead()),
        (Ok(()), None, true),
        "the lowered acknowledgement answers its committed value, its connection closes inside the call, and its handle reads dead"
    );
}

/// The reader holds its close checkpoint, so its close leaves the log's bytes.
fn stored(dir: &Path) -> (i64, i64) {
    let reader = other(dir, Duration::from_secs(5));
    reader
        .set_db_config(HOLD, true)
        .expect("hold the reader's close checkpoint");
    let sql = "SELECT last, acked FROM source WHERE name = ?1";
    reader
        .query_row(sql, [b"producer".as_slice()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("read the source's row")
}

fn positions(last: u64, acked: u64) -> (i64, i64) {
    let stored = |at: u64| i64::try_from(at).expect("a stored position");
    (stored(last), stored(acked))
}

fn image(dir: &Path) -> (Vec<u8>, Option<Vec<u8>>) {
    let main = std::fs::read(dir.join(FILE_NAME)).expect("read the spool file");
    (main, std::fs::read(log_of(dir)).ok())
}

fn read_len(handle: &IntakeSpool) -> Result<usize, PortError> {
    let read = handle.read(&source("producer"), Position::START, 8);
    read.map(|batch| batch.arrivals().len())
}

#[test]
fn a_failed_threshold_checkpoint_behind_a_lowered_ack_closes_every_handle_of_the_file() {
    let mut case = case("marked-threshold");
    let (dir, mut first, second) = pair(&mut case);
    let name = source("producer");
    let reader = IntakeSpool::open(&dir).expect("a third handle joins ahead of the mark");
    mark(&mut first);
    let marked = image(&dir);
    assert_eq!(
        read_len(&reader),
        closed(),
        "a third handle that joined ahead of the mark: its first call, a read, answers the closed handle's text"
    );
    assert_eq!(
        second.append(&name, &arrival("c")),
        closed(),
        "the second handle's next append"
    );
    assert_eq!(
        stored(&dir),
        positions(BASE + 2, BASE + 1),
        "the refused append committed nothing"
    );
    assert_eq!(read_len(&second), closed(), "the second handle's next read");
    drop((first, second, reader));
    assert_eq!(
        image(&dir),
        marked,
        "the last connection closed with its checkpoint held: the spool file and its log keep their bytes"
    );
    case.remove();
}

#[test]
fn a_failed_truncating_checkpoint_behind_a_lowered_ack_closes_every_handle_of_the_file() {
    let mut case = case("marked-truncation");
    let (dir, mut first, second) = pair(&mut case);
    let name = source("producer");
    let reader = IntakeSpool::open(&dir).expect("a third handle joins ahead of the mark");
    lower(&first);
    first.frames = 0;
    first.truncate_sql = failing(&first);
    let failed = PortError::new(
        PortErrorKind::Unavailable,
        "truncate the log failed with code 1034",
    );
    assert_eq!(
        (first.ack(&name, at(BASE + 2)), first.is_dead()),
        (Err(failed), true),
        "the engine's answer at the truncating checkpoint, and the handle closed"
    );
    assert_eq!(
        read_len(&reader),
        closed(),
        "a third handle that joined ahead of the mark: its first call, a read, answers the closed handle's text"
    );
    assert_eq!(
        second.append(&name, &arrival("c")),
        closed(),
        "the second handle's next append"
    );
    assert_eq!(
        stored(&dir),
        positions(BASE + 2, BASE + 1),
        "the refused append committed nothing"
    );
    assert_eq!(read_len(&second), closed(), "the second handle's next read");
    drop((first, second, reader));
    case.remove();
}

#[test]
fn a_failed_commit_behind_a_lowered_ack_closes_every_handle_of_the_file() {
    let mut case = case("marked-commit");
    let (dir, mut first, second) = pair(&mut case);
    let name = source("producer");
    let reader = IntakeSpool::open(&dir).expect("a third handle joins ahead of the mark");
    lower(&first);
    first.commit_sql = failing(&first);
    let failed = PortError::new(
        PortErrorKind::OutcomeUnknown,
        "commit the write failed with code 1034",
    );
    assert_eq!(
        (first.append(&name, &arrival("c")), first.is_dead()),
        (Err(failed), true),
        "the commit's answer, and the handle closed"
    );
    assert_eq!(
        read_len(&reader),
        closed(),
        "a third handle that joined ahead of the mark: its first call, a read, answers the closed handle's text"
    );
    assert_eq!(
        second.append(&name, &arrival("d")),
        closed(),
        "the second handle's next append"
    );
    assert_eq!(
        stored(&dir),
        positions(BASE + 2, BASE + 1),
        "neither append committed"
    );
    assert_eq!(read_len(&second), closed(), "the second handle's next read");
    drop((first, second, reader));
    case.remove();
}

#[test]
fn a_commit_asked_while_another_handle_is_inside_its_failing_checkpoint_answers_behind_the_mark() {
    let mut case = case("marked-gate");
    let (dir, owner) = owned(&mut case);
    let (start, asked) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let (armed, waits) = (Arc::new(AtomicBool::new(false)), Arc::clone(&asked));
    let begun = Arc::clone(&start);
    let mut first = hooked(&dir, &armed, move |action| {
        if matches!(action, AuthAction::Pragma { pragma_name, pragma_value: Some(mode) }
            if pragma_name.eq_ignore_ascii_case("wal_checkpoint") && mode.eq_ignore_ascii_case("NOOP"))
        {
            begun.wait();
            waits.wait();
        }
    });
    let mut once = true;
    let second = hooked(&dir, &armed, move |action| {
        if once
            && matches!(action, AuthAction::Pragma { pragma_name, .. }
                if pragma_name.eq_ignore_ascii_case("busy_timeout"))
        {
            once = false;
            asked.wait();
        }
    });
    second
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(Duration::from_secs(3_600))
        .expect("set a long busy timeout");
    let name = source("producer");
    for key in ["a", "b"] {
        first.append(&name, &arrival(key)).expect("append");
    }
    first.threshold = 1;
    first.threshold_sql = failing(&first);
    armed.store(true, Ordering::Relaxed);
    let answers = std::thread::scope(|scope| {
        let producer = scope.spawn(|| {
            start.wait();
            second.append(&name, &arrival("c"))
        });
        let acked = first.ack(&name, at(BASE + 1));
        (acked, producer.join().expect("the second thread"))
    });
    assert_eq!(
        answers,
        (Ok(()), closed()),
        "the lowered acknowledgement answers its committed value, and the append asked inside its section \
         answers behind the mark"
    );
    drop((first, second, owner));
    case.remove();
}

fn denied(case: &mut Scratch, statement: &'static str) -> (IntakeSpool, IntakeSpool, Arc<Levels>) {
    let (dir, created) = spool(case);
    drop(created);
    let second = IntakeSpool::open_sole(&dir).expect("the second handle opens");
    let (first, levels) = levels(&dir, None);
    lower(&first);
    levels.take();
    *levels.armed.lock().expect("the arming's lock") = Some((statement, Authorization::Deny));
    (first, second, levels)
}

#[test]
fn another_code_at_each_place_keeps_todays_road_with_a_lowered_commit_standing() {
    let name = source("producer");
    let mut threshold = case("denied-threshold");
    let (mut first, second, levels) = denied(&mut threshold, "wal_checkpoint FULL");
    first.threshold = 1;
    assert_eq!(
        (
            first.append(&name, &arrival("c")),
            first.is_dead(),
            second.append(&name, &arrival("d"))
        ),
        (Ok(at(BASE + 3)), false, Ok(at(BASE + 4))),
        "a denied threshold checkpoint: its answer is dropped, and both handles go on"
    );
    assert_eq!(
        levels.take(),
        texts([BEGIN, COMMIT, "wal_checkpoint NOOP", "wal_checkpoint FULL"]),
        "the append reached its threshold checkpoint, which the authorizer denied"
    );
    drop((first, second));
    threshold.remove();
    let mut truncation = case("denied-truncation");
    let (mut first, second, _) = denied(&mut truncation, "wal_checkpoint TRUNCATE");
    first.frames = 0;
    let truncate = PortError::new(
        PortErrorKind::Unavailable,
        "truncate the log failed with code 23",
    );
    assert_eq!(
        (
            first.ack(&name, at(BASE + 2)),
            first.is_dead(),
            second.append(&name, &arrival("c"))
        ),
        (Err(truncate), true, Ok(at(BASE + 3))),
        "a denied truncating checkpoint closes its own handle, and the other goes on"
    );
    drop((first, second));
    truncation.remove();
    let mut commit_case = case("denied-commit");
    let (first, second, _) = denied(&mut commit_case, COMMIT);
    let commit = PortError::new(
        PortErrorKind::OutcomeUnknown,
        "commit the write failed with code 23",
    );
    assert_eq!(
        (
            first.append(&name, &arrival("c")),
            first.is_dead(),
            second.append(&name, &arrival("d"))
        ),
        (Err(commit), true, Ok(at(BASE + 3))),
        "a denied commit closes its own handle, and the other goes on"
    );
    drop((first, second));
    commit_case.remove();
}

#[test]
fn an_io_error_at_the_threshold_checkpoint_with_no_lowered_commit_on_the_file_is_dropped() {
    let mut case = case("unlowered-threshold");
    let (_, mut first, second) = pair(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        first.append(&name, &arrival(key)).expect("append");
    }
    first.threshold = 1;
    let calls = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counted = Arc::clone(&calls);
    first
        .lock()
        .as_ref()
        .expect("a live connection")
        .create_scalar_function("spool_fail", 0, FunctionFlags::SQLITE_UTF8, move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            let error = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_FSYNC);
            Err::<i64, _>(rusqlite::Error::SqliteFailure(error, None))
        })
        .expect("register the counted failing function");
    first.threshold_sql = "SELECT spool_fail()";
    assert_eq!(
        (
            first.append(&name, &arrival("c")),
            first.is_dead(),
            second.append(&name, &arrival("d"))
        ),
        (Ok(at(BASE + 3)), false, Ok(at(BASE + 4))),
        "the threshold checkpoint's answer is dropped, and both handles go on"
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "the append ran its threshold checkpoint, which answered the I/O error"
    );
    drop((first, second));
    case.remove();
}

#[test]
fn a_peer_dropped_while_the_mark_stands_holds_its_close_checkpoint() {
    let mut case = case("marked-drop");
    let (dir, mut first, second) = pair(&mut case);
    mark(&mut first);
    let marked = image(&dir);
    drop(second);
    assert_eq!(
        image(&dir),
        marked,
        "the dropped peer ran no close checkpoint: the spool file and its log keep their bytes"
    );
    drop(first);
    let control = case.spool("control");
    let created = IntakeSpool::create(&control, Timestamp::from_millis(NOW)).expect("create");
    created
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let peer = IntakeSpool::open(&control).expect("a peer joins");
    drop(created);
    let held = image(&control).1.is_some();
    drop(peer);
    assert_eq!(
        (held, image(&control).1),
        (true, None),
        "with no mark the last handle's drop runs the engine's close, which removes the log"
    );
    case.remove();
}

#[test]
fn an_open_a_create_and_a_replacement_are_refused_while_the_mark_stands() {
    let mut case = case("marked-opens");
    let (dir, mut first, second) = pair(&mut case);
    mark(&mut first);
    let refused = Err(OpenError::Failed {
        step: MARKED,
        code: 0,
    });
    assert_eq!(
        IntakeSpool::open(&dir).map(drop),
        refused,
        "an open beside the live handle"
    );
    let next = case.spool("next");
    let joined = IntakeSpool::open_sole_held(&dir).map(drop);
    assert_eq!(joined, refused, "a held join answers the mark");
    assert_eq!(
        (
            second
                .replacement(&next, Timestamp::from_millis(NOW + 2))
                .map(drop),
            crate::absent(&next)
        ),
        (refused.clone(), true),
        "a replacement on the live handle, which makes no directory"
    );
    let fresh = unlaid_at(case.spool("fresh"));
    let path = fresh.join(FILE_NAME);
    let planted = Share::take(&path).expect("a share of the new file");
    planted.with(|entry| entry.faulted = true);
    let connection = connect(&path).expect("connect");
    let base = i64::try_from(BASE).expect("fits");
    assert_eq!(
        IntakeSpool::lay(connection, &fresh, base, &File::sync_all, None, None).map(drop),
        refused,
        "create's road into a file whose mark stands"
    );
    drop((planted, first, second));
    let opened = IntakeSpool::open(&dir).expect("an open behind the drop of every handle");
    let name = source("producer");
    assert_eq!(
        (
            log_length(&dir),
            opened.acked(&name),
            opened.append(&name, &arrival("c"))
        ),
        (0, Ok(at(BASE + 1)), Ok(at(BASE + 3))),
        "the open's step empties the log, and the next append answers a position"
    );
    drop(opened);
    case.remove();
}

#[test]
fn handles_that_joined_ahead_of_the_mark_close_at_their_next_call() {
    let mut case = case("marked-joiners");
    let (dir, mut first, second) = pair(&mut case);
    let third = IntakeSpool::open(&dir).expect("a third handle joins");
    let fourth = IntakeSpool::open(&dir).expect("a fourth handle joins");
    mark(&mut first);
    let marked = image(&dir);
    assert_eq!(
        (
            read_len(&second),
            third.append(&source("producer"), &arrival("c")),
            fourth.is_dead()
        ),
        (closed(), closed(), true),
        "a read and an append, each the first call of its handle behind the mark, and the fault question of the \
         fourth handle, which is a reading and no call"
    );
    drop((first, second, third, fourth));
    assert_eq!(
        image(&dir),
        marked,
        "each handle closed with its checkpoint held: the spool file and its log keep their bytes"
    );
    case.remove();
}

#[test]
fn an_image_that_lacks_the_lowered_acks_frames_keeps_every_accepted_arrival() {
    let mut case = case("marked-image");
    let (dir, mut first, second) = pair(&mut case);
    let name = source("producer");
    let mut accepted = Vec::new();
    for key in ["a", "b"] {
        first.append(&name, &arrival(key)).expect("append");
        accepted.push(arrival(key));
    }
    let ahead = std::fs::read(log_of(&dir)).expect("read the log ahead of the acknowledgement");
    first.threshold = 1;
    first.threshold_sql = failing(&first);
    first
        .ack(&name, at(BASE + 1))
        .expect("the lowered acknowledgement");
    let end = usize::try_from(log_length(&dir)).expect("a length");
    if second.append(&name, &arrival("c")).is_ok() {
        accepted.push(arrival("c"));
    }
    let copy = case.image(&dir, log_length(&dir), "image");
    drop((first, second));
    let mut log = std::fs::read(log_of(&copy)).expect("read the image's log");
    let mut before = ahead.clone();
    before.resize(log.len(), 0);
    log[ahead.len()..end].copy_from_slice(&before[ahead.len()..end]);
    overwrite(&log_of(&copy), &log);
    let opened = IntakeSpool::open(&copy).expect("the image opens");
    let batch = opened.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (batch.arrivals(), opened.acked(&name)),
        (accepted.as_slice(), Ok(at(BASE))),
        "each accepted arrival stands, and the acknowledged position stands under the lost acknowledgement"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_writer_that_finds_the_gate_held_past_its_busy_timeout_answers_busy_and_keeps_its_handle() {
    let mut case = case("held-gate");
    let (dir, created) = spool(&mut case);
    drop(created);
    let handle = short(&dir);
    let elsewhere = std::thread::spawn(|| std::thread::current().id())
        .join()
        .expect("a thread's id");
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
    share.with(|entry| entry.gate = Some(elsewhere));
    let name = source("producer");
    let busy = PortError::new(
        PortErrorKind::Unavailable,
        "begin the write failed with code 5",
    );
    assert_eq!(
        (handle.append(&name, &arrival("a")), handle.is_dead()),
        (Err(busy), false),
        "a gate that another thread holds past the busy timeout answers as a busy lock, and the handle stays"
    );
    assert_eq!(
        share.with(|entry| entry.gate),
        Some(elsewhere),
        "the timed-out write leaves the other thread's gate"
    );
    assert_eq!(
        (handle.last(&name), share.with(|entry| entry.gate)),
        (Ok(at(BASE)), Some(elsewhere)),
        "a read answers and leaves the other thread's gate"
    );
    share.with(|entry| entry.gate = None);
    assert_eq!(
        handle.append(&name, &arrival("a")),
        Ok(at(BASE + 1)),
        "behind the gate's release the handle appends"
    );
    drop((share, handle));
    case.remove();
}

#[test]
fn a_refused_write_whose_rollback_fails_beside_the_mark_closes_with_its_checkpoint_held() {
    let mut case = case("marked-rollback");
    let (dir, created) = spool(&mut case);
    let full = source("full");
    created.append(&full, &arrival("a")).expect("append");
    created.ack(&full, at(BASE + 1)).expect("drain");
    drop(created);
    let ceiling = i64::try_from(BASE + (1 << 20)).expect("fits");
    other(&dir, Duration::from_secs(5))
        .execute(
            "UPDATE source SET last = ?1, acked = ?1 WHERE name = ?2",
            rusqlite::params![ceiling, b"full".as_slice()],
        )
        .expect("raise the source to its ceiling");
    let mut peer = IntakeSpool::open_sole(&dir).expect("a peer opens");
    let name = source("producer");
    for key in ["a", "b"] {
        peer.append(&name, &arrival(key)).expect("append");
    }
    peer.threshold = 1;
    peer.threshold_sql = failing(&peer);
    let (handle, levels) = levels(&dir, Some((ROLLBACK, Authorization::Deny)));
    let marked = Arc::new(Mutex::new(None));
    let (seen, at_mark) = (Arc::clone(&marked), dir.clone());
    *levels.before_begin.lock().expect("the hook's lock") = Some(Box::new(move || {
        let answer = (peer.ack(&name, at(BASE + 1)), peer.is_dead());
        *seen.lock().expect("the image's lock") = Some(image(&at_mark));
        format!("the peer marked the file: {answer:?}")
    }));
    assert_eq!(
        (
            handle
                .append(&full, &arrival("b"))
                .map_err(|error| error.kind()),
            levels.take()
        ),
        (
            Err(PortErrorKind::Refused),
            texts(["the peer marked the file: (Ok(()), true)", BEGIN, ROLLBACK])
        ),
        "the write at the source's ceiling is refused behind the peer's mark, and its rollback is denied"
    );
    let slot = handle
        .connection
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert!(
        slot.is_none(),
        "the connection left in its transaction closes"
    );
    drop(slot);
    let marked = marked.lock().expect("the image's lock").take();
    assert_eq!(
        Some(image(&dir)),
        marked,
        "the file's last connection closed with its checkpoint held: the spool file and its log keep their bytes"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_failed_threshold_checkpoint_whose_busy_timeout_restore_fails_still_marks_the_file() {
    for truncate in [false, true] {
        let mut case = case("marked-behind-restore");
        let (dir, mut first, second) = pair(&mut case);
        let name = source("producer");
        for key in ["a", "b"] {
            first.append(&name, &arrival(key)).expect("append");
        }
        let (through, expected) = if truncate {
            first
                .ack(&name, at(BASE + 1))
                .expect("a lowered acknowledgement");
            first.frames = 0;
            first.truncate_sql = failing(&first);
            (
                BASE + 2,
                Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "truncate the log failed with code 1034",
                )),
            )
        } else {
            first.threshold = 1;
            first.threshold_sql = failing(&first);
            (BASE + 1, Ok(()))
        };
        let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let seen = Arc::clone(&reads);
        first
            .lock()
            .as_mut()
            .expect("a live connection")
            .authorizer(Some(
                move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
                    AuthAction::Pragma { pragma_name, .. }
                        if pragma_name.eq_ignore_ascii_case("busy_timeout")
                            && seen.fetch_add(1, Ordering::Relaxed) + 1 == 3 =>
                    {
                        Authorization::Deny
                    }
                    _ => Authorization::Allow,
                },
            ))
            .expect("install the authorizer");
        assert_eq!(
            (first.ack(&name, at(through)), first.is_dead()),
            (expected, true),
            "checkpoint failure with a failed timeout restore, truncate={truncate}"
        );
        assert_eq!(
            reads.load(Ordering::Relaxed),
            3,
            "the reads of the busy timeout up to the denied one, behind the failed checkpoint statement"
        );
        assert_eq!(
            second.append(&name, &arrival("c")),
            closed(),
            "the second handle's next append"
        );
        assert_eq!(
            stored(&dir),
            positions(BASE + 2, BASE + 1),
            "the refused append committed nothing"
        );
        drop((first, second));
        case.remove();
    }
}

#[test]
fn a_failed_threshold_checkpoint_whose_busy_timeout_restore_fails_closes_its_handle_where_no_lowered_commit_marked_the_file()
 {
    let mut case = case("unmarked-behind-restore");
    let (_, mut first, second) = pair(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        first.append(&name, &arrival(key)).expect("append");
    }
    first.threshold = 1;
    first.threshold_sql = failing(&first);
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = Arc::clone(&reads);
    first
        .lock()
        .as_mut()
        .expect("a live connection")
        .authorizer(Some(
            move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("busy_timeout")
                        && seen.fetch_add(1, Ordering::Relaxed) + 1 == 3 =>
                {
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            },
        ))
        .expect("install the authorizer");
    assert_eq!(
        (
            first.append(&name, &arrival("c")),
            first.is_dead(),
            reads.load(Ordering::Relaxed)
        ),
        (Ok(at(BASE + 3)), true, 3),
        "with no lowered commit on the file, the append's threshold checkpoint fails and its restore's read of the busy timeout is denied"
    );
    assert_eq!(
        second.append(&name, &arrival("d")),
        Ok(at(BASE + 4)),
        "the file carries no mark, and the second handle appends"
    );
    drop((first, second));
    case.remove();
}

#[test]
fn a_failed_commit_of_a_handle_that_lowered_nothing_closes_the_handle_whose_acks_were_lowered() {
    let mut case = case("marked-by-another-handle");
    let (dir, kernel, mut producer) = pair(&mut case);
    let name = source("producer");
    for key in ["a", "b", "c", "d"] {
        producer.append(&name, &arrival(key)).expect("append");
    }
    for position in [BASE + 1, BASE + 2, BASE + 3] {
        assert_eq!(
            kernel.ack(&name, at(position)),
            Ok(()),
            "the kernel's acknowledgements: the first at FULL, the next two lowered"
        );
    }
    producer.commit_sql = failing(&producer);
    let failed = PortError::new(
        PortErrorKind::OutcomeUnknown,
        "commit the write failed with code 1034",
    );
    assert_eq!(
        (producer.append(&name, &arrival("e")), producer.is_dead()),
        (Err(failed), true),
        "the producer's commit answers the I/O error, and its handle closes"
    );
    let next = case.spool("next");
    let now = Timestamp::from_millis(NOW + 2);
    let refused = producer.replacement(&next, now).map(drop);
    let (step, code) = (MARKED, 0);
    assert_eq!(refused, Err(OpenError::Failed { step, code }));
    assert!(crate::absent(&next));
    assert_eq!(
        read_len(&kernel),
        closed(),
        "the kernel's next read meets the mark that the producer's commit set"
    );
    assert_eq!(
        stored(&dir),
        positions(BASE + 4, BASE + 3),
        "the failed append committed nothing"
    );
    let made = producer.replacement(&next, now);
    drop(made.expect("replacement behind the last share's close"));
    drop((kernel, producer));
    case.remove();
}

fn file_lowered(dir: &Path) -> bool {
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
    share.with(|entry| entry.lowered)
}

#[test]
fn the_file_s_lowered_is_set_by_a_lowered_commit_alone_and_kept_behind_a_passed_commit() {
    let name = source("producer");
    let mut full = case("lowered-unset-at-full");
    let (dir, kernel, mut producer) = pair(&mut full);
    for key in ["a", "b"] {
        producer.append(&name, &arrival(key)).expect("append");
    }
    assert_eq!(
        (kernel.ack(&name, at(BASE + 1)), file_lowered(&dir)),
        (Ok(()), false),
        "an acknowledgement of a handle that has synced no commit commits at FULL and leaves the file's lowered"
    );
    producer.threshold = 1;
    producer.threshold_sql = failing(&producer);
    assert_eq!(
        (
            producer.append(&name, &arrival("c")),
            producer.is_dead(),
            read_len(&kernel)
        ),
        (Ok(at(BASE + 3)), false, Ok(2)),
        "the threshold checkpoint's I/O error is dropped, and both handles go on"
    );
    drop((kernel, producer));
    full.remove();
    let mut kept = case("lowered-kept");
    let (dir, first, mut second) = pair(&mut kept);
    lower(&first);
    assert_eq!(
        (first.append(&name, &arrival("c")), file_lowered(&dir)),
        (Ok(at(BASE + 3)), true),
        "a passed commit at FULL behind the lowered acknowledgement keeps the file's lowered"
    );
    second.commit_sql = failing(&second);
    let failed = PortError::new(
        PortErrorKind::OutcomeUnknown,
        "commit the write failed with code 1034",
    );
    assert_eq!(
        (second.append(&name, &arrival("d")), read_len(&first)),
        (Err(failed), closed()),
        "a failed commit behind it marks the file, and the other handle's next read meets the mark"
    );
    drop((first, second));
    kept.remove();
}

/// `alone` opens one handle on a new spool, appends two arrivals and returns the spool file's bytes behind them.
fn alone(case: &mut Scratch) -> (PathBuf, IntakeSpool, Vec<u8>) {
    let (dir, created) = spool(case);
    drop(created);
    let handle = IntakeSpool::open_sole(&dir).expect("the one handle opens");
    let name = source("producer");
    for key in ["a", "b"] {
        handle.append(&name, &arrival(key)).expect("append");
    }
    let main = std::fs::read(dir.join(FILE_NAME)).expect("read the spool file");
    (dir, handle, main)
}

fn closed_alone(dir: &Path, handle: &IntakeSpool, main: &[u8], row: &str) {
    assert_eq!(
        kept(handle),
        None,
        "{row}: the call closed the file's one connection"
    );
    let (now, log) = image(dir);
    assert_eq!(
        (now.as_slice(), log.is_some_and(|log| !log.is_empty())),
        (main, true),
        "{row}: the last close held its checkpoint: the spool file keeps its bytes and the log stands"
    );
}

#[test]
fn a_handle_that_meets_the_failure_as_the_file_s_one_connection_closes_with_its_checkpoint_held() {
    let name = source("producer");
    let mut threshold = case("alone-threshold");
    let (dir, mut handle, main) = alone(&mut threshold);
    handle.threshold = 1;
    handle.threshold_sql = failing(&handle);
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "threshold: the answer"
    );
    closed_alone(&dir, &handle, &main, "threshold");
    drop(handle);
    threshold.remove();
    let mut truncation = case("alone-truncation");
    let (dir, mut handle, main) = alone(&mut truncation);
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "the lowered acknowledgement"
    );
    handle.frames = 0;
    handle.truncate_sql = failing(&handle);
    let failed = PortError::new(
        PortErrorKind::Unavailable,
        "truncate the log failed with code 1034",
    );
    assert_eq!(
        handle.ack(&name, at(BASE + 2)),
        Err(failed),
        "truncation: the answer"
    );
    closed_alone(&dir, &handle, &main, "truncation");
    drop(handle);
    truncation.remove();
    let mut commit = case("alone-commit");
    let (dir, mut handle, main) = alone(&mut commit);
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "the lowered acknowledgement"
    );
    handle.commit_sql = failing(&handle);
    let failed = PortError::new(
        PortErrorKind::OutcomeUnknown,
        "commit the write failed with code 1034",
    );
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Err(failed),
        "commit: the answer"
    );
    closed_alone(&dir, &handle, &main, "commit");
    drop(handle);
    commit.remove();
}

fn copied(dir: &Path) -> Option<u32> {
    let path = dir.join(FILE_NAME);
    let share = Share::take(&path)?;
    let header = index_header(Some(&share), &path)?;
    Some(u32::from_ne_bytes([
        header[96], header[97], header[98], header[99],
    ]))
}

#[derive(Clone, PartialEq)]
struct Log(Vec<u8>);

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

fn kept_log(dir: &Path) -> (Option<Log>, Option<u32>) {
    (std::fs::read(log_of(dir)).ok().map(Log), copied(dir))
}

const EMPTY: (Option<Log>, Option<u32>) = (Some(Log(Vec::new())), Some(0));

#[test]
fn the_last_close_of_a_sole_handle_behind_a_lowered_ack_empties_the_log_and_the_next_first_open_writes_none_of_it()
 {
    let name = source("producer");
    for row in ["open", "open_sole"] {
        let mut case = case(&format!("sole-last-close-{row}"));
        let (dir, handle) = owned(&mut case);
        for key in ["a", "b", "c"] {
            handle.append(&name, &arrival(key)).expect("append");
        }
        assert_eq!(
            (handle.ack(&name, at(BASE + 1)), file_lowered(&dir)),
            (Ok(()), true),
            "{row}: the acknowledgement behind the handle's synced appends is a lowered one"
        );
        let stood = kept_log(&dir);
        drop(handle);
        assert_eq!(
            (stood.0.is_some_and(|log| !log.0.is_empty()), kept_log(&dir)),
            (true, EMPTY),
            "{row}: the file's last close empties the log that stood with frames"
        );
        drop(positioned());
        let opened = match row {
            "open" => IntakeSpool::open(&dir),
            _ => IntakeSpool::open_sole(&dir),
        };
        let opened = opened.expect("the next first open");
        let (rewritten, emptied) = (positioned(), log_length(&dir));
        let batch = opened.read(&name, Position::START, 8).expect("read");
        assert_eq!(
            (rewritten, emptied, batch.arrivals()),
            (Vec::new(), 0, [arrival("b"), arrival("c")].as_slice()),
            "{row}: the next first open reads and writes no byte of the log, which stays empty, and the two \
             arrivals above the acknowledged position read back"
        );
        assert_eq!(
            (opened.last(&name), opened.acked(&name)),
            (Ok(at(BASE + 3)), Ok(at(BASE + 1))),
            "{row}: the last position of the three answered appends and the acknowledged position"
        );
        drop(opened);
        case.remove();
    }
}

#[test]
fn the_later_of_two_sole_drops_and_a_sole_owner_with_no_ack_each_empty_the_log() {
    let name = source("producer");
    for row in ["quiet-last", "quiet-first"] {
        let mut case = case(&format!("sole-{row}"));
        let (dir, quiet) = owned(&mut case);
        let peer = IntakeSpool::open_sole(&dir).expect("a second sole handle");
        for key in ["a", "b"] {
            peer.append(&name, &arrival(key)).expect("append");
        }
        assert_eq!(
            quiet.last(&name),
            Ok(at(BASE + 2)),
            "{row}: the quiet handle's last call, a read"
        );
        assert_eq!(
            (peer.ack(&name, at(BASE + 1)), file_lowered(&dir)),
            (Ok(()), true),
            "{row}: the peer's first lowered acknowledgement, behind the quiet handle's last call"
        );
        let stood = kept_log(&dir);
        let (first, last) = match row {
            "quiet-last" => (peer, quiet),
            _ => (quiet, peer),
        };
        drop(first);
        let between = kept_log(&dir);
        drop(last);
        assert_eq!(
            (
                stood.0.as_ref().is_some_and(|log| !log.0.is_empty()),
                [between, kept_log(&dir)]
            ),
            (true, [stood, EMPTY]),
            "{row}: behind the first drop the log's bytes and the index's count of copied frames stand, and the \
             second drop, the file's last, empties the log"
        );
        case.remove();
    }
    let mut case = case("sole-no-ack");
    let (dir, owner) = owned(&mut case);
    owner.append(&name, &arrival("a")).expect("append");
    let stood = kept_log(&dir);
    drop(owner);
    assert_eq!(
        (stood.0.is_some_and(|log| !log.0.is_empty()), kept_log(&dir)),
        (true, EMPTY),
        "a sole owner that made no acknowledgement empties its log at its last close"
    );
    case.remove();
}

#[test]
fn a_shared_handle_s_ack_commits_at_full_and_its_last_close_removes_the_log() {
    let mut case = case("shared-ack");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (handle, levels) = recorded(&dir, None, Lock::Shared);
    let name = source("producer");
    for key in ["a", "b", "c"] {
        handle.append(&name, &arrival(key)).expect("append");
    }
    levels.take();
    for through in [BASE + 1, BASE + 2] {
        assert_eq!(
            (
                handle.ack(&name, at(through)),
                levels.take(),
                file_lowered(&dir)
            ),
            (Ok(()), texts([BEGIN, COMMIT]), false),
            "an advancing acknowledgement of a shared handle that has synced runs no statement on the level and \
             leaves the file's lowered unset"
        );
    }
    let stood = kept_log(&dir).0.is_some_and(|log| !log.0.is_empty());
    drop(handle);
    assert_eq!(
        (stood, kept_log(&dir)),
        (true, (None, None)),
        "the shared handle's close, the file's last, runs the engine's checkpoint, which removes the log and its index"
    );
    case.remove();
}

#[test]
fn a_plain_open_beside_a_sole_entry_joins_in_the_sole_mode_and_a_sole_open_beside_a_shared_handle_is_refused()
 {
    let name = source("producer");
    let mut sole = case("sole-joined");
    let (dir, owner) = owned(&mut sole);
    let joined = IntakeSpool::open(&dir).expect("a plain open joins through the entry");
    for key in ["a", "b"] {
        joined.append(&name, &arrival(key)).expect("append");
    }
    assert_eq!(
        (joined.ack(&name, at(BASE + 1)), file_lowered(&dir)),
        (Ok(()), true),
        "the joined handle's acknowledgement behind its own synced appends is a lowered one"
    );
    drop(owner);
    let stood = kept_log(&dir);
    drop(joined);
    assert_eq!(
        (stood.0.is_some_and(|log| !log.0.is_empty()), kept_log(&dir)),
        (true, EMPTY),
        "the joined handle's close, the file's last, empties the log that stood with frames"
    );
    sole.remove();
    let mut shared = case("sole-beside-shared");
    let (dir, created) = spool(&mut shared);
    let declined = |_: &dyn Fn() -> Duration, _: &OpenError| false;
    let road = |sole: bool, dir: &Path| {
        let (hold, now) = (|at: &Path| File::open(at), std::time::Instant::now);
        IntakeSpool::enter_as(sole, dir, connect, hold, &File::sync_all, now, declined).map(drop)
    };
    let held = OpenError::Failed {
        step: LIVE,
        code: 0,
    };
    assert_eq!(
        (
            road(true, &dir),
            created.append(&name, &arrival("a")),
            file_lowered(&dir)
        ),
        (Err(held.clone()), Ok(at(BASE + 1)), false),
        "the sole open's road with its retry declined answers the held live lock beside the shared handle, which \
         goes on"
    );
    drop(created);
    std::fs::remove_file(dir.join(LOCK_FILE)).expect("remove the spool's lock file");
    let owner =
        IntakeSpool::open_sole(&dir).expect("behind the shared handle's drop the sole open passes");
    assert_eq!(
        (road(false, &dir), road(true, &dir)),
        (Err(held.clone()), Err(held)),
        "on a spool without its lock file a second open of either mode answers the held live lock"
    );
    drop(owner);
    shared.remove();
}

const OTHER_PROCESS: &str = "TOD_SPOOL_SOLE_OTHER_PROCESS";
const OTHER_PROCESS_CASE: &str =
    "tests::unsynced::an_open_by_another_process_beside_a_sole_owner_is_refused_in_both_modes";
const REPORT: &str = "@tod-sole ";

struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn opens(dir: &Path) -> String {
    let answers = (
        IntakeSpool::open(dir).map(drop),
        IntakeSpool::open_sole(dir).map(drop),
    );
    format!("{answers:?}")
}

fn other_process(dir: &Path) {
    println!("{REPORT}{}", opens(dir));
    let mut word = String::new();
    std::io::stdin()
        .read_line(&mut word)
        .expect("read the parent's word");
    if !word.is_empty() {
        println!("{REPORT}{}", opens(dir));
    }
}

#[test]
fn an_open_by_another_process_beside_a_sole_owner_is_refused_in_both_modes() {
    if let Some(dir) = std::env::var_os(OTHER_PROCESS) {
        return other_process(Path::new(&dir));
    }
    let mut case = case("sole-other-process");
    let (dir, owner) = owned(&mut case);
    let peer = IntakeSpool::open(&dir).expect("a second handle joins through the entry");
    let child = Command::new(std::env::current_exe().expect("the test binary's path"))
        .args([
            OTHER_PROCESS_CASE,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(OTHER_PROCESS, &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the child");
    let mut child = Started(child);
    let id = child.0.id().to_string();
    let noted = case.file(case.path().join("child.pid"));
    std::fs::write(&noted, &id).expect("write the child's id");
    assert_eq!(
        std::fs::read_to_string(&noted).ok(),
        Some(id),
        "the child's id reads back as written"
    );
    let output = child.0.stdout.take().expect("the child's output");
    let mut lines = BufReader::new(output).lines().map_while(Result::ok);
    let mut report = || {
        lines.find_map(|line| {
            line.find(REPORT)
                .map(|at| line[at + REPORT.len()..].to_owned())
        })
    };
    let held = "Err(Failed { step: \"hold the live spool\", code: 0 })";
    assert_eq!(
        report(),
        Some(format!("({held}, {held})")),
        "beside the sole owner's two handles the child's open and its sole open answer the held live lock"
    );
    drop((owner, peer));
    let mut input = child.0.stdin.take().expect("the child's input");
    input.write_all(b"gone\n").expect("tell the child");
    assert_eq!(
        report(),
        Some("(Ok(()), Ok(()))".to_owned()),
        "behind the drop of the owner's handles the child opens in each mode"
    );
    let ended = child.0.wait().expect("the child ends");
    assert!(ended.success(), "the child's own run passes: {ended}");
    drop(child);
    case.remove();
}

fn file_faulted(dir: &Path) -> bool {
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
    share.with(|entry| entry.faulted)
}

#[test]
fn a_commit_that_passes_behind_the_mark_leaves_the_mark_standing() {
    let mut case = case("marked-then-committed");
    let (dir, created) = spool(&mut case);
    drop(created);
    let mut peer = IntakeSpool::open_sole(&dir).expect("a peer opens");
    let reader = IntakeSpool::open(&dir).expect("a third handle joins ahead of the mark");
    let name = source("producer");
    for key in ["a", "b"] {
        peer.append(&name, &arrival(key)).expect("append");
    }
    peer.threshold = 1;
    peer.threshold_sql = failing(&peer);
    let (handle, levels) = levels(&dir, None);
    let through = name.clone();
    *levels.before_begin.lock().expect("the hook's lock") = Some(Box::new(move || {
        let answer = (peer.ack(&through, at(BASE + 1)), peer.is_dead());
        format!("the peer marked the file: {answer:?}")
    }));
    assert_eq!(
        (
            handle.append(&name, &arrival("c")),
            levels.take(),
            file_faulted(&dir)
        ),
        (
            Ok(at(BASE + 3)),
            texts(["the peer marked the file: (Ok(()), true)", BEGIN, COMMIT]),
            true
        ),
        "the write read the mark ahead of its BEGIN, the peer marked the file on the same thread inside that \
         BEGIN, and the write's commit passed: the mark stands behind the passed commit"
    );
    assert_eq!(
        (stored(&dir), read_len(&reader), handle.is_dead()),
        (positions(BASE + 3, BASE + 1), closed(), true),
        "the append is stored, the third handle's next read meets the mark, and the writer's fault question reads \
         true"
    );
    drop((handle, reader));
    case.remove();
}

/// An acknowledgement on the handle's connection that updates `source` also writes the database attached at
/// `beside`. The commit hook unlinks that database's rollback journal, so SQLite's delete of the journal reports
/// `SQLITE_IOERR_DELETE_NOENT` (5898) at `COMMIT`.
fn failing_commit(handle: &IntakeSpool, beside: &Path) {
    let journal = sidecar(beside, "-journal");
    let mut kept = handle.lock();
    let connection = kept.as_mut().expect("a live connection");
    let attached = beside.to_str().expect("a UTF-8 path");
    rusqlite::Connection::open(beside)
        .and_then(|made| made.execute_batch("CREATE TABLE fault (at INTEGER)"))
        .expect("make a database in the rollback journal mode");
    connection
        .execute("ATTACH DATABASE ?1 AS beside", [attached])
        .expect("attach the database");
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER fault AFTER UPDATE ON source BEGIN INSERT INTO fault VALUES (1); END",
        )
        .expect("make the trigger that writes the attached table");
    connection
        .commit_hook(Some(move || std::fs::remove_file(&journal).is_err()))
        .expect("install the commit hook");
}

#[test]
fn a_lowered_ack_whose_commit_meets_an_io_error_and_whose_set_back_fails_marks_the_file() {
    let name = source("producer");
    let lost = "commit the write failed with code 5898";
    let rows = [
        (
            "wrapped-commit",
            MAX_FRAMES,
            BASE + 2,
            PortError::new(PortErrorKind::OutcomeUnknown, lost),
            COMMIT,
            (true, closed(), positions(BASE + 2, BASE + 2)),
        ),
        (
            "wrapped-refusal",
            MAX_FRAMES,
            BASE + 3,
            PortError::new(PortErrorKind::Refused, PAST),
            ROLLBACK,
            (false, Ok(at(BASE + 3)), positions(BASE + 3, BASE + 1)),
        ),
        (
            "wrapped-full-log",
            0,
            BASE + 2,
            PortError::new(PortErrorKind::Unavailable, LOG_FULL),
            ROLLBACK,
            (false, Ok(at(BASE + 3)), positions(BASE + 3, BASE + 1)),
        ),
    ];
    for (row, frames, through, answer, end, behind) in rows {
        let mut case = case(row);
        let (dir, created) = spool(&mut case);
        drop(created);
        let (mut owner, levels) = levels(&dir, None);
        let joined = IntakeSpool::open_sole(&dir).expect("a second handle joins the sole owner");
        lower(&owner);
        owner.frames = frames;
        failing_commit(&owner, &case.database(case.path().join("beside.db")));
        levels.take();
        *levels.armed.lock().expect("the arming's lock") = Some((SET, Authorization::Deny));
        assert_eq!(
            (
                owner.ack(&name, at(through)),
                levels.take(),
                owner.is_dead()
            ),
            (Err(answer), texts([LOWER, BEGIN, end, SET]), true),
            "{row}: the answer of the acknowledgement's body, its statements up to the denied set-back, and the \
             acknowledging handle closed"
        );
        assert_eq!(
            (
                file_faulted(&dir),
                joined.append(&name, &arrival("c")),
                stored(&dir)
            ),
            behind,
            "{row}: the file's mark, the joined handle's next append, and the stored positions behind it"
        );
        drop((owner, joined));
        case.remove();
    }
}

#[test]
fn the_arm_that_hands_a_wrapped_truncation_fault_to_the_mark_marks_the_file_under_a_hand_built_fault()
 {
    let name = source("producer");
    let mut case = case("wrapped-truncation");
    let (dir, owner, joined) = pair(&mut case);
    lower(&owner);
    let io = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_FSYNC);
    let wrapped =
        || crate::Fault::Engine("truncate the log", rusqlite::Error::SqliteFailure(io, None));
    let set_back = || OpenError::Failed {
        step: LIVE,
        code: 0,
    };
    let answer = owner.run(|_| {
        Err::<((), bool), _>(crate::Fault::Lowered(Some(Box::new(wrapped())), set_back()))
    });
    let truncation = PortError::new(
        PortErrorKind::Unavailable,
        "truncate the log failed with code 1034",
    );
    assert_eq!(
        (
            answer,
            owner.is_dead(),
            file_faulted(&dir),
            joined.append(&name, &arrival("c"))
        ),
        (Err(truncation), true, true, closed()),
        "wrapped-truncation: the truncating checkpoint's I/O error under a failed set-back marks the file"
    );
    drop((owner, joined));
    case.remove();
}

const JOINED: &str = "TOD_SPOOL_SOLE_JOINED_HANDLE";
const JOINED_CASE: &str = "tests::unsynced::another_process_stays_refused_while_a_joined_handle_outlives_the_handle_that_took_the_lock";

fn asked(dir: &Path) {
    let declined = |_: &dyn Fn() -> Duration, _: &OpenError| false;
    let road = |sole: bool| {
        let (hold, now) = (|at: &Path| File::open(at), std::time::Instant::now);
        IntakeSpool::enter_as(sole, dir, connect, hold, &File::sync_all, now, declined).map(drop)
    };
    for _ in std::io::stdin().lines().map_while(Result::ok) {
        println!("{REPORT}{:?}", (road(false), road(true)));
    }
}

#[test]
fn another_process_stays_refused_while_a_joined_handle_outlives_the_handle_that_took_the_lock() {
    if let Some(dir) = std::env::var_os(JOINED) {
        return asked(Path::new(&dir));
    }
    let mut case = case("sole-joined-outlives");
    let (dir, owner) = owned(&mut case);
    let joined = IntakeSpool::open(&dir).expect("a plain open joins through the entry");
    let child = Command::new(std::env::current_exe().expect("the test binary's path"))
        .args([JOINED_CASE, "--exact", "--nocapture", "--test-threads=1"])
        .env(JOINED, &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the child");
    let mut child = Started(child);
    let id = child.0.id().to_string();
    let noted = case.file(case.path().join("child.pid"));
    std::fs::write(&noted, &id).expect("write the child's id");
    assert_eq!(
        std::fs::read_to_string(&noted).ok(),
        Some(id),
        "the child's id reads back as written"
    );
    let mut input = child.0.stdin.take().expect("the child's input");
    let output = child.0.stdout.take().expect("the child's output");
    let mut lines = BufReader::new(output).lines().map_while(Result::ok);
    let mut report = || {
        input.write_all(b"ask\n").expect("ask the child");
        lines.find_map(|line| {
            line.find(REPORT)
                .map(|at| line[at + REPORT.len()..].to_owned())
        })
    };
    let held = "Err(Failed { step: \"hold the live spool\", code: 0 })";
    let refused = Some(format!("({held}, {held})"));
    assert_eq!(
        report(),
        refused,
        "beside the owner's two handles the child's open and its sole open answer the held live lock"
    );
    drop(owner);
    assert_eq!(
        report(),
        refused,
        "behind the drop of the handle whose open took the lock, the joined handle keeps the file's entry and \
         the entry keeps the lock: the child's two opens answer the held live lock"
    );
    drop(joined);
    assert_eq!(
        report(),
        Some("(Ok(()), Ok(()))".to_owned()),
        "behind the drop of the joined handle, the file's last, the child opens in each mode"
    );
    drop(input);
    let ended = child.0.wait().expect("the child ends");
    assert!(ended.success(), "the child's own run passes: {ended}");
    drop(child);
    case.remove();
}

#[test]
fn a_join_and_its_first_lowered_ack_inside_a_last_close_whose_checkpoint_fails_mark_the_file_and_lose_nothing()
 {
    let name = source("producer");
    for (row, refused) in [("restored", false), ("restore-refused", true)] {
        let mut case = case(&format!("sole-close-failed-{row}"));
        let (dir, mut owner) = owned(&mut case);
        let seen = Arc::new(Mutex::new(None));
        let (inside, spool_dir, through) = (Arc::clone(&seen), dir.clone(), name.clone());
        let close = move |_: &mut rusqlite::functions::Context<'_>| {
            let share = Share::take(&spool_dir.join(FILE_NAME));
            let gate = share.map(|share| share.with(|entry| entry.gate));
            let joined =
                IntakeSpool::open(&spool_dir).expect("a plain open joins inside the close");
            let answers = [
                joined.append(&through, &arrival("a")).map(drop),
                joined.append(&through, &arrival("b")).map(drop),
                joined.ack(&through, at(BASE + 1)),
            ];
            let read = (gate, answers);
            *inside.lock().expect("the record's lock") = Some((read, image(&spool_dir), joined));
            let error = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_FSYNC);
            Err::<i64, _>(rusqlite::Error::SqliteFailure(error, None))
        };
        owner
            .lock()
            .as_ref()
            .expect("a live connection")
            .create_scalar_function("spool_close", 0, FunctionFlags::SQLITE_UTF8, close)
            .expect("register the function of the close");
        owner.truncate_sql = "SELECT spool_close()";
        let counted = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counter = Arc::clone(&counted);
        owner
            .lock()
            .as_mut()
            .expect("a live connection")
            .authorizer(Some(
                move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
                    AuthAction::Pragma { pragma_name, .. }
                        if pragma_name.eq_ignore_ascii_case("busy_timeout") =>
                    {
                        let read = counter.fetch_add(1, Ordering::Relaxed) + 1;
                        if refused && read == 2 {
                            Authorization::Deny
                        } else {
                            Authorization::Allow
                        }
                    }
                    _ => Authorization::Allow,
                },
            ))
            .expect("install the authorizer");
        let me = std::thread::current().id();
        drop(owner);
        let found = seen.lock().expect("the record's lock").take();
        let (read, files, joined) = found.expect("the last close ran its checkpoint's statement");
        assert_eq!(
            (
                read,
                file_faulted(&dir),
                image(&dir) == files,
                counted.load(Ordering::Relaxed)
            ),
            ((Some(Some(me)), [Ok(()), Ok(()), Ok(())]), true, true, 2),
            "{row}: the statement ran inside the gate that the dropping thread took, the joined handle's two appends \
             and its lowered acknowledgement passed, the statement's I/O error marked the file, both files keep the \
             bytes that the statement read, and the authorizer counted two reads of the busy timeout, the \
             checkpoint's and the restore's, of which it denied the restore's in restore-refused alone"
        );
        drop(joined);
        assert!(
            files.1.as_ref().is_some_and(|log| log.len() > 32) && image(&dir) == files,
            "{row}: the marked joined handle's drop runs no checkpoint: the log that stood with frames and the main \
             file keep the bytes that the statement read"
        );
        let opened = IntakeSpool::open(&dir).expect("the next first open");
        let batch = opened.read(&name, Position::START, 8).expect("read");
        assert_eq!(
            (log_length(&dir), batch.arrivals(), opened.acked(&name)),
            (0, [arrival("b")].as_slice(), Ok(at(BASE + 1))),
            "{row}: behind the joined handle's drop the next first open empties the log, and the delivery above \
             the acknowledged position reads back"
        );
        drop(opened);
        case.remove();
    }
}

#[test]
fn a_last_close_whose_checkpoint_fails_with_no_lowered_ack_or_no_io_error_leaves_the_file_unmarked()
{
    let name = source("producer");
    let rows = [
        ("unlowered-io", false, rusqlite::ffi::SQLITE_IOERR_FSYNC),
        ("lowered-full", true, rusqlite::ffi::SQLITE_FULL),
    ];
    for (row, acks, code) in rows {
        let mut case = case(&format!("sole-close-failed-unmarked-{row}"));
        let (dir, mut owner) = owned(&mut case);
        let seen = Arc::new(Mutex::new(None));
        let (inside, spool_dir, through) = (Arc::clone(&seen), dir.clone(), name.clone());
        let close = move |_: &mut rusqlite::functions::Context<'_>| {
            let joined =
                IntakeSpool::open(&spool_dir).expect("a plain open joins inside the close");
            let mut answers = vec![
                joined.append(&through, &arrival("a")).map(drop),
                joined.append(&through, &arrival("b")).map(drop),
            ];
            if acks {
                answers.push(joined.ack(&through, at(BASE + 1)));
            }
            let read = (answers, file_lowered(&spool_dir));
            *inside.lock().expect("the record's lock") = Some((read, joined));
            let error = rusqlite::ffi::Error::new(code);
            Err::<i64, _>(rusqlite::Error::SqliteFailure(error, None))
        };
        owner
            .lock()
            .as_ref()
            .expect("a live connection")
            .create_scalar_function("spool_close", 0, FunctionFlags::SQLITE_UTF8, close)
            .expect("register the function of the close");
        owner.truncate_sql = "SELECT spool_close()";
        drop(owner);
        let found = seen.lock().expect("the record's lock").take();
        let (read, joined) = found.expect("the last close ran its checkpoint's statement");
        let answered = vec![Ok(()); 2 + usize::from(acks)];
        assert_eq!(
            (
                read,
                file_faulted(&dir),
                joined.append(&name, &arrival("c"))
            ),
            ((answered, acks), false, Ok(at(BASE + 3))),
            "{row}: the joined handle's answers inside the statement and the file's lowered flag there, the file \
             unmarked behind the statement's error, and the joined handle's next append"
        );
        drop(joined);
        case.remove();
    }
}

#[test]
fn a_join_inside_the_close_of_a_sole_owner_s_one_handle_closes_last_and_empties_the_log() {
    let name = source("producer");
    let mut case = case("sole-close-joined");
    let (dir, owner) = owned(&mut case);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (inside, spool_dir, appended) = (Arc::clone(&seen), dir.clone(), name.clone());
    let close = super::AtClose(move || {
        let share = Share::take(&spool_dir.join(FILE_NAME));
        let gate = share.map(|share| share.with(|entry| entry.gate));
        let joined = IntakeSpool::open(&spool_dir);
        let answer = joined.map(|joined| joined.append(&appended, &arrival("a")));
        inside
            .lock()
            .expect("the record's lock")
            .push((gate, answer));
    });
    owner
        .lock()
        .as_ref()
        .expect("a live connection")
        .create_scalar_function(
            "spool_test_close",
            0,
            FunctionFlags::SQLITE_UTF8,
            move |_| {
                let _ = &close;
                Ok(0_i64)
            },
        )
        .expect("make the function that the close frees");
    drop(owner);
    let answers = std::mem::take(&mut *seen.lock().expect("the record's lock"));
    assert_eq!(
        (answers, kept_log(&dir)),
        (vec![(Some(None), Ok(Ok(at(BASE + 1))))], EMPTY),
        "inside the owner's close the gate that its step took stands released, a plain open joins and appends, \
         and its drop, the file's last, empties the log"
    );
    let opened = IntakeSpool::open(&dir).expect("the next first open");
    let batch = opened.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")].as_slice(),
        "the next first open reads the arrival"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_last_close_whose_checkpoint_a_reader_holds_leaves_the_log_s_bytes_and_loses_nothing() {
    let name = source("producer");
    let mut case = case("sole-close-held");
    let (dir, owner) = owned(&mut case);
    for key in ["a", "b", "c"] {
        owner.append(&name, &arrival(key)).expect("append");
    }
    assert_eq!(
        (owner.ack(&name, at(BASE + 1)), file_lowered(&dir)),
        (Ok(()), true),
        "the lowered acknowledgement"
    );
    owner
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(Duration::from_secs(3_600))
        .expect("set a long busy timeout");
    let seen = Arc::new(Mutex::new(None));
    let (inside, file) = (Arc::clone(&seen), dir.join(FILE_NAME));
    let close = super::AtClose(move || {
        let share = Share::take(&file);
        let read = share.map(|share| share.with(|entry| (entry.gate, entry.faulted)));
        *inside.lock().expect("the record's lock") = read;
    });
    owner
        .lock()
        .as_ref()
        .expect("a live connection")
        .create_scalar_function(
            "spool_test_close",
            0,
            FunctionFlags::SQLITE_UTF8,
            move |_| {
                let _ = &close;
                Ok(0_i64)
            },
        )
        .expect("make the function that the close frees");
    let reader = other(&dir, Duration::from_secs(5));
    reader
        .set_db_config(HOLD, true)
        .expect("hold the reader's close checkpoint");
    reader.execute_batch("BEGIN").expect("begin the read");
    let count = |sql| reader.query_row(sql, [], |row| row.get::<_, i64>(0));
    let read = count("SELECT count(*) FROM delivery").expect("read at the log's end");
    let stood = std::fs::read(log_of(&dir)).expect("read the log");
    let past = stood
        .len()
        .checked_sub(32)
        .expect("the log stands past its header");
    let frames = u32::try_from(past / (24 + 4_096)).expect("a count of frames");
    drop(owner);
    let within = seen.lock().expect("the record's lock").take();
    assert_eq!(
        (read, kept_log(&dir), within),
        (2, (Some(Log(stood)), Some(frames)), Some((None, false))),
        "a reader at the log's end holds the last close's checkpoint back: the log keeps its bytes, the index \
         counts each of its frames copied, and inside the connection's close the gate stands released and the \
         file unmarked"
    );
    reader.execute_batch("COMMIT").expect("end the read");
    drop(reader);
    let length = log_length(&dir);
    drop(positioned());
    let opened = IntakeSpool::open_sole(&dir).expect("the next first open");
    let rewritten = positioned();
    let batch = opened.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (
            rewritten,
            batch.arrivals(),
            opened.acked(&name),
            log_length(&dir)
        ),
        (
            pieces(length, 4_096),
            [arrival("b"), arrival("c")].as_slice(),
            Ok(at(BASE + 1)),
            0
        ),
        "behind the reader's close the next first open, a sole one, reads and writes the log's header and frames \
         once and empties the log, and the deliveries above the acknowledged position read back"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_last_close_that_finds_the_gate_held_by_another_thread_or_its_own_runs_no_checkpoint() {
    let name = source("producer");
    let other = std::thread::spawn(|| std::thread::current().id());
    let other = other.join().expect("the other thread's id");
    let me = std::thread::current().id();
    for (row, holder, whose) in [("other", other, "another"), ("own", me, "the dropping")] {
        let mut case = case(&format!("sole-close-gate-held-{row}"));
        let (dir, owner) = owned(&mut case);
        owner.append(&name, &arrival("a")).expect("append");
        let planted = Share::take(&dir.join(FILE_NAME)).expect("a share of the owner's entry");
        planted.with(|entry| entry.gate = Some(holder));
        drop(planted);
        let stood = kept_log(&dir);
        drop(owner);
        assert_eq!(
            (
                stood.0.as_ref().is_some_and(|log| log.0.len() > 32),
                kept_log(&dir)
            ),
            (true, stood),
            "{row}: the last close that finds {whose} thread's id in the gate leaves the log that stood with \
             frames and the index's count of copied frames"
        );
        let opened = IntakeSpool::open(&dir).expect("the next first open");
        let batch = opened.read(&name, Position::START, 8).expect("read");
        assert_eq!(
            (batch.arrivals(), log_length(&dir)),
            ([arrival("a")].as_slice(), 0),
            "{row}: the next first open empties the log, and the delivery reads back"
        );
        drop(opened);
        case.remove();
    }
}

#[test]
fn the_last_close_of_a_handle_that_a_call_left_lowered_runs_no_checkpoint_and_loses_nothing() {
    let name = source("producer");
    let mut case = case("sole-close-left-lowered");
    let (dir, owner) = owned(&mut case);
    owner.append(&name, &arrival("a")).expect("append");
    owner.lowered.store(true, Ordering::Relaxed);
    let stood = kept_log(&dir);
    drop(owner);
    assert_eq!(
        (
            stood.0.as_ref().is_some_and(|log| log.0.len() > 32),
            kept_log(&dir)
        ),
        (true, stood),
        "the last close of a handle whose lowered flag a call left set leaves the log that stood with frames and \
         the index's count of copied frames"
    );
    let opened = IntakeSpool::open(&dir).expect("the next first open");
    let batch = opened.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (batch.arrivals(), log_length(&dir)),
        ([arrival("a")].as_slice(), 0),
        "the next first open empties the log, and the delivery reads back"
    );
    drop(opened);
    case.remove();
}

#[test]
fn the_last_close_of_a_shared_handle_prepares_no_checkpoint_statement() {
    let mut case = case("shared-close-statements");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (handle, levels) = recorded(&dir, None, Lock::Shared);
    handle
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    levels.take();
    let stood = kept_log(&dir).0.is_some_and(|log| log.0.len() > 32);
    drop(handle);
    assert_eq!(
        (stood, levels.take(), kept_log(&dir)),
        (true, Vec::new(), (None, None)),
        "a shared handle's close, the file's last, prepares no statement on the level, of a transaction or of a \
         checkpoint, and the engine's close removes the log that stood with frames and its index"
    );
    case.remove();
}

#[test]
fn a_sole_owner_s_last_close_opens_the_log_by_its_name_behind_a_complete_truncation_alone() {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    let name = source("producer");
    let rows = [
        (
            "lowered",
            true,
            false,
            true,
            closed(),
            ["b", "c"].as_slice(),
        ),
        (
            "unlowered",
            false,
            false,
            false,
            Ok(at(BASE + 4)),
            &["a", "b", "c", "d"],
        ),
        (
            "held",
            true,
            true,
            false,
            Ok(at(BASE + 4)),
            &["b", "c", "d"],
        ),
    ];
    for (row, acks, held, marked, appended, kept) in rows {
        let mut case = case(&format!("sole-close-log-sync-{row}"));
        let (dir, owner) = owned(&mut case);
        for key in ["a", "b", "c"] {
            owner.append(&name, &arrival(key)).expect("append");
        }
        if acks {
            assert_eq!(owner.ack(&name, at(BASE + 1)), Ok(()), "{row}: the ack");
        }
        let reader = held.then(|| {
            let reader = other(&dir, Duration::from_secs(5));
            reader
                .set_db_config(HOLD, true)
                .expect("hold the reader's close checkpoint");
            reader.execute_batch("BEGIN").expect("begin the read");
            let count = "SELECT count(*) FROM delivery";
            let read = reader.query_row(count, [], |row| row.get::<_, i64>(0));
            assert_eq!(
                read,
                Ok(2),
                "{row}: the reader stands at the log's end, behind the ack"
            );
            reader
        });
        let seen = Arc::new(Mutex::new(None));
        let (inside, spool_dir, truncate) = (Arc::clone(&seen), dir.clone(), owner.truncate_sql);
        let away = dir.join("spool.db-wal.away");
        let taken = away.clone();
        let trace = move |event: TraceEvent<'_>| {
            if let TraceEvent::Profile(statement, _) = event
                && statement.sql() == truncate
            {
                let joined = IntakeSpool::open(&spool_dir);
                let length = std::fs::metadata(log_of(&spool_dir)).map(|log| log.len());
                let moved = std::fs::rename(log_of(&spool_dir), &taken);
                *inside.lock().expect("the record's lock") = Some((joined, length, moved));
            }
        };
        owner
            .lock()
            .as_mut()
            .expect("a live connection")
            .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(trace))
            .expect("install the trace");
        let stood = log_length(&dir);
        drop(owner);
        let found = seen.lock().expect("the record's lock").take();
        let (joined, length, moved) = found.expect("the last close ran its checkpoint");
        std::fs::rename(&away, log_of(&dir)).expect("give the log its name back");
        let joined = joined.expect("a plain open joins inside the close");
        assert_eq!(
            (
                length.ok(),
                moved.is_ok(),
                file_faulted(&dir),
                joined.append(&name, &arrival("d")),
            ),
            (Some(if held { stood } else { 0 }), true, marked, appended),
            "{row}: at the end of the checkpoint's statement the log stands at 0 bytes behind a complete \
             truncation and at its length behind a held one, and with the log's name taken away there the close \
             opens the log by its name behind a complete truncation alone: the failed open marks the file where a \
             lowered ack stands, and a joined handle's next append answers by the mark"
        );
        drop(reader);
        drop(joined);
        let opened = IntakeSpool::open(&dir).expect("the next first open");
        let batch = opened.read(&name, Position::START, 8).expect("read");
        let kept: Vec<_> = kept.iter().map(|key| arrival(key)).collect();
        assert_eq!(
            (batch.arrivals(), log_length(&dir)),
            (kept.as_slice(), 0),
            "{row}: the next first open reads every append that answered Ok, and the log stands at 0 bytes"
        );
        drop(opened);
        case.remove();
    }
}

thread_local! {
    static SYNCED: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn note_length(log: &File) {
    let length = log.metadata().expect("the log's metadata").len();
    SYNCED.with_borrow_mut(|lengths| lengths.push(length));
}

fn passing_sync(log: &File) -> std::io::Result<()> {
    note_length(log);
    log.sync_all()
}

fn failing_sync(log: &File) -> std::io::Result<()> {
    note_length(log);
    Err(std::io::Error::other("a refused sync"))
}

#[test]
fn a_sole_owner_s_last_close_syncs_the_emptied_log_once_and_a_failed_sync_marks_a_lowered_file() {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    type LogSync = fn(&File) -> std::io::Result<()>;
    let name = source("producer");
    let rows: [(_, _, LogSync, _); 3] = [
        ("lowered-passing", true, passing_sync, false),
        ("lowered-failing", true, failing_sync, true),
        ("unlowered-failing", false, failing_sync, false),
    ];
    for (row, acks, sync, marked) in rows {
        let mut case = case(&format!("sole-close-sync-counted-{row}"));
        let (dir, mut owner) = owned(&mut case);
        for key in ["a", "b", "c"] {
            owner.append(&name, &arrival(key)).expect("append");
        }
        let answer = acks.then(|| owner.ack(&name, at(BASE + 1)));
        assert_eq!(
            (answer, file_lowered(&dir)),
            (acks.then_some(Ok(())), acks),
            "{row}: the file holds a lowered commit where the owner acknowledged"
        );
        let seen = Arc::new(Mutex::new(None));
        let (inside, spool_dir, truncate) = (Arc::clone(&seen), dir.clone(), owner.truncate_sql);
        let trace = move |event: TraceEvent<'_>| {
            if let TraceEvent::Profile(statement, _) = event
                && statement.sql() == truncate
            {
                *inside.lock().expect("the record's lock") = Some(IntakeSpool::open(&spool_dir));
            }
        };
        owner
            .lock()
            .as_mut()
            .expect("a live connection")
            .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(trace))
            .expect("install the trace");
        owner.log_sync = sync;
        let stood = log_length(&dir) > 32;
        drop(owner);
        let found = seen.lock().expect("the record's lock").take();
        let joined = found.expect("the last close ran its checkpoint");
        let joined = joined.expect("a plain open joins inside the close");
        assert_eq!(
            (stood, SYNCED.take(), file_faulted(&dir), joined.is_dead()),
            (true, vec![0], marked, marked),
            "{row}: the log held frames ahead of the drop, the close called the handle's sync one time, on the log \
             at 0 bytes, and the file is marked where that sync fails beside a lowered commit, which the joined \
             handle's fault question answers ahead of any call on it"
        );
        drop(joined);
        case.remove();
    }
}

#[test]
fn a_sole_owner_s_last_close_syncs_the_emptied_log_where_the_restore_of_the_busy_timeout_fails() {
    let mut case = case("sole-close-sync-restore-refused");
    let (dir, mut owner) = owned(&mut case);
    lower(&owner);
    assert!(file_lowered(&dir), "the file holds a lowered commit");
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = Arc::clone(&reads);
    owner
        .lock()
        .as_mut()
        .expect("a live connection")
        .authorizer(Some(
            move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("busy_timeout")
                        && counter.fetch_add(1, Ordering::Relaxed) == 1 =>
                {
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            },
        ))
        .expect("install the authorizer");
    owner.log_sync = passing_sync;
    let stood = log_length(&dir) > 32;
    drop(owner);
    assert_eq!(
        (
            stood,
            reads.load(Ordering::Relaxed),
            SYNCED.take(),
            log_length(&dir)
        ),
        (true, 2, vec![0], 0),
        "the log held frames ahead of the drop, the authorizer counted two reads of the busy timeout, the \
         checkpoint's and the restore's, of which it denied the second, the close called the handle's sync one \
         time, on the log at 0 bytes, and the log stands empty"
    );
    case.remove();
}

thread_local! {
    static MAIN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static GATES: std::cell::RefCell<Vec<Option<Option<std::thread::ThreadId>>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn gate_noting_sync(log: &File) -> std::io::Result<()> {
    let share = MAIN.with_borrow(|main| main.as_deref().and_then(Share::take));
    // `Some(None)` is a free gate on an owned entry, and `None` is a lookup that found no owned entry.
    let gate = share.and_then(|share| share.with(|entry| entry.owned().then_some(entry.gate)));
    GATES.with_borrow_mut(|gates| gates.push(gate));
    passing_sync(log)
}

#[test]
fn a_sole_owner_s_last_close_syncs_the_emptied_log_inside_the_gate_that_it_took() {
    let mut case = case("sole-close-sync-gated");
    let (dir, mut owner) = owned(&mut case);
    lower(&owner);
    MAIN.set(Some(dir.join(FILE_NAME)));
    owner.log_sync = gate_noting_sync;
    let (stood, me) = (log_length(&dir) > 32, std::thread::current().id());
    drop(owner);
    assert_eq!(
        (stood, SYNCED.take(), GATES.take()),
        (true, vec![0], vec![Some(Some(me))]),
        "the log held frames ahead of the drop, the close called the handle's sync one time, on the log at 0 bytes, \
         and the dropping thread held the file's gate at that call"
    );
    case.remove();
}

#[cfg(target_os = "linux")]
#[test]
fn the_sync_that_a_built_handle_keeps_passes_on_the_log_and_answers_the_system_s_error_on_the_null_device()
 {
    let mut case = case("sole-close-built-sync");
    let (dir, owner) = owned(&mut case);
    let synced = |path: &Path| {
        let file = File::open(path).expect("open the file as the close opens the log");
        (owner.log_sync)(&file).map_err(|error| error.raw_os_error())
    };
    assert_eq!(
        (synced(&log_of(&dir)), synced(Path::new("/dev/null"))),
        (Ok(()), Err(Some(22))),
        "the function that a built handle keeps passes on the log and answers EINVAL on the null device, which has \
         no sync"
    );
    drop(owner);
    case.remove();
}

#[test]
fn a_sole_owner_s_last_close_leaves_a_lowered_file_unmarked_where_the_restore_fails_and_the_sync_passes()
 {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    let mut case = case("sole-close-restore-refused-unmarked");
    let (dir, mut owner) = owned(&mut case);
    lower(&owner);
    assert!(file_lowered(&dir), "the file holds a lowered commit");
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = Arc::clone(&reads);
    owner
        .lock()
        .as_mut()
        .expect("a live connection")
        .authorizer(Some(
            move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("busy_timeout")
                        && counter.fetch_add(1, Ordering::Relaxed) == 1 =>
                {
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            },
        ))
        .expect("install the authorizer");
    let seen = Arc::new(Mutex::new(None));
    let (inside, spool_dir, truncate) = (Arc::clone(&seen), dir.clone(), owner.truncate_sql);
    let trace = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event
            && statement.sql() == truncate
        {
            *inside.lock().expect("the record's lock") = Some(IntakeSpool::open(&spool_dir));
        }
    };
    owner
        .lock()
        .as_mut()
        .expect("a live connection")
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(trace))
        .expect("install the trace");
    owner.log_sync = passing_sync;
    let stood = log_length(&dir) > 32;
    drop(owner);
    let found = seen.lock().expect("the record's lock").take();
    let joined = found.expect("the last close ran its checkpoint");
    let joined = joined.expect("a plain open joins inside the close");
    assert_eq!(
        (
            stood,
            reads.load(Ordering::Relaxed),
            SYNCED.take(),
            file_faulted(&dir)
        ),
        (true, 2, vec![0], false),
        "the log held frames ahead of the drop, the authorizer counted two reads of the busy timeout, of which it \
         denied the restore's, the close called the handle's sync one time, on the log at 0 bytes, and the \
         restore's error leaves the file unmarked where that sync passes beside a lowered commit"
    );
    drop(joined);
    case.remove();
}
