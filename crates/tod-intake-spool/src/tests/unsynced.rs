use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::hooks::{AuthAction, Authorization, TransactionOperation};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN};

use super::{
    AFTER_METADATA, BASE, arrival, at, case, other, pragma, short, source, spool, watching,
};
use crate::{FILE_FULL, FILE_NAME, IntakeSpool, LOG_FULL, MAX_FRAMES, sidecar};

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

/// `levels` adopts a connection whose authorizer records into the returned `Levels`. After `adopt` returns,
/// `levels` clears the record and stores `armed`. The authorizer returns the stored answer for the statement that
/// `armed` names and `Authorization::Allow` for every other statement.
fn levels(dir: &Path, armed: Option<(&'static str, Authorization)>) -> (IntakeSpool, Arc<Levels>) {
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
    let handle = IntakeSpool::adopt(connection, &path, None, None, &File::sync_all)
        .expect("adopt the connection");
    levels.take();
    *levels.armed.lock().expect("the arming's lock") = armed;
    (handle, levels)
}

#[test]
fn an_ack_that_keeps_its_handle_leaves_the_level_at_full() {
    let mut case = case("kept-level");
    let (dir, created) = spool(&mut case);
    drop(created);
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
    drop(handle);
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
    let (_, handle) = spool(&mut case);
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
fn a_marked_handle_reads_as_closed_at_once_and_its_first_call_changes_nothing_stored() {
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
        let handle = IntakeSpool::open(&dir).expect("open");
        handle.lowered.store(true, Ordering::Relaxed);
        let first = match row {
            "append-first" => handle.append(&name, &arrival("b")).map(drop),
            "ack-first" => handle.ack(&name, at(BASE + 1)),
            _ => closed.clone(),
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
    let (dir, handle) = spool(&mut case);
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
        let peer = Arc::new(IntakeSpool::open(&dir).expect("a peer opens"));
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
