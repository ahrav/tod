use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::thread;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::Intake;

use super::scratch::Scratch;
use super::{BASE, arrival, at, case, positioned, source, spool};
use crate::{FILE_NAME, IntakeSpool, Lock, OpenError, Share, connect, sidecar, sleep_to_retry};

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
    INSIDE.wait();
    LEAVE.wait();
    failed(log)
}

#[test]
fn a_fold_beside_a_running_one_answers_behind_it_and_runs_the_step_that_failed() {
    let mut case = case("held-two-folds");
    let dir = killed(&mut case);
    let mut first = IntakeSpool::open_sole_held(&dir).expect("a held handle");
    let second = IntakeSpool::open_sole(&dir).expect("a joining handle");
    first.log_sync = stopped;
    let share = Share::take(&dir.join(FILE_NAME)).expect("a share of the file");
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
