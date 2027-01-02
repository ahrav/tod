use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rusqlite::config::DbConfig;
use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};

use super::{Form, clock, connect, fresh, remove, subject};
use crate::{
    ErrorClass, FILE_NAME, Older, OpenError, Phase, SqliteStore, Unwritten, layout, sidecar,
};

const SUFFIXES: [&str; 3] = ["", "-wal", "-shm"];

fn file(dir: &Path, suffix: &str) -> PathBuf {
    sidecar(&dir.join(FILE_NAME), suffix)
}

fn main_and_log(dir: &Path) -> [Option<Vec<u8>>; 2] {
    ["", "-wal"].map(|suffix| fs::read(file(dir, suffix)).ok())
}

fn log_length(dir: &Path) -> Option<u64> {
    fs::metadata(file(dir, "-wal")).ok().map(|log| log.len())
}

fn put(draw: u128) -> Transaction {
    Transaction::new().put(subject(draw), Expect::Absent)
}

/// A store whose record of draw 1 stands in the log alone, as a process that ended by a signal leaves it.
fn killed(name: &str) -> PathBuf {
    let dir = fresh(name);
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let store = SqliteStore::open(&dir, clock()).expect("open");
    store.commit(put(1)).expect("a commit");
    let read = |suffix| fs::read(file(&dir, suffix)).expect("a file of the live store");
    let stood = SUFFIXES.map(read);
    drop(store);
    for (suffix, bytes) in SUFFIXES.into_iter().zip(stood) {
        let mut options = OpenOptions::new();
        let options = options.write(true).create(true).truncate(true).mode(0o600);
        let laid = options.open(file(&dir, suffix));
        let laid = laid.and_then(|mut file| file.write_all(&bytes));
        laid.expect("the file is laid");
    }
    assert!(log_length(&dir).is_some_and(|length| length > 32));
    dir
}

/// Runs `sql` with the close checkpoint off, so its frames join those of the log.
fn run_keeping(dir: &Path, sql: &str) {
    let store = connect(dir);
    let kept = store.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    kept.expect("the close checkpoint is off");
    store.execute_batch(sql).expect("the statements run");
}

fn holds_the_record(store: &dyn RecordStore) -> bool {
    let read = store.get(&subject(1).key()).expect("a read");
    read.is_some()
}

#[test]
fn k6_a_first_step_whose_directory_sync_fails_leaves_the_main_file_and_the_log_at_its_drop() {
    let dir = killed("held-failed-sync");
    let before = main_and_log(&dir);
    let open = |path: &Path| File::open(path);
    let sync = |_: &File| Err(std::io::Error::from_raw_os_error(5));
    let older = Older::Held { raises: true };
    let store = Form::enter_by(&dir, clock(), older, &open, &sync).expect("a handle");
    let fault = store.fault().expect("the failed sync's fault");
    let found = (fault.phase(), fault.class(), fault.code());
    assert_eq!(found, (Phase::DirectorySync, ErrorClass::Io, 5));
    let (step, class, code) = ("fold a quarantined handle", ErrorClass::Other, 0);
    let refusal = OpenError::Failed { step, class, code };
    assert_eq!(store.fold(), Err(refusal));
    assert!(holds_the_record(&store), "a quarantined handle reads");
    drop(store);
    assert!(main_and_log(&dir) == before, "the store file and the log");
    remove(&dir);
}

#[test]
fn a_held_handle_reads_the_log_s_rows_and_its_drop_leaves_the_main_file_and_the_log() {
    let dir = killed("held-reads");
    let log = File::open(file(&dir, "-wal")).expect("the log");
    assert_eq!(Unwritten(&log).write_at(&[0; 7], 3).ok(), Some(7));
    drop(log);
    let before = main_and_log(&dir);
    for held in [Form::open_held, Form::open_held_as_found] {
        let store = held(&dir, clock()).expect("a held handle");
        assert!(holds_the_record(&store));
        assert!(!store.layout_pending());
        assert_eq!(store.fault(), None);
        assert!(main_and_log(&dir) == before, "beside the held handle");
        drop(store);
        assert!(main_and_log(&dir) == before, "behind its drop");
    }
    remove(&dir);
}

#[test]
fn a_fold_empties_the_log_and_the_handle_commits_and_closes_as_an_open_one() {
    let dir = killed("held-folds");
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    store.fold().expect("the second step");
    assert_eq!(log_length(&dir), Some(0), "the log is empty");
    assert!(holds_the_record(&store));
    store.commit(put(2)).expect("a commit");
    let main = fs::read(file(&dir, "")).expect("the store file");
    store.fold().expect("a second call");
    assert!(log_length(&dir) > Some(32), "a second call copies nothing");
    assert!(fs::read(file(&dir, "")).expect("the store file") == main);
    drop(store);
    assert_eq!(log_length(&dir), None, "the last close removes the log");
    remove(&dir);
}

#[test]
fn a_held_handle_refuses_a_commit_and_commits_behind_its_fold() {
    for held in [Form::open_held, Form::open_held_as_found] {
        let dir = killed("held-commit");
        let before = main_and_log(&dir);
        let store = held(&dir, clock()).expect("a held handle");
        assert_eq!(store.commit(put(2)), Err(CommitError::Unavailable));
        assert_eq!(store.fault(), None);
        assert!(main_and_log(&dir) == before);
        store.fold().expect("the second step");
        assert_eq!(store.commit(put(2)), Ok(()));
        drop(store);
        remove(&dir);
    }
}

shared_form! {
#[test]
fn a_first_step_refuses_a_log_that_gained_a_second_name_behind_the_gate() {
    let dir = killed("held-linked-log");
    let (main, sync) = (file(&dir, ""), File::sync_all);
    let share = crate::Share::take(&fs::metadata(&main).expect("the store file"));
    let validated = || {
        let mut store = connect(&dir);
        let kept = store.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
        kept.expect("the close checkpoint is off");
        let older = Older::Held { raises: true };
        crate::validate(
            &mut store,
            layout::STEPS,
            older,
            super::at(&main),
            true,
            &sync,
            None,
        )
        .map(drop)
    };
    let before = main_and_log(&dir);
    assert_eq!(validated(), Ok(()), "one name");
    let second = dir.join("second");
    fs::hard_link(file(&dir, "-wal"), &second).expect("a second name");
    assert_eq!(validated(), Err(OpenError::NotRegularFile));
    fs::remove_file(second).expect("the second name goes");
    drop(share);
    assert!(main_and_log(&dir) == before);
    remove(&dir);
}
}

#[test]
fn a_fold_whose_sync_fails_closes_the_handle_and_its_drop_changes_nothing() {
    let failed = || Err(std::io::Error::from_raw_os_error(5));
    let behind_the_pass = |log: &File| match log.metadata()?.len() {
        0 => failed(),
        _ => Ok(()),
    };
    let syncs: [(crate::SyncDir<'_>, bool); 2] = [(&|_| failed(), false), (&behind_the_pass, true)];
    for (sync, passed) in syncs {
        let dir = killed("held-fold-sync");
        let before = main_and_log(&dir);
        let store = Form::open_held(&dir, clock()).expect("a held handle");
        let (step, class, code) = ("sync the store's log", ErrorClass::Io, 5);
        assert_eq!(
            store.fold_by(sync),
            Err(OpenError::Failed { step, class, code })
        );
        let left = main_and_log(&dir);
        assert_eq!(left == before, !passed);
        assert_eq!(
            log_length(&dir) == Some(0),
            passed,
            "the pass empties the log"
        );
        let (step, class) = ("fold a closed handle", ErrorClass::Other);
        let closed = OpenError::Failed {
            step,
            class,
            code: 0,
        };
        assert_eq!(store.fold(), Err(closed), "a second call");
        let read = store.get(&subject(1).key()).expect_err("a closed handle");
        assert_eq!(
            read.detail(),
            "this handle closed its connection at a failed fold"
        );
        drop(store);
        assert!(main_and_log(&dir) == left, "behind the drop");
        assert!(holds_the_record(
            &SqliteStore::open(&dir, clock()).expect("open")
        ));
        remove(&dir);
    }
}

#[test]
fn a_fold_raises_the_form_level_behind_a_held_open_and_keeps_it_behind_one_as_found() {
    let dir = killed("held-level");
    run_keeping(&dir, "UPDATE meta SET form_level = 2");
    let before = main_and_log(&dir);
    let store = Form::open_held_as_found(&dir, clock()).expect("a handle as found");
    store.fold().expect("the second step");
    assert_eq!((store.form_level(), log_length(&dir)), (2, Some(0)));
    drop(store);
    assert!(
        main_and_log(&dir) != before,
        "the second step copied the log"
    );
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    assert_eq!(store.form_level(), 2, "the first step raises no level");
    store.fold().expect("the second step");
    let raised = store.form_level();
    assert_eq!(raised, layout::FORM_LEVEL.unsigned_abs());
    store.commit(put(2)).expect("a commit at the raised level");
    drop(store);
    remove(&dir);
}

#[test]
fn a_pending_layout_step_is_named_by_a_held_handle_run_by_its_fold_and_refused_as_found() {
    let dir = killed("held-layout");
    let back = "DROP INDEX record_at_restart_bound; ALTER TABLE record DROP COLUMN at_restart_bound; \
                PRAGMA user_version = 3; UPDATE meta SET layout = 3;";
    run_keeping(&dir, back);
    let before = main_and_log(&dir);
    let refused = Form::open_held_as_found(&dir, clock()).map(drop);
    let (step, class, code) = ("run the pending layout steps", ErrorClass::Other, 0);
    assert_eq!(refused, Err(OpenError::Failed { step, class, code }));
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    assert!(store.layout_pending());
    assert!(main_and_log(&dir) == before, "the first steps");
    store.fold().expect("the second step");
    assert!(!store.layout_pending() && holds_the_record(&store));
    store.commit(put(2)).expect("a commit over the new layout");
    drop(store);
    remove(&dir);
}

#[test]
fn a_held_open_over_no_log_leaves_neither_a_log_nor_an_index_at_its_drop() {
    let dir = fresh("held-no-log");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = fs::read(file(&dir, "")).expect("the store file");
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    assert_eq!(log_length(&dir), Some(0), "the first read makes the log");
    drop(store);
    let left = SUFFIXES.map(|suffix| file(&dir, suffix).exists());
    assert_eq!(left, [true, false, false]);
    assert!(fs::read(file(&dir, "")).expect("the store file") == main);
    remove(&dir);
}

#[test]
fn a_changed_log_is_refused_by_a_held_open_and_by_a_fold_and_keeps_its_bytes() {
    let refusal = OpenError::Failed {
        step: "compare the log with the engine's index",
        class: ErrorClass::Other,
        code: 0,
    };
    let dir = killed("held-changed");
    let change = || {
        let log = File::options().write(true).open(file(&dir, "-wal"));
        let changed = log.and_then(|log| log.write_all_at(&[0xff; 8], 16));
        changed.expect("another salt in the log's header");
    };
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    change();
    let before = main_and_log(&dir);
    assert_eq!(store.fold(), Err(refusal.clone()), "the second step");
    assert!(store.fold().is_err(), "a second call over a closed handle");
    assert!(store.get(&subject(1).key()).is_err(), "a closed handle");
    drop(store);
    let refused = Form::open_held(&dir, clock()).map(drop);
    assert_eq!(refused, Err(refusal), "the first step");
    assert!(main_and_log(&dir) == before, "the store file and the log");
    remove(&dir);
}

#[test]
fn a_held_open_refuses_whole_commits_behind_a_failing_frame_and_keeps_its_bytes() {
    let dir = killed("held-later-commits");
    for _ in 0..3 {
        run_keeping(&dir, "UPDATE meta SET clock_mark = clock_mark + 1");
    }
    let sound = fs::read(file(&dir, "-wal")).expect("the log");
    let frames = (sound.len() - 32) / FRAME;
    let marked = |frame: &usize| sound[32 + frame * FRAME + 4..][..4] != [0; 4];
    let marks: Vec<_> = (0..frames).filter(marked).collect();
    assert!(marks.len() > 3, "{marks:?} of {frames}");
    for frame in [0, marks[0] + 1] {
        let mut changed = sound.clone();
        changed[32 + frame * FRAME + 124] ^= 1;
        fs::write(file(&dir, "-wal"), &changed).expect("the changed log");
        let before = main_and_log(&dir);
        for held in [Form::open_held, Form::open_held_as_found] {
            let refused = held(&dir, clock()).map(drop);
            assert_eq!(
                refused,
                Err(OpenError::CommitsBehindFailingFrame),
                "{frame}"
            );
            assert!(main_and_log(&dir) == before, "frame {frame}");
        }
    }
    remove(&dir);
}

const FRAME: usize = 4_120;

/// The `fold` waits out its bound of 5,000 ms once, since the reader ends behind the call.
#[test]
fn a_fold_that_a_reader_held_back_closes_the_handle_and_its_drop_changes_nothing() {
    let dir = killed("held-busy");
    let store = Form::open_held(&dir, clock()).expect("a held handle");
    let before = main_and_log(&dir);
    let reader = connect(&dir);
    let kept = reader.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    kept.expect("the close copies nothing");
    let pinned = reader.execute_batch("BEGIN; SELECT count(*) FROM record");
    pinned.expect("a snapshot at the log's end");
    let (step, class, code) = ("empty the store's log", ErrorClass::Busy, 5);
    let busy = OpenError::Failed { step, class, code };
    assert_eq!(store.fold(), Err(busy));
    drop(reader);
    let left = main_and_log(&dir);
    assert!(left[0] != before[0], "the pass copied the log's frames");
    assert!(left[1] == before[1], "the log keeps its bytes");
    assert!(store.fold().is_err(), "a second call over a closed handle");
    assert!(store.get(&subject(1).key()).is_err(), "a closed handle");
    assert_eq!(store.commit(put(2)), Err(CommitError::Unavailable));
    drop(store);
    assert!(main_and_log(&dir) == left, "behind the drop");
    remove(&dir);
}

shared_form! {
#[test]
fn a_held_open_refuses_a_log_that_differs_from_the_index_and_keeps_its_bytes() {
    let refusal = OpenError::Failed {
        step: "compare the log with the engine's index",
        class: ErrorClass::Other,
        code: 0,
    };
    let dir = killed("held-behind-an-index");
    let sound = fs::read(file(&dir, "-wal")).expect("the log");
    let refused = |what: &str, log: &[u8], refusal: &OpenError| {
        fs::write(file(&dir, "-wal"), log).expect("the changed log");
        let before = main_and_log(&dir);
        for held in [SqliteStore::open_held, SqliteStore::open_held_as_found] {
            assert_eq!(
                held(&dir, clock()).map(drop),
                Err(refusal.clone()),
                "{what}"
            );
            assert!(main_and_log(&dir) == before, "{what}");
        }
    };
    let mut other = sound.clone();
    other[0] ^= 1;
    let sum = crate::checksum([0, 0], &other[..24], other[3] & 1 == 1);
    other[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
    let first_block = OpenError::FirstBlockNotAsWritten;
    let what = "another first word ahead of numbered frames";
    refused(what, &other, &first_block);
    fs::write(file(&dir, "-wal"), &sound).expect("the sound log");
    let reader = connect(&dir);
    let kept = reader.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    kept.expect("the close copies nothing");
    let counted = reader.execute_batch("SELECT count(*) FROM record");
    counted.expect("the reader's index counts the log's frames");
    let mut marked = sound.clone();
    marked[32 + 7] ^= 1;
    refused("another mark in the first frame", &marked, &refusal);
    let shorter = &sound[..sound.len() - 1];
    refused("a log without its last byte", shorter, &refusal);
    drop(reader);
    remove(&dir);
}
}

shared_form! {
#[test]
fn a_handle_that_is_not_held_names_the_rollback_once_its_connection_closed() {
    let detail = "this handle closed its connection after a rollback left its transaction open";
    let dir = killed("held-not-named");
    let opens = [
        ("an open handle", SqliteStore::open as fn(&Path, _) -> _),
        ("a folded handle", SqliteStore::open_held),
    ];
    for (what, open) in opens {
        let store = open(&dir, clock()).expect(what);
        assert_eq!(store.fold(), Ok(()), "{what}");
        let closed = store
            .raw()
            .connection
            .take()
            .map(rusqlite::Connection::close);
        assert!(matches!(closed, Some(Ok(()))), "{what}");
        let read = store.get(&subject(1).key()).expect_err(what);
        assert_eq!(read.detail(), detail, "{what}");
    }
    remove(&dir);
}
}
