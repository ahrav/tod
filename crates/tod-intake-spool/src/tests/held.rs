use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::Intake;
use tod_core::records::Timestamp;

use super::recorded::{CHANGE, Change};
use super::scratch::Scratch;
use super::{BASE, PROBED, READ_LOCKED, arrival, at, case, other, positioned, source, spool};
use crate::{
    FILE_NAME, Gate, IntakeSpool, Lock, OpenError, Share, connect, sidecar, sleep_to_retry,
};

const SUFFIXES: [&str; 3] = ["", "-wal", "-shm"];

fn file(dir: &Path, suffix: &str) -> PathBuf {
    sidecar(&dir.join(FILE_NAME), suffix)
}

fn main_and_log(dir: &Path) -> [Vec<u8>; 2] {
    ["", "-wal"].map(|suffix| fs::read(file(dir, suffix)).expect("a file of the spool"))
}

fn lay(at: &Path, bytes: &[u8]) {
    let mut options = OpenOptions::new();
    let options = options.write(true).create(true).truncate(true).mode(0o600);
    let laid = options.open(at).and_then(|mut file| file.write_all(bytes));
    laid.expect("the file is laid");
}

/// A spool whose delivery stands in the log alone, as a process that ended by a signal leaves it.
fn killed(case: &mut Scratch) -> PathBuf {
    let (dir, created) = spool(case);
    drop(created);
    let handle = IntakeSpool::open(&dir).expect("open");
    let appended = handle.append(&source("one"), &arrival("a"));
    assert_eq!(appended, Ok(at(BASE + 1)));
    let read = |suffix| fs::read(file(&dir, suffix)).expect("a file of the live spool");
    let stood = SUFFIXES.map(read);
    drop(handle);
    for (suffix, bytes) in SUFFIXES.into_iter().zip(stood) {
        lay(&file(&dir, suffix), &bytes);
    }
    assert!(main_and_log(&dir)[1].len() > 32);
    dir
}

#[test]
fn a_held_handle_and_its_joiner_read_the_log_s_rows_and_their_drops_leave_the_file_and_the_log() {
    let mut case = case("held-reads");
    let dir = killed(&mut case);
    let before = main_and_log(&dir);
    for joiner_last in [false, true] {
        let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
        let joiner = IntakeSpool::open_sole(&dir).expect("a joining handle");
        for handle in [&held, &joiner] {
            assert_eq!(handle.last(&source("one")), Ok(at(BASE + 1)));
        }
        assert!(main_and_log(&dir) == before, "beside the two handles");
        let (first, last) = if joiner_last {
            (held, joiner)
        } else {
            (joiner, held)
        };
        drop(first);
        drop(last);
        assert!(main_and_log(&dir) == before, "behind the last drop");
    }
    case.remove();
}

#[test]
fn a_held_open_refuses_to_join_an_unheld_sole_owner() {
    let mut case = case("held-join-unheld");
    let dir = killed(&mut case);
    let owner = IntakeSpool::open_sole(&dir).expect("a sole owner");
    let refused = IntakeSpool::open_sole_held(&dir).map(drop);
    let (step, code) = ("hold the live spool", 0);
    assert_eq!(refused, Err(OpenError::Failed { step, code }));
    let appended = owner.append(&source("one"), &arrival("b"));
    assert_eq!(appended, Ok(at(BASE + 2)));
    drop(owner);
    let mut owner = Some(IntakeSpool::open_sole(&dir).expect("a sole owner"));
    let retry = |_: &dyn Fn() -> Duration, _: &OpenError| owner.take().is_some();
    let (hold, now) = (|dir: &Path| File::open(dir), std::time::Instant::now);
    let lock = Some(Lock::Held);
    let held = IntakeSpool::enter_by(lock, &dir, connect, hold, &File::sync_all, now, retry);
    let held = held.expect("the held open retries after the sole owner drops");
    assert!(owner.is_none());
    let joiner = IntakeSpool::open_sole_held(&dir).expect("a join while held");
    drop((held, joiner));
    case.remove();
}

#[test]
fn a_fold_beside_a_joiner_empties_the_log_once_and_the_last_drop_empties_it_again() {
    let mut case = case("held-folds");
    let dir = killed(&mut case);
    let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let joiner = IntakeSpool::open_sole(&dir).expect("a joining handle");
    assert_eq!(held.fold(), Ok(()));
    assert_eq!(main_and_log(&dir)[1].len(), 0, "the log is empty");
    let appended = joiner.append(&source("one"), &arrival("b"));
    assert_eq!(appended, Ok(at(BASE + 2)));
    let before = main_and_log(&dir);
    assert_eq!((held.fold(), joiner.fold()), (Ok(()), Ok(())));
    assert!(main_and_log(&dir) == before, "a second call copies nothing");
    drop((held, joiner));
    assert_eq!(main_and_log(&dir)[1].len(), 0, "the last drop's pass");
    let plain = IntakeSpool::open_sole(&dir).expect("a sole handle");
    assert_eq!(plain.last(&source("one")), Ok(at(BASE + 2)));
    drop(plain);
    case.remove();
}

#[test]
fn a_held_open_reads_the_log_and_neither_writes_nor_syncs_it() {
    let mut case = case("held-calls");
    let dir = killed(&mut case);
    let inode = |at: &Path| fs::metadata(at).expect("an entry of the spool").ino();
    let (log, synced) = (file(&dir, "-wal"), RefCell::new(Vec::new()));
    let sync = |file: &File| {
        synced.borrow_mut().push(file.metadata()?.ino());
        file.sync_all()
    };
    let (hold, now) = (|dir: &Path| File::open(dir), std::time::Instant::now);
    drop(positioned());
    let lock = Some(Lock::Held);
    let held = IntakeSpool::enter_by(lock, &dir, connect, hold, &sync, now, sleep_to_retry);
    let calls = positioned();
    let held = held.expect("a held handle");
    assert!(calls.len() > 1, "the header and a frame: {calls:?}");
    assert!(calls.iter().all(|(call, ..)| *call == "read"), "{calls:?}");
    assert!(synced.borrow().contains(&inode(&dir)), "the directory");
    assert!(!synced.borrow().contains(&inode(&log)), "the log");
    drop(held);
    case.remove();
}

#[test]
fn each_handle_of_a_held_spool_refuses_a_write_and_writes_behind_the_fold() {
    let mut case = case("held-writes");
    let dir = killed(&mut case);
    let before = main_and_log(&dir);
    let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let joiner = IntakeSpool::open_sole(&dir).expect("a joining handle");
    let (one, last) = (source("one"), at(BASE + 1));
    let refusal = PortError::new(
        PortErrorKind::Unavailable,
        "begin the write failed with code 5",
    );
    for handle in [&held, &joiner] {
        let appended = handle.append(&one, &arrival("b"));
        assert_eq!(appended, Err(refusal.clone()));
        assert_eq!(handle.ack(&one, last), Err(refusal.clone()));
        assert_eq!((handle.last(&one), handle.is_dead()), (Ok(last), false));
    }
    assert!(main_and_log(&dir) == before);
    assert_eq!(held.fold(), Ok(()));
    for (handle, key, position) in [(&held, "b", BASE + 2), (&joiner, "c", BASE + 3)] {
        assert_eq!(handle.append(&one, &arrival(key)), Ok(at(position)));
        assert_eq!(handle.ack(&one, at(position)), Ok(()));
    }
    drop((held, joiner));
    case.remove();
}

const SYNC: OpenError = OpenError::Failed {
    step: "sync the spool's log",
    code: 5,
};

fn failed(_: &File) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(5))
}

fn failed_at_an_empty_log(log: &File) -> std::io::Result<()> {
    match log.metadata()?.len() {
        0 => failed(log),
        _ => Ok(()),
    }
}

thread_local! {
    static SYNCS: Cell<usize> = const { Cell::new(0) };
}

fn counted(_: &File) -> std::io::Result<()> {
    SYNCS.set(SYNCS.get() + 1);
    Ok(())
}

#[test]
fn a_fold_whose_sync_fails_changes_nothing_at_the_drop_and_owes_the_sync_to_the_next() {
    type Sync = fn(&File) -> std::io::Result<()>;
    let syncs: [(Sync, bool); 2] = [(failed, false), (failed_at_an_empty_log, true)];
    for (sync, passed) in syncs {
        let mut case = case("held-failed-sync");
        let dir = killed(&mut case);
        let before = main_and_log(&dir);
        let mut held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
        held.log_sync = sync;
        assert_eq!((held.fold(), held.fold()), (Err(SYNC), Err(SYNC)));
        let left = main_and_log(&dir);
        assert_eq!(left[1].is_empty(), passed, "the pass empties the log");
        assert_eq!(left == before, !passed);
        drop(held);
        assert!(main_and_log(&dir) == left, "behind the drop");
        case.remove();
    }
    let mut case = case("held-owed-sync");
    let dir = killed(&mut case);
    let mut held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    held.log_sync = failed_at_an_empty_log;
    assert_eq!(held.fold(), Err(SYNC));
    held.log_sync = counted;
    SYNCS.set(0);
    assert_eq!((held.fold(), SYNCS.get()), (Ok(()), 1));
    assert_eq!((held.fold(), SYNCS.get()), (Ok(()), 1), "nothing is owed");
    drop(held);
    case.remove();
}

static INSIDE: Barrier = Barrier::new(2);
static LEAVE: Barrier = Barrier::new(2);

fn stopped(log: &File) -> std::io::Result<()> {
    if !thread::panicking() {
        INSIDE.wait();
        LEAVE.wait();
    }
    failed(log)
}

fn stopped_at_last_sync(log: &File) -> std::io::Result<()> {
    if !thread::panicking() && log.metadata()?.len() == 0 {
        INSIDE.wait();
        LEAVE.wait();
    }
    log.sync_all()
}

#[test]
fn a_write_and_a_fold_beside_a_running_fold_answer_behind_it_and_the_fold_runs_the_failed_step() {
    let mut case = case("held-two-folds");
    let dir = killed(&mut case);
    let mut first = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let second = IntakeSpool::open_sole(&dir).expect("a joining handle");
    first.log_sync = stopped;
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
    let hour = Duration::from_secs(3_600);
    let set = second.lock().as_ref().map(|kept| kept.busy_timeout(hour));
    set.expect("an open handle").expect("no wait that ends");
    let before = main_and_log(&dir);
    let refusal = PortError::new(
        PortErrorKind::Unavailable,
        "begin the write failed with code 5",
    );
    for acknowledges in [false, true] {
        thread::scope(|scope| {
            let failing = scope.spawn(|| first.fold());
            INSIDE.wait();
            let waiting = scope.spawn(|| match acknowledges {
                true => second.ack(&source("one"), at(BASE + 1)),
                false => second.append(&source("one"), &arrival("b")).map(drop),
            });
            let queued = || share.with(|entry| entry.queue.len() + entry.acks) > 0;
            while !queued() && !waiting.is_finished() {
                thread::yield_now();
            }
            let waited = queued();
            LEAVE.wait();
            assert!(waited, "the writer queued before the fold was released");
            assert_eq!(failing.join().expect("the fold"), Err(SYNC));
            let written = waiting.join().expect("the write");
            assert_eq!(written, Err(refusal.clone()), "an ack: {acknowledges}");
        });
        assert!(main_and_log(&dir) == before, "an ack: {acknowledges}");
    }
    thread::scope(|scope| {
        let failing = scope.spawn(|| first.fold());
        INSIDE.wait();
        let waiting = scope.spawn(|| second.fold());
        while share.with(|entry| entry.acks) == 0 && !waiting.is_finished() {
            thread::yield_now();
        }
        LEAVE.wait();
        assert_eq!(failing.join().expect("the first fold"), Err(SYNC));
        assert_eq!(waiting.join().expect("the second fold"), Ok(()));
    });
    assert_eq!(main_and_log(&dir)[1].len(), 0, "the second fold's pass");
    drop(share);
    drop((first, second));
    let mut first = IntakeSpool::open_sole_held(&dir).expect("a held owner");
    let second = IntakeSpool::open_sole(&dir).expect("a joining handle");
    let next = case.spool("next");
    let now = Timestamp::from_millis(super::NOW + 2);
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share");
    for succeeds in [false, true] {
        first.log_sync = if succeeds {
            stopped_at_last_sync
        } else {
            stopped
        };
        thread::scope(|scope| {
            let folding = scope.spawn(|| first.fold());
            INSIDE.wait();
            let waits = share.with(|entry| entry.waits);
            let waiting = scope.spawn(|| second.replacement(&next, now).map(drop));
            while share.with(|entry| entry.waits) == waits && !waiting.is_finished() {
                thread::yield_now();
            }
            let waited = share.with(|entry| entry.waits) > waits;
            let absent = !next.exists();
            LEAVE.wait();
            assert!(waited && absent, "replacement waited with no successor");
            let (step, code) = ("begin the write", 5);
            let refused = OpenError::Failed { step, code };
            let folded = folding.join().expect("the fold");
            let made = waiting.join().expect("replacement");
            assert_eq!(folded, succeeds.then_some(()).ok_or(SYNC));
            assert_eq!(made, succeeds.then_some(()).ok_or(refused));
            assert_eq!(next.exists(), succeeds);
        });
    }
    drop(share);
    first.log_sync = File::sync_all;
    drop((first, second));
    case.remove();
}

#[test]
fn a_changed_log_is_refused_by_a_held_open_and_by_a_fold_and_keeps_its_bytes() {
    let mismatch = OpenError::Failed {
        step: "compare the log with the engine's index",
        code: 0,
    };
    let mut case = case("held-changed");
    let dir = killed(&mut case);
    let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let [main, mut log] = main_and_log(&dir);
    log[24] ^= 0xff;
    lay(&file(&dir, "-wal"), &log);
    assert_eq!(held.fold(), Err(mismatch.clone()), "the second step");
    drop(held);
    assert!(main_and_log(&dir) == [main.clone(), log.clone()]);
    let refused = IntakeSpool::open_sole_held(&dir).map(drop);
    assert_eq!(refused, Err(mismatch), "the first step");
    assert!(main_and_log(&dir) == [main, log]);
    case.remove();
}

#[test]
fn a_held_spool_makes_no_replacement_and_makes_one_behind_the_fold() {
    let mut case = case("held-replacement");
    let dir = killed(&mut case);
    let before = main_and_log(&dir);
    let next = case.spool("next");
    let now = Timestamp::from_millis(super::NOW + 2);
    let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let joiner = IntakeSpool::open_sole(&dir).expect("a joining handle");
    let (step, code) = ("begin the write", 5);
    for handle in [&held, &joiner] {
        let made = handle.replacement(&next, now).map(drop);
        assert_eq!(made, Err(OpenError::Failed { step, code }));
    }
    assert!(!next.exists(), "no directory is made");
    assert!(main_and_log(&dir) == before);
    assert_eq!(held.fold(), Ok(()));
    let made = joiner.replacement(&next, now).expect("a successor");
    drop((made, held, joiner));
    case.remove();
}

#[test]
fn a_replacement_of_an_open_spool_waits_for_no_other_thread_s_gate() {
    let mut case = case("held-open-gate");
    let dir = killed(&mut case);
    let spool = IntakeSpool::open_sole(&dir).expect("a sole handle");
    let next = case.spool("next");
    let now = Timestamp::from_millis(super::NOW + 2);
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
    let me = thread::current().id();
    let taken = share.with(|entry| entry.gate.replace(me));
    assert_eq!(taken, None, "a free gate");
    let gate = Gate(Some(share.0));
    let waits = share.with(|entry| entry.waits);
    let made = thread::scope(|scope| {
        let made = scope.spawn(|| spool.replacement(&next, now).map(drop));
        made.join().expect("the second thread")
    });
    assert_eq!(made, Ok(()));
    let stands = share.with(|entry| (entry.gate, entry.waits));
    assert_eq!(stands, (Some(me), waits), "the held gate and no wait");
    drop((gate, share, spool));
    case.remove();
}

fn deny_the_rollback(handle: &IntakeSpool) {
    let mut slot = handle.lock();
    let connection = slot.as_mut().expect("an open handle");
    let denied = connection.authorizer(Some(|context: AuthContext<'_>| match context.action {
        AuthAction::Transaction {
            operation: TransactionOperation::Rollback,
        } => Authorization::Deny,
        _ => Authorization::Allow,
    }));
    denied.expect("install the authorizer");
}

#[test]
fn a_fold_whose_rollback_fails_closes_its_handle_and_a_joiner_s_fold_passes() {
    let (step, code) = ("empty the spool's log", 23);
    let mut case = case("held-stuck");
    let dir = killed(&mut case);
    let before = main_and_log(&dir);
    let stuck = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    deny_the_rollback(&stuck);
    assert_eq!(stuck.fold(), Err(OpenError::Failed { step, code }));
    assert!(stuck.is_dead());
    drop(stuck);
    assert!(
        main_and_log(&dir) == before,
        "behind the only handle's drop"
    );

    let stuck = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let joiner = IntakeSpool::open_sole(&dir).expect("a joining handle");
    deny_the_rollback(&stuck);
    assert_eq!(stuck.fold(), Err(OpenError::Failed { step, code }));
    assert_eq!((stuck.is_dead(), joiner.is_dead()), (true, false));
    assert!(joiner.append(&source("one"), &arrival("b")).is_err());
    assert_eq!(joiner.fold(), Ok(()), "beside the closed handle");
    assert_eq!(main_and_log(&dir)[1].len(), 0, "the log is empty");
    let appended = joiner.append(&source("one"), &arrival("b"));
    assert_eq!(appended, Ok(at(BASE + 2)));
    drop((stuck, joiner));
    case.remove();
}

/// A held handle whose `fold` ended busy beside a reader at the log's end. The reader has closed.
fn held_back(case: &mut Scratch) -> (IntakeSpool, PathBuf) {
    let dir = killed(case);
    let held = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let wait = Duration::from_millis(20);
    let set = held.lock().as_ref().map(|kept| kept.busy_timeout(wait));
    set.expect("an open handle").expect("a short wait");
    let before = main_and_log(&dir);
    let reader = other(&dir, wait);
    let kept = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
    let kept = reader.set_db_config(kept, true);
    kept.expect("the close copies nothing");
    let pinned = reader.execute_batch("BEGIN; SELECT count(*) FROM delivery");
    pinned.expect("a snapshot at the log's end");
    let (step, code) = ("empty the spool's log", 5);
    assert_eq!(held.fold(), Err(OpenError::Failed { step, code }));
    drop(reader);
    let left = main_and_log(&dir);
    assert!(left[0] != before[0], "the pass copied the log's frames");
    assert!(left[1] == before[1], "the log keeps its bytes");
    (held, dir)
}

#[test]
fn a_fold_that_a_reader_held_back_keeps_the_hold_and_a_later_one_passes() {
    let mut case = case("held-busy");
    let (held, dir) = held_back(&mut case);
    let refused = held.append(&source("one"), &arrival("b"));
    assert!(refused.is_err() && !held.is_dead(), "{refused:?}");
    assert_eq!(held.fold(), Ok(()));
    assert_eq!(main_and_log(&dir)[1].len(), 0, "the log is empty");
    let appended = held.append(&source("one"), &arrival("b"));
    assert_eq!(appended, Ok(at(BASE + 2)));
    drop(held);
    case.remove();
}

#[test]
fn a_handle_whose_fold_a_reader_held_back_changes_nothing_at_its_drop() {
    let mut case = case("held-busy-drop");
    let (held, dir) = held_back(&mut case);
    let left = main_and_log(&dir);
    drop(held);
    assert!(main_and_log(&dir) == left);
    case.remove();
}

#[test]
fn a_held_open_refuses_a_log_read_that_differs_from_the_index_and_keeps_its_bytes() {
    let mismatch = OpenError::Failed {
        step: "compare the log with the engine's index",
        code: 0,
    };
    let mut case = case("held-behind-an-index");
    let dir = killed(&mut case);
    let before = main_and_log(&dir);
    let reads = [
        ("another sum in the header", (0, Change::Flip(24))),
        ("another mark in the first frame", (32, Change::Flip(7))),
    ];
    for (what, read) in reads {
        CHANGE.set(Some(read));
        let refused = IntakeSpool::open_sole_held(&dir).map(drop);
        CHANGE.set(None);
        assert_eq!(refused, Err(mismatch.clone()), "{what}");
        assert!(main_and_log(&dir) == before, "{what}");
    }
    case.remove();
}

#[test]
fn a_held_open_reads_the_log_under_the_write_lock() {
    let mut case = case("held-locked");
    let dir = killed(&mut case);
    PROBED.set(Some(dir.clone()));
    drop(positioned());
    let held = IntakeSpool::open_sole_held(&dir);
    PROBED.set(None);
    let calls = positioned();
    let held = held.expect("a held handle");
    assert!(calls.len() > 1, "the header and a frame: {calls:?}");
    let locked = calls.iter().all(|(call, ..)| *call == READ_LOCKED);
    assert!(locked, "{calls:?}");
    drop(held);
    case.remove();
}
