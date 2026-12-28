use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::scratch::Scratch;
use super::{BASE, arrival, at, case, source, spool};
use crate::{FILE_NAME, IntakeSpool, OpenError, sidecar};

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
