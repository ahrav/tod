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
    let mut all: Vec<Found> = fs::read_dir(dir)
        .expect("list a directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let seen = fs::symlink_metadata(entry.path()).expect("read an entry's metadata");
            let bytes = seen
                .is_file()
                .then(|| fs::read(entry.path()).map_err(|error| error.kind()));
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
        let before = found(&dir);
        for user in [owner.wrapping_add(1), owner.wrapping_sub(1), u32::MAX] {
            assert_eq!(
                crate::sound(&path, user),
                Err(failed(crate::OWNER)),
                "the user {user} owns no file of the spool (a log beside it: {logged})"
            );
            assert_eq!(found(&dir), before, "the refusal changes nothing");
        }
        let bytes = if logged { 4_096 } else { 0 };
        assert_eq!(crate::sound(&path, owner), Ok((length, bytes)));
        assert_eq!(found(&dir), before, "the passed read changes nothing");
    }
    let second = case.file(case.path().join("second"));
    fs::hard_link(&path, &second).expect("give spool.db a second name");
    let before = found(&dir);
    assert_eq!(
        crate::sound(&path, owner.wrapping_add(1)),
        Err(failed(crate::OWNER)),
        "the main file's owner is judged ahead of its count of names"
    );
    assert_eq!(crate::sound(&path, owner), Err(failed(crate::ONE_NAME)));
    assert_eq!(found(&dir), before, "the refusals change nothing");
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
    assert_eq!(crate::repair(&repaired, &first, user), Ok(()));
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
    let rows = [
        ("bytes at both reads", &bytes, both, user),
        ("bytes at the first read", &emptied, full, user),
        ("a second name at the first read", &linked, two, user),
        ("a second name at the second read", &linking, one, user),
        ("another inode at the name", &replaced, moved, user),
        ("an absent name", &absent, gone, user),
        ("another user", &owned, plant(&owned, &[]), other_user),
    ];
    for (row, path, seen, user) in rows {
        let before = found(&dir);
        assert_eq!(crate::repair(path, &seen, user), Ok(()), "{row}");
        assert_eq!(
            found(&dir),
            before,
            "{row}: every name, mode and byte as found"
        );
    }
    assert!(crate::absent(&absent), "the absent name stays absent");
    case.remove();
}

const VIEW: &str = "an extra view that calls the size check";
const LONG: &str = "an extra table with a cell of 2,000 bytes";

fn changes() -> [(&'static str, String); 12] {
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
    ];
    rows.map(|(what, sql)| (what, sql.to_owned()))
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
    let listed = || {
        let mut all = found(&dir);
        for entry in &mut all {
            if entry.0 == "spool.db-shm" {
                entry.2 = None;
            }
        }
        all
    };
    let before = listed();
    assert!(
        before
            .iter()
            .any(|entry| entry.0 == "spool.db-wal" && entry.1.3 > 32),
        "the live handle's log holds frames"
    );
    let (answer, handles, connections) = entered(&dir);
    assert_eq!(
        (answer.map(drop), handles, connections),
        (Err(OpenError::Schema), 1, 1),
        "beside a live handle whose log holds frames, the kept connection's check answers"
    );
    assert_eq!(
        listed(),
        before,
        "every name, mode and byte as found, the live index's bytes aside"
    );
    first
        .append(&source("producer"), &arrival("c"))
        .expect("the first handle still appends");
    reads(&first, &["a", "b", "c"]);
    drop(first);
    case.remove();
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

const OTHER_OWNER_CASE: &str =
    "tests::admission::open_refuses_a_spool_file_or_a_log_of_another_owner";
const OTHER_OWNER_CHILD: &str = "TOD_SPOOL_OTHER_OWNER_CHILD";
const OTHER_OWNER_PARENT: &str = "TOD_SPOOL_OTHER_OWNER_PARENT";
const OTHER_OWNER_ARM: &str = "open_refuses_a_spool_file_or_a_log_of_another_owner: the host gives the \
     process no user namespace with a mount over a file of another owner";
const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const OWNERS: [&str; 5] = ["main", "log", "empty", "unwritable", "control"];
const UNWRITABLE: &str = "/sys/devices/system/cpu/online";

fn mount_namespace() -> Option<OsString> {
    fs::read_link("/proc/self/ns/mnt")
        .ok()
        .map(PathBuf::into_os_string)
}

fn host_binds(case: &Path) -> bool {
    let probe = std::process::Command::new("unshare")
        .args(NAMESPACE)
        .arg("true")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    let Ok(own) = fs::symlink_metadata(case).map(|found| found.uid()) else {
        return false;
    };
    let another = |path: &str, empty: bool| {
        fs::symlink_metadata(path)
            .is_ok_and(|found| found.is_file() && found.uid() != own && (found.len() == 0) == empty)
    };
    let unwritable = fs::symlink_metadata(UNWRITABLE).is_ok_and(|found| found.mode() & 0o200 == 0);
    probe
        && another("/etc/passwd", false)
        && another("/proc/version", true)
        && another(UNWRITABLE, false)
        && unwritable
}

fn handed(named: &std::ffi::OsStr) -> PathBuf {
    let root = fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"))
        .expect("resolve the scratch root");
    let resolved = fs::canonicalize(named).ok();
    let beneath = resolved.filter(|case| *case != root && case.starts_with(&root));
    let (own, parent) = (mount_namespace(), std::env::var_os(OTHER_OWNER_PARENT));
    match beneath {
        Some(case) if own.is_some() && parent.is_some() && own != parent => case,
        _ => panic!(
            "refused handoff: the case directory {named:?} beneath {root:?}, in the mount namespace \
             {own:?} beside the parent's {parent:?}"
        ),
    }
}

fn bound_and_refused(case: &Path) {
    let [main, log, empty, unwritable, control] = OWNERS.map(|name| case.join(name));
    let own = fs::symlink_metadata(case)
        .expect("read the case directory")
        .uid();
    assert_eq!(
        crate::run_user().expect("read the user"),
        own,
        "the case's files read as this process's user"
    );
    let targets = [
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
    ];
    for (target, other, bytes) in &targets {
        let bound = std::process::Command::new("mount")
            .arg("--bind")
            .arg(other)
            .arg(target)
            .status()
            .expect("run mount");
        assert!(bound.success(), "bind {other} over {}", target.display());
        let seen = fs::symlink_metadata(target).expect("read the bound file");
        assert!(
            seen.is_file()
                && seen.nlink() == 1
                && seen.uid() != own
                && seen.mode() & 0o077 != 0
                && (seen.len() > 0) == *bytes,
            "{}: a regular file of one name and another owner, with a group or other bit",
            target.display()
        );
    }
    let held = fs::symlink_metadata(sidecar(&unwritable.join(FILE_NAME), "-wal"))
        .expect("read the bound log");
    assert_eq!(
        held.mode() & 0o200,
        0,
        "a log of another owner that holds bytes and lacks its owner's write bit"
    );
    for dir in [&main, &log, &empty, &unwritable] {
        let (answer, handles, connections) = entered(dir);
        assert_eq!(
            (answer.map(drop), handles, connections),
            (Err(failed(crate::OWNER)), 0, 0),
            "{}: refused at the owner's step with no directory handle and no connection",
            dir.display()
        );
    }
    for dir in [&log, &empty, &unwritable] {
        assert_eq!(
            crate::sound(&dir.join(FILE_NAME), own),
            Err(failed(crate::OWNER)),
            "{}: each run of the entries' read judges the log's owner",
            dir.display()
        );
    }
    let handle = IntakeSpool::open(&control).expect("the control opens inside the namespace");
    reads(&handle, &["a"]);
    drop(handle);
}

#[test]
fn open_refuses_a_spool_file_or_a_log_of_another_owner() {
    if let Some(named) = std::env::var_os(OTHER_OWNER_CHILD) {
        bound_and_refused(&handed(&named));
        return;
    }
    let mut case = case("other-owner");
    let dirs = OWNERS.map(|name| stored(&mut case, name, &["a"]));
    for dir in &dirs[1..4] {
        let log = sidecar(&dir.join(FILE_NAME), "-wal");
        File::create_new(&log).expect("make the log's name");
        mode(&log, 0o600);
    }
    let before = dirs.each_ref().map(|dir| found(dir));
    let binary = std::env::current_exe().expect("the test binary's path");
    if !super::privileged() {
        let mut wrong = std::process::Command::new(&binary);
        wrong
            .args([
                OTHER_OWNER_CASE,
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(OTHER_OWNER_CHILD, case.path())
            .env_remove(OTHER_OWNER_PARENT)
            .stdin(std::process::Stdio::null());
        if let Some(parent) = mount_namespace() {
            wrong.env(OTHER_OWNER_PARENT, parent);
        }
        let refused = wrong
            .output()
            .expect("run the child in this mount namespace");
        assert!(
            !refused.status.success()
                && String::from_utf8_lossy(&refused.stderr).contains("refused handoff"),
            "a child in the parent's own mount namespace refuses its handoff"
        );
        assert_eq!(
            dirs.each_ref().map(|dir| found(dir)),
            before,
            "a refused handoff changes nothing"
        );
    }
    if host_binds(case.path()) {
        let mut command = std::process::Command::new("unshare");
        command
            .args(NAMESPACE)
            .arg(binary)
            .args([
                OTHER_OWNER_CASE,
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(OTHER_OWNER_CHILD, case.path())
            .env_remove(OTHER_OWNER_PARENT)
            .stdin(std::process::Stdio::null());
        if let Some(parent) = mount_namespace() {
            command.env(OTHER_OWNER_PARENT, parent);
        }
        let run = command.output().expect("run the child in a namespace");
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && out.contains("test result: ok. 1 passed"),
            "the case in the namespace: {out}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            dirs.each_ref().map(|dir| found(dir)),
            before,
            "every listing as found around the child"
        );
    } else {
        let keys = std::env::var("TOD_P2_WAIVED_ARMS").unwrap_or_default();
        let waived = keys.split(',').any(|key| key.trim() == "other-owner");
        assert!(
            waived,
            "TOD_P2_WAIVED_ARMS does not list the key other-owner: {OTHER_OWNER_ARM}"
        );
        let line = format!("passed over: {OTHER_OWNER_ARM}\n");
        eprint!("{line}");
    }
    for dir in &dirs {
        let handle = IntakeSpool::open(dir).expect("each spool opens outside the namespace");
        reads(&handle, &["a"]);
        drop(handle);
    }
    case.remove();
}
