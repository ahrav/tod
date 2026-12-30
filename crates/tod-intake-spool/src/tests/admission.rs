use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tod_core::ports::intake::Intake;
use tod_core::records::{Position, Timestamp};

use super::{NOW, Scratch, arrival, case, other, source, spool};
use crate::{FILE_NAME, IntakeSpool, OpenError, connect, sidecar};

type Found = (
    OsString,
    (u32, u64, u64, u64),
    Option<Result<Vec<u8>, std::io::ErrorKind>>,
);

fn found(dir: &Path) -> Vec<Found> {
    listed(dir, &[])
}

fn listed(dir: &Path, unread: &[&str]) -> Vec<Found> {
    let mut all: Vec<Found> = fs::read_dir(dir)
        .expect("list a directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let seen = fs::symlink_metadata(entry.path()).expect("read an entry's metadata");
            let read = seen.is_file() && !unread.iter().any(|name| entry.file_name() == *name);
            let bytes = read.then(|| fs::read(entry.path()).map_err(|error| error.kind()));
            let identity = (seen.mode(), seen.ino(), seen.nlink(), seen.len());
            (entry.file_name(), identity, bytes)
        })
        .collect();
    all.sort();
    all
}

fn entered(dir: &Path) -> (Result<IntakeSpool, OpenError>, usize, usize) {
    let (handles, connections) = (Cell::new(0), Cell::new(0));
    let answer = IntakeSpool::enter(
        dir,
        |at: &Path| {
            connections.set(connections.get() + 1);
            connect(at)
        },
        |at: &Path| {
            handles.set(handles.get() + 1);
            File::open(at)
        },
        &File::sync_all,
    );
    (answer, handles.get(), connections.get())
}

fn seen_at_connect(dir: &Path, log: &Path) -> (Result<IntakeSpool, OpenError>, Option<(u32, u64)>) {
    let seen = Cell::new(None);
    let answer = IntakeSpool::enter(
        dir,
        |at: &Path| {
            seen.set(Some(log_mode(log)));
            connect(at)
        },
        |at: &Path| File::open(at),
        &File::sync_all,
    );
    (answer, seen.get())
}

fn failed(step: &'static str) -> OpenError {
    OpenError::Failed { step, code: 0 }
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, Permissions::from_mode(bits)).expect("set a file's mode");
}

fn stored(case: &mut Scratch, name: &str, keys: &[&str]) -> PathBuf {
    let dir = case.spool(name);
    let handle = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    for key in keys {
        handle
            .append(&source("producer"), &arrival(key))
            .expect("append");
    }
    drop(handle);
    dir
}

fn reads(handle: &IntakeSpool, keys: &[&str]) {
    let batch = handle
        .read(&source("producer"), Position::START, 64)
        .expect("read");
    let expected: Vec<_> = keys.iter().map(|key| arrival(key)).collect();
    assert_eq!(batch.arrivals(), expected, "every stored delivery reads");
}

#[test]
fn open_refuses_a_second_name_of_the_spool_file_and_keeps_every_name() {
    let mut case = case("one-name");
    let dir = stored(&mut case, "spool", &["a", "b"]);
    let elsewhere = case.dir(case.path().join("elsewhere"));
    fs::create_dir(&elsewhere).expect("make the second directory");
    mode(&elsewhere, 0o700);
    let file = dir.join(FILE_NAME);
    let names = ["second", "third"].map(|name| case.file(elsewhere.join(name)));
    for count in [2, 3] {
        fs::hard_link(&file, &names[count - 2]).expect("give spool.db a further name");
        assert_eq!(fs::metadata(&file).expect("stat").nlink(), count as u64);
        let before = (found(&dir), found(&elsewhere));
        let (answer, handles, connections) = entered(&dir);
        assert_eq!(
            (answer.map(drop), handles, connections),
            (Err(failed(crate::ONE_NAME)), 0, 0),
            "{count} names: refused ahead of the directory's handle and of every connection"
        );
        assert_eq!((found(&dir), found(&elsewhere)), before, "{count} names");
    }
    for name in &names {
        fs::remove_file(name).expect("remove a further name");
    }
    let late = case.file(elsewhere.join("late"));
    for at_connect in [false, true] {
        let before = (found(&dir), found(&elsewhere));
        let planted = std::cell::RefCell::new(None);
        let link = || {
            fs::hard_link(&file, &late).expect("give spool.db a second name");
            planted.replace(Some((found(&dir), found(&elsewhere))));
        };
        let statements = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let connections = Cell::new(0);
        let answer = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                let mut connection = connect(at)?;
                connections.set(connections.get() + 1);
                if at_connect {
                    link();
                }
                let seen = std::sync::Arc::clone(&statements);
                connection
                    .authorizer(Some(move |_: rusqlite::hooks::AuthContext<'_>| {
                        seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        rusqlite::hooks::Authorization::Allow
                    }))
                    .expect("count the kept connection's statements");
                Ok(connection)
            },
            |at: &Path| {
                if !at_connect {
                    link();
                }
                File::open(at)
            },
            &File::sync_all,
        );
        assert_eq!(
            (
                answer.map(drop),
                connections.get(),
                statements.load(std::sync::atomic::Ordering::Relaxed)
            ),
            (Err(failed(crate::ONE_NAME)), usize::from(at_connect), 0),
            "a second name made behind the first read (at the kept connection: {at_connect}), \
             refused ahead of every statement"
        );
        assert_eq!(
            Some((found(&dir), found(&elsewhere))),
            planted.take(),
            "both directories as the late name left them (at the kept connection: {at_connect})"
        );
        fs::remove_file(&late).expect("remove the late name");
        assert_eq!(
            (found(&dir), found(&elsewhere)),
            before,
            "a late name (at the kept connection: {at_connect})"
        );
    }
    let handle = IntakeSpool::open(&dir).expect("with one name the spool opens");
    reads(&handle, &["a", "b"]);
    drop(handle);
    case.remove();
}

#[test]
fn sound_refuses_a_user_other_than_the_files_owner_at_the_owners_step_and_passes_the_owner() {
    let mut case = case("owner-step");
    let dir = stored(&mut case, "spool", &["a"]);
    let path = dir.join(FILE_NAME);
    let parent = case.path().to_owned();
    let listings = || (found(&dir), found(&parent));
    let log = sidecar(&path, "-wal");
    assert!(crate::absent(&log), "the close removed the log");
    let owner = fs::symlink_metadata(&path).expect("stat").uid();
    assert_eq!(crate::run_user().expect("read the user"), owner);
    let length = fs::symlink_metadata(&path).expect("stat").len();
    for logged in [false, true] {
        if logged {
            fs::write(&log, [0x5a; 4_096]).expect("write a log of the owner with bytes");
            mode(&log, 0o600);
        }
        let before = listings();
        for user in [owner.wrapping_add(1), owner.wrapping_sub(1), u32::MAX] {
            assert_eq!(
                crate::sound(&path, user),
                Err(failed(crate::OWNER)),
                "the user {user} owns no file of the spool (a log beside it: {logged})"
            );
            assert_eq!(listings(), before, "the refusal changes nothing");
        }
        let bytes = if logged { 4_096 } else { 0 };
        assert_eq!(crate::sound(&path, owner), Ok((length, bytes)));
        assert_eq!(listings(), before, "the passed read changes nothing");
    }
    let second = case.file(case.path().join("second"));
    fs::hard_link(&path, &second).expect("give spool.db a second name");
    let before = listings();
    assert_eq!(
        crate::sound(&path, owner.wrapping_add(1)),
        Err(OpenError::Failed {
            step: "find the spool's files under this process's user",
            code: 0
        }),
        "the main file's owner is judged ahead of its count of names"
    );
    assert_eq!(
        crate::sound(&path, owner),
        Err(OpenError::Failed {
            step: "find the spool file under one name",
            code: 0
        })
    );
    assert_eq!(listings(), before, "the refusals change nothing");
    let text = |answer: Result<(u64, u64), OpenError>| answer.map_err(|error| error.to_string());
    assert_eq!(
        text(crate::sound(&path, owner.wrapping_add(1))),
        Err("find the spool's files under this process's user failed with code 0".to_owned())
    );
    assert_eq!(
        text(crate::sound(&path, owner)),
        Err("find the spool file under one name failed with code 0".to_owned())
    );
    File::options()
        .write(true)
        .open(&path)
        .expect("open the spool file")
        .set_len(1)
        .expect("cut the spool file to one byte");
    let before = listings();
    assert_eq!(
        crate::sound(&path, owner),
        Err(failed(crate::ONE_NAME)),
        "the count of names is judged ahead of the file's length"
    );
    assert_eq!(listings(), before, "the refusal changes nothing");
    fs::remove_file(&second).expect("remove the second name");
    assert_eq!(
        crate::sound(&path, owner),
        Err(OpenError::ApplicationId { found: 0 }),
        "with one name the file of one byte answers its length"
    );
    case.remove();
}

#[test]
fn open_refuses_a_log_with_frames_that_lacks_an_owner_bit_ahead_of_every_connection() {
    let mut case = case("log-bits");
    let (dir, handle) = spool(&mut case);
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .set_db_config(crate::HOLD, true)
        .expect("keep the log at close");
    for key in ["a", "b"] {
        handle
            .append(&source("producer"), &arrival(key))
            .expect("append");
    }
    drop(handle);
    let log = sidecar(&dir.join(FILE_NAME), "-wal");
    let bytes = fs::read(&log).expect("read the log");
    assert!(bytes.len() > 32, "the log holds frames");
    let lone = case.spool("lone");
    drop(IntakeSpool::create(&lone, Timestamp::from_millis(NOW)).expect("create"));
    let short = sidecar(&lone.join(FILE_NAME), "-wal");
    fs::write(&short, [0x5a]).expect("write a log of one byte");
    let user = crate::run_user().expect("read the user");
    let rows = [
        (&dir, &log, 0o200),
        (&dir, &log, 0o400),
        (&dir, &log, 0o000),
        (&lone, &short, 0o200),
    ];
    for (dir, log, bits) in rows {
        mode(log, bits);
        let before = found(dir);
        let (answer, handles, connections) = entered(dir);
        assert_eq!(
            (answer.map(drop), handles, connections),
            (Err(failed(crate::LOG)), 0, 0),
            "{}: a log of bytes at {bits:o} is refused ahead of every connection",
            log.display()
        );
        assert_eq!(
            crate::sound(&dir.join(FILE_NAME), user),
            Err(failed(crate::LOG)),
            "{bits:o}: each run of the entries' read judges the log's mode"
        );
        assert_eq!(found(dir), before, "{bits:o}: every name and byte as found");
        mode(log, 0o600);
    }
    let main = dir.join(FILE_NAME);
    let length = fs::symlink_metadata(&main).expect("stat").len();
    for bits in [0o640, 0o700, 0o644] {
        mode(&log, bits);
        assert_eq!(
            crate::sound(&main, user),
            Ok((length, bytes.len() as u64)),
            "{bits:o}: a log of bytes with both owner bits passes the entries' read"
        );
    }
    mode(&log, 0o600);
    for bits in [0o640, 0o700] {
        let framed = stored(&mut case, &format!("framed-{bits:o}"), &["a"]);
        let handle = IntakeSpool::open(&framed).expect("open");
        handle
            .lock()
            .as_ref()
            .expect("a live connection")
            .set_db_config(crate::HOLD, true)
            .expect("keep the log at close");
        handle
            .append(&source("producer"), &arrival("b"))
            .expect("append");
        drop(handle);
        let framed_log = sidecar(&framed.join(FILE_NAME), "-wal");
        assert!(
            fs::symlink_metadata(&framed_log).is_ok_and(|log| log.len() > 32),
            "the log holds frames"
        );
        mode(&framed_log, bits);
        let handle = IntakeSpool::open(&framed).expect("a log of bytes with both owner bits opens");
        reads(&handle, &["a", "b"]);
        drop(handle);
    }
    assert_eq!(
        fs::read(&log).expect("read the log"),
        bytes,
        "every byte of the log stands"
    );
    assert_eq!(
        fs::read(&short).expect("read the log of one byte"),
        [0x5a],
        "the byte of the log of one byte stands"
    );
    let handle = IntakeSpool::open(&dir).expect("at 0600 the spool opens");
    reads(&handle, &["a", "b"]);
    drop(handle);
    drop(IntakeSpool::open(&lone).expect("a log of one byte at 0600 opens"));
    case.remove();
}

fn log_mode(log: &Path) -> (u32, u64) {
    let seen = fs::symlink_metadata(log).expect("the log stands");
    (seen.mode() & 0o777, seen.len())
}

fn alone(dir: &Path) {
    let held = File::open(dir).expect("open the spool directory");
    held.lock().expect(
        "take the directory's lock behind every earlier holder, a launched child's copy of a closed handle among them",
    );
    held.unlock().expect("release the directory's lock");
}

#[test]
fn a_first_open_sets_an_empty_logs_mode_ahead_of_its_kept_connection() {
    let mut case = case("empty-log-mode");
    let mut keys = vec!["a", "b"];
    let dir = stored(&mut case, "spool", &keys);
    let log = sidecar(&dir.join(FILE_NAME), "-wal");
    for (bits, key) in [(0o000, "c"), (0o400, "d"), (0o200, "e"), (0o640, "f")] {
        assert!(crate::absent(&log), "the last close removed the log");
        File::create_new(&log).expect("make an empty log");
        mode(&log, bits);
        alone(&dir);
        let (handle, seen) = seen_at_connect(&dir, &log);
        let handle = handle.expect("a first open beside an empty masked log passes");
        assert_eq!(
            seen,
            Some((0o600, 0)),
            "{bits:o}: the kept connection's connect meets the log at 0600 and 0 bytes"
        );
        reads(&handle, &keys);
        handle
            .append(&source("producer"), &arrival(key))
            .expect("an append passes");
        keys.push(key);
        reads(&handle, &keys);
        drop(handle);
    }
    assert!(crate::absent(&log), "the last close removed the log");
    mode(&dir.join(FILE_NAME), 0o700);
    File::create_new(&log).expect("make an empty log");
    mode(&log, 0o000);
    alone(&dir);
    let (handle, seen) = seen_at_connect(&dir, &log);
    let handle = handle.expect("a first open beside a spool file at 0700 passes");
    assert_eq!(
        seen,
        Some((0o600, 0)),
        "the kept connection's connect meets 0600"
    );
    assert_eq!(
        log_mode(&log),
        (0o700, 0),
        "the engine's open of the empty log gives it the spool file's mode"
    );
    reads(&handle, &keys);
    drop(handle);
    case.remove();
}

#[test]
fn an_open_under_the_shared_lock_leaves_an_empty_logs_mode() {
    let mut case = case("shared-log-mode");
    let mut keys = vec!["a"];
    let dir = stored(&mut case, "spool", &keys);
    let log = sidecar(&dir.join(FILE_NAME), "-wal");
    for (bits, key) in [(0o000, "b"), (0o200, "c")] {
        let first = IntakeSpool::open(&dir).expect("the first handle");
        assert_eq!(log_mode(&log), (0o600, 0), "the first handle's empty log");
        mode(&log, bits);
        let (joined, seen) = seen_at_connect(&dir, &log);
        assert_eq!(
            seen,
            Some((bits, 0)),
            "{bits:o}: the joining open's kept connection opens beside the masked mode as found"
        );
        if !super::privileged() {
            let answer = joined
                .as_ref()
                .map(drop)
                .expect_err("the engine refuses the log");
            assert!(
                matches!(answer, OpenError::Failed { step, code } if *step == crate::CHECK && *code == rusqlite::ffi::SQLITE_CANTOPEN),
                "{bits:o}: the engine's answer at the check's step: {answer:?}"
            );
            assert_eq!(log_mode(&log).0, bits, "{bits:o}: the log's mode stands");
        }
        drop(joined);
        first
            .append(&source("producer"), &arrival(key))
            .expect("the first handle still appends");
        keys.push(key);
        reads(&first, &keys);
        drop(first);
    }
    case.remove();
}

#[test]
fn a_refused_open_leaves_an_empty_logs_mode() {
    let mut case = case("refused-log-mode");
    let refused = stored(&mut case, "refused", &["a"]);
    let control = stored(&mut case, "control", &["a"]);
    other(&refused, Duration::from_secs(5))
        .execute_batch("PRAGMA application_id = 7")
        .expect("store another application id");
    let logs = [&refused, &control].map(|dir| sidecar(&dir.join(FILE_NAME), "-wal"));
    for log in &logs {
        assert!(crate::absent(log), "the close removed the log");
        File::create_new(log).expect("make an empty log");
        mode(log, 0o400);
    }
    let before = found(&refused);
    assert_eq!(
        IntakeSpool::open(&refused).map(drop),
        Err(OpenError::ApplicationId { found: 7 })
    );
    assert_eq!(
        found(&refused),
        before,
        "every name, mode and byte as found"
    );
    assert_eq!(
        log_mode(&logs[0]),
        (0o400, 0),
        "the refused open leaves the log's mode"
    );
    alone(&control);
    let before = found(&control);
    let failed_connect = failed("open the spool file");
    let answer = IntakeSpool::enter(
        &control,
        |_| {
            assert_eq!(log_mode(&logs[1]), (0o600, 0));
            Err(failed_connect.clone())
        },
        |dir| File::open(dir),
        &File::sync_all,
    );
    assert_eq!(answer.map(drop), Err(failed_connect.clone()));
    assert_eq!(
        found(&control),
        before,
        "a failed connect keeps the original mode"
    );
    for replaced in [false, true] {
        let answer = IntakeSpool::enter(
            &control,
            |_| {
                if replaced {
                    let new = control.join("new-log");
                    File::create_new(&new).expect("make a different empty log");
                    mode(&new, 0o600);
                    fs::rename(new, &logs[1]).expect("replace the repaired log");
                } else {
                    fs::write(&logs[1], b"frame").expect("grow the repaired log");
                }
                Err(failed_connect.clone())
            },
            |dir| File::open(dir),
            &File::sync_all,
        );
        assert_eq!(answer.map(drop), Err(failed_connect.clone()));
        assert_eq!(log_mode(&logs[1]), (0o600, if replaced { 0 } else { 5 }));
        fs::write(&logs[1], []).expect("restore the empty fixture");
        mode(&logs[1], 0o400);
    }
    let resolved = control.canonicalize().expect("the spool path");
    let read = sidecar(&resolved.join(FILE_NAME), "-wal");
    let unread = OpenError::Failed {
        step: "read the spool's metadata",
        code: 5,
    };
    let rows = [
        ("another mode behind the repair", &failed_connect, 0o640),
        (
            "a failed read of the log's entry by the undo",
            &unread,
            0o600,
        ),
    ];
    for (row, answer, left) in rows {
        alone(&control);
        let planted = fs::symlink_metadata(&logs[1]).expect("the log stands");
        let opened = IntakeSpool::enter(
            &control,
            |_| {
                assert_eq!(log_mode(&logs[1]), (0o600, 0), "{row}: the repair ran");
                if left == 0o640 {
                    mode(&logs[1], left);
                } else {
                    super::FAIL_METADATA.set(Some(read.clone()));
                }
                Err(failed_connect.clone())
            },
            |dir| File::open(dir),
            &File::sync_all,
        );
        assert_eq!(opened.map(drop).as_ref(), Err(answer), "{row}");
        assert!(
            super::FAIL_METADATA.with_borrow(Option::is_none),
            "{row}: the undo's read of the log's entry met the fault"
        );
        let seen = fs::symlink_metadata(&logs[1]).expect("the log stands");
        assert_eq!(
            (seen.mode() & 0o7777, seen.len(), seen.ino()),
            (left, 0, planted.ino()),
            "{row}: the undo leaves the log's mode as that row left it"
        );
        mode(&logs[1], 0o400);
    }
    let handle = IntakeSpool::open(&control).expect("the control opens");
    reads(&handle, &["a"]);
    assert_eq!(
        log_mode(&logs[1]),
        (0o600, 0),
        "the control's open sets 0600"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_admission_refused_behind_the_kept_connection_leaves_an_empty_logs_mode_as_found() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, Mutex};
    const SYNC: &str = "the log's sync fails";
    const CHECK: &str = "the kept connection's check answers the schema";
    const DIRECTORY: &str = "the directory's sync fails";
    const ALONE: &str =
        "the automatic checkpoint's pragma is denied in a spool without a lock file";
    const SHARED: &str = "the same pragma is denied behind the attempt to share the lock";
    let io = |step| OpenError::Failed { step, code: 5 };
    let denied = OpenError::Failed {
        step: "turn the automatic checkpoint off",
        code: rusqlite::ffi::SQLITE_AUTH,
    };
    let rows = [
        (SYNC, io(crate::LOG_SYNC), Some((0o400, 0))),
        (CHECK, OpenError::Schema, Some((0o400, 0))),
        (DIRECTORY, io(crate::DIR_SYNC), None),
        (ALONE, denied.clone(), Some((0o400, 0))),
        (SHARED, denied, Some((0o600, 0))),
    ];
    let state = |log: &Path| match fs::symlink_metadata(log) {
        Ok(seen) => Some((seen.mode() & 0o777, seen.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("the read of the log's entry fails: {error}"),
    };
    let mut case = case("late-refusal-log-mode");
    for (index, (row, answer, left)) in rows.into_iter().enumerate() {
        let dir = stored(&mut case, &format!("spool-{index}"), &["a"]);
        let resolved = dir.canonicalize().expect("the spool path");
        let log = sidecar(&resolved.join(FILE_NAME), "-wal");
        if row == ALONE {
            fs::remove_file(dir.join(crate::LOCK_FILE)).expect("remove the lock file");
        }
        File::create_new(&log).expect("make an empty log");
        mode(&log, 0o400);
        let planted = fs::symlink_metadata(&log).expect("the log stands").ino();
        alone(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let refuse = {
            let (dir, log, events) = (dir.clone(), log.clone(), Arc::clone(&events));
            move || {
                let mut all = events.lock().expect("the events");
                if !all.is_empty() {
                    return;
                }
                all.push(("refused", state(&log)));
                let (dir, at, events) = (dir.clone(), log.clone(), Arc::clone(&events));
                let sample = move || {
                    let event = (super::lock_seen(&dir), state(&at));
                    events.lock().expect("the events").push(event);
                };
                super::AFTER_METADATA.set(Some((log.clone(), Box::new(sample))));
            }
        };
        let rest = || -> Vec<Found> {
            let engine = |entry: &Found| entry.0 == "spool.db-wal" || entry.0 == "spool.db-shm";
            found(&dir)
                .into_iter()
                .filter(|entry| !engine(entry))
                .collect()
        };
        let before = std::cell::RefCell::new(None);
        let opened = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                if row == CHECK {
                    let edit = other(&dir, Duration::from_secs(5));
                    edit.set_db_config(crate::HOLD, true)
                        .expect("keep the log at close");
                    edit.execute_batch(
                        "CREATE VIEW extra AS SELECT 1; PRAGMA wal_checkpoint(TRUNCATE)",
                    )
                    .expect("change the schema behind the check and leave the log empty");
                }
                before.replace(Some(rest()));
                let mut connection = connect(at)?;
                let refuse = refuse.clone();
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                        AuthAction::Read {
                            table_name: "sqlite_master",
                            ..
                        } if row == CHECK => {
                            refuse();
                            Authorization::Allow
                        }
                        AuthAction::Pragma {
                            pragma_name: "wal_autocheckpoint",
                            ..
                        } if row == ALONE || row == SHARED => {
                            refuse();
                            Authorization::Deny
                        }
                        _ => Authorization::Allow,
                    }))
                    .expect("set the authorizer");
                Ok(connection)
            },
            |at: &Path| File::open(at),
            &|handle: &File| {
                let directory = handle.metadata()?.is_dir();
                if (row == SYNC && !directory) || (row == DIRECTORY && directory) {
                    refuse();
                    return Err(std::io::Error::from_raw_os_error(5));
                }
                handle.sync_all()
            },
        );
        assert_eq!(opened.map(drop), Err(answer), "{row}");
        let unread = super::AFTER_METADATA.take().is_some();
        let events = events.lock().expect("the events").clone();
        let repaired = ("refused", Some((0o600, 0)));
        if row == SHARED {
            assert_eq!(
                (events, unread),
                (vec![repaired], true),
                "{row}: behind the attempt to share the lock the open reads the log's entry no more"
            );
        } else {
            let met = if row == DIRECTORY { None } else { repaired.1 };
            assert_eq!(
                (events, unread),
                (vec![repaired, (super::HELD, met)], false),
                "{row}: the refusal meets the empty log at 0600, and the open's next read of the log's \
                 entry runs while the directory's lock is held exclusively"
            );
        }
        assert_eq!(
            state(&log),
            left,
            "{row}: the log at the mode the open found, at 0600 behind the attempt to share the lock, \
             or removed by the engine's close behind the directory's failed sync"
        );
        if left.is_some() {
            let seen = fs::symlink_metadata(&log).expect("the log stands");
            assert_eq!(
                (seen.ino(), seen.nlink()),
                (planted, 1),
                "{row}: the planted log stands under its one name"
            );
        }
        assert_eq!(
            Some(rest()),
            before.take(),
            "{row}: every other name, mode and byte as the kept connection's connect met them"
        );
        if row != CHECK {
            let handle = IntakeSpool::open(&dir).expect("behind the refusal the spool opens");
            reads(&handle, &["a"]);
            assert_eq!(state(&log), Some((0o600, 0)), "{row}: the control's open");
            drop(handle);
        }
    }
    case.remove();
}

#[test]
fn the_repair_sets_0600_on_an_empty_file_of_one_name_that_both_reads_show() {
    let mut case = case("repair");
    let dir = case.dir(case.path().join("files"));
    fs::create_dir(&dir).expect("make the directory");
    mode(&dir, 0o700);
    let user = crate::run_user().expect("read the user");
    let stat = |path: &Path| fs::symlink_metadata(path).expect("read a file's metadata");
    let plant = |path: &Path, bytes: &[u8]| {
        fs::write(path, bytes).expect("write a file");
        mode(path, 0o400);
        stat(path)
    };
    let repaired = case.file(dir.join("empty"));
    let first = plant(&repaired, &[]);
    assert_eq!(
        crate::repair(&repaired, &first, user),
        Ok(Some(((first.dev(), first.ino()), 0o400)))
    );
    let now = stat(&repaired);
    assert_eq!(
        (now.mode() & 0o777, now.ino(), now.nlink(), now.len()),
        (0o600, first.ino(), 1, 0),
        "an empty file of one name takes 0600 and stays the same file"
    );
    let names = [
        "bytes", "emptied", "linked", "linking", "replaced", "absent", "owned",
    ];
    let [bytes, emptied, linked, linking, replaced, absent, owned] =
        names.map(|name| case.file(dir.join(name)));
    let [spare, link, swap] = ["spare", "link", "swap"].map(|name| case.file(dir.join(name)));
    let both = plant(&bytes, b"frames");
    let held = File::create_new(&emptied).expect("make a file");
    std::io::Write::write_all(&mut &held, b"frames").expect("write bytes");
    mode(&emptied, 0o400);
    let full = stat(&emptied);
    held.set_len(0)
        .expect("empty the file behind its first read");
    plant(&linked, &[]);
    fs::hard_link(&linked, &spare).expect("a second name");
    let two = stat(&linked);
    fs::remove_file(&spare).expect("remove the second name behind the first read");
    let one = plant(&linking, &[]);
    fs::hard_link(&linking, &link).expect("a second name behind the first read");
    let moved = plant(&replaced, &[]);
    plant(&swap, &[]);
    fs::rename(&swap, &replaced).expect("another inode at the name");
    let gone = plant(&absent, &[]);
    fs::remove_file(&absent).expect("remove the name behind the first read");
    let other_user = user.wrapping_add(1);
    let growing = case.file(dir.join("growing"));
    let grown = File::create_new(&growing).expect("make a file");
    mode(&growing, 0o400);
    let empty = stat(&growing);
    std::io::Write::write_all(&mut &grown, b"frames").expect("write bytes behind the first read");
    let fifo = case.file(dir.join("fifo"));
    super::mkfifo(&fifo);
    mode(&fifo, 0o400);
    let rows = [
        ("bytes at both reads", &bytes, both, user),
        ("bytes at the first read", &emptied, full, user),
        ("bytes at the second read", &growing, empty, user),
        ("a second name at the first read", &linked, two, user),
        ("a second name at the second read", &linking, one, user),
        ("another inode at the name", &replaced, moved, user),
        ("an absent name", &absent, gone, user),
        ("another user", &owned, plant(&owned, &[]), other_user),
        ("a FIFO", &fifo, stat(&fifo), user),
    ];
    for (row, path, seen, user) in rows {
        let before = found(&dir);
        assert_eq!(crate::repair(path, &seen, user), Ok(None), "{row}");
        assert_eq!(
            found(&dir),
            before,
            "{row}: every name, mode and byte as found"
        );
    }
    assert!(crate::absent(&absent), "the absent name stays absent");
    let failing = case.file(dir.join("failing"));
    let seen = plant(&failing, &[]);
    let before = found(&dir);
    super::FAIL_METADATA.set(Some(failing.clone()));
    assert_eq!(
        crate::repair(&failing, &seen, user),
        Err(OpenError::Failed {
            step: "read the spool's metadata",
            code: 5
        }),
        "a failed second read answers at the metadata step"
    );
    assert!(
        super::FAIL_METADATA.with_borrow(Option::is_none),
        "the second read met the fault"
    );
    assert_eq!(found(&dir), before, "a failed second read changes nothing");
    case.remove();
}

#[test]
fn the_repair_leaves_an_empty_log_whose_low_nine_bits_read_0600_at_one_of_its_two_reads() {
    let mut case = case("repair-one-read");
    let user = crate::run_user().expect("read the user");
    let log = case.file(case.path().join("log"));
    File::create_new(&log).expect("make an empty log");
    for (first, second) in [
        (0o600, 0o400),
        (0o1600, 0o400),
        (0o400, 0o600),
        (0o400, 0o1600),
    ] {
        let row = format!("{first:o} at the first read and {second:o} at the second");
        mode(&log, first);
        let seen = fs::symlink_metadata(&log).expect("read the log's metadata");
        mode(&log, second);
        let before = found(case.path());
        assert_eq!(crate::repair(&log, &seen, user), Ok(None), "{row}");
        assert_eq!(found(case.path()), before, "{row}: the log as found");
    }
    case.remove();
}

const VIEW: &str = "an extra view that calls the size check";
const LONG: &str = "an extra table with a cell of 2,000 bytes";
const NULLABLE: &str = "delivery made again with a position that may be NULL";
const FORGED: [&str; 3] = [
    "the index's entry with its type in capitals",
    "a table's entry with its name in capitals",
    "the index's entry with its table name in capitals",
];

fn changes() -> Vec<(&'static str, String)> {
    let long = format!(
        "CREATE TABLE extra (x TEXT DEFAULT '{}')",
        "a".repeat(1_962)
    );
    let rows = [
        (
            VIEW,
            "CREATE VIEW sized AS SELECT spool_check_size(1, 1, 0, 0, 0, 0, 0) AS fits",
        ),
        ("a dropped table", "DROP TABLE source"),
        ("a dropped index", "DROP INDEX delivery_position"),
        (
            "an added column",
            "ALTER TABLE delivery ADD COLUMN extra BLOB",
        ),
        (
            "base made again without its check",
            "CREATE TABLE kept AS SELECT * FROM base; DROP TABLE base;
             CREATE TABLE base (id INTEGER PRIMARY KEY, position INTEGER NOT NULL) STRICT;
             INSERT INTO base SELECT * FROM kept; DROP TABLE kept",
        ),
        (
            "the index made again without UNIQUE",
            "DROP INDEX delivery_position; CREATE INDEX delivery_position ON delivery (source, position)",
        ),
        (
            "the index made again on another table",
            "DROP INDEX delivery_position; CREATE UNIQUE INDEX delivery_position ON source (name, last)",
        ),
        (
            "an extra table",
            "CREATE TABLE extra (id INTEGER PRIMARY KEY)",
        ),
        ("an extra index", "CREATE INDEX extra ON delivery (key)"),
        (
            "an extra trigger",
            "CREATE TRIGGER extra AFTER INSERT ON delivery BEGIN SELECT 1; END",
        ),
        (LONG, &long),
        (
            "every table dropped",
            "DROP TABLE delivery; DROP TABLE source; DROP TABLE base",
        ),
        (
            FORGED[0],
            "PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET type = 'INDEX' WHERE name = 'delivery_position'",
        ),
        (
            FORGED[1],
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET name = 'BASE' WHERE name = 'base'",
        ),
        (
            FORGED[2],
            "PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET tbl_name = 'DELIVERY' WHERE name = 'delivery_position'",
        ),
    ];
    let delivery = crate::layout::STEP_1
        .split_inclusive(';')
        .find(|statement| statement.trim_start().starts_with("CREATE TABLE delivery"))
        .expect("the layout's delivery table")
        .replacen("position INTEGER NOT NULL", "position INTEGER", 1);
    let nullable = format!(
        "CREATE TABLE kept AS SELECT * FROM delivery; DROP TABLE delivery; {delivery}
         INSERT INTO delivery SELECT * FROM kept; DROP TABLE kept;
         CREATE UNIQUE INDEX delivery_position ON delivery (source, position)"
    );
    let mut all: Vec<_> = rows
        .into_iter()
        .map(|(what, sql)| (what, sql.to_owned()))
        .collect();
    all.push((NULLABLE, nullable));
    all
}

#[test]
fn open_answers_schema_for_a_missing_a_changed_or_an_extra_entry() {
    let mut case = case("schema");
    for (index, (what, sql)) in changes().into_iter().enumerate() {
        for in_log in [false, true] {
            let dir = stored(&mut case, &format!("{index}-{in_log}"), &["a"]);
            let handle = IntakeSpool::open(&dir).expect("the layout's own file opens");
            reads(&handle, &["a"]);
            drop(handle);
            let edit = other(&dir, Duration::from_secs(5));
            edit.set_db_config(crate::HOLD, in_log)
                .expect("set the close checkpoint");
            edit.execute_batch(&sql).expect("change the schema");
            if what == LONG {
                let length: i64 = edit
                    .query_row(
                        "SELECT length(sql) FROM sqlite_schema WHERE name = 'extra'",
                        [],
                        |row| row.get(0),
                    )
                    .expect("read the cell's length");
                assert_eq!(length, 2_000, "the extra table's text holds 2,000 bytes");
            }
            if what == NULLABLE {
                let required: i64 = edit
                    .query_row(
                        "SELECT \"notnull\" FROM pragma_table_info('delivery') WHERE name = 'position'",
                        [],
                        |row| row.get(0),
                    )
                    .expect("read the column's constraint");
                assert_eq!(required, 0, "the position column takes NULL");
            }
            if FORGED.contains(&what) {
                assert_eq!(edit.changes(), 1, "{what}: one cell of one entry changes");
            }
            drop(edit);
            let log = fs::symlink_metadata(sidecar(&dir.join(FILE_NAME), "-wal"));
            assert_eq!(
                log.is_ok_and(|log| log.len() > 32),
                in_log,
                "{what}: the change stands in the log's frames or in the main file alone"
            );
            let before = found(&dir);
            let (answer, handles, connections) = entered(&dir);
            assert_eq!(
                (answer.map(drop), handles, connections),
                (Err(OpenError::Schema), 1, 0),
                "{what} (in the log: {in_log}): the check's connection answers, ahead of the kept connection"
            );
            assert_eq!(found(&dir), before, "{what} (in the log: {in_log})");
            if what == VIEW && in_log {
                let held = File::open(&dir).expect("open the spool directory");
                held.lock_shared()
                    .expect("hold the lock that live handles hold");
                let tries = Cell::new(0);
                let answer = IntakeSpool::enter_then(
                    &dir,
                    connect,
                    |at: &Path| File::open(at),
                    &File::sync_all,
                    std::time::Instant::now,
                    |_, _| {
                        tries.set(tries.get() + 1);
                        false
                    },
                );
                assert_eq!(
                    (answer.map(drop), tries.get()),
                    (Err(OpenError::Schema), 0),
                    "beside a shared holder the answer comes at once, with no further try asked"
                );
                assert_eq!(found(&dir), before, "{what}: beside a shared holder");
            }
        }
    }
    let dir = stored(&mut case, "beside-a-live-handle", &["a"]);
    let main = File::open(dir.join(FILE_NAME)).expect("hold a descriptor on the spool file");
    let first = IntakeSpool::open(&dir).expect("the first handle");
    first
        .append(&source("producer"), &arrival("b"))
        .expect("an append leaves frames in the log");
    let (joined, handles, connections) = entered(&dir);
    let joined = joined.expect("beside the live handle the layout's own file opens");
    assert_eq!(
        (handles, connections),
        (1, 1),
        "the control joins through its kept connection"
    );
    reads(&joined, &["a", "b"]);
    drop(joined);
    other(&dir, Duration::from_secs(5))
        .execute_batch("CREATE TRIGGER extra AFTER INSERT ON delivery BEGIN SELECT 1; END")
        .expect("add a trigger beside the live handle");
    let entries: i64 = other(&dir, Duration::from_secs(5))
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .expect("read behind the change, which sets the index's read mark at the log's end");
    assert_eq!(
        entries, 5,
        "the read meets the layout's four entries and the trigger"
    );
    let index = File::open(sidecar(&dir.join(FILE_NAME), "-shm"))
        .expect("hold a descriptor on the live handle's index");
    let snapshot = || {
        let mut all = listed(&dir, &[FILE_NAME, "spool.db-shm"]);
        for entry in &mut all {
            let held = match entry.0.to_str() {
                Some(FILE_NAME) => &main,
                Some("spool.db-shm") => &index,
                _ => continue,
            };
            let mut bytes = vec![0; usize::try_from(entry.1.3).expect("a length")];
            std::os::unix::fs::FileExt::read_exact_at(held, &mut bytes, 0)
                .expect("read the file through the held descriptor");
            entry.2 = Some(Ok(bytes));
        }
        all
    };
    let before = snapshot();
    assert!(
        before
            .iter()
            .any(|entry| entry.0 == "spool.db-wal" && entry.1.3 > 32),
        "the live handle's log holds frames"
    );
    assert!(
        before.iter().any(|entry| entry.0 == "spool.db-shm"
            && matches!(&entry.2, Some(Ok(bytes)) if bytes.len() > 136)),
        "the live handle's index stands with its header, and its bytes are read"
    );
    let (answer, handles, connections) = entered(&dir);
    assert_eq!(
        (answer.map(drop), handles, connections),
        (Err(OpenError::Schema), 1, 1),
        "beside a live handle whose log holds frames, the kept connection's check answers"
    );
    assert_eq!(
        snapshot(),
        before,
        "every name, mode and byte as found, the live index's bytes among them"
    );
    first
        .append(&source("producer"), &arrival("c"))
        .expect("the first handle still appends");
    reads(&first, &["a", "b", "c"]);
    drop(first);
    drop((main, index));
    case.remove();
}

#[test]
fn concurrent_schema_checks_retry_a_failed_scratch_build_and_share_one_success() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, OnceLock};

    let rows = OnceLock::new();
    let error = rusqlite::ffi::SQLITE_NOMEM;
    assert_eq!(
        crate::fill_layout_rows(&rows, || Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(error),
            None,
        ))),
        Err(OpenError::Failed {
            step: crate::SCRATCH,
            code: error,
        })
    );

    let missed = Barrier::new(2);
    let builds = AtomicUsize::new(0);
    let check = || {
        assert!(rows.get().is_none());
        missed.wait();
        crate::fill_layout_rows(&rows, || {
            builds.fetch_add(1, Ordering::Relaxed);
            rusqlite::Connection::open_in_memory()
        })
        .expect("a cold check gets the layout rows")
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(check);
        let expected = check();
        assert!(!expected.is_empty());
        assert!(std::ptr::eq(expected, other.join().expect("second check")));
    });
    assert_eq!(builds.into_inner(), 1, "one successful scratch build");
}

#[test]
fn the_schema_read_takes_the_same_steps_whatever_the_deliveries() {
    use rusqlite::StatementStatus;
    let mut case = case("schema-steps");
    let (dir, handle) = spool(&mut case);
    let limit =
        i64::try_from(crate::layout_rows().expect("the layout's rows").len() + 1).expect("fits");
    let mut steps = Vec::new();
    let mut appended = 0;
    for count in [20, 200] {
        while appended < count {
            let key = format!("k{appended}");
            handle
                .append(&source("producer"), &arrival(&key))
                .expect("append");
            appended += 1;
        }
        let connection = other(&dir, Duration::from_secs(5));
        let deliveries: i64 = connection
            .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
            .expect("count the deliveries");
        assert_eq!(deliveries, count, "the spool holds {count} deliveries");
        let mut statement = connection.prepare(crate::SCHEMA_ROWS).expect("prepare");
        let names: Vec<String> = statement
            .query_map([limit], |row| row.get(1))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("read the schema rows");
        assert_eq!(names, ["delivery_position", "base", "delivery", "source"]);
        steps.push(statement.get_status(StatementStatus::VmStep));
    }
    assert_eq!(
        steps[0], steps[1],
        "the same engine steps over 20 deliveries and over 200"
    );
    drop(handle);
    case.remove();
}

#[test]
fn the_schema_read_copies_a_cell_up_to_its_bound_and_a_failed_read_answers_at_the_checks_step() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let scratch = rusqlite::Connection::open_in_memory().expect("open a scratch connection");
    let rows = [
        ("a".repeat(987), 1_024_i64, true),
        ("a".repeat(988), 1_025, false),
        (format!("{}a", "\u{e9}".repeat(493)), 1_024, true),
        ("\u{e9}".repeat(494), 1_025, false),
    ];
    for (payload, length, copied) in rows {
        let sql =
            format!("DROP TABLE IF EXISTS cell; CREATE TABLE cell (x TEXT DEFAULT '{payload}')");
        scratch.execute_batch(&sql).expect("make the table");
        let stored: (i64, i64) = scratch
            .query_row(
                "SELECT octet_length(sql), length(sql) FROM sqlite_schema WHERE name = 'cell'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read the text's length");
        assert!(
            stored.0 == length && stored.1 <= length,
            "the table's text holds {length} bytes: {stored:?}"
        );
        let rows = crate::schema(&scratch, 2).expect("read the schema");
        assert_eq!(
            rows.iter().map(|row| !row.is_empty()).collect::<Vec<_>>(),
            [copied],
            "{length} bytes in {} characters: the one row is copied ({copied}) or reads as a mismatch",
            stored.1
        );
    }
    assert_eq!(
        OpenError::Schema.to_string(),
        "the spool file's schema differs from the layout's"
    );
    assert_eq!(crate::SCRATCH, "build the scratch layout");
    let mut case = case("schema-read-fails");
    let dir = stored(&mut case, "spool", &["a"]);
    let mut connection = other(&dir, Duration::from_secs(5));
    let denied = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&denied);
    connection
        .authorizer(Some(move |context: AuthContext<'_>| match context.action {
            AuthAction::Read {
                table_name: "sqlite_master",
                ..
            } => {
                seen.store(true, Ordering::Relaxed);
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }))
        .expect("set the authorizer");
    assert_eq!(
        crate::check(&connection),
        Err(OpenError::Failed {
            step: crate::CHECK,
            code: rusqlite::ffi::SQLITE_AUTH
        }),
        "a read of the schema that the engine fails answers at the check's step with its code"
    );
    assert!(
        denied.load(Ordering::Relaxed),
        "the denial fell on the schema table's read"
    );
    drop(connection);
    let passed = crate::check(&other(&dir, Duration::from_secs(5)));
    assert!(
        passed.is_ok(),
        "without the denial the check passes: {passed:?}"
    );
    case.remove();
}

#[test]
fn a_schema_change_behind_the_check_meets_the_kept_connections_check_ahead_of_the_logs_step() {
    let mut case = case("schema-kept");
    for shared in [false, true] {
        for changed in [true, false] {
            let dir = stored(&mut case, &format!("{shared}-{changed}"), &["a"]);
            let handle = IntakeSpool::open(&dir).expect("open");
            handle
                .lock()
                .as_ref()
                .expect("a live connection")
                .set_db_config(crate::HOLD, true)
                .expect("keep the log at close");
            handle
                .append(&source("producer"), &arrival("b"))
                .expect("append");
            drop(handle);
            let log = sidecar(&dir.join(FILE_NAME), "-wal");
            assert!(
                fs::symlink_metadata(&log).is_ok_and(|log| log.len() > 32),
                "the log holds frames"
            );
            let holder = shared.then(|| {
                let held = File::open(&dir).expect("open the spool directory");
                held.lock_shared()
                    .expect("hold the lock that live handles hold");
                held
            });
            let edited = std::cell::RefCell::new(None);
            let connections = Cell::new(0);
            let checkpoints = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let answer = IntakeSpool::enter(
                &dir,
                |at: &Path| {
                    connections.set(connections.get() + 1);
                    if changed {
                        let edit = other(&dir, Duration::from_secs(5));
                        edit.set_db_config(crate::HOLD, true)
                            .expect("keep the log at close");
                        edit.execute_batch("CREATE VIEW extra AS SELECT 1")
                            .expect("change the schema behind the check");
                        drop(edit);
                    }
                    edited.replace(Some(listed(&dir, &["spool.db-shm"])));
                    let mut connection = connect(at)?;
                    let seen = std::sync::Arc::clone(&checkpoints);
                    connection
                        .authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
                            if let rusqlite::hooks::AuthAction::Pragma {
                                pragma_name: "wal_checkpoint",
                                ..
                            } = context.action
                            {
                                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                            rusqlite::hooks::Authorization::Allow
                        }))
                        .expect("count the kept connection's checkpoints");
                    Ok(connection)
                },
                |at: &Path| File::open(at),
                &File::sync_all,
            );
            let route = if shared { "shared" } else { "exclusive" };
            let checkpoints = checkpoints.load(std::sync::atomic::Ordering::Relaxed);
            if changed {
                assert_eq!(
                    (answer.map(drop), connections.get(), checkpoints),
                    (Err(OpenError::Schema), 1, 0),
                    "under the {route} lock the kept connection's check refuses the change ahead of every checkpoint"
                );
                assert_eq!(
                    Some(listed(&dir, &["spool.db-shm"])),
                    edited.take(),
                    "under the {route} lock the spool file and its log stand as the change left them"
                );
            } else {
                let handle = answer.expect("the layout's own file opens");
                assert!(
                    checkpoints > 0 && fs::symlink_metadata(&log).is_ok_and(|log| log.len() == 0),
                    "under the {route} lock the control's open empties the log through a checkpoint"
                );
                reads(&handle, &["a", "b"]);
                drop(handle);
            }
            drop(holder);
        }
    }
    case.remove();
}

const OTHER_OWNER_CASE: &str =
    "tests::admission::open_refuses_a_spool_file_or_a_log_of_another_owner";
const OTHER_OWNER_CHILD: &str = "TOD_SPOOL_OTHER_OWNER_CHILD";
const OTHER_OWNER_PARENT: &str = "TOD_SPOOL_OTHER_OWNER_PARENT";
const OTHER_OWNER_PARENT_USER: &str = "TOD_SPOOL_OTHER_OWNER_PARENT_USER";
const OTHER_OWNER_DRIVER: &str = "TOD_SPOOL_OTHER_OWNER_DRIVER";
const BOUND: &str = "other-owner: the namespace's child ran";
const UNBOUND: &str = "other-owner: the host binds no file of another owner";
const UNORDERED: &str = "other-owner: the host binds no log without its owner's write bit";
const ORDERED: &str =
    "other-owner: the namespace's child judged the log without its owner's write bit";
const REMAPPED: &str = "other-owner: the repair's child ran under a late user map";
const UNMAPPED: &str = "other-owner: the host starts no child under a late user map";
const FIRST_READ: &str = "other-owner: the repair's child took its first read";
const OTHER_OWNER_REMAPPED: &str = "TOD_SPOOL_OTHER_OWNER_REMAPPED";
const OTHER_OWNER_ARM: &str = "open_refuses_a_spool_file_or_a_log_of_another_owner: the host gives the \
     process no user namespace with a mount over a file of another owner";
const ORDERING_ARM: &str = "open_refuses_a_spool_file_or_a_log_of_another_owner: the host binds no \
     file of another owner that holds bytes and lacks its owner's write bit, for the log's owner judged ahead \
     of its mode";
const REMAPPED_ARM: &str = "open_refuses_a_spool_file_or_a_log_of_another_owner: the host starts no \
     child in a user namespace whose user map is written behind the child's first read, for the repair \
     beside another owner at one of its two reads";
const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const OWNERS: [&str; 5] = ["main", "log", "empty", "unwritable", "control"];
const UNWRITABLE: &str = "/sys/devices/system/cpu/online";
const OTHER_OWNER_ORDERING: &str = "TOD_SPOOL_OTHER_OWNER_ORDERING";
const HANDED: [(&str, &str); 2] = [
    ("mnt", OTHER_OWNER_PARENT),
    ("user", OTHER_OWNER_PARENT_USER),
];
const BIND: &str = "while [ \"$1\" != -- ]; do mount --bind \"$1\" \"$2\" || exit 1; shift 2; done; shift; exec \"$@\"";
const READ: &str = "mount --bind \"$1\" \"$2\" && exec cat \"$2\"";

fn owner_bindings(mut available: impl FnMut(&str) -> bool) -> Option<bool> {
    (available("/etc/passwd") && available("/proc/version")).then(|| available(UNWRITABLE))
}

#[test]
fn owner_bindings_require_only_the_main_and_empty_sources() {
    for missing in ["/etc/passwd", "/proc/version"] {
        assert_eq!(owner_bindings(|source| source != missing), None);
    }
    assert_eq!(owner_bindings(|_| true), Some(true));
    let ordering = owner_bindings(|source| source != UNWRITABLE)
        .expect("the mandatory sources still bind without sysfs");
    let dirs: Vec<_> = targets(Path::new(""), ordering)
        .map(|(path, _, _)| path.parent().unwrap().to_owned())
        .collect();
    assert_eq!(dirs, ["main", "log", "empty"].map(PathBuf::from));
}

fn owner_entries_unchanged(case: &Path, check: impl FnOnce()) -> bool {
    let snapshot = || {
        OWNERS.map(|name| {
            let entries = found(&case.join(name));
            for (file, _, bytes) in &entries {
                assert!(
                    !matches!(bytes, Some(Err(_))),
                    "could not read {name}/{file:?}"
                );
            }
            entries
        })
    };
    let before = snapshot();
    check();
    before == snapshot()
}

#[test]
fn owner_preservation_detects_a_same_length_change_in_a_sibling() {
    let mut case = case("owner-preservation");
    let dirs = OWNERS.map(|name| case.spool(name));
    for dir in &dirs {
        fs::create_dir(dir).expect("create the fixture directory");
    }
    let file = case.file(dirs[2].join("sample"));
    fs::write(&file, b"one").expect("write the sample");
    let unchanged = owner_entries_unchanged(case.path(), || {
        fs::write(&file, b"two").expect("replace the sample's bytes");
    });
    case.remove();
    assert!(
        !unchanged,
        "the changed bytes escaped the preservation check"
    );
}

fn targets(case: &Path, ordering: bool) -> impl Iterator<Item = (PathBuf, &'static str, bool)> {
    let [main, log, empty, unwritable, _] = OWNERS.map(|name| case.join(name));
    [
        (main.join(FILE_NAME), "/etc/passwd", true),
        (sidecar(&log.join(FILE_NAME), "-wal"), "/etc/passwd", true),
        (
            sidecar(&empty.join(FILE_NAME), "-wal"),
            "/proc/version",
            false,
        ),
        (
            sidecar(&unwritable.join(FILE_NAME), "-wal"),
            UNWRITABLE,
            true,
        ),
    ]
    .into_iter()
    .filter(move |(_, source, _)| ordering || *source != UNWRITABLE)
}

fn of_another(seen: &fs::Metadata, own: u32, bytes: bool) -> bool {
    seen.is_file()
        && seen.nlink() == 1
        && seen.uid() != own
        && seen.mode() & 0o077 != 0
        && (seen.len() > 0) == bytes
}

fn namespace(kind: &str) -> Option<OsString> {
    fs::read_link(format!("/proc/self/ns/{kind}"))
        .ok()
        .map(PathBuf::into_os_string)
}

fn host_binds(case: &Path) -> Option<bool> {
    let own = fs::symlink_metadata(case).ok()?.uid();
    let target = case.join("probe");
    File::create_new(&target).expect("make the probe's target");
    let binds = owner_bindings(|source| {
        fs::symlink_metadata(source).is_ok_and(|seen| {
            of_another(&seen, own, source != "/proc/version")
                && (source != UNWRITABLE || seen.mode() & 0o200 == 0)
        }) && std::process::Command::new("unshare")
            .args(NAMESPACE)
            .args(["sh", "-c", READ, "sh", source])
            .arg(&target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });
    fs::remove_file(&target).expect("remove the probe's target");
    binds
}

fn apart(own: &[Option<OsString>; 2], parent: &[Option<OsString>; 2], map: Option<&str>) -> bool {
    own.iter()
        .zip(parent)
        .all(|(own, parent)| own.is_some() && parent.is_some() && own != parent)
        && map.is_some_and(|map| map.split_whitespace().ne(["0", "0", "4294967295"]))
}

fn handed(named: &std::ffi::OsStr) -> PathBuf {
    let root = fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"))
        .expect("resolve the scratch root");
    let resolved = fs::canonicalize(named).ok();
    let beneath = resolved.filter(|case| *case != root && case.starts_with(&root));
    let own = HANDED.map(|(kind, _)| namespace(kind));
    let parent = HANDED.map(|(_, variable)| std::env::var_os(variable));
    let map = fs::read_to_string("/proc/self/uid_map").ok();
    match beneath {
        Some(case) if apart(&own, &parent, map.as_deref()) => case,
        _ => panic!(
            "refused handoff: the case directory {named:?} beneath {root:?}, in the namespaces \
             {own:?} beside the parent's {parent:?}, with the user map {map:?}"
        ),
    }
}

fn bound_and_refused(case: &Path) {
    let control = case.join("control");
    let ordering = std::env::var_os(OTHER_OWNER_ORDERING).is_some();
    let own = fs::symlink_metadata(case)
        .expect("read the case directory")
        .uid();
    assert_eq!(
        crate::run_user().expect("read the user"),
        own,
        "the case's files read as this process's user"
    );
    for (target, source, bytes) in targets(case, ordering) {
        let seen = fs::symlink_metadata(&target).expect("read the bound file");
        assert!(
            of_another(&seen, own, bytes),
            "{}: a regular file of one name and another owner, with a group or other bit",
            target.display()
        );
        if source == UNWRITABLE {
            assert_eq!(
                seen.mode() & 0o200,
                0,
                "a log of another owner that holds bytes and lacks its owner's write bit"
            );
        }
        let dir = target.parent().expect("the bound entry's spool");
        let unchanged = owner_entries_unchanged(case, || {
            let (answer, handles, connections) = entered(dir);
            assert_eq!(
                (answer.map(drop), handles, connections),
                (Err(failed(crate::OWNER)), 0, 0),
                "{}: refused at the owner's step with no directory handle and no connection",
                dir.display()
            );
        });
        assert!(unchanged, "{}: open changed an entry", dir.display());
        if !target.ends_with(FILE_NAME) {
            let unchanged = owner_entries_unchanged(case, || {
                assert_eq!(
                    crate::sound(&dir.join(FILE_NAME), own),
                    Err(failed(crate::OWNER)),
                    "{}: each run of the entries' read judges the log's owner",
                    dir.display()
                );
            });
            assert!(unchanged, "{}: sound changed an entry", dir.display());
        }
        if source == UNWRITABLE {
            println!("{ORDERED}");
        }
    }
    let handle = IntakeSpool::open(&control).expect("the control opens inside the namespace");
    reads(&handle, &["a"]);
    drop(handle);
}

fn launched(
    case: &Path,
    mut command: std::process::Command,
) -> std::io::Result<std::process::Output> {
    command
        .args([
            OTHER_OWNER_CASE,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(OTHER_OWNER_CHILD, case)
        .env_remove(OTHER_OWNER_DRIVER)
        .env_remove(OTHER_OWNER_PARENT)
        .env_remove(OTHER_OWNER_PARENT_USER)
        .stdin(std::process::Stdio::null());
    for (kind, variable) in HANDED {
        if let Some(parent) = namespace(kind) {
            command.env(variable, parent);
        }
    }
    command.output()
}

fn remapped(case: &Path, binary: &Path) -> bool {
    use std::io::{BufRead, Read, Write};
    use std::process::Stdio;
    let mut command = std::process::Command::new("unshare");
    command
        .arg("--user")
        .arg(binary)
        .args([
            OTHER_OWNER_CASE,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(OTHER_OWNER_REMAPPED, case)
        .env_remove(OTHER_OWNER_DRIVER)
        .env_remove(OTHER_OWNER_CHILD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let mut out = std::io::BufReader::new(child.stdout.take().expect("the child's output"));
    let mut printed = String::new();
    let marker = format!("{FIRST_READ}\n");
    let mut reached = false;
    while !reached && out.read_line(&mut printed).is_ok_and(|read| read > 0) {
        reached = printed.ends_with(&marker);
    }
    let user = crate::run_user().expect("read the user");
    let map = format!("/proc/{}/uid_map", child.id());
    let mapped = reached && fs::write(map, format!("0 {user} 1\n")).is_ok();
    let mut input = child.stdin.take().expect("the child's input");
    if mapped {
        input
            .write_all(b"mapped\n")
            .expect("tell the child that its user map stands");
    }
    drop(input);
    out.read_to_string(&mut printed)
        .expect("read the child's output to its end");
    let run = child.wait_with_output().expect("wait for the child");
    if !printed.contains("running 1 test") || (reached && !mapped) {
        return false;
    }
    assert!(
        run.status.success() && printed.contains("test result: ok. 1 passed"),
        "the case under a user map written behind its first read: {printed}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    true
}

fn repaired_beside_another_owner_at_one_read(named: &std::ffi::OsStr) {
    let root = fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"))
        .expect("resolve the scratch root");
    let case = fs::canonicalize(named)
        .ok()
        .filter(|case| *case != root && case.starts_with(&root))
        .unwrap_or_else(|| panic!("refused remap: the case directory {named:?} beneath {root:?}"));
    let dir = case.join("repair");
    let path = dir.join("mapped");
    let stat = || fs::symlink_metadata(&path).expect("read the file's metadata");
    let first = stat();
    println!("{FIRST_READ}");
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .expect("wait for the user map");
    assert_eq!(line, "mapped\n", "the driver wrote this process's user map");
    let second = stat();
    let file = |seen: &fs::Metadata| (seen.dev(), seen.ino(), seen.mode(), seen.nlink());
    let planted = (first.dev(), first.ino(), 0o100_400, 1);
    assert_eq!(
        (file(&first), file(&second), first.len(), second.len()),
        (planted, planted, 0, 0),
        "both reads show one empty file of one name at 0400"
    );
    let (unmapped, user) = (first.uid(), second.uid());
    assert_ne!(unmapped, user, "the two reads show two owners");
    assert_eq!(
        crate::run_user().expect("read the user"),
        user,
        "behind the map the file reads as this process's user"
    );
    let rows = [
        ("another owner at the first read", user),
        ("another owner at the second read", unmapped),
    ];
    for (row, user) in rows {
        let before = found(&dir);
        assert_eq!(crate::repair(&path, &first, user), Ok(None), "{row}");
        assert_eq!(
            found(&dir),
            before,
            "{row}: every name, mode and byte as found"
        );
    }
    assert_eq!(
        crate::repair(&path, &second, user),
        Ok(Some(((second.dev(), second.ino()), 0o400))),
        "the control: this process's user at both reads"
    );
    assert_eq!(log_mode(&path), (0o600, 0), "the control's file takes 0600");
}

fn driven(named: &std::ffi::OsStr) {
    let root = fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"))
        .expect("resolve the scratch root");
    let case = fs::canonicalize(named)
        .ok()
        .filter(|case| *case != root && case.starts_with(&root))
        .unwrap_or_else(|| panic!("refused drive: the case directory {named:?} beneath {root:?}"));
    let binary = std::env::current_exe().expect("the test binary's path");
    let control = case.join("control");
    let descriptors = || {
        fs::read_dir("/proc/self/fd")
            .expect("list this process's descriptors")
            .count()
    };
    drop(IntakeSpool::open(&control).expect("the control opens in the driver"));
    let before = descriptors();
    for _ in 0..2 {
        let handle = IntakeSpool::open(&control).expect("the control opens in the driver");
        reads(&handle, &["a"]);
        drop(handle);
    }
    assert_eq!(
        descriptors(),
        before,
        "two opens and their closes leave the driver, which runs this case alone, its count of descriptors"
    );
    let listings = || OWNERS.map(|name| found(&case.join(name)));
    let ahead = listings();
    let refused = launched(&case, std::process::Command::new(&binary))
        .expect("run the child in this mount namespace");
    assert!(
        !refused.status.success()
            && String::from_utf8_lossy(&refused.stderr).contains("refused handoff"),
        "a child in the parent's own mount namespace refuses its handoff"
    );
    assert_eq!(listings(), ahead, "a refused handoff changes nothing");
    let rows = if remapped(&case, &binary) {
        REMAPPED
    } else {
        UNMAPPED
    };
    println!("{rows}");
    let Some(ordering) = host_binds(&case) else {
        println!("{UNBOUND}");
        return;
    };
    let mut command = std::process::Command::new("unshare");
    command.args(NAMESPACE).args(["sh", "-c", BIND, "sh"]);
    for (target, source, _) in targets(&case, ordering) {
        command.arg(source).arg(target);
    }
    command.env_remove(OTHER_OWNER_ORDERING);
    if ordering {
        command.env(OTHER_OWNER_ORDERING, "1");
    }
    command.arg("--").arg(&binary);
    let run = launched(&case, command).expect("run the child in a namespace");
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && out.contains("test result: ok. 1 passed"),
        "the case in the namespace: {out}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        out.matches(ORDERED).count(),
        usize::from(ordering),
        "the child reports the log without its owner's write bit as judged where the probe bound its \
         file, and nowhere else: {out}"
    );
    println!("{BOUND}");
    if ordering {
        println!("{ORDERED}");
    } else {
        println!("{UNORDERED}");
    }
}

#[test]
fn open_refuses_a_spool_file_or_a_log_of_another_owner() {
    if let Some(named) = std::env::var_os(OTHER_OWNER_CHILD) {
        bound_and_refused(&handed(&named));
        return;
    }
    if let Some(named) = std::env::var_os(OTHER_OWNER_DRIVER) {
        driven(&named);
        return;
    }
    if let Some(named) = std::env::var_os(OTHER_OWNER_REMAPPED) {
        repaired_beside_another_owner_at_one_read(&named);
        return;
    }
    let mut case = case("other-owner");
    let dirs = OWNERS.map(|name| stored(&mut case, name, &["a"]));
    for dir in &dirs[1..4] {
        let log = sidecar(&dir.join(FILE_NAME), "-wal");
        File::create_new(&log).expect("make the log's name");
        mode(&log, 0o600);
    }
    let repair = case.dir(case.path().join("repair"));
    fs::create_dir(&repair).expect("make the repair's directory");
    mode(&repair, 0o700);
    let mapped = case.file(repair.join("mapped"));
    File::create_new(&mapped).expect("make the repair's empty file");
    mode(&mapped, 0o400);
    let before = dirs.each_ref().map(|dir| found(dir));
    let (one, two) = (Some(OsString::from("one")), Some(OsString::from("two")));
    let own = [one.clone(), one.clone()];
    let others = [two.clone(), two.clone()];
    let map = Some("0 1000 1");
    assert!(
        apart(&own, &others, map),
        "namespaces apart from the parent's, with a user map of their own"
    );
    for (row, parent, map) in [
        (
            "the parent's mount namespace",
            [one.clone(), two.clone()],
            map,
        ),
        (
            "the parent's user namespace",
            [two.clone(), one.clone()],
            map,
        ),
        ("no parent value", [None, two.clone()], map),
        (
            "the initial user map",
            others.clone(),
            Some("0 0 4294967295"),
        ),
        ("no user map", others.clone(), None),
    ] {
        assert!(!apart(&own, &parent, map), "{row}: the handoff is refused");
    }
    let binary = std::env::current_exe().expect("the test binary's path");
    let driver = std::process::Command::new(&binary)
        .args([
            OTHER_OWNER_CASE,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(OTHER_OWNER_DRIVER, case.path())
        .env_remove(OTHER_OWNER_CHILD)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the driver");
    let out = String::from_utf8_lossy(&driver.stdout);
    assert!(
        driver.status.success() && out.contains("test result: ok. 1 passed"),
        "the driver: {out}\n{}",
        String::from_utf8_lossy(&driver.stderr)
    );
    let arms = [BOUND, UNBOUND].map(|arm| out.matches(arm).count());
    assert!(
        arms == [1, 0] || arms == [0, 1],
        "the driver names one arm once: {out}"
    );
    let rows = [REMAPPED, UNMAPPED].map(|arm| out.matches(arm).count());
    assert!(
        rows == [1, 0] || rows == [0, 1],
        "the driver names the repair's rows once, as run or as left: {out}"
    );
    let unordered = out.matches(UNORDERED).count();
    assert!(
        unordered == 0 || (unordered == 1 && arms == [1, 0]),
        "the driver names the log without its owner's write bit as left at most once, beside the namespace's child: {out}"
    );
    assert_eq!(
        out.matches(ORDERED).count() + unordered,
        usize::from(arms == [1, 0]),
        "beside the namespace's child the driver names that log once, as judged by the child or as left: {out}"
    );
    assert_eq!(
        dirs.each_ref().map(|dir| found(dir)),
        before,
        "every listing as found around the driver and its children"
    );
    assert_eq!(
        log_mode(&mapped),
        (if rows == [1, 0] { 0o600 } else { 0o400 }, 0),
        "the repair's file stands at the mode its child's control set, or as planted where no child ran"
    );
    let left = [
        (arms == [0, 1], OTHER_OWNER_ARM),
        (unordered == 1, ORDERING_ARM),
        (rows == [0, 1], REMAPPED_ARM),
    ];
    for (_, arm) in left.into_iter().filter(|(left, _)| *left) {
        let keys = std::env::var("TOD_P2_WAIVED_ARMS").unwrap_or_default();
        let waived = keys.split(',').any(|key| key.trim() == "other-owner");
        assert!(
            waived,
            "TOD_P2_WAIVED_ARMS does not list the key other-owner: {arm}"
        );
        let line = format!("passed over: {arm}\n");
        eprint!("{line}");
    }
    for dir in &dirs {
        let handle = IntakeSpool::open(dir).expect("each spool opens outside the namespace");
        reads(&handle, &["a"]);
        drop(handle);
    }
    case.remove();
}
