#[path = "../tests/support/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};

use super::{IntakeSpool, OpenError, connect};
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
    Arrival::new(key, kind, Vec::new(), key_bytes())
}

fn key_bytes() -> Vec<u8> {
    b"payload \x00\xff".to_vec()
}

fn at(value: u64) -> Position {
    Position::new(value).expect("a position above 0")
}

/// A connection of the test's own on the spool's file, with a busy timeout of `wait`.
fn other(dir: &Path, wait: Duration) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(dir.join("spool.db"), flags).expect("open");
    connection.busy_timeout(wait).expect("set the busy timeout");
    connection
}

/// A handle over a connection the test opened with a busy timeout of 20 ms.
fn short(dir: &Path) -> IntakeSpool {
    IntakeSpool::adopt(other(dir, Duration::from_millis(20))).expect("adopt the connection")
}

fn spool(case: &mut Scratch) -> (PathBuf, IntakeSpool) {
    let dir = case.spool("spool");
    let spool = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    (dir, spool)
}

fn unavailable<T: std::fmt::Debug>(answer: Result<T, tod_core::port_error::PortError>) -> bool {
    answer.expect_err("the call fails").kind() == PortErrorKind::Unavailable
}

const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<IntakeSpool>();
};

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
    let plain = connect(&dir.join("spool.db")).expect("connect");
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
    let pinned: Vec<_> = SCHEMA
        .iter()
        .map(|(a, b, c, d)| {
            (
                (*a).to_owned(),
                (*b).to_owned(),
                (*c).to_owned(),
                (*d).to_owned(),
            )
        })
        .collect();
    assert_eq!(rows, pinned, "the schema rows equal the pinned rows");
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
    drop(last);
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
    for part in dir.components() {
        if let std::path::Component::Normal(part) = part {
            let part = part.to_string_lossy();
            assert!(!text.contains(part.as_ref()), "{text} holds {part}");
        }
    }
    assert!(!text.contains('/'), "{text} holds no separator");
    drop(handle);
    case.remove();
}
