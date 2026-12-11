#[path = "../tests/support/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use rusqlite::{Connection, OpenFlags, params};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{
    DeliveryKey, EventKind, Key, MAX_BODY_LEN, Position, SourceId, SubjectId, Timestamp,
};

use super::{FILE_NAME, Fault, IntakeSpool, MAX_SUBJECTS, OpenError, connect};
use scratch::Scratch;

const NOW: u64 = 1_790_000_000_000;
const BASE: u64 = NOW << 20;

/// The schema rows a new spool holds, pinned apart from the layout step's text.
const SCHEMA: [(&str, &str, &str, &str); 4] = [
    (
        "index",
        "delivery_position",
        "delivery",
        "CREATE UNIQUE INDEX delivery_position ON delivery (source, position)",
    ),
    (
        "table",
        "base",
        "base",
        "CREATE TABLE base (id INTEGER PRIMARY KEY CHECK (id = 1), position INTEGER NOT NULL CHECK (position >= 1)) STRICT",
    ),
    (
        "table",
        "delivery",
        "delivery",
        "CREATE TABLE delivery (source BLOB NOT NULL, position INTEGER NOT NULL, key BLOB NOT NULL, kind BLOB NOT NULL,
  subjects BLOB NOT NULL CHECK (length(subjects) % 16 = 0), payload BLOB NOT NULL,
  correlation BLOB CHECK (correlation IS NULL OR length(correlation) = 16),
  task BLOB CHECK (task IS NULL OR length(task) = 16)) STRICT",
    ),
    (
        "table",
        "source",
        "source",
        "CREATE TABLE source (name BLOB NOT NULL PRIMARY KEY, last INTEGER NOT NULL,
  acked INTEGER NOT NULL CHECK (acked >= 1 AND acked <= last)) STRICT, WITHOUT ROWID",
    ),
];

/// A unit test's new directory under `target/tmp` of the workspace; `CARGO_TARGET_TMPDIR` is set for
/// integration tests alone.
fn case(name: &str) -> Scratch {
    let parent = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"));
    std::fs::create_dir_all(&parent).expect("make the unit tests' parent directory");
    Scratch::new(&parent, name)
}

fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a valid source")
}

fn arrival(key: &str) -> Arrival {
    let key = DeliveryKey::new(key).expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    Arrival::new(key, kind, Vec::new(), b"payload \x00\xff".to_vec())
}

fn at(value: u64) -> Position {
    Position::new(value).expect("a position above 0")
}

/// A connection of the test's own on the spool's file, with a busy timeout of `wait`.
fn other(dir: &Path, wait: Duration) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open");
    connection.busy_timeout(wait).expect("set the busy timeout");
    connection
}

/// A handle over a connection the test opened with a busy timeout of 20 ms.
fn short(dir: &Path) -> IntakeSpool {
    IntakeSpool::adopt(other(dir, Duration::from_millis(20)), None).expect("adopt the connection")
}

fn spool(case: &mut Scratch) -> (PathBuf, IntakeSpool) {
    let dir = case.spool("spool");
    let spool = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    (dir, spool)
}

fn unavailable<T: std::fmt::Debug>(answer: Result<T, tod_core::port_error::PortError>) -> bool {
    answer.expect_err("the call fails").kind() == PortErrorKind::Unavailable
}

#[test]
fn a_crate_connection_reads_back_full_and_a_five_second_timeout() {
    let mut case = case("settings");
    let (dir, created) = spool(&mut case);
    let opened = IntakeSpool::open(&dir).expect("open");
    for handle in [&created, &opened] {
        let slot = handle.lock();
        let connection = slot.as_ref().expect("a live connection");
        let level: i64 = connection
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .expect("read");
        let wait: i64 = connection
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .expect("read");
        assert_eq!(
            (level, wait),
            (2, 5_000),
            "synchronous=FULL and a 5,000 ms busy timeout"
        );
    }
    let plain = connect(&dir.join(FILE_NAME)).expect("connect");
    let wait: i64 = plain
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .expect("read");
    assert_eq!(
        wait, 5_000,
        "every connection the crate opens takes the busy timeout"
    );
    drop((created, opened, plain));
    case.remove();
}

#[test]
fn the_schema_rows_and_the_base_row_are_pinned() {
    let mut case = case("schema");
    let (dir, created) = spool(&mut case);
    drop(created);
    let connection = other(&dir, Duration::from_secs(5));
    let mut statement = connection
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .expect("prepare");
    let rows: Vec<(String, String, String, String)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the schema rows");
    let rows: Vec<_> = rows
        .iter()
        .map(|(a, b, c, d)| (a.as_str(), b.as_str(), c.as_str(), d.as_str()))
        .collect();
    assert_eq!(rows, SCHEMA, "the schema rows equal the pinned rows");
    let number = |sql| {
        connection
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .expect("read")
    };
    assert_eq!(
        number("PRAGMA application_id"),
        0x546F_6449,
        "the application id"
    );
    assert_eq!(number("PRAGMA user_version"), 1, "the layout number");
    assert_eq!(
        number("SELECT position FROM base"),
        i64::try_from(BASE).expect("fits"),
        "B"
    );
    let mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read");
    assert_eq!(mode, "wal", "create sets the write-ahead log");
    drop(statement);
    drop(connection);
    case.remove();
}

#[test]
fn create_refuses_a_time_out_of_range_before_it_touches_a_path() {
    let mut case = case("now-range");
    let dir = case.dir(case.path().join("spool"));
    let orphan = case.path().join("absent").join("spool");
    for millis in [0, 1 << 43, u64::MAX] {
        for path in [&dir, &orphan] {
            let refused = IntakeSpool::create(path, Timestamp::from_millis(millis));
            assert_eq!(refused.expect_err("refused"), OpenError::NowOutOfRange);
            assert!(std::fs::symlink_metadata(path).is_err(), "no path is made");
        }
    }
    let last = IntakeSpool::create(&case.spool("last"), Timestamp::from_millis((1 << 43) - 1));
    assert!(last.is_ok(), "the last millisecond below 2^43 is taken");
    let first = IntakeSpool::create(&case.spool("first"), Timestamp::from_millis(1));
    assert!(first.is_ok(), "the first millisecond is taken");
    let (existing, created) = spool(&mut case);
    drop(created);
    for millis in [0, 1 << 43] {
        let refused = IntakeSpool::create(&existing, Timestamp::from_millis(millis));
        assert_eq!(
            refused.expect_err("refused"),
            OpenError::NowOutOfRange,
            "the time's refusal precedes the path's"
        );
    }
    drop((last, first));
    case.remove();
}

#[test]
fn a_held_write_lock_is_unavailable_and_the_handle_goes_on() {
    let mut case = case("held-lock");
    let (dir, created) = spool(&mut case);
    drop(created);
    let handle = short(&dir);
    let name = source("producer");
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    assert!(
        unavailable(handle.append(&name, &arrival("a"))),
        "a held lock is unavailable"
    );
    lock.execute_batch("COMMIT").expect("release the lock");
    assert_eq!(
        handle.append(&name, &arrival("a")),
        Ok(at(BASE + 1)),
        "the same handle goes on"
    );
    drop((handle, lock));
    case.remove();
}

#[test]
fn an_ack_at_or_below_acked_takes_no_write_lock() {
    let mut case = case("old-ack");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b", "c"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    created.ack(&name, at(BASE + 2)).expect("ack");
    drop(created);
    let handle = short(&dir);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    for through in [BASE + 2, BASE + 1, 1] {
        assert_eq!(
            handle.ack(&name, at(through)),
            Ok(()),
            "an old ack returns under the lock"
        );
    }
    assert!(
        unavailable(handle.ack(&name, at(BASE + 3))),
        "a new ack waits for the lock"
    );
    lock.execute_batch("COMMIT").expect("release the lock");
    assert_eq!(handle.acked(&name), Ok(at(BASE + 2)), "nothing moved");
    drop((handle, lock));
    case.remove();
}

#[test]
fn a_refused_commit_is_outcome_unknown_and_the_handle_closes() {
    let mut case = case("refused-commit");
    let (dir, handle) = spool(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("kept")).expect("append");
    let refuse = Arc::new(AtomicBool::new(true));
    let once = Arc::clone(&refuse);
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(move || once.swap(false, Ordering::Relaxed)))
        .expect("install the commit hook");
    let answer = handle.append(&name, &arrival("refused"));
    assert_eq!(
        answer.expect_err("refused").kind(),
        PortErrorKind::OutcomeUnknown
    );
    assert!(
        !refuse.load(Ordering::Relaxed),
        "the hook refused one commit"
    );
    assert!(
        unavailable(handle.append(&name, &arrival("after"))),
        "append answers unavailable"
    );
    assert!(
        unavailable(handle.ack(&name, at(BASE + 1))),
        "ack answers unavailable"
    );
    assert!(
        unavailable(handle.read(&name, Position::START, 4)),
        "read answers unavailable"
    );
    assert!(
        unavailable(handle.acked(&name)),
        "acked answers unavailable"
    );
    assert!(unavailable(handle.last(&name)), "last answers unavailable");
    let second = IntakeSpool::open(&dir).expect("a second handle opens");
    assert_eq!(
        second.last(&name),
        Ok(at(BASE + 1)),
        "the refused commit left nothing"
    );
    assert_eq!(
        second.append(&name, &arrival("next")),
        Ok(at(BASE + 2)),
        "a second handle goes on"
    );
    drop((handle, second));
    case.remove();
}

#[test]
fn append_and_ack_each_commit_once() {
    let mut case = case("commit-count");
    let (_, handle) = spool(&mut case);
    let commits = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&commits);
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }))
        .expect("install the commit hook");
    let name = source("producer");
    let count = || commits.load(Ordering::Relaxed);
    handle.append(&name, &arrival("a")).expect("append");
    assert_eq!(count(), 1, "the first append of a source commits once");
    handle.append(&name, &arrival("b")).expect("append");
    assert_eq!(count(), 2, "a later append commits once");
    handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(count(), 2, "a read commits no write");
    handle.ack(&name, at(BASE + 1)).expect("ack");
    assert_eq!(count(), 3, "an ack commits once");
    handle.ack(&name, at(BASE + 1)).expect("ack");
    assert_eq!(count(), 3, "a repeated ack commits nothing");
    drop(handle);
    case.remove();
}

#[test]
fn a_row_missing_at_a_window_edge_is_damage_and_closes_the_handle() {
    let mut case = case("damage");
    let (dir, created) = spool(&mut case);
    let (low, high) = (source("low"), source("high"));
    for name in [&low, &high] {
        for key in ["a", "b", "c"] {
            created.append(name, &arrival(key)).expect("append");
        }
    }
    drop(created);
    let edit = other(&dir, Duration::from_secs(5));
    let edge = i64::try_from(BASE).expect("fits");
    let gone = "DELETE FROM delivery WHERE source = ?1 AND position = ?2";
    edit.execute(gone, rusqlite::params![low.as_str().as_bytes(), edge + 1])
        .expect("delete");
    edit.execute(gone, rusqlite::params![high.as_str().as_bytes(), edge + 3])
        .expect("delete");
    drop(edit);
    for name in [&low, &high] {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(name, Position::START, 8)),
            "a gap is damage"
        );
        assert!(handle.lock().is_none(), "damage closes the handle");
        assert!(
            unavailable(handle.last(name)),
            "the closed handle answers unavailable"
        );
    }
    let handle = IntakeSpool::open(&dir).expect("open");
    assert!(
        unavailable(handle.read(&low, Position::START, 2)),
        "a window of full length that starts past a gap is damage"
    );
    let handle = IntakeSpool::open(&dir).expect("open");
    let window = handle
        .read(&high, Position::START, 2)
        .expect("a window short of the gap");
    assert_eq!(
        window.position(),
        at(BASE + 2),
        "a window that holds every row reads"
    );
    drop(handle);
    case.remove();
}

#[test]
fn debug_text_holds_no_part_of_the_path() {
    let mut case = case("debug-text");
    let (dir, handle) = spool(&mut case);
    let text = format!("{handle:?}");
    let made = case
        .path()
        .file_name()
        .expect("a case name")
        .to_string_lossy()
        .into_owned();
    for part in [made.as_str(), "spool"] {
        assert!(!text.contains(part), "{text} holds {part}");
    }
    assert!(!text.contains('/'), "{text} holds no separator");
    drop(dir);
    drop(handle);
    case.remove();
}

#[test]
fn create_refuses_a_path_that_exists_and_leaves_it() {
    let mut case = case("path-exists");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let empty = case.dir(case.path().join("empty"));
    std::fs::create_dir(&empty).expect("make an empty directory");
    let bytes = std::fs::read(dir.join(FILE_NAME)).expect("read the spool file");
    for path in [&dir, &empty] {
        let refused = IntakeSpool::create(path, Timestamp::from_millis(NOW + 1));
        assert_eq!(refused.expect_err("refused"), OpenError::PathExists);
    }
    assert_eq!(
        std::fs::read(dir.join(FILE_NAME)).expect("read"),
        bytes,
        "the spool is untouched"
    );
    let names = std::fs::read_dir(&empty).expect("list").count();
    assert_eq!(names, 0, "the empty directory stays empty");
    let orphan = case.path().join("absent").join("spool");
    let refused = IntakeSpool::create(&orphan, Timestamp::from_millis(NOW));
    assert!(
        matches!(refused, Err(OpenError::Failed { .. })),
        "an absent parent is a failure of its step"
    );
    case.remove();
}

/// A read cannot meet a busy lock in the log's mode on demand, so the test hands `settle`, the one place that
/// keeps or closes a handle, the engine's busy error from a real lock, and an engine error of another code.
#[test]
fn a_busy_lock_keeps_the_handle_and_another_engine_error_closes_it() {
    let mut case = case("busy-rule");
    let (dir, handle) = spool(&mut case);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let busy = other(&dir, Duration::from_millis(1))
        .execute_batch("BEGIN IMMEDIATE")
        .expect_err("the lock is held");
    let mut slot = handle.lock();
    let answer = Fault::Engine(super::RANGE, busy).settle(&mut slot);
    assert_eq!(
        answer.kind(),
        PortErrorKind::Unavailable,
        "a busy read is unavailable"
    );
    assert!(slot.is_some(), "a busy lock keeps the handle");
    let other_error = slot
        .as_ref()
        .expect("a live connection")
        .execute_batch("SELECT * FROM absent")
        .expect_err("no such table");
    assert_eq!(
        super::code(&other_error),
        1,
        "a prepare error keeps its code"
    );
    let answer = Fault::Engine(super::RANGE, other_error).settle(&mut slot);
    assert_eq!(
        answer.kind(),
        PortErrorKind::Unavailable,
        "another engine error is unavailable"
    );
    assert!(slot.is_none(), "another engine error closes the handle");
    drop(slot);
    lock.execute_batch("COMMIT").expect("release the lock");
    drop((handle, lock));
    case.remove();
}

#[test]
fn append_answers_in_its_order() {
    let mut case = case("append-order");
    let (dir, created) = spool(&mut case);
    drop(created);
    let name = source("producer");
    let key = DeliveryKey::new("big").expect("a key");
    let kind = EventKind::new("failure-bundle").expect("a kind");
    let big = Arrival::new(
        key,
        kind,
        Vec::new(),
        vec![0; tod_core::records::MAX_BODY_LEN + 1],
    );
    let handle = short(&dir);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let answer = handle.append(&name, &big).expect_err("refused");
    assert_eq!(
        answer.kind(),
        PortErrorKind::Refused,
        "the size refusal precedes the lock"
    );
    let subject = SubjectId::mint(Timestamp::from_millis(NOW), 7).expect("a subject");
    let many = Arrival::new(
        DeliveryKey::new("many").expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        vec![subject; MAX_SUBJECTS + 1],
        Vec::new(),
    );
    let answer = handle.append(&name, &many).expect_err("refused");
    assert_eq!(
        answer.kind(),
        PortErrorKind::Refused,
        "the subject refusal precedes the lock"
    );
    lock.execute_batch("COMMIT").expect("release the lock");
    *handle.lock() = None;
    assert!(
        unavailable(handle.append(&name, &big)),
        "a failed handle answers first"
    );
    assert!(
        unavailable(handle.ack(&name, at(u64::MAX))),
        "before the position's refusal"
    );
    assert!(
        unavailable(handle.read(&name, at(u64::MAX), 1)),
        "for a read as well"
    );
    assert_eq!(MAX_SUBJECTS, 65_280, "the subject bound");
    drop((handle, lock));
    case.remove();
}

#[test]
fn a_source_at_the_top_of_the_range_takes_its_last_position_then_is_refused() {
    let mut case = case("top-of-range");
    let (dir, created) = spool(&mut case);
    let (name, next) = (source("producer"), source("next"));
    created.append(&name, &arrival("a")).expect("append");
    created.ack(&name, at(BASE + 1)).expect("ack");
    drop(created);
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET last = ?1, acked = ?1", [i64::MAX - 1])
        .expect("raise the source");
    let handle = IntakeSpool::open(&dir).expect("open");
    let top = u64::try_from(i64::MAX).expect("fits");
    assert_eq!(
        handle.append(&name, &arrival("b")),
        Ok(at(top)),
        "2^63 - 1 is taken"
    );
    let batch = handle.read(&name, at(top - 1), 4).expect("read");
    assert_eq!(
        (batch.arrivals(), batch.position()),
        (&[arrival("b")][..], at(top))
    );
    let empty = handle
        .read(&name, at(top), 4)
        .expect("an empty read at the top");
    assert_eq!((empty.arrivals().len(), empty.position()), (0, at(top)));
    let refused = handle.append(&name, &arrival("c")).expect_err("refused");
    assert_eq!(refused.kind(), PortErrorKind::Refused, "past 2^63 - 1");
    assert_eq!(handle.last(&name), Ok(at(top)), "the refusal leaves last");
    assert_eq!(
        handle
            .read(&name, at(top - 1), 4)
            .expect("read")
            .arrivals()
            .len(),
        1
    );
    assert_eq!(
        handle.append(&next, &arrival("d")),
        Ok(at(BASE + 1)),
        "the handle goes on"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_stored_row_past_the_bounds_is_damage() {
    let mut case = case("stored-bounds");
    let (dir, created) = spool(&mut case);
    let (payload, subjects) = (source("payload"), source("subjects"));
    for name in [&payload, &subjects] {
        created.append(name, &arrival("a")).expect("append");
    }
    drop(created);
    let id = SubjectId::mint(Timestamp::from_millis(NOW), 7).expect("a subject");
    let blob: Vec<u8> = (0..=MAX_SUBJECTS).flat_map(|_| id.to_bytes()).collect();
    let edit = other(&dir, Duration::from_secs(5));
    let long = i64::try_from(MAX_BODY_LEN + 1).expect("fits");
    edit.execute(
        "UPDATE delivery SET payload = zeroblob(?2) WHERE source = ?1",
        params![payload.as_str().as_bytes(), long],
    )
    .expect("lengthen the payload");
    edit.execute(
        "UPDATE delivery SET subjects = ?2 WHERE source = ?1",
        params![subjects.as_str().as_bytes(), blob],
    )
    .expect("lengthen the subjects");
    drop(edit);
    for name in [&payload, &subjects] {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(name, Position::START, 1)),
            "a row past a bound is damage"
        );
        assert!(handle.lock().is_none(), "damage closes the handle");
    }
    case.remove();
}

#[test]
fn a_row_past_last_is_damage() {
    let mut case = case("past-last");
    let (dir, created) = spool(&mut case);
    let (lowered, unlisted) = (source("lowered"), source("unlisted"));
    for key in ["a", "b"] {
        created.append(&lowered, &arrival(key)).expect("append");
    }
    created.append(&unlisted, &arrival("a")).expect("append");
    drop(created);
    let edit = other(&dir, Duration::from_secs(5));
    let base = i64::try_from(BASE).expect("fits");
    edit.execute(
        "UPDATE source SET last = ?2 WHERE name = ?1",
        params![lowered.as_str().as_bytes(), base + 1],
    )
    .expect("lower last");
    edit.execute(
        "DELETE FROM source WHERE name = ?1",
        [unlisted.as_str().as_bytes()],
    )
    .expect("delete the source row");
    drop(edit);
    let handle = IntakeSpool::open(&dir).expect("open");
    let window = handle
        .read(&lowered, Position::START, 1)
        .expect("a window short of the row");
    assert_eq!(
        window.position(),
        at(BASE + 1),
        "a window that max cuts short reads"
    );
    for name in [&lowered, &unlisted] {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(name, Position::START, 8)),
            "a row past last is damage"
        );
        assert!(handle.lock().is_none(), "damage closes the handle");
    }
    drop(handle);
    case.remove();
}

#[test]
fn a_refused_ack_commit_is_outcome_unknown_and_releases_nothing() {
    let mut case = case("refused-ack");
    let (dir, handle) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        handle.append(&name, &arrival(key)).expect("append");
    }
    let refuse = Arc::new(AtomicBool::new(true));
    let once = Arc::clone(&refuse);
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(move || once.swap(false, Ordering::Relaxed)))
        .expect("install the commit hook");
    let answer = handle.ack(&name, at(BASE + 1)).expect_err("refused");
    assert_eq!(answer.kind(), PortErrorKind::OutcomeUnknown);
    assert!(
        !refuse.load(Ordering::Relaxed),
        "the hook refused the ack's commit"
    );
    assert!(
        unavailable(handle.read(&name, Position::START, 4)),
        "the handle closed"
    );
    let second = IntakeSpool::open(&dir).expect("a second handle opens");
    assert_eq!(second.acked(&name), Ok(at(BASE)), "acked did not move");
    let batch = second.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a"), arrival("b")],
        "every delivery stands"
    );
    drop((handle, second));
    case.remove();
}

#[test]
fn an_extended_busy_code_keeps_the_handle_and_the_locked_code_closes_it() {
    let mut case = case("busy-codes");
    let (_, handle) = spool(&mut case);
    let failure = |code| rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None);
    let mut slot = handle.lock();
    let answer = Fault::Engine(super::RANGE, failure(261)).settle(&mut slot);
    assert_eq!(answer.kind(), PortErrorKind::Unavailable);
    assert!(slot.is_some(), "busy recovery, code 261, keeps the handle");
    let answer = Fault::Engine(super::RANGE, failure(6)).settle(&mut slot);
    assert_eq!(answer.kind(), PortErrorKind::Unavailable);
    assert!(slot.is_none(), "the locked code 6 closes the handle");
    drop(slot);
    drop(handle);
    case.remove();
}

#[test]
fn adopt_raises_a_lowered_synchronous_to_full() {
    let mut case = case("adopt-full");
    let (dir, created) = spool(&mut case);
    drop(created);
    let lowered = other(&dir, Duration::from_secs(5));
    lowered
        .execute_batch("PRAGMA synchronous = OFF")
        .expect("lower the level");
    let handle = IntakeSpool::adopt(lowered, None).expect("adopt");
    let level: i64 = handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read");
    assert_eq!(level, 2, "adopt sets FULL on the connection it keeps");
    drop(handle);
    case.remove();
}

#[test]
fn a_refusal_whose_rollback_fails_closes_the_handle() {
    let mut case = case("failed-rollback");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET last = ?1, acked = ?1", [i64::MAX])
        .expect("raise the source");
    let mut connection = other(&dir, Duration::from_millis(20));
    connection
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }))
        .expect("install the authorizer");
    let handle = IntakeSpool::adopt(connection, None).expect("adopt");
    let refused = handle.append(&name, &arrival("b")).expect_err("refused");
    assert_eq!(
        refused.kind(),
        PortErrorKind::Refused,
        "the answer keeps its kind"
    );
    assert!(
        handle.lock().is_none(),
        "a connection left in its transaction closes"
    );
    let second = IntakeSpool::open(&dir).expect("open");
    let next = source("next");
    assert_eq!(
        second.append(&next, &arrival("c")),
        Ok(at(BASE + 1)),
        "the lock is free"
    );
    drop((handle, second));
    case.remove();
}

#[test]
fn a_spool_under_a_linked_ancestor_creates_and_reopens() {
    let mut case = case("linked-ancestor");
    let real = case.dir(case.path().join("real"));
    std::fs::create_dir(&real).expect("make a directory");
    let link = case.file(case.path().join("link"));
    std::os::unix::fs::symlink(&real, &link).expect("link to it");
    case.spool("real/spool");
    let dir = link.join("spool");
    let name = source("producer");
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let reopened = IntakeSpool::open(&dir).expect("open through the link");
    let batch = reopened.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the same spool reads back"
    );
    drop(reopened);
    case.remove();
}

fn literal<T>(kind: RecordKind, bytes: [u8; 16], pick: fn(Key) -> Option<T>) -> T {
    pick(Key::from_bytes(kind, &bytes).expect("valid id bytes")).expect("an id of the kind")
}

#[test]
fn a_delivery_row_holds_the_pinned_bytes() {
    const A: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    const B: [u8; 16] = [
        0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    ];
    const C: [u8; 16] = [0, 0, 1, 0x7f, 2, 3, 4, 5, 0xfe, 9, 8, 7, 6, 5, 4, 0];
    const T: [u8; 16] = [0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0x80, 0xff];
    let subject = |bytes| {
        literal(RecordKind::Subject, bytes, |key| match key {
            Key::Subject(id) => Some(id),
            _ => None,
        })
    };
    let correlation = literal(RecordKind::Wait, C, |key| match key {
        Key::Wait(id) => Some(id),
        _ => None,
    });
    let task = literal(RecordKind::Task, T, |key| match key {
        Key::Task(id) => Some(id),
        _ => None,
    });
    let kind = EventKind::new("failure-bundle").expect("a kind");
    let full = Arrival::new(
        DeliveryKey::new("key-7").expect("a key"),
        kind.clone(),
        vec![subject(A), subject(B), subject(A)],
        b"\x00\xffpay".to_vec(),
    )
    .with_correlation_id(correlation)
    .with_task(task);
    let bare = Arrival::new(
        DeliveryKey::new("bare").expect("a key"),
        kind,
        Vec::new(),
        Vec::new(),
    );
    let mut case = case("known-answer");
    let (dir, handle) = spool(&mut case);
    let name = source("producer");
    for arrival in [&full, &bare] {
        handle.append(&name, arrival).expect("append");
    }
    drop(handle);
    type Stored = (
        Vec<u8>,
        i64,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    );
    let connection = other(&dir, Duration::from_secs(5));
    let mut statement = connection
        .prepare("SELECT source, position, key, kind, subjects, payload, correlation, task FROM delivery ORDER BY position")
        .expect("prepare");
    let rows: Vec<Stored> = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the rows");
    let base = i64::try_from(BASE).expect("fits");
    let expected: [Stored; 2] = [
        (
            b"producer".to_vec(),
            base + 1,
            b"key-7".to_vec(),
            b"failure-bundle".to_vec(),
            [A, B, A].concat(),
            vec![0, 0xff, b'p', b'a', b'y'],
            Some(C.to_vec()),
            Some(T.to_vec()),
        ),
        (
            b"producer".to_vec(),
            base + 2,
            b"bare".to_vec(),
            b"failure-bundle".to_vec(),
            Vec::new(),
            Vec::new(),
            None,
            None,
        ),
    ];
    assert_eq!(rows, expected, "each column holds the pinned bytes");
    drop(statement);
    drop(connection);
    case.remove();
}
