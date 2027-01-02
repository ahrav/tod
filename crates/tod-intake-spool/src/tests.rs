mod admission;
mod failing_frame;
mod held;
mod held_log;
mod replacement;
#[path = "../tests/support/scratch.rs"]
mod scratch;
mod turns;
mod unsynced;

use std::fs::File;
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
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open");
    connection.busy_timeout(wait).expect("set the busy timeout");
    connection
}

/// A handle over a connection the test opened with a busy timeout of 20 ms.
fn short(dir: &Path) -> IntakeSpool {
    IntakeSpool::adopt(
        other(dir, Duration::from_millis(20)),
        &dir.join(FILE_NAME),
        None,
        None,
        &File::sync_all,
    )
    .expect("adopt the connection")
}

fn spool(case: &mut Scratch) -> (PathBuf, IntakeSpool) {
    let dir = case.spool("spool");
    let spool = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    (dir, spool)
}

/// `unavailable` also requires the answer's text to be one of the crate's two fixed texts or a step of the
/// crate with the engine's code, so that no engine text stands in it.
fn unavailable<T: std::fmt::Debug>(answer: Result<T, tod_core::port_error::PortError>) -> bool {
    let error = answer.expect_err("the call fails");
    let fixed = [
        "the spool handle closed after an engine error",
        "the source's stored deliveries are damaged",
    ];
    let coded = |(step, code): (&str, &str)| {
        let plain = |c: char| c.is_ascii_lowercase() || c == ' ' || c == '\'';
        !step.is_empty() && step.chars().all(plain) && code.parse::<i32>().is_ok()
    };
    let detail = error.detail();
    assert!(
        fixed.contains(&detail) || detail.rsplit_once(" failed with code ").is_some_and(coded),
        "the answer's text is a fixed step and a code: {detail}"
    );
    error.kind() == PortErrorKind::Unavailable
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
fn each_handles_log_has_no_size_limit_as_the_tail_read_of_a_start_takes_it() {
    let mut case = case("log-size-limit");
    let unlimited = |handle: &IntakeSpool, made: &str| {
        let slot = handle.lock();
        let connection = slot.as_ref().expect("a live connection");
        let limit: i64 = connection
            .query_row("PRAGMA journal_size_limit", [], |row| row.get(0))
            .expect("read the limit");
        assert_eq!(
            limit, -1,
            "{made}: under a limit the `tail` read of `tod_store_sqlite::read_pair` can refuse a sound spool"
        );
    };
    let (dir, created) = spool(&mut case);
    unlimited(&created, "create");
    let opened = IntakeSpool::open(&dir).expect("open");
    unlimited(&opened, "open");
    drop((created, opened));
    let sole = IntakeSpool::open_sole(&dir).expect("open_sole");
    unlimited(&sole, "open_sole");
    drop(sole);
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
    let held = handle.append(&name, &arrival("a")).expect_err("held");
    assert_eq!(
        (held.kind(), held.detail()),
        (
            PortErrorKind::Unavailable,
            "begin the write failed with code 5"
        ),
        "a held lock is unavailable, by its step and the engine's code"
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
    let answer = handle
        .append(&name, &arrival("refused"))
        .expect_err("refused");
    assert_eq!(
        (answer.kind(), answer.detail()),
        (
            PortErrorKind::OutcomeUnknown,
            "commit the write failed with code 531"
        ),
        "the commit's error names its step and the engine's code"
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
    std::fs::File::open(&dir)
        .unwrap()
        .try_lock()
        .expect("closing the failed connection releases its live-handle lock");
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
    assert_eq!(
        text,
        format!("IntakeSpool {{ base: {BASE}, .. }}"),
        "the text is the type's name and the base"
    );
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
        (answer.kind(), answer.detail()),
        (
            PortErrorKind::Unavailable,
            "read the source's positions failed with code 5"
        ),
        "a busy read is unavailable, by its step and the engine's code"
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
        (answer.kind(), answer.detail()),
        (
            PortErrorKind::Unavailable,
            "read the source's positions failed with code 1"
        ),
        "another engine error is unavailable, by its step and the engine's code alone"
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
    let long = "the payload is longer than 1,048,576 bytes";
    assert_eq!(
        (answer.kind(), answer.detail()),
        (PortErrorKind::Refused, long),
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
        (answer.kind(), answer.detail()),
        (
            PortErrorKind::Refused,
            "the arrival names more than 65,280 subjects"
        ),
        "the subject refusal precedes the lock"
    );
    let both = Arrival::new(
        many.key().clone(),
        many.kind().clone(),
        many.subjects().to_vec(),
        big.payload().to_vec(),
    );
    let answer = handle.append(&name, &both).expect_err("refused");
    assert_eq!(
        (answer.kind(), answer.detail()),
        (PortErrorKind::Refused, long),
        "the payload's bound is checked before the subjects'"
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
    let dir = case.spool("spool");
    let now = (1 << 43) - 1;
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(now)).expect("create");
    let (name, next) = (source("producer"), source("next"));
    created.append(&name, &arrival("a")).expect("append");
    created.ack(&name, at((now << 20) + 1)).expect("ack");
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
        Ok(at((now << 20) + 1)),
        "the handle goes on"
    );
    drop(handle);
    case.remove();
}

#[test]
fn the_last_cursor_of_a_millisecond_reads_the_next_spools_first_delivery() {
    let mut case = case("position-rollover");
    let (dir, first) = spool(&mut case);
    let name = source("producer");
    let ceiling = BASE + (1 << 20);
    let penultimate = i64::try_from(ceiling - 1).expect("fits");
    other(&dir, Duration::ZERO)
        .execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
            params![name.as_str().as_bytes(), penultimate],
        )
        .expect("seed a fully acknowledged source one delivery short of the boundary");
    let cursor = first.append(&name, &arrival("old")).expect("last append");
    assert_eq!(cursor, at(ceiling));
    first.ack(&name, cursor).expect("drain");
    drop(first);
    let first = IntakeSpool::open(&dir).expect("reopen");
    let full = first
        .append(&name, &arrival("overflow"))
        .expect_err("full source");
    assert_eq!(
        (full.kind(), full.detail()),
        (PortErrorKind::Refused, super::EXHAUSTED),
        "an exhausted source answers the pinned detail after a drain and a reopen"
    );
    let oversized = Arrival::new(
        DeliveryKey::new("big").expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        vec![0; MAX_BODY_LEN + 1],
    );
    let invalid = first.append(&name, &oversized).expect_err("too long");
    assert_eq!(invalid.kind(), PortErrorKind::Refused);
    assert_ne!(
        invalid.detail(),
        super::EXHAUSTED,
        "an invalid arrival answers another detail"
    );
    assert_eq!(first.last(&name), Ok(cursor));
    let empty = first.read(&name, cursor, 1).expect("read");
    assert!(empty.arrivals().is_empty());
    let next =
        IntakeSpool::create(&case.spool("next"), Timestamp::from_millis(NOW + 1)).expect("create");
    let new = arrival("new");
    assert_eq!(next.append(&name, &new), Ok(at(ceiling + 1)));
    assert_eq!(next.read(&name, cursor, 1).expect("read").arrivals(), [new]);
    drop((first, next));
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
    for (name, max) in [(&lowered, 1), (&lowered, 8), (&unlisted, 8)] {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(name, Position::START, max)),
            "a row past last is damage, whatever the window"
        );
        assert!(handle.lock().is_none(), "damage closes the handle");
    }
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
    assert_eq!(
        (answer.kind(), answer.detail()),
        (
            PortErrorKind::OutcomeUnknown,
            "commit the write failed with code 531"
        ),
        "the commit's error names its step and the engine's code"
    );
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
    let handle = IntakeSpool::adopt(lowered, &dir.join(FILE_NAME), None, None, &File::sync_all)
        .expect("adopt");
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
    created.ack(&name, at(BASE + 1)).expect("drain");
    drop(created);
    let ceiling = i64::try_from(BASE + (1 << 20)).expect("fits");
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET last = ?1, acked = ?1", [ceiling])
        .expect("raise the source to its ceiling");
    let mut connection = other(&dir, Duration::from_millis(20));
    connection
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }))
        .expect("install the authorizer");
    let handle = IntakeSpool::adopt(
        connection,
        &dir.join(FILE_NAME),
        None,
        None,
        &File::sync_all,
    )
    .expect("adopt");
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

/// An authorizer runs as the engine prepares a statement, so a test's peer can commit between two statements
/// of one call. `armed` keeps the hook quiet through `adopt` and the test's own calls.
fn hooked(
    dir: &Path,
    armed: &Arc<AtomicBool>,
    mut hook: impl FnMut(&AuthAction<'_>) + Send + 'static,
) -> IntakeSpool {
    let mut connection = other(dir, Duration::from_secs(5));
    let live = Arc::clone(armed);
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            if live.load(Ordering::Relaxed) {
                hook(&context.action);
            }
            Authorization::Allow
        }))
        .expect("install the authorizer");
    IntakeSpool::adopt(
        connection,
        &dir.join(FILE_NAME),
        None,
        None,
        &File::sync_all,
    )
    .expect("adopt the connection")
}

#[test]
fn a_peer_ack_between_a_reads_two_queries_stays_outside_its_snapshot() {
    let mut case = case("read-snapshot");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b", "c"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let peer = IntakeSpool::open(&dir).expect("a peer opens");
    let (armed, acked) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let (once, through) = (Arc::clone(&acked), name.clone());
    let handle = hooked(&dir, &armed, move |action| {
        // Only the rows query reads a delivery's payload; the positions' query reads the table's keys.
        let rows = matches!(action, AuthAction::Read { table_name, column_name }
            if *table_name == "delivery" && *column_name == "payload");
        if rows && !once.swap(true, Ordering::Relaxed) {
            peer.ack(&through, at(BASE + 2))
                .expect("the peer acknowledges between the read's two queries");
        }
    });
    armed.store(true, Ordering::Relaxed);
    let batch = handle
        .read(&name, Position::START, 8)
        .expect("the read answers from its one snapshot");
    armed.store(false, Ordering::Relaxed);
    assert!(
        acked.load(Ordering::Relaxed),
        "the peer acknowledged after the positions were read and before the rows were"
    );
    assert_eq!(
        (batch.arrivals(), batch.position()),
        (
            [arrival("a"), arrival("b"), arrival("c")].as_slice(),
            at(BASE + 3)
        ),
        "the read holds the rows of the snapshot its positions came from"
    );
    let later = handle.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (later.arrivals(), handle.acked(&name)),
        ([arrival("c")].as_slice(), Ok(at(BASE + 2))),
        "the next read starts after the peer's acknowledgement"
    );
    drop(handle);
    case.remove();
}

#[test]
fn ack_judges_through_by_a_read_under_its_write_lock() {
    let mut case = case("ack-second-read");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let peer = IntakeSpool::open(&dir).expect("a peer opens");
    let probe = other(&dir, Duration::ZERO);
    let (armed, begun) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let locked = Arc::new(AtomicU64::new(0));
    let (once, held, producer) = (Arc::clone(&begun), Arc::clone(&locked), name.clone());
    let handle = hooked(&dir, &armed, move |action| match action {
        AuthAction::Transaction {
            operation: TransactionOperation::Begin,
        } if !once.swap(true, Ordering::Relaxed) => {
            let third = peer.append(&producer, &arrival("c"));
            assert_eq!(
                third,
                Ok(at(BASE + 3)),
                "the peer appends before the write begins"
            );
        }
        AuthAction::Update { table_name, .. } if *table_name == "source" => {
            match probe.execute_batch("BEGIN IMMEDIATE") {
                Err(error) if super::busy(&error) => held.fetch_add(1, Ordering::Relaxed),
                other => panic!("a second writer began inside the acknowledgement: {other:?}"),
            };
        }
        _ => {}
    });
    armed.store(true, Ordering::Relaxed);
    let answer = handle.ack(&name, at(BASE + 3));
    armed.store(false, Ordering::Relaxed);
    assert!(begun.load(Ordering::Relaxed), "the peer appended");
    assert_eq!(
        answer,
        Ok(()),
        "the acknowledgement takes the last position it reads under its write lock"
    );
    assert!(
        locked.load(Ordering::Relaxed) > 0,
        "the write lock stood from the write's begin to the update"
    );
    assert_eq!(
        (handle.acked(&name), handle.last(&name)),
        (Ok(at(BASE + 3)), Ok(at(BASE + 3))),
        "the acknowledgement covers the peer's delivery"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_quiescent_check_reads_the_wal_and_preserves_its_index() {
    let mut case = case("refusal-hot-log");
    let (dir, created) = spool(&mut case);
    drop(created);
    let writer = other(&dir, Duration::from_secs(5));
    writer
        .set_db_config(super::HOLD, true)
        .expect("keep the log at close");
    writer
        .execute_batch("PRAGMA application_id = 7")
        .expect("write a frame to the log");
    drop(writer);
    let path = dir.join(FILE_NAME);
    let log = super::sidecar(&path, "-wal");
    let bytes = || {
        (
            std::fs::read(&path).ok(),
            std::fs::read(&log).ok(),
            std::fs::read(super::sidecar(&path, "-shm")).ok(),
        )
    };
    let before = bytes();
    assert!(
        before.1.as_ref().is_some_and(|log| !log.is_empty()),
        "the fixture's log holds frames"
    );
    let refused = super::check_quiescent(&path, super::run_user().expect("read the user"));
    assert_eq!(
        refused.expect_err("refused"),
        OpenError::ApplicationId { found: 7 },
        "the frame's application id is refused"
    );
    assert_eq!(
        bytes(),
        before,
        "the refusal folds no frame into the file and keeps the log"
    );
    case.remove();
}

#[test]
fn the_last_position_as_found_fails_at_a_damaged_page_of_its_table_and_at_an_absent_parent() {
    use std::os::unix::fs::FileExt;
    let mut case = case("last-as-found-unread");
    let (dir, handle) = spool(&mut case);
    let fed = source("producer");
    assert_eq!(handle.append(&fed, &arrival("a")), Ok(at(BASE + 1)));
    drop(handle);
    let edit = other(&dir, Duration::from_secs(5));
    let number = |sql| {
        let read = edit.query_row(sql, [], |row| row.get::<_, u32>(0));
        u64::from(read.expect("a number of the file"))
    };
    assert_eq!(number("PRAGMA wal_checkpoint(TRUNCATE)"), 0, "not busy");
    let root = number("SELECT rootpage FROM sqlite_schema WHERE name = 'source'");
    let page = (root - 1) * number("PRAGMA page_size");
    drop(edit);
    let main = dir.join(FILE_NAME);
    let file = std::fs::File::options().write(true).open(&main);
    let zeroed = file.and_then(|file| file.write_all_at(&[0; 8], page));
    zeroed.expect("zero the page's header");
    let paths = [main.clone(), log_of(&dir), index_of(&dir)];
    let bytes = || paths.each_ref().map(|path| std::fs::read(path).ok());
    let laid = bytes();
    let user = super::run_user().expect("the user");
    let checked = super::check_quiescent(&main, user).map(|(base, _)| base);
    assert_eq!(checked, Ok(BASE.cast_signed()), "the open's own check");
    let failed = |step, code| Err(OpenError::Failed { step, code });
    let found = IntakeSpool::last_as_found(&dir, &fed);
    assert_eq!(found, failed(super::RANGE, 11), "the damaged page");
    assert_eq!(bytes(), laid, "the three files");
    let absent = case.path().join("absent").join("spool");
    let found = IntakeSpool::last_as_found(&absent, &fed);
    assert_eq!(found, failed(super::RESOLVE, 2), "an absent parent");
    case.remove();
}

#[test]
#[cfg_attr(
    target_env = "musl",
    ignore = "SQLite reads the double-slash path as a URI authority"
)]
fn the_last_position_as_found_accepts_two_leading_slashes() {
    let mut case = case("last-as-found-slashes");
    let (dir, handle) = spool(&mut case);
    drop(handle);
    let dir = std::fs::canonicalize(dir).expect("resolve the directory");
    let twice = Path::new("//").join(dir.strip_prefix("/").unwrap());
    let fed = source("producer");
    assert_eq!(IntakeSpool::last_as_found(&dir, &fed), Ok(at(BASE)));
    assert_eq!(IntakeSpool::last_as_found(&twice, &fed), Ok(at(BASE)));
    case.remove();
}

#[test]
fn the_last_position_as_found_is_the_one_an_open_then_reads_and_no_file_changes() {
    let mut case = case("last-as-found");
    let (dir, handle) = spool(&mut case);
    let (fed, unfed) = (source("producer"), source("unfed"));
    let paths = [dir.join(FILE_NAME), log_of(&dir), index_of(&dir)];
    let bytes = || paths.each_ref().map(|path| std::fs::read(path).ok());
    let link = case.file(case.path().join("link"));
    std::os::unix::fs::symlink(case.path(), &link).expect("a link to the parent");
    let linked = link.join("spool");
    let found = || [&fed, &unfed].map(|source| IntakeSpool::last_as_found(&linked, source));
    for (key, position) in [("a", 1), ("b", 2)] {
        assert_eq!(handle.append(&fed, &arrival(key)), Ok(at(BASE + position)));
    }
    let killed = bytes();
    assert!(
        killed.iter().all(Option::is_some),
        "the live handle's files"
    );
    let busy = OpenError::Failed {
        step: super::CHECK,
        code: 5,
    };
    assert_eq!(found(), [Err(busy.clone()), Err(busy)], "beside a holder");
    assert_eq!(bytes(), killed, "the holder's files");
    drop(handle);
    drop(IntakeSpool::open_sole(&dir).expect("a sole owner"));
    let emptied = bytes();
    assert_eq!(emptied[1], Some(Vec::new()), "the sole owner's empty log");
    assert_ne!(
        emptied[0], killed[0],
        "the two appends stood in the log alone"
    );
    for (laid, what) in [(emptied, "an empty log"), (killed, "a log of two appends")] {
        for (path, bytes) in paths.iter().zip(&laid) {
            let Some(bytes) = bytes else { continue };
            std::fs::write(path, bytes).expect("lay the file");
            set_mode(path, 0o600);
        }
        assert_eq!(found(), [Ok(at(BASE + 2)), Ok(at(BASE))], "beside {what}");
        assert_eq!(bytes(), laid, "the three files beside {what}");
        let handle = IntakeSpool::open(&dir).expect("a later open");
        let read = [&fed, &unfed].map(|source| handle.last(source));
        assert_eq!(
            read,
            [Ok(at(BASE + 2)), Ok(at(BASE))],
            "an open beside {what}"
        );
    }
    other(&dir, Duration::from_secs(5))
        .execute_batch("PRAGMA application_id = 7")
        .expect("another application's file");
    let foreign = OpenError::ApplicationId { found: 7 };
    assert_eq!(found(), [Err(foreign.clone()), Err(foreign)], "the check");
    case.remove();
}

#[test]
fn the_last_position_as_found_refuses_a_log_past_the_frame_bound_and_keeps_its_bytes() {
    let mut case = case("last-as-found-frame-bound");
    let (dir, log) = logged(&mut case, 1_024, &[arrival("a")]);
    let frames = std::fs::read(&log).expect("read the log");
    let frame = 1_024 + 24;
    let admitted = 32 + super::MAX_FRAMES * frame + frame - 1;
    let found = || IntakeSpool::last_as_found(&dir, &source("producer"));
    set_len(&log, admitted + 1);
    let before = entries(&dir);
    let past = OpenError::Failed {
        step: super::CHECK,
        code: 0,
    };
    assert_eq!(found(), Err(past), "a frame past the bound");
    assert_eq!(entries(&dir), before, "every name and length");
    assert_eq!(prefix(&log, frames.len()), frames, "the log's bytes");
    set_len(&log, admitted);
    let read = found();
    assert_eq!(prefix(&log, frames.len()), frames, "the log at the bound");
    let handle = IntakeSpool::open(&dir).expect("a log at the bound opens");
    let last = handle.last(&source("producer")).expect("the last position");
    assert_eq!(read, Ok(last), "the read at the bound");
    drop(handle);
    case.remove();
}

#[test]
fn the_last_position_as_found_refuses_a_stored_position_under_1_and_keeps_the_files() {
    let mut case = case("last-as-found-under-1");
    let (dir, handle) = spool(&mut case);
    let (fed, unfed) = (source("producer"), source("unfed"));
    assert_eq!(handle.append(&fed, &arrival("a")), Ok(at(BASE + 1)));
    drop(handle);
    let found = |source| IntakeSpool::last_as_found(&dir, source);
    assert_eq!(found(&fed), Ok(at(BASE + 1)), "the row as appended");
    let paths = [dir.join(FILE_NAME), log_of(&dir), index_of(&dir)];
    let bytes = || paths.each_ref().map(|path| std::fs::read(path).ok());
    let damage = OpenError::Failed {
        step: super::RANGE,
        code: 0,
    };
    for last in [0_i64, -1] {
        let edit = other(&dir, Duration::from_secs(5));
        edit.execute_batch("PRAGMA ignore_check_constraints = ON")
            .expect("lay any value");
        edit.execute("UPDATE source SET last = ?1, acked = ?1", [last])
            .expect("a position under 1");
        drop(edit);
        let laid = bytes();
        assert_eq!(found(&fed), Err(damage.clone()), "a row at {last}");
        assert_eq!(found(&unfed), Ok(at(BASE)), "no row, beside {last}");
        assert_eq!(bytes(), laid, "the three files beside {last}");
    }
    case.remove();
}

#[test]
fn a_busy_lock_in_a_read_is_unavailable_and_the_handle_goes_on() {
    let mut case = case("busy-read");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    // With the write-ahead log a reader waits for no lock. The rule also covers a file that another program
    // moved to a rollback journal, where a writer's exclusive lock stops a read, so the test moves the file.
    let mode: String = other(&dir, Duration::from_secs(5))
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .expect("leave the write-ahead log");
    assert_eq!(mode, "delete", "the file uses a rollback journal");
    let handle = short(&dir);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN EXCLUSIVE")
        .expect("take the file's lock");
    assert!(
        unavailable(handle.read(&name, Position::START, 4)),
        "a busy read is unavailable"
    );
    assert!(unavailable(handle.last(&name)), "a busy last");
    assert!(unavailable(handle.acked(&name)), "a busy acked");
    assert!(
        unavailable(handle.ack(&name, at(BASE + 1))),
        "a busy read at the start of an acknowledgement"
    );
    assert!(handle.lock().is_some(), "a busy read keeps the handle");
    lock.execute_batch("COMMIT").expect("release the lock");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        (batch.arrivals(), handle.last(&name)),
        ([arrival("a")].as_slice(), Ok(at(BASE + 1))),
        "the same handle reads once the lock is free"
    );
    drop((handle, lock));
    case.remove();
}

#[test]
fn a_stored_text_that_the_core_refuses_is_damage() {
    let mut case = case("stored-text");
    let (dir, created) = spool(&mut case);
    let long_key = "k".repeat(DeliveryKey::MAX_LEN + 1);
    let long_kind = "k".repeat(EventKind::MAX_LEN + 1);
    let edits: [(&str, &str, &[u8]); 7] = [
        ("key-bytes", "key", b"\xff\xfe"),
        ("key-empty", "key", b""),
        ("key-long", "key", long_key.as_bytes()),
        ("kind-bytes", "kind", b"\xff\xfe"),
        ("kind-empty", "kind", b""),
        ("kind-upper", "kind", b"Failure"),
        ("kind-long", "kind", long_kind.as_bytes()),
    ];
    for (name, _, _) in edits {
        created
            .append(&source(name), &arrival("a"))
            .expect("append");
    }
    drop(created);
    let edit = other(&dir, Duration::from_secs(5));
    for (name, column, bytes) in edits {
        let changed = edit
            .execute(
                &format!("UPDATE delivery SET {column} = ?2 WHERE source = ?1"),
                params![name.as_bytes(), bytes],
            )
            .expect("store the text");
        assert_eq!(changed, 1, "one row of {name} changed");
    }
    drop(edit);
    for (name, _, _) in edits {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(&source(name), Position::START, 1)),
            "{name}: a text the core refuses is damage"
        );
        assert!(handle.lock().is_none(), "{name}: damage closes the handle");
    }
    case.remove();
}

#[test]
fn a_handles_close_folds_its_log_into_the_file() {
    let mut case = case("close-folds");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    created.append(&name, &arrival("a")).expect("append");
    assert!(!super::absent(&log), "an open handle keeps its log");
    drop(created);
    assert!(
        super::absent(&log),
        "the hold on the close checkpoint ends with create's checks"
    );
    let opened = IntakeSpool::open(&dir).expect("open");
    opened.append(&name, &arrival("b")).expect("append");
    drop(opened);
    assert!(
        super::absent(&log),
        "the hold on the close checkpoint ends with open's checks"
    );
    let reopened = IntakeSpool::open(&dir).expect("open");
    let batch = reopened.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a"), arrival("b")],
        "the folded file holds both deliveries"
    );
    drop(reopened);
    case.remove();
}

/// Tests can use the returned connection to write rows that violate CHECK constraints.
fn unchecked(dir: &Path) -> Connection {
    let edit = other(dir, Duration::from_secs(5));
    edit.execute_batch("PRAGMA ignore_check_constraints = ON")
        .expect("switch the check constraints off");
    edit
}

fn layout_text(dir: &Path) {
    let edit = other(dir, Duration::from_secs(5));
    edit.execute_batch("PRAGMA writable_schema = ON")
        .expect("let the connection write the schema table");
    for (kind, name, _, sql) in SCHEMA {
        let written = edit
            .execute(
                "UPDATE sqlite_schema SET sql = ?3 WHERE type = ?1 AND name = ?2",
                params![kind, name, sql],
            )
            .expect("write the layout's text");
        assert_eq!(written, 1, "{name}: one entry takes the layout's text");
    }
}

#[test]
fn open_refuses_a_base_below_the_first_one_create_writes() {
    let mut case = case("base-below");
    let (dir, created) = spool(&mut case);
    drop(created);
    for base in [
        0_i64,
        -(1 << 20),
        -(1 << 40),
        (1 << 20) + 1,
        1 << 19,
        1 << 20,
    ] {
        unchecked(&dir)
            .execute("UPDATE base SET position = ?1", [base])
            .expect("store the base");
        let opened = IntakeSpool::open(&dir);
        if base == 1 << 20 {
            let handle = opened.expect("the first base create writes opens");
            assert_eq!(handle.last(&source("idle")), Ok(at(1 << 20)), "B is 2^20");
        } else {
            let step = super::CHECK;
            assert_eq!(
                opened.expect_err("refused"),
                OpenError::Failed { step, code: 0 },
                "a base of {base} is refused by the general reason"
            );
        }
    }
    case.remove();
}

#[test]
fn invalid_source_positions_are_damage_in_every_call() {
    let mut case = case("position-below");
    let (dir, created) = spool(&mut case);
    drop(created);
    let edit = unchecked(&dir);
    let base = i64::try_from(BASE).expect("fits");
    let stored: i64 = edit
        .query_row("SELECT position FROM base WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("read the base");
    assert_eq!(stored, base, "the base that create stored");
    let rows = [
        ("zero", 0, 0),
        ("negative", -5, -5),
        ("minus-one", -1, -1),
        ("crossed", base + 1, base + 2),
        ("acked-zero", base + 1, 0),
        ("below-base", 1, 1),
        ("acked-below-base", base + 1, base - 1),
    ];
    for (name, last, acked) in rows {
        edit.execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?3)",
            params![name.as_bytes(), last, acked],
        )
        .expect("store a source's positions");
    }
    drop(edit);
    type Call = fn(&IntakeSpool, &SourceId) -> bool;
    let calls: [(&str, Call); 5] = [
        ("last", |handle, name| unavailable(handle.last(name))),
        ("acked", |handle, name| unavailable(handle.acked(name))),
        ("a read from the start", |handle, name| {
            unavailable(handle.read(name, Position::START, 4))
        }),
        ("a read after B", |handle, name| {
            unavailable(handle.read(name, at(BASE), 4))
        }),
        ("an ack", |handle, name| {
            unavailable(handle.ack(name, at(BASE + 1)))
        }),
    ];
    for (name, _, _) in rows {
        for (what, call) in calls {
            let handle = IntakeSpool::open(&dir).expect("open");
            assert!(
                call(&handle, &source(name)),
                "{what} of the source {name} answers damage"
            );
            assert!(
                handle.lock().is_none(),
                "{what} of the source {name} closes the handle"
            );
        }
    }
    for (name, _, _) in rows {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.append(&source(name), &arrival("a"))),
            "an append to the source {name} answers damage"
        );
        assert!(handle.lock().is_none(), "the append closes the handle");
    }
    let edit = other(&dir, Duration::from_secs(5));
    let stored: Vec<(Vec<u8>, i64, i64)> = edit
        .prepare("SELECT name, last, acked FROM source ORDER BY last, acked")
        .expect("prepare")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the rows");
    let mut expected: Vec<_> = rows
        .iter()
        .map(|(name, last, acked)| (name.as_bytes().to_vec(), *last, *acked))
        .collect();
    expected.sort_by_key(|(_, last, acked)| (*last, *acked));
    let deliveries: i64 = edit
        .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
        .expect("count");
    assert_eq!(
        (stored, deliveries),
        (expected, 0),
        "no call changed a damaged row or stored a delivery"
    );
    drop(edit);
    case.remove();
}

#[test]
fn a_failed_open_names_its_step_and_the_engines_code() {
    let mut case = case("failed-open");
    let dir = case.spool("spool");
    std::fs::create_dir(&dir).expect("make the directory");
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .expect("set 0700");
    let path = dir.join(FILE_NAME);
    std::fs::write(&path, [0x5a; 4096]).expect("write a file that is no database");
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .expect("set 0600");
    let step = super::CHECK;
    assert_eq!(
        IntakeSpool::open(&dir).expect_err("refused"),
        OpenError::Failed { step, code: 26 },
        "the engine's not-a-database code stands in the error"
    );
    case.remove();
}

#[test]
fn a_read_returns_the_lesser_of_max_and_the_deliveries_after_its_start() {
    const COUNT: u64 = 100;
    let mut case = case("read-window");
    let (_, handle) = spool(&mut case);
    let name = source("producer");
    let keys: Vec<String> = (1..=COUNT).map(|k| format!("bundle-{k}")).collect();
    for (k, key) in (1..).zip(&keys) {
        assert_eq!(
            handle.append(&name, &arrival(key)),
            Ok(at(BASE + k)),
            "the k-th append takes B + k"
        );
    }
    handle.ack(&name, at(BASE + 3)).expect("ack");
    // Each window: where the read starts, its `max`, and the offsets of the first and last delivery it holds.
    let windows: [(Position, usize, u64, u64); 7] = [
        (Position::START, usize::MAX, 4, COUNT),
        (Position::START, 97, 4, COUNT),
        (Position::START, 96, 4, 99),
        (at(BASE + 1), 64, 4, 67),
        (at(BASE + 10), 31, 11, 41),
        (at(BASE + 10), 1_000, 11, COUNT),
        (at(BASE + 99), 2, COUNT, COUNT),
    ];
    for (after, max, first, last) in windows {
        let batch = handle.read(&name, after, max).expect("read");
        let expected: Vec<Arrival> = keys[first as usize - 1..last as usize]
            .iter()
            .map(|key| arrival(key))
            .collect();
        assert_eq!(
            (batch.arrivals(), batch.position()),
            (expected.as_slice(), at(BASE + last)),
            "a read after {after:?} with max {max} holds the offsets {first} to {last}"
        );
    }
    drop(handle);
    case.remove();
}

/// A spool directory as `create` leaves it before the engine opens the file: mode 0700, with an empty
/// `spool.lock` and an empty `spool.db`, each of mode 0600.
fn unlaid(case: &mut Scratch) -> PathBuf {
    unlaid_at(case.spool("spool"))
}

/// `unlaid` at `dir`, a recorded spool directory whose parent exists.
fn unlaid_at(dir: PathBuf) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(&dir).expect("make the directory");
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).expect("set 0700");
    for path in [dir.join(super::LOCK_FILE), dir.join(FILE_NAME)] {
        std::fs::write(&path, []).expect("make the empty file");
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).expect("set 0600");
    }
    dir
}

/// The application id, the layout number and the count of schema rows, through a connection of the test's own.
fn header(dir: &Path) -> (i64, i64, i64) {
    let read = other(dir, Duration::from_secs(5));
    let number = |sql| read.query_row(sql, [], |row| row.get(0)).expect("read");
    (
        number("PRAGMA application_id"),
        number("PRAGMA user_version"),
        number("SELECT count(*) FROM sqlite_schema"),
    )
}

#[test]
fn a_refused_commit_of_the_log_switch_fails_create_at_that_step() {
    let mut case = case("switch-commit");
    let dir = unlaid(&mut case);
    let mut connection = connect(&dir.join(FILE_NAME)).expect("connect");
    let commits = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&commits);
    connection
        .commit_hook(Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            true
        }))
        .expect("install the commit hook");
    let base = i64::try_from(BASE).expect("fits");
    let failed =
        IntakeSpool::lay(connection, &dir, base, &File::sync_all, None, None).expect_err("refused");
    let step = "switch to the write-ahead log";
    assert_eq!(
        failed,
        OpenError::Failed { step, code: 531 },
        "the refused commit of the switch fails create at the switch"
    );
    assert_eq!(
        commits.load(Ordering::Relaxed),
        1,
        "the switch's commit was the one commit: the layout's transaction never ran"
    );
    assert_eq!(header(&dir), (0, 0, 0), "the file holds no layout");
    let refused = IntakeSpool::open(&dir).expect_err("open refuses what create left");
    assert_eq!(
        refused,
        OpenError::ApplicationId { found: 0 },
        "the incomplete spool is refused"
    );
    case.remove();
}

/// The spool directory's handle, locked as `create` holds it, and the handle of its parent.
fn held_handles(dir: &Path) -> (File, File) {
    let live = File::open(dir).expect("open the spool directory");
    live.try_lock().expect("hold the directory's lock");
    let above = File::open(dir.parent().expect("a parent")).expect("open the parent");
    (live, above)
}

/// SYNC-6: `create` runs three syncs, each on a held handle: the directory's beside the log, the parent's, and,
/// behind the layout's commit, the directory's again.
#[test]
fn create_syncs_the_directory_and_its_parent_between_the_log_switch_and_the_layout_commit() {
    use std::os::fd::AsRawFd;
    let mut case = case("sync-order");
    let dir = unlaid(&mut case);
    let mut connection = connect(&dir.join(FILE_NAME)).expect("connect");
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let commits = Arc::clone(&events);
    connection
        .commit_hook(Some(move || {
            commits
                .lock()
                .expect("the events")
                .push("a commit".to_owned());
            false
        }))
        .expect("install the commit hook");
    let (live, above) = held_handles(&dir);
    // The duplicates retain both exclusive locks. A lock attempt through an independent open fails
    // even if it reuses the descriptor number that `lay` received.
    above.try_lock().expect("lock the parent");
    let _locks = (live.try_clone().unwrap(), above.try_clone().unwrap());
    let (live_fd, above_fd) = (live.as_raw_fd(), above.as_raw_fd());
    let log = dir.join("spool.db-wal");
    let sync = |handle: &File| {
        handle.try_lock().expect("sync uses the locked handle");
        let place = match handle.as_raw_fd() {
            fd if fd == live_fd => "the directory's handle",
            fd if fd == above_fd => "the parent's handle",
            _ => "another descriptor",
        };
        let log = if log.exists() {
            "the log stands"
        } else {
            "no log"
        };
        events
            .lock()
            .expect("the events")
            .push(format!("{place}, {log}"));
        handle.sync_all()
    };
    let base = i64::try_from(BASE).expect("fits");
    let handle = IntakeSpool::lay(connection, &dir, base, &sync, Some(live), Some(above))
        .expect("lay the spool");
    assert_eq!(
        *events.lock().expect("the events"),
        [
            "a commit",
            "the directory's handle, the log stands",
            "the parent's handle, the log stands",
            "a commit",
            "the directory's handle, the log stands",
        ],
        "the switch commits, the two held handles are synced beside the log, the layout commits, the \
         directory's handle is synced"
    );
    assert_eq!(
        (
            header(&dir),
            handle.append(&source("producer"), &arrival("a"))
        ),
        ((0x546F_6449, 1, 4), Ok(at(BASE + 1))),
        "the laid spool holds the layout and takes an append"
    );
    drop(handle);
    case.remove();
}

/// SYNC-1: each of `create`'s three syncs in turn fails, from that call on: `create` answers at its step and
/// runs no further sync, and `open` refuses what a failure ahead of the layout's commit left.
#[test]
fn a_failed_sync_stops_create_and_open_takes_the_spool_only_after_the_layout_commit() {
    let base = i64::try_from(BASE).expect("fits");
    for failing in 0..3 {
        let mut case = case("sync-fails");
        let dir = unlaid(&mut case);
        let connection = connect(&dir.join(FILE_NAME)).expect("connect");
        let calls = AtomicU64::new(0);
        let sync = |handle: &File| {
            if calls.fetch_add(1, Ordering::Relaxed) >= failing {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            handle.sync_all()
        };
        let (live, above) = held_handles(&dir);
        let failed = IntakeSpool::lay(connection, &dir, base, &sync, Some(live), Some(above))
            .expect_err("the sync fails");
        let step = [
            "sync the spool directory",
            "sync the spool directory's parent",
            "sync the spool directory",
        ][failing as usize];
        assert_eq!(
            (failed, calls.load(Ordering::Relaxed)),
            (OpenError::Failed { step, code: 5 }, failing + 1),
            "create stops at the sync that failed"
        );
        assert!(
            !dir.join(format!("{FILE_NAME}-wal")).exists(),
            "the failed create's connection closed with its checkpoint and took the log away"
        );
        let opened = IntakeSpool::open(&dir);
        if failing < 2 {
            assert_eq!(
                (opened.expect_err("refused"), header(&dir)),
                (OpenError::ApplicationId { found: 0 }, (0, 0, 0)),
                "a sync that fails ahead of the layout leaves a spool that open refuses"
            );
        } else {
            let handle = opened.expect("the layout committed, so open takes the spool");
            assert_eq!(handle.last(&source("idle")), Ok(at(BASE)), "B stands");
        }
        case.remove();
    }
}

/// When the connection closes, the engine drops the registered function's `Guard`. `Guard::drop` probes the
/// directory's lock through a second descriptor.
fn early_return(syncs: u64, commits: u64, step: &'static str, code: i32) {
    struct Guard(PathBuf, Arc<std::sync::Mutex<Option<&'static str>>>);
    impl std::ops::Drop for Guard {
        fn drop(&mut self) {
            let tried = File::open(&self.0).map(|second| second.try_lock());
            let found = match tried {
                Ok(Err(std::fs::TryLockError::WouldBlock)) => "held",
                Ok(Ok(())) => "free",
                _ => "unread",
            };
            *self.1.lock().expect("the record") = Some(found);
        }
    }
    let mut case = case("early-return");
    let dir = unlaid(&mut case);
    let mut connection = connect(&dir.join(FILE_NAME)).expect("connect");
    let record = Arc::new(std::sync::Mutex::new(None));
    let guard = Guard(dir.clone(), Arc::clone(&record));
    connection
        .create_scalar_function(
            "guard",
            0,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            move |_| {
                let _ = &guard;
                Ok(0)
            },
        )
        .expect("register the guard");
    let mut passing = commits;
    connection
        .commit_hook(Some(move || {
            let refused = passing == 0;
            passing = passing.saturating_sub(1);
            refused
        }))
        .expect("install the commit hook");
    let (live, above) = held_handles(&dir);
    let calls = AtomicU64::new(0);
    let sync = |handle: &File| {
        if calls.fetch_add(1, Ordering::Relaxed) >= syncs {
            return Err(std::io::Error::from_raw_os_error(5));
        }
        handle.sync_all()
    };
    let base = i64::try_from(BASE).expect("fits");
    let failed = IntakeSpool::lay(connection, &dir, base, &sync, Some(live), Some(above));
    assert_eq!(
        (failed.map(drop), *record.lock().expect("the record")),
        (Err(OpenError::Failed { step, code }), Some("held")),
        "the connection closed while the directory's lock was held"
    );
    case.remove();
}

mod an_early_return_of_create_closes_the_connection_before_the_lock_is_released {
    use super::early_return;

    #[test]
    fn at_a_refused_commit_of_the_switch() {
        early_return(u64::MAX, 0, "switch to the write-ahead log", 531);
    }

    #[test]
    fn at_the_first_sync() {
        early_return(0, u64::MAX, "sync the spool directory", 5);
    }

    #[test]
    fn at_the_parents_sync() {
        early_return(1, u64::MAX, "sync the spool directory's parent", 5);
    }

    #[test]
    fn at_a_refused_commit_of_the_layout() {
        early_return(u64::MAX, 1, "write the first layout", 531);
    }

    #[test]
    fn at_the_third_sync() {
        early_return(2, u64::MAX, "sync the spool directory", 5);
    }
}

/// `create` opens its handle on the spool directory's parent before the directory exists and syncs that handle
/// ahead of the layout's commit: where the parent handle's sync fails and the directory handle's passes,
/// `create` stops at the parent's sync and leaves a spool that `open` refuses. The socket makes the handle's sync
/// return EINVAL.
#[test]
fn create_syncs_the_parent_handle_it_opened_before_the_directory_existed() {
    use std::cell::Cell;
    let mut case = case("parent-handle-sync");
    let dir = case.spool("spool");
    let opened = Cell::new(None);
    let (kept, _peer) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    let parent = std::fs::canonicalize(case.path()).expect("the parent's path");
    let failed = IntakeSpool::make(&dir, Timestamp::from_millis(NOW), |path| {
        if path != parent {
            return File::open(path);
        }
        opened.set(Some((path.to_path_buf(), super::absent(&dir))));
        Ok(File::from(std::os::fd::OwnedFd::from(kept.try_clone()?)))
    })
    .map(drop);
    assert_eq!(
        opened.take(),
        Some((parent, true)),
        "create opens the parent's handle while the directory is absent"
    );
    assert_eq!(
        failed,
        Err(OpenError::Failed {
            step: super::PARENT_SYNC,
            code: 22
        }),
        "create stops at the parent handle's sync"
    );
    assert_eq!(header(&dir), (0, 0, 0), "the file holds no layout");
    assert_eq!(
        IntakeSpool::open(&dir).map(drop),
        Err(OpenError::ApplicationId { found: 0 }),
        "open refuses what create left"
    );
    case.remove();
}

#[test]
fn create_syncs_the_directory_handle_it_opened_before_the_spool_file_existed() {
    let mut case = case("directory-handle-sync");
    let dir = case.spool("spool");
    let parent = case.path().canonicalize().expect("the parent's path");
    let (socket, _peer) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    let failed = IntakeSpool::make(&dir, Timestamp::from_millis(NOW), |path| {
        if path == parent {
            return File::open(path);
        }
        assert_eq!(path, parent.join("spool"));
        assert!(path.is_dir());
        assert!(
            super::absent(&path.join(FILE_NAME)),
            "the directory opens before spool.db exists"
        );
        Ok(File::from(std::os::fd::OwnedFd::from(socket.try_clone()?)))
    });
    assert_eq!(
        failed.expect_err("the socket's sync fails"),
        OpenError::Failed {
            step: super::DIR_SYNC,
            code: 22
        }
    );
    assert_eq!(
        header(&dir),
        (0, 0, 0),
        "the first directory sync precedes the layout commit"
    );
    case.remove();
}

#[test]
fn one_byte_file_with_sidecars_is_refused_intact() {
    let mut case = case("one-byte-sidecars");
    let path = unlaid(&mut case).join(FILE_NAME);
    let files = [
        (&path, &[1][..]),
        (&super::sidecar(&path, "-wal"), b"log"),
        (&super::sidecar(&path, "-shm"), b"index"),
    ];
    for (file, bytes) in files {
        std::fs::write(file, bytes).unwrap();
    }
    assert_eq!(
        IntakeSpool::open(path.parent().unwrap()).unwrap_err(),
        OpenError::ApplicationId { found: 0 }
    );
    for (file, bytes) in files {
        assert_eq!(std::fs::read(file).unwrap(), bytes);
    }
    case.remove();
}

#[test]
fn read_applies_the_connection_length_limit_to_the_whole_delivery() {
    let mut case = case("aggregate-row-limit");
    let (dir, handle) = spool(&mut case);
    let name = source("aggregate");
    let event = Arrival::new(
        DeliveryKey::new(&"k".repeat(128)).expect("valid key"),
        EventKind::new("event").expect("valid kind"),
        Vec::new(),
        vec![42; 960],
    );
    handle.append(&name, &event).expect("append valid delivery");
    let limited = IntakeSpool::open(&dir).expect("open");
    limited
        .lock()
        .as_ref()
        .expect("live connection")
        .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1024)
        .expect("lower read limit");
    let normal = handle.read(&name, Position::START, 1).expect("normal read");
    assert_eq!(normal.arrivals(), [event]);
    let error = limited
        .read(&name, Position::START, 1)
        .expect_err("key and payload together exceed 1024 bytes");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert_eq!(error.detail(), "read the deliveries failed with code 18");
    assert!(limited.lock().is_none());
    case.remove();
}

#[test]
fn the_engine_loads_no_stored_row_past_the_row_limit() {
    let mut case = case("row-limit");
    let (dir, created) = spool(&mut case);
    let (over, under) = (source("over"), source("under"));
    for name in [&over, &under] {
        created.append(name, &arrival("a")).expect("append");
    }
    let opened = IntakeSpool::open(&dir).expect("open");
    for handle in [&created, &opened] {
        let slot = handle.lock();
        let connection = slot.as_ref().expect("a live connection");
        assert_eq!(
            connection.limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH),
            Ok(4_194_304),
            "a connection the crate opens loads no row past 4 MiB"
        );
    }
    let limit = i64::from(super::ROW_LIMIT);
    drop(opened);
    drop(created);
    let edit = other(&dir, Duration::from_secs(5));
    for (name, len) in [(&over, limit + 1), (&under, limit - 4_096)] {
        edit.execute(
            "UPDATE delivery SET payload = zeroblob(?2) WHERE source = ?1",
            params![name.as_str().as_bytes(), len],
        )
        .expect("lengthen the payload");
    }
    drop(edit);
    let handle = IntakeSpool::open(&dir).expect("open");
    let refused = handle
        .read(&over, Position::START, 1)
        .expect_err("the row is past the limit");
    assert_eq!(
        (refused.kind(), refused.detail()),
        (
            PortErrorKind::Unavailable,
            "read the deliveries failed with code 18"
        ),
        "the engine refuses the row by its length before it loads it"
    );
    assert!(
        handle.lock().is_none(),
        "the engine's error closes the handle"
    );
    let handle = IntakeSpool::open(&dir).expect("open");
    let damaged = handle
        .read(&under, Position::START, 1)
        .expect_err("the payload is past its bound");
    assert_eq!(
        (damaged.kind(), damaged.detail()),
        (
            PortErrorKind::Unavailable,
            "the source's stored deliveries are damaged"
        ),
        "a row under the limit is loaded and answered as damage by its payload's bound"
    );
    case.remove();
}

/// `open` resolves the links of the directory's parent before it reads the directory's own entry, so a parent
/// that is absent, or that stands under a regular file, fails in `resolve`, and a regular file as the parent
/// fails at the entry.
#[test]
fn open_answers_no_spool_file_where_the_directorys_parent_is_absent_or_no_directory() {
    let mut case = case("no-parent");
    let file = case.file(case.path().join("file"));
    std::fs::write(&file, b"a regular file").expect("write a regular file");
    let absent = case.path().join("absent");
    for (what, dir) in [
        ("an absent parent", absent.join("spool")),
        (
            "a parent under a regular file",
            file.join("under").join("spool"),
        ),
        ("a regular file as the parent", file.join("spool")),
    ] {
        assert_eq!(
            IntakeSpool::open(&dir).expect_err("refused"),
            OpenError::NoSpoolFile,
            "{what} holds no spool"
        );
    }
    assert!(super::absent(&absent), "open creates nothing");
    case.remove();
}

/// A name of 256 bytes is longer than a file system stores, so the read of the entry fails with an error that
/// is neither "not found" nor "not a directory".
#[test]
fn an_entry_that_cannot_be_read_fails_open_at_that_step_with_the_systems_code() {
    let case = case("unreadable-entry");
    let dir = case.path().join("n".repeat(256));
    let error = std::fs::symlink_metadata(&dir).expect_err("the name is too long to read");
    assert!(
        !matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
        "the fixture's error is of another kind: {error:?}"
    );
    let code = error.raw_os_error().expect("the system's error number");
    let step = "read the spool's metadata";
    assert_eq!(
        IntakeSpool::open(&dir).expect_err("refused"),
        OpenError::Failed { step, code },
        "an entry that cannot be read is a failure of its step, where an absent one is no spool file"
    );
    case.remove();
}

/// The directory and the file carry the same group or other bit in each row, so a check that compares the
/// two modes with each other finds no difference.
#[test]
fn open_refuses_a_mode_bit_that_the_directory_and_the_file_both_carry() {
    use std::os::unix::fs::PermissionsExt;
    let mut case = case("shared-mode-bit");
    for bit in [0o040, 0o020, 0o010, 0o004, 0o002, 0o001, 0o077] {
        let dir = case.spool(&format!("both-{bit:o}"));
        drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
        let path = dir.join(FILE_NAME);
        std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700 | bit)).expect("loosen");
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600 | bit)).expect("loosen");
        assert_eq!(
            IntakeSpool::open(&dir).expect_err("refused"),
            OpenError::ModeBits,
            "the bit {bit:o} on the directory and on the file is refused"
        );
        std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).expect("restore");
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).expect("restore");
        drop(IntakeSpool::open(&dir).expect("the owner-only spool opens"));
    }
    case.remove();
}

#[test]
fn a_refused_open_removes_no_log_or_index_that_stood_before_it() {
    let mut case = case("refusal-one-sidecar");
    for suffix in ["-wal", "-shm"] {
        let dir = case.spool(&format!("stood{suffix}"));
        drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
        other(&dir, Duration::from_secs(5))
            .execute_batch("PRAGMA application_id = 7")
            .expect("make the file foreign");
        let path = dir.join(FILE_NAME);
        let stands = |suffix| !super::absent(&super::sidecar(&path, suffix));
        assert!(
            !stands("-wal") && !stands("-shm"),
            "{suffix}: the file is closed clean"
        );
        std::fs::write(super::sidecar(&path, suffix), []).expect("make the one file");
        assert_eq!(
            IntakeSpool::open(&dir).expect_err("refused"),
            OpenError::ApplicationId { found: 7 },
            "{suffix}: the foreign file is refused"
        );
        for side in ["-wal", "-shm"] {
            assert_eq!(stands(side), side == suffix, "{suffix}: unexpected {side}");
            if side == suffix {
                assert!(
                    std::fs::read(super::sidecar(&path, side))
                        .unwrap()
                        .is_empty()
                );
            }
        }
    }
    case.remove();
}

#[test]
fn forbidden_directory_mode_precedes_child_lookup() {
    use std::os::unix::fs::PermissionsExt;
    let mut case = case("unsearchable");
    // The fixture is an empty directory: a runner that can search it finds `spool.db` missing, and one that
    // cannot gets a permission error, so only the mode check answers `ModeBits`.
    let dir = case.spool("spool");
    std::fs::create_dir(&dir).expect("make the directory");
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o640)).unwrap();
    let refused = IntakeSpool::open(&dir).unwrap_err();
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(refused, OpenError::ModeBits);
    case.remove();
}

#[test]
fn header_refusal_precedes_schema_settings_or_writing_statements() {
    let mut case = case("header-order");
    let (dir, handle) = spool(&mut case);
    drop(handle);
    for (sql, reason) in [
        (
            "PRAGMA user_version=2",
            OpenError::Layout { found: 2, known: 1 },
        ),
        (
            "PRAGMA application_id=17",
            OpenError::ApplicationId { found: 17 },
        ),
    ] {
        other(&dir, Duration::ZERO).execute_batch(sql).unwrap();
        let mut connection = connect(&dir.join(FILE_NAME)).unwrap();
        connection
            .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 128)
            .unwrap();
        let denied = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&denied);
        connection
            .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Pragma {
                    pragma_name: "application_id" | "user_version",
                    pragma_value: None,
                }
                | AuthAction::Transaction { .. } => Authorization::Allow,
                _ => {
                    seen.store(true, Ordering::Relaxed);
                    Authorization::Deny
                }
            }))
            .unwrap();
        assert_eq!(
            IntakeSpool::adopt(
                connection,
                &dir.join(FILE_NAME),
                None,
                None,
                &File::sync_all
            )
            .unwrap_err(),
            reason
        );
        assert!(!denied.load(Ordering::Relaxed));
    }
    case.remove();
}

#[test]
fn validation_only_authorizes_header_and_base_reads() {
    let mut case = case("validation-reads");
    let (dir, handle) = spool(&mut case);
    drop(handle);
    for sql in [None, Some("UPDATE base SET position=1")] {
        let mut connection = other(&dir, Duration::ZERO);
        if let Some(sql) = sql {
            connection.execute_batch(sql).unwrap();
        }
        let base_reads = Arc::new(AtomicU64::new(0));
        let read_base = Arc::clone(&base_reads);
        let schema_seen = Arc::new(AtomicBool::new(false));
        let read_schema = Arc::clone(&schema_seen);
        connection
            .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Pragma {
                    pragma_name: "application_id" | "user_version" | "max_page_count",
                    pragma_value: None,
                }
                | AuthAction::Select
                | AuthAction::Transaction { .. } => Authorization::Allow,
                AuthAction::Read {
                    table_name: "base",
                    column_name: "id" | "position",
                } => {
                    read_base.fetch_add(1, Ordering::Relaxed);
                    Authorization::Allow
                }
                AuthAction::Read {
                    table_name: "sqlite_master",
                    column_name: "type" | "name" | "tbl_name" | "sql",
                } => {
                    read_schema.store(true, Ordering::Relaxed);
                    Authorization::Allow
                }
                _ => Authorization::Deny,
            }))
            .unwrap();
        let expected = if sql.is_some() {
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0,
            })
        } else {
            Ok(BASE as i64)
        };
        assert_eq!(super::check(&connection), expected);
        assert_eq!(
            base_reads.load(Ordering::Relaxed),
            2,
            "one statement names base, once by its id and once by its position"
        );
        assert!(schema_seen.load(Ordering::Relaxed));
    }
    case.remove();
}

#[test]
fn damage_takes_precedence_over_position_exhaustion() {
    let mut case = case("position-damaged-full");
    let (dir, created) = spool(&mut case);
    let name = source("edge");
    let edit = other(&dir, Duration::ZERO);
    edit.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2, 1)",
        params![name.as_str().as_bytes(), i64::MAX],
    )
    .expect("store a source's positions");
    let error = created.append(&name, &arrival("a")).expect_err("damage");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert_eq!(error.detail(), "the source's stored deliveries are damaged");
    assert!(created.lock().is_none());
    drop((edit, created));
    case.remove();
}

/// A peer acknowledges through the last position as the handle's write begins, so the read under the write
/// lock finds `through` equal to both stored positions.
#[test]
fn an_ack_that_a_peer_made_first_through_the_last_position_is_old() {
    let mut case = case("ack-peer-first");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let peer = IntakeSpool::open(&dir).expect("a peer opens");
    let (armed, begun) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let (once, producer) = (Arc::clone(&begun), name.clone());
    let handle = hooked(&dir, &armed, move |action| {
        let begin = matches!(
            action,
            AuthAction::Transaction {
                operation: TransactionOperation::Begin
            }
        );
        if begin && !once.swap(true, Ordering::Relaxed) {
            assert_eq!(
                peer.ack(&producer, at(BASE + 2)),
                Ok(()),
                "the peer acknowledges before the write begins"
            );
        }
    });
    armed.store(true, Ordering::Relaxed);
    let answer = handle.ack(&name, at(BASE + 2));
    armed.store(false, Ordering::Relaxed);
    assert!(begun.load(Ordering::Relaxed), "the peer acknowledged");
    assert_eq!(
        answer,
        Ok(()),
        "an ack at the acknowledged position is old, also where that is the last position"
    );
    assert_eq!(
        (handle.acked(&name), handle.last(&name)),
        (Ok(at(BASE + 2)), Ok(at(BASE + 2))),
        "the peer's acknowledgement stands"
    );
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Ok(at(BASE + 3)),
        "the handle goes on"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_open_errors_text_names_its_reason_and_the_numbers_it_carries() {
    let rows = [
        (
            OpenError::NowOutOfRange,
            "the creation time is 0 or at least 2^43 milliseconds",
        ),
        (OpenError::PathExists, "the spool path already exists"),
        (OpenError::NoSpoolFile, "the path holds no spool file"),
        (
            OpenError::ModeBits,
            "the spool directory or the spool file has a group or other mode bit",
        ),
        (
            OpenError::ApplicationId { found: 0x546F_6452 },
            "the spool file's application id 0x546f6452 differs from the spool's",
        ),
        (
            OpenError::ApplicationId { found: -1 },
            "the spool file's application id 0xffffffff differs from the spool's",
        ),
        (
            OpenError::Layout { found: 2, known: 1 },
            "the spool file's layout 2 differs from this binary's layout 1",
        ),
        (
            OpenError::Failed {
                step: super::SYNCHRONOUS,
                code: 26,
            },
            "set synchronous to FULL failed with code 26",
        ),
        (
            OpenError::NowNotLater {
                earlier: Timestamp::from_millis(NOW),
            },
            "the creation time is less than 2 milliseconds after the earlier spool's creation time of 1790000000000 milliseconds",
        ),
        (
            OpenError::NowNotLater {
                earlier: Timestamp::from_millis((1 << 43) - 1),
            },
            "the creation time is less than 2 milliseconds after the earlier spool's creation time of 8796093022207 milliseconds",
        ),
    ];
    for (error, text) in rows {
        assert_eq!(error.to_string(), text, "the text of {error:?}");
    }
}

/// `open` reads each name before the engine opens the file, so the engine's own refusal of a link is reached
/// through `connect` alone.
#[test]
fn connect_follows_no_link_to_a_spool_file() {
    let mut case = case("connect-link");
    let (dir, created) = spool(&mut case);
    drop(created);
    let link = case.file(case.path().join("link.db"));
    std::os::unix::fs::symlink(dir.join(FILE_NAME), &link).expect("link to the spool file");
    let step = "open the spool file";
    assert_eq!(
        connect(&link).expect_err("the engine opens no link"),
        OpenError::Failed { step, code: 1550 },
        "the engine refuses a link in the name by its code for one"
    );
    drop(connect(&dir.join(FILE_NAME)).expect("the file itself opens"));
    case.remove();
}

/// Each of the six calls, on a fresh handle, answers the source `name` as damage and closes its handle.
fn damage_in_every_call(dir: &Path, name: &SourceId) {
    check_damage_calls(name, || IntakeSpool::open(dir).expect("open"));
}

type DamageCall = fn(&IntakeSpool, &SourceId) -> bool;
const DAMAGE_CALLS: [(&str, DamageCall); 6] = [
    ("last", |handle, name| unavailable(handle.last(name))),
    ("acked", |handle, name| unavailable(handle.acked(name))),
    ("a read from the start", |handle, name| {
        unavailable(handle.read(name, Position::START, 4))
    }),
    ("a read after B", |handle, name| {
        unavailable(handle.read(name, at(BASE), 4))
    }),
    ("an ack", |handle, name| {
        unavailable(handle.ack(name, at(BASE + 1)))
    }),
    ("an append", |handle, name| {
        unavailable(handle.append(name, &arrival("new")))
    }),
];

fn check_damage_calls(name: &SourceId, mut next: impl FnMut() -> IntakeSpool) {
    for (what, call) in DAMAGE_CALLS {
        let handle = next();
        assert!(call(&handle, name), "{what} answers damage");
        assert!(handle.lock().is_none(), "{what} closes the handle");
    }
}

/// The source rows and the delivery positions, through a connection of the test's own.
type Rows = (Vec<(Vec<u8>, i64, i64)>, Vec<i64>);

fn stored_rows(dir: &Path) -> Rows {
    let read = other(dir, Duration::from_secs(5));
    let sources = read
        .prepare("SELECT name, last, acked FROM source ORDER BY name")
        .expect("prepare")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the source rows");
    let positions = read
        .prepare("SELECT position FROM delivery ORDER BY position")
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the positions");
    (sources, positions)
}

#[test]
fn a_stored_source_row_at_the_base_is_damage_in_every_call() {
    let mut case = case("row-at-base");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    created.ack(&name, at(BASE + 1)).expect("drain");
    drop(created);
    let base = i64::try_from(BASE).expect("fits");
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET last = ?1, acked = ?1", [base])
        .expect("store (B, B), which the pinned schema admits");
    let before = stored_rows(&dir);
    assert_eq!(before, (vec![(b"producer".to_vec(), base, base)], vec![]));
    damage_in_every_call(&dir, &name);
    assert_eq!(
        stored_rows(&dir),
        before,
        "no call changed the row or stored a delivery"
    );
    case.remove();
}

#[test]
fn a_lost_source_row_beside_a_surviving_delivery_is_damage() {
    let mut case = case("row-lost");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    created.append(&name, &arrival("b")).expect("append");
    created.ack(&name, at(BASE + 1)).expect("prune the first");
    drop(created);
    other(&dir, Duration::from_secs(5))
        .execute("DELETE FROM source", [])
        .expect("lose the source row");
    let before = stored_rows(&dir);
    let survivor = i64::try_from(BASE + 2).expect("fits");
    assert_eq!(before, (vec![], vec![survivor]));
    damage_in_every_call(&dir, &name);
    assert_eq!(
        stored_rows(&dir),
        before,
        "no call wrote a row or a delivery"
    );
    let fresh = IntakeSpool::open(&dir).expect("open");
    assert_eq!(
        fresh.append(&source("new"), &arrival("d")),
        Ok(at(BASE + 1)),
        "a source with no row and no delivery still starts at B + 1"
    );
    drop(fresh);
    case.remove();
}

#[test]
fn append_refuses_a_source_row_whose_counter_is_no_integer() {
    let mut case = case("row-real");
    let dir = case.spool("spool");
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(1)).expect("create");
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let base = 1_i64 << 20;
    let edit = other(&dir, Duration::from_secs(5));
    edit.execute_batch(
        "DROP TABLE source;
         CREATE TABLE source (name BLOB NOT NULL PRIMARY KEY, last INTEGER NOT NULL, acked NOT NULL) WITHOUT ROWID;",
    )
    .expect("replace the source table with one that stores any type");
    edit.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?3)",
        params![name.as_str().as_bytes(), base + 1, base as f64 + 0.5],
    )
    .expect("store a REAL acknowledged position inside [B, last]");
    let kind: String = edit
        .query_row("SELECT typeof(acked) FROM source", [], |row| row.get(0))
        .expect("read the type");
    assert_eq!(kind, "real", "the fixture stores a REAL");
    drop(edit);
    layout_text(&dir);
    let count = || -> (i64, f64) {
        let read = other(&dir, Duration::from_secs(5));
        (
            read.query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
                .expect("count"),
            read.query_row("SELECT last + acked FROM source", [], |row| row.get(0))
                .expect("sum"),
        )
    };
    let before = count();
    let handle = IntakeSpool::open(&dir).expect("open");
    let answer = handle.append(&name, &arrival("b"));
    let detail = answer.as_ref().err().map(|error| error.detail().to_owned());
    assert!(
        unavailable(answer),
        "an append over a counter that is no integer fails"
    );
    assert_eq!(
        detail.as_deref(),
        Some("read the source's positions failed with code 0"),
        "the read of the source's positions refuses the counter"
    );
    assert!(handle.lock().is_none(), "the append closes the handle");
    drop(handle);
    assert_eq!(
        count(),
        before,
        "the append changed no row and stored no delivery"
    );
    case.remove();
}

#[test]
fn a_source_above_its_position_ceiling_is_damage_in_every_call() {
    let mut case = case("position-above-ceiling");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("old")).expect("append");
    drop(created);
    let last = i64::try_from(BASE + (1 << 20) + 1).expect("fits");
    let edit = other(&dir, Duration::ZERO);
    edit.execute("UPDATE source SET last = ?1, acked = ?1 - 1", [last])
        .expect("seed positions past the ceiling");
    edit.execute("UPDATE delivery SET position = ?1", [last])
        .expect("seed the delivery");
    drop(edit);
    let before = stored_rows(&dir);
    damage_in_every_call(&dir, &name);
    assert_eq!(
        stored_rows(&dir),
        before,
        "no call changed the row or the delivery"
    );
    case.remove();
}

#[test]
fn open_refuses_a_main_file_whose_page_count_wraps_and_keeps_its_log() {
    use std::os::unix::fs::PermissionsExt;
    let mut case = case("page-wrap");
    let dir = case.spool("spool");
    std::fs::create_dir(&dir).expect("make the directory");
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).expect("set 0700");
    let path = dir.join(FILE_NAME);
    let writer = Connection::open(&path).expect("make the file");
    writer
        .execute_batch("PRAGMA page_size = 512")
        .expect("set 512-byte pages");
    let mode: String = writer
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("switch to the log");
    assert_eq!(mode, "wal");
    writer
        .set_db_config(super::HOLD, true)
        .expect("keep the log at close");
    writer
        .execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1);")
        .expect("write frames");
    drop(writer);
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).expect("set 0600");
    let log = super::sidecar(&path, "-wal");
    let index = super::sidecar(&path, "-shm");
    let sidecars = || (std::fs::read(&log).ok(), std::fs::read(&index).ok());
    let before = sidecars();
    assert!(
        before.0.as_ref().is_some_and(|log| !log.is_empty()),
        "the log holds frames"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_len((1 << 32) * 512))
        .expect("grow the file sparsely to 2^32 pages");
    let refused = IntakeSpool::open(&dir).expect_err("refused");
    assert_eq!(
        refused,
        OpenError::Failed {
            step: super::CHECK,
            code: 0
        },
        "a page count past the engine's range is refused by the general reason"
    );
    assert_eq!(
        sidecars(),
        before,
        "the refusal keeps the log's and the index's bytes"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_len(512))
        .expect("shrink the file");
    case.remove();
}

/// The cases start `mkfifo` by the first listed absolute path that resolves to a regular file.
const MKFIFO: [&str; 2] = ["/usr/bin/mkfifo", "/bin/mkfifo"];

/// `mkfifo` makes a FIFO at `path` through the first path in `MKFIFO` that resolves to a regular file, and
/// panics where none does or the program fails.
fn mkfifo(path: &Path) {
    let program = MKFIFO
        .into_iter()
        .map(Path::new)
        .find(|program| program.is_file())
        .expect("mkfifo stands at a fixed system path");
    let made = std::process::Command::new(program)
        .arg(path)
        .status()
        .expect("run mkfifo");
    assert!(made.success(), "mkfifo makes the FIFO");
}

#[test]
fn create_under_a_fifo_parent_fails_without_blocking() {
    let mut case = case("fifo-parent");
    let named = case.path().join("fifo");
    let fifo = case.file(named);
    mkfifo(&fifo);
    let dir = fifo.join("spool");
    let (send, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let answer = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).map(drop);
        let _ = send.send(answer);
    });
    let answer = answers
        .recv_timeout(Duration::from_secs(10))
        .expect("create answers within 10 s");
    assert!(
        matches!(answer, Err(OpenError::Failed { .. })),
        "a FIFO parent fails create: {answer:?}"
    );
    case.remove();
}

#[test]
fn a_lock_held_on_the_parent_stops_no_create_or_open() {
    let mut case = case("parent-lock");
    let (dir, created) = spool(&mut case);
    drop(created);
    let held = std::fs::File::open(case.path()).expect("open the parent");
    held.lock()
        .expect("hold the parent's lock from another descriptor");
    let opened = IntakeSpool::open(&dir).expect("open beside the held parent lock");
    let sibling = case.spool("sibling");
    let made =
        IntakeSpool::create(&sibling, Timestamp::from_millis(NOW)).expect("create a sibling");
    let second = std::fs::File::open(case.path()).expect("open the parent again");
    assert!(
        matches!(second.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        "both calls returned while the parent's lock was still held, so neither waits on it"
    );
    drop((opened, made, held));
    case.remove();
}

/// `open` acquires the spool directory lock on its first attempt even when another descriptor holds the parent
/// lock.
#[test]
fn open_beside_a_lock_held_on_the_parent_asks_for_no_further_try() {
    let mut case = case("parent-lock-tries");
    let (dir, created) = spool(&mut case);
    drop(created);
    settled(&dir);
    let held = File::open(case.path()).expect("open the parent");
    held.lock()
        .expect("hold the parent's lock from another descriptor");
    let mut asked = 0;
    let opened = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| {
            asked += 1;
            false
        },
    )
    .expect("open beside the held parent lock");
    assert_eq!(
        asked, 0,
        "open took the directory's lock at its first try and asked for no further one"
    );
    drop((opened, held));
    case.remove();
}

/// A second descriptor can acquire the parent's exclusive lock at each callback in `make` and `enter` and
/// immediately after each call returns with a live handle.
#[test]
fn a_second_descriptor_takes_the_parents_lock_at_each_step_of_create_and_open() {
    use std::cell::RefCell;
    let mut case = case("parent-lock-free");
    let dir = case.spool("spool");
    let parent = case.path().to_path_buf();
    let seen = RefCell::new(Vec::new());
    let free = |at: &'static str| {
        let probe = File::open(&parent).expect("open the parent");
        seen.borrow_mut().push((at, probe.try_lock().is_ok()));
    };
    let created = IntakeSpool::make(&dir, Timestamp::from_millis(NOW), |path| {
        free("create opens a directory");
        File::open(path)
    })
    .expect("create");
    free("create returned");
    drop(created);
    let opened = IntakeSpool::enter(
        &dir,
        |path: &Path| {
            free("open connects");
            connect(path)
        },
        |at: &Path| {
            free("open opens the directory");
            File::open(at)
        },
        &|handle: &File| {
            free("open syncs the directory");
            handle.sync_all()
        },
    )
    .expect("open");
    free("open returned");
    assert_eq!(
        *seen.borrow(),
        [
            ("create opens a directory", true),
            ("create opens a directory", true),
            ("create returned", true),
            ("open opens the directory", true),
            ("open connects", true),
            ("open syncs the directory", true),
            ("open returned", true),
        ],
        "each probe took the parent's exclusive lock, so neither call held it"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_spool_reopens_through_a_parent_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os(UNPRIVILEGED).is_some() {
        println!("{STARTED}");
    }
    let mut case = case("parent-unreadable");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let parent = case.path().to_path_buf();
    std::fs::set_permissions(&parent, PermissionsExt::from_mode(0o300)).expect("drop the read bit");
    let restricted = std::fs::read_dir(&parent).is_err();
    let opened = IntakeSpool::open(&dir).map(|handle| handle.last(&name));
    std::fs::set_permissions(&parent, PermissionsExt::from_mode(0o700)).expect("restore the mode");
    assert_eq!(
        opened,
        Ok(Ok(at(BASE + 1))),
        "open reaches the spool through a searchable parent it cannot read"
    );
    case.remove();
    let rerun = std::env::var_os(UNPRIVILEGED).is_some();
    if restricted {
        if rerun {
            println!("{REFUSED}");
        }
        return;
    }
    assert!(
        !rerun && privileged(),
        "the parent refuses a listing to an unprivileged run"
    );
    match unprivileged("tests::a_spool_reopens_through_a_parent_it_cannot_read") {
        Some(output) => assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains(&format!("{REFUSED}\n")),
            "the unprivileged run lists no parent and opens the spool: {output:?}"
        ),
        None => eprintln!(
            "unexercised: this runner lists the parent, and no unprivileged run could start"
        ),
    }
}

const UNPRIVILEGED: &str = "TOD_SPOOL_UNPRIVILEGED_RUN";
const REFUSED: &str = "the parent refused a listing";
/// The rerun prints this line first, which tells a started rerun from a `setpriv` that could not start it.
const STARTED: &str = "the unprivileged run started";
/// The probe invokes `setpriv` by the first listed absolute path that resolves to a regular file.
const SETPRIV: [&str; 4] = [
    "/usr/bin/setpriv",
    "/bin/setpriv",
    "/usr/sbin/setpriv",
    "/sbin/setpriv",
];

/// `unprivileged` reruns the one unit test `test` through `setpriv`, which drops `dac_override` and
/// `dac_read_search`, so the directory mode bits govern listing and search in the rerun. It selects the first
/// path in `SETPRIV` that resolves to a regular file and returns `None` if none qualifies or if the rerun
/// prints no `STARTED` line.
fn unprivileged(test: &str) -> Option<std::process::Output> {
    const CAPS: &str = "-dac_override,-dac_read_search";
    let exe = std::env::current_exe().expect("the test binary's path");
    let setpriv = SETPRIV
        .into_iter()
        .map(Path::new)
        .find(|path| path.is_file())?;
    let output = std::process::Command::new(setpriv)
        .arg(format!("--inh-caps={CAPS}"))
        .arg(format!("--bounding-set={CAPS}"))
        .arg("--")
        .arg(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(UNPRIVILEGED, "1")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .contains(STARTED)
        .then_some(output)
}

/// A privileged runner reads a directory without its read bit.
fn privileged() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|status| {
        status
            .lines()
            .find(|line| line.starts_with("Uid:"))
            .is_some_and(|line| line.split_whitespace().nth(2) == Some("0"))
    })
}

/// A hot log whose frame holds a foreign application id beside a closed spool, and the bytes of the main file,
/// the log and the index.
fn hot_foreign(case: &mut Scratch) -> (PathBuf, impl Fn() -> [Option<Vec<u8>>; 3] + use<>) {
    let (dir, created) = spool(case);
    drop(created);
    let writer = other(&dir, Duration::from_secs(5));
    writer
        .set_db_config(super::HOLD, true)
        .expect("keep the log at close");
    writer
        .execute_batch("PRAGMA application_id = 7")
        .expect("write a frame to the log");
    drop(writer);
    let path = dir.join(FILE_NAME);
    let bytes = move || {
        ["", "-wal", "-shm"].map(|suffix| std::fs::read(super::sidecar(&path, suffix)).ok())
    };
    (dir, bytes)
}

#[test]
fn a_shared_lock_without_an_engine_connection_is_no_evidence_of_a_checked_file() {
    let mut case = case("lock-no-peer");
    let (dir, bytes) = hot_foreign(&mut case);
    let before = bytes();
    let held = std::fs::File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold a shared lock with no engine connection");
    let refused = IntakeSpool::open(&dir).expect_err("refused");
    assert_eq!(
        refused,
        OpenError::ApplicationId { found: 7 },
        "the frame's id is refused"
    );
    assert_eq!(
        bytes(),
        before,
        "the refusal keeps the file's, the log's and the index's bytes"
    );
    drop(held);
    case.remove();
}

#[test]
fn an_exclusive_holder_of_the_spool_directory_keeps_open_out_until_the_busy_timeout() {
    let mut case = case("lock-exclusive");
    let (dir, created) = spool(&mut case);
    drop(created);
    let held = std::fs::File::open(&dir).expect("open the spool directory");
    held.lock()
        .expect("hold the lock a creator holds through its layout");
    let started = std::time::Instant::now();
    let refused = IntakeSpool::open(&dir).map(drop);
    let took = started.elapsed();
    assert!(
        matches!(
            refused,
            Err(OpenError::Failed {
                step: super::LIVE,
                ..
            })
        ),
        "open answers at the live lock: {refused:?}"
    );
    assert!(
        took >= super::BUSY_TIMEOUT && took < Duration::from_secs(10),
        "open waits the busy timeout: {took:?}"
    );
    drop(held);
    let handle = IntakeSpool::open(&dir).expect("open once the holder has left");
    assert_eq!(handle.last(&source("idle")), Ok(at(BASE)));
    drop(handle);
    case.remove();
}

#[test]
fn a_first_open_beside_a_reading_connection_of_the_process_answers_busy_and_changes_nothing() {
    let mut case = case("reader-same-process");
    let (dir, bytes) = hot_foreign(&mut case);
    let reader = other(&dir, Duration::from_secs(5));
    let _: i64 = reader
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .expect("read once");
    let before = bytes();
    let refused = IntakeSpool::open(&dir).expect_err("refused");
    let step = super::CHECK;
    assert_eq!(
        refused,
        OpenError::Failed { step, code: 5 },
        "the check meets the reader's lock"
    );
    assert_eq!(bytes(), before, "the busy check changes no byte");
    drop(reader);
    assert_eq!(
        IntakeSpool::open(&dir).expect_err("refused"),
        OpenError::ApplicationId { found: 7 },
        "once the reader has left, the check reads the log"
    );
    case.remove();
}

#[test]
fn a_peers_first_append_during_a_lookup_of_a_new_source_is_no_damage() {
    let mut case = case("range-snapshot");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    let (armed, appended) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let (once, first) = (Arc::clone(&appended), name.clone());
    let handle = hooked(&dir, &armed, move |action| {
        let rows =
            matches!(action, AuthAction::Read { table_name, .. } if *table_name == "delivery");
        if rows && !once.swap(true, Ordering::Relaxed) {
            created
                .append(&first, &arrival("a"))
                .expect("the peer's first append commits during the lookup");
        }
    });
    armed.store(true, Ordering::Relaxed);
    let last = handle.last(&name);
    armed.store(false, Ordering::Relaxed);
    assert!(
        appended.load(Ordering::Relaxed),
        "the peer appended during the lookup"
    );
    assert!(
        matches!(last, Ok(position) if position == at(BASE) || position == at(BASE + 1)),
        "the lookup answers one snapshot: {last:?}"
    );
    assert!(handle.lock().is_some(), "the handle stays live");
    assert_eq!(handle.last(&name), Ok(at(BASE + 1)));
    drop(handle);
    case.remove();
}

#[test]
fn a_counter_below_a_surviving_delivery_is_damage_in_every_call() {
    let mut case = case("row-below-delivery");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b", "c"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    created
        .ack(&name, at(BASE + 2))
        .expect("prune the first two");
    drop(created);
    let low = i64::try_from(BASE + 1).expect("fits");
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET last = ?1, acked = ?1", [low])
        .expect("lower both counters below the delivery at B + 3");
    let before = stored_rows(&dir);
    assert_eq!(
        before,
        (vec![(b"producer".to_vec(), low, low)], vec![low + 2])
    );
    damage_in_every_call(&dir, &name);
    assert_eq!(
        stored_rows(&dir),
        before,
        "no call issued B + 2 again or pruned B + 3"
    );
    case.remove();
}

#[test]
fn an_acked_counter_over_a_surviving_delivery_is_damage_in_every_call() {
    let mut case = case("acked-over-delivery");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let first = i64::try_from(BASE + 1).expect("fits");
    other(&dir, Duration::from_secs(5))
        .execute("UPDATE source SET acked = ?1", [first])
        .expect("raise acked over the delivery at B + 1");
    let before = stored_rows(&dir);
    let rows = vec![(b"producer".to_vec(), first + 1, first)];
    assert_eq!(before, (rows, vec![first, first + 1]));
    damage_in_every_call(&dir, &name);
    let handle = IntakeSpool::open(&dir).expect("open");
    assert!(
        unavailable(handle.ack(&name, at(BASE + 2))),
        "an ack past the raised counter answers damage"
    );
    assert!(handle.lock().is_none(), "the ack closes the handle");
    drop(handle);
    assert_eq!(
        stored_rows(&dir),
        before,
        "no call skipped or pruned the delivery at B + 1"
    );
    case.remove();
}

/// A spool laid with 512-byte pages and one delivery of `producer` at B + 1, its handle left open.
fn small_pages(case: &mut Scratch) -> (PathBuf, IntakeSpool) {
    paged(case, 512)
}

/// A laid spool whose main file has pages of `page` bytes.
fn paged(case: &mut Scratch, page: u32) -> (PathBuf, IntakeSpool) {
    paged_at(unlaid(case), page)
}

/// `paged` at `dir`, a directory that `unlaid_at` made.
fn paged_at(dir: PathBuf, page: u32) -> (PathBuf, IntakeSpool) {
    let connection = connect(&dir.join(FILE_NAME)).expect("connect");
    connection
        .execute_batch(&format!("PRAGMA page_size = {page}"))
        .expect("set the page size");
    let base = i64::try_from(BASE).expect("fits");
    let handle =
        IntakeSpool::lay(connection, &dir, base, &File::sync_all, None, None).expect("lay");
    (dir, handle)
}

/// The names in `dir` with their lengths, read without reading a file.
fn entries(dir: &Path) -> Vec<(std::ffi::OsString, u64)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("list the directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let length = entry.metadata().expect("metadata").len();
            (entry.file_name(), length)
        })
        .collect();
    found.sort();
    found
}

fn set_len(path: &Path, length: u64) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_len(length))
        .expect("set the file's length");
}

#[test]
fn open_refuses_a_main_file_whose_page_count_wraps_beside_an_absent_or_empty_log() {
    use std::os::unix::fs::PermissionsExt;
    let mut case = case("page-wrap-cold");
    let (dir, handle) = small_pages(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let path = dir.join(FILE_NAME);
    let log = super::sidecar(&path, "-wal");
    assert!(super::absent(&log), "the close removed the log");
    let length = std::fs::metadata(&path).expect("metadata").len();
    set_len(&path, (1 << 32) * 512 + length);
    for log_state in ["absent", "empty"] {
        if log_state == "empty" {
            std::fs::write(&log, []).expect("make an empty log");
            std::fs::set_permissions(&log, PermissionsExt::from_mode(0o600)).expect("set 0600");
        }
        let before = entries(&dir);
        let refused = IntakeSpool::open(&dir).map(drop);
        assert_eq!(
            refused,
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0
            }),
            "a page count past the engine's range is refused beside an {log_state} log"
        );
        assert_eq!(
            entries(&dir),
            before,
            "the refusal keeps every name and length"
        );
    }
    set_len(&path, length);
    let handle = IntakeSpool::open(&dir).expect("the narrowed file opens");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(batch.arrivals(), [arrival("a")], "the delivery stands");
    drop(handle);
    case.remove();
}

#[test]
fn open_refuses_a_log_whose_frame_count_wraps_and_keeps_it() {
    let mut case = case("frame-wrap");
    let (dir, handle) = small_pages(&mut case);
    {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("fold the layout into the main file");
        connection
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
    }
    let name = source("producer");
    handle
        .append(&name, &arrival("a"))
        .expect("append into the log");
    drop(handle);
    let path = dir.join(FILE_NAME);
    let log = super::sidecar(&path, "-wal");
    let frames = std::fs::read(&log).expect("read the log");
    assert!(frames.len() > 32, "the log holds the delivery's frames");
    set_len(&log, 32 + (1 << 32) * (512 + 24));
    let prefix = || {
        let mut bytes = vec![0; frames.len()];
        std::io::Read::read_exact(&mut std::fs::File::open(&log).expect("open"), &mut bytes)
            .expect("read the log's prefix");
        bytes
    };
    let index = || std::fs::read(super::sidecar(&path, "-shm")).ok();
    let before = (entries(&dir), index());
    let refused = IntakeSpool::open(&dir).map(drop);
    assert_eq!(
        refused,
        Err(OpenError::Failed {
            step: super::CHECK,
            code: 0
        }),
        "a frame count past the engine's 32-bit range is refused"
    );
    assert_eq!(
        (entries(&dir), index()),
        before,
        "the refusal keeps every name, length and index byte"
    );
    assert_eq!(prefix(), frames, "the refusal keeps the log's frames");
    set_len(&log, u64::try_from(frames.len()).expect("fits"));
    let handle = IntakeSpool::open(&dir).expect("the narrowed log opens");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the log's delivery is read"
    );
    drop(handle);
    case.remove();
}

/// Beside a shared holder of the spool directory's lock, the lock-free read of `spool.db` can meet a live
/// handle's checkpoint; a torn page that a later write mends stands in for it.
#[test]
fn beside_a_shared_holder_a_failed_check_reads_again_until_the_busy_timeout() {
    let mut case = case("shared-retry");
    let (dir, created) = spool(&mut case);
    drop(created);
    let path = dir.join(FILE_NAME);
    let healthy = std::fs::read(&path).expect("read the file");
    let page = usize::from(u16::from_be_bytes([healthy[16], healthy[17]]));
    let in_place = |bytes: &[u8]| {
        use std::os::unix::fs::FileExt;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open the file");
        file.write_all_at(bytes, page as u64)
            .expect("write the base's page in place");
    };
    in_place(&vec![0; page]);
    let held = std::fs::File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold the lock that live handles hold");
    // A live handle keeps a log, which a join takes; the empty log stands in for it beside the bare holder.
    let log = super::sidecar(&path, "-wal");
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&log);
    drop(made.expect("make an empty log"));
    let corrupt = OpenError::Failed {
        step: super::CHECK,
        code: 11,
    };
    let started = std::time::Instant::now();
    let refused = IntakeSpool::open(&dir).map(drop);
    let took = started.elapsed();
    assert_eq!(
        refused,
        Err(corrupt.clone()),
        "a torn page that stays is refused"
    );
    assert!(took >= super::BUSY_TIMEOUT, "early timeout: {took:?}");
    let mut mended = false;
    let handle = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, error| {
            assert!(!mended, "the first retry must see the repaired page");
            assert_eq!(error, &corrupt);
            held.unlock().expect("release the case's shared hold");
            let second = File::open(&dir).expect("open the spool directory again");
            second
                .try_lock()
                .expect("the failed check released its lock");
            drop(second);
            held.lock_shared().expect("take the shared hold again");
            in_place(&healthy[page..2 * page]);
            mended = true;
            true
        },
    )
    .expect("the next check meets the mended page");
    assert!(mended, "the check must fail before the repair");
    assert_eq!(handle.last(&source("idle")), Ok(at(BASE)));
    drop((handle, held));
    case.remove();
}

/// While a peer holds the shared directory lock, a missing log makes `open` retry the join. `wait_to_retry`
/// ends retries at `BUSY_TIMEOUT`: a sleep of `RETRY` precedes each retry, which bounds the retry decisions
/// at `BUSY_TIMEOUT / RETRY + 1`.
#[test]
fn a_join_that_finds_no_log_at_each_try_reads_again_until_the_busy_timeout() {
    let mut case = case("join-retry-count");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let held = File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold the lock that live handles hold");
    let most = super::BUSY_TIMEOUT.as_millis() / super::RETRY.as_millis() + 1;
    let mut decisions = 0;
    let started = std::time::Instant::now();
    let refused = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |elapsed, answer| {
            decisions += 1;
            assert!(
                decisions <= most,
                "the retry decisions end at the busy timeout, within {most} decisions"
            );
            super::sleep_to_retry(elapsed, answer)
        },
    )
    .map(drop);
    let took = started.elapsed();
    assert_eq!(
        refused,
        Err(OpenError::Failed {
            step: super::LIVE,
            code: 0
        }),
        "a join that finds no log at any try gets no handle"
    );
    assert!(took >= super::BUSY_TIMEOUT, "early timeout: {took:?}");
    assert!(
        (2..=most).contains(&decisions),
        "open reads again after a join that found no log, and stops within {most} retry decisions: \
         {decisions} decisions. A count below 2 has one innocent cause: a run stalled until the busy timeout \
         had passed before the loop's second pass read the clock"
    );
    let mut asked = 0;
    let joined = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| {
            asked += 1;
            assert_eq!(asked, 1, "the pass behind the refused join finds the log");
            let made = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&log);
            drop(made.expect("make an empty log"));
            true
        },
    )
    .expect("the pass behind a refused join tries the join again");
    assert_eq!(asked, 1, "one join was refused ahead of the log");
    assert_eq!(
        joined.last(&source("idle")),
        Ok(at(BASE)),
        "the joined handle serves"
    );
    drop((joined, held));
    case.remove();
}

/// A first open and a join whose log is empty check `spool.db`, and `connect` then moves a later spool's file,
/// log and index over it before the kept connection opens.
#[test]
fn open_refuses_a_file_replaced_between_its_check_and_its_kept_connection() {
    let mut case = case("replaced-file");
    let name = source("producer");
    for (label, joining) in [("first", false), ("joined", true)] {
        let dir = case.spool(label);
        let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
        if joining {
            let kept = created.lock();
            let connection = kept.as_ref().expect("a live connection");
            connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("empty the live handle's log");
        }
        let live = joining.then_some(created);
        let later = case.spool(&format!("{label}-later"));
        let replacement =
            IntakeSpool::create(&later, Timestamp::from_millis(NOW + 1)).expect("create");
        replacement
            .lock()
            .as_ref()
            .expect("a live connection")
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
        replacement
            .append(&name, &arrival("later"))
            .expect("append");
        drop(replacement);
        let path = dir.join(FILE_NAME);
        let log = super::sidecar(&path, "-wal");
        let frames = std::fs::metadata(super::sidecar(&later.join(FILE_NAME), "-wal"))
            .expect("the later spool's log")
            .len();
        let replace = |at: &Path| {
            for suffix in ["", "-wal", "-shm"] {
                let from = super::sidecar(&later.join(FILE_NAME), suffix);
                std::fs::rename(from, super::sidecar(&path, suffix)).expect("move the file");
            }
            super::connect(at)
        };
        let refused =
            IntakeSpool::enter(&dir, replace, |dir: &Path| File::open(dir), &File::sync_all)
                .map(drop);
        assert_eq!(
            refused,
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0
            }),
            "a {label} open refuses a base other than the one it checked"
        );
        let kept = std::fs::metadata(&log).expect("the log stands").len();
        assert_eq!(
            kept, frames,
            "the {label} refusal folds no frame of the log"
        );
        drop(live);
    }
    case.remove();
}

#[test]
fn a_repeated_position_inside_a_reads_window_is_damage() {
    let mut case = case("repeated-position");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        created.append(&name, &arrival(key)).expect("append");
    }
    drop(created);
    let repeat = |at: u64| {
        let at = i64::try_from(at).expect("fits");
        let edit = other(&dir, Duration::from_secs(5));
        edit.execute_batch("DROP INDEX delivery_position")
            .expect("drop the unique index");
        edit.execute(
            "INSERT INTO delivery SELECT * FROM delivery WHERE position = ?1",
            [at],
        )
        .expect("repeat the delivery");
        edit.execute_batch("CREATE INDEX delivery_position ON delivery (source, position)")
            .expect("make a plain index over the repeat");
        drop(edit);
        layout_text(&dir);
    };
    repeat(BASE + 2);
    let before = stored_rows(&dir);
    let first = i64::try_from(BASE + 1).expect("fits");
    assert_eq!(before.1, vec![first, first + 1, first + 1]);
    let handle = IntakeSpool::open(&dir).expect("open");
    let batch = handle
        .read(&name, Position::START, 1)
        .expect("a window short of the repeat reads");
    assert_eq!(batch.arrivals(), [arrival("a")]);
    assert!(handle.lock().is_some(), "the short window keeps the handle");
    drop(handle);
    let windows: [(&str, Position, usize); 3] = [
        ("a max past the count", Position::START, 4),
        ("a max at the count", Position::START, 2),
        ("a one-row window", at(BASE + 1), 1),
    ];
    for (what, after, max) in windows {
        let handle = IntakeSpool::open(&dir).expect("open");
        assert!(
            unavailable(handle.read(&name, after, max)),
            "{what} answers the repeat at the window's end as damage"
        );
        assert!(handle.lock().is_none(), "{what} closes the handle");
    }
    repeat(BASE + 1);
    let handle = IntakeSpool::open(&dir).expect("open");
    assert!(
        unavailable(handle.read(&name, Position::START, 1)),
        "a window that max cuts short answers its repeat as damage"
    );
    assert!(handle.lock().is_none(), "the cut window closes the handle");
    drop(handle);
    let mut after = before;
    after.1.insert(0, first);
    assert_eq!(stored_rows(&dir), after, "no call wrote or pruned a row");
    case.remove();
}

/// The fixture rebuilds `delivery` with a nullable `position` so it can copy an existing delivery with `position`
/// set to NULL.
#[test]
fn a_delivery_without_a_position_is_damage_in_every_call() {
    let mut case = case("null-position");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let live =
        DAMAGE_CALLS.map(|_| IntakeSpool::open(&dir).expect("open before the schema changes"));
    other(&dir, Duration::from_secs(5))
        .execute_batch(
        "ALTER TABLE delivery RENAME TO kept;
         CREATE TABLE delivery (source BLOB NOT NULL, position INTEGER, key BLOB NOT NULL, kind BLOB NOT NULL,
           subjects BLOB NOT NULL, payload BLOB NOT NULL, correlation BLOB, task BLOB) STRICT;
         INSERT INTO delivery SELECT * FROM kept;
         DROP TABLE kept;
         CREATE UNIQUE INDEX delivery_position ON delivery (source, position);
         INSERT INTO delivery SELECT source, NULL, key, kind, subjects, payload, correlation, task FROM delivery;",
    )
    .expect("store a delivery with no position");
    let rows = || {
        other(&dir, Duration::from_secs(5)).query_row(
            "SELECT (SELECT last || ' ' || acked FROM source), count(*), count(position) FROM delivery",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)),
        )
        .expect("read the rows")
    };
    let before = rows();
    assert_eq!((before.1, before.2), (2, 1), "one delivery has no position");
    let mut live = live.into_iter();
    check_damage_calls(&name, || live.next().expect("one live handle per call"));
    assert_eq!(rows(), before, "no live call wrote or pruned a row");
    layout_text(&dir);
    assert_eq!(
        rows(),
        before,
        "restoring the schema text leaves the NULL on disk"
    );
    damage_in_every_call(&dir, &name);
    assert_eq!(rows(), before, "no call wrote or pruned a row");
    case.remove();
}

/// `paged` with the layout folded into `spool.db`, the handle's automatic and close checkpoints off, and
/// `arrivals` appended into the log; returns the directory and the log's path.
fn logged(case: &mut Scratch, page: u32, arrivals: &[Arrival]) -> (PathBuf, PathBuf) {
    logged_at(paged(case, page), arrivals)
}

/// `logged` on the directory and handle that `paged` or `paged_at` returned.
fn logged_at(
    (dir, mut handle): (PathBuf, IntakeSpool),
    arrivals: &[Arrival],
) -> (PathBuf, PathBuf) {
    handle.threshold = u64::MAX;
    {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("fold the layout into the main file");
        connection
            .query_row("PRAGMA wal_autocheckpoint = 0", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("keep every frame in the log");
        connection
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
    }
    let name = source("producer");
    for arrival in arrivals {
        handle.append(&name, arrival).expect("append into the log");
    }
    drop(handle);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    (dir, log)
}

fn laid_log((dir, handle): (PathBuf, IntakeSpool)) -> (PathBuf, PathBuf) {
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .set_db_config(super::HOLD, true)
        .expect("keep the layout's commit in the log at close");
    drop(handle);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    (dir, log)
}

/// The log's first `length` bytes.
fn prefix(log: &Path, length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    std::io::Read::read_exact(&mut std::fs::File::open(log).expect("open"), &mut bytes)
        .expect("read the log's prefix");
    bytes
}

/// The count of frames that the pinned engine's Unix index maps, as `MAX_FRAMES`'s rustdoc derives it: the first
/// region's 4,062 frames and 4,096 frames for each region up to 65,527.
const INDEX_FRAMES: u64 = 268_402_654;

/// `MAX_FRAMES` is the last frame whose index region the pinned engine's Unix index maps for every group of up
/// to 8 regions a mapping. `walFramePage` puts frame f in region (f + 33) / 4,096, and `unixShmMap` asks for the
/// regions up to that one as whole groups, a count that its 16-bit `nRegion` holds up to 65,535.
#[test]
fn the_frame_bound_is_the_last_frame_the_engines_unix_index_maps() {
    let region = |frame: u64| (frame + 33) / 4_096;
    let request = |frame: u64, group: u64| (region(frame) + group) / group * group;
    assert_eq!(super::MAX_FRAMES, INDEX_FRAMES, "the bound is the index's");
    assert_eq!(
        (region(4_062), region(4_063), region(INDEX_FRAMES)),
        (0, 1, 65_527),
        "the first region holds 4,062 frames and the bound's frame stands in region 65,527"
    );
    for group in [1, 2, 4, 8] {
        assert!(
            request(INDEX_FRAMES, group) <= u64::from(u16::MAX),
            "the bound's region maps in groups of {group}"
        );
    }
    assert!(
        request(INDEX_FRAMES + 1, 8) > u64::from(u16::MAX),
        "the next frame's request passes the counter in groups of 8"
    );
}

/// The engine sums a frame's number and 33 in 32 bits to find its hash page, so a log of 2^32 - 33 frames or
/// more reads as one page of 4,062 frames and drops its later commits; its Unix index counts its regions in 16
/// bits, so `open` refuses a log past `INDEX_FRAMES` frames, the old bound of `u32::MAX - 4096` among them.
#[test]
fn open_refuses_a_log_whose_frame_count_wraps_the_engines_hash_pages() {
    let mut case = case("frame-hash-wrap");
    let large = |key: &str| {
        let key = DeliveryKey::new(key).expect("a valid key");
        let kind = EventKind::new("failure-bundle").expect("a valid kind");
        Arrival::new(key, kind, Vec::new(), vec![7; MAX_BODY_LEN])
    };
    let arrivals = [large("a"), large("b"), arrival("later")];
    let (dir, log) = logged(&mut case, 512, &arrivals);
    let frames = std::fs::read(&log).expect("read the log");
    assert!(
        (frames.len() - 32) / 536 > 4_100,
        "the later delivery stands past the first hash page"
    );
    let index = || std::fs::read(super::sidecar(&dir.join(FILE_NAME), "-shm")).ok();
    for count in [
        u64::from(u32::MAX),
        u64::from(u32::MAX) - 32,
        u64::from(u32::MAX) - 4_096,
        INDEX_FRAMES + 1,
    ] {
        set_len(&log, 32 + count * 536);
        let before = (entries(&dir), index());
        let refused = IntakeSpool::open(&dir).map(drop);
        assert_eq!(
            refused,
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0
            }),
            "a log of {count} frames is refused"
        );
        assert_eq!(
            (entries(&dir), index()),
            before,
            "the refusal keeps every name, length and index byte"
        );
        assert_eq!(
            prefix(&log, frames.len()),
            frames,
            "the refusal keeps the log's frames"
        );
    }
    set_len(&log, 32 + INDEX_FRAMES * 536);
    let handle = IntakeSpool::open(&dir).expect("a log at the bound opens");
    let batch = handle
        .read(&source("producer"), Position::START, 4)
        .expect("read");
    assert_eq!(
        batch.arrivals(),
        arrivals,
        "every delivery of the log is read, the later one too"
    );
    drop(handle);
    case.remove();
}

/// The frame guard counts each frame at the engine's smallest, 536 bytes, where the log's header names a page
/// size other than the main file's: a word the engine refuses, one past its range, or one larger than the
/// database's pages.
#[test]
fn the_frame_guard_counts_at_the_smallest_frame_where_the_header_names_another_page_size() {
    let mut case = case("frame-header-word");
    let (dir, log) = logged(&mut case, 512, &[arrival("a")]);
    let frames = std::fs::read(&log).expect("read the log");
    let length = u64::try_from(frames.len()).expect("fits");
    let index = || std::fs::read(super::sidecar(&dir.join(FILE_NAME), "-shm")).ok();
    for word in [600_u32, 131_072, 4_096] {
        let mut bytes = frames.clone();
        bytes[8..12].copy_from_slice(&word.to_be_bytes());
        std::fs::write(&log, &bytes).expect("name another page size");
        set_len(&log, 32 + (1 << 32) * 536);
        let before = (entries(&dir), index());
        let refused = IntakeSpool::open(&dir).map(drop);
        assert_eq!(
            refused,
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0
            }),
            "a header naming {word}-byte pages is counted at 536 bytes a frame"
        );
        assert_eq!(
            (entries(&dir), index()),
            before,
            "the refusal keeps every name, length and index byte"
        );
        assert_eq!(
            prefix(&log, frames.len()),
            bytes,
            "the refusal keeps the log's bytes"
        );
    }
    std::fs::write(&log, &frames).expect("restore the log");
    assert_eq!(std::fs::metadata(&log).expect("metadata").len(), length);
    let handle = IntakeSpool::open(&dir).expect("the restored log opens");
    let batch = handle
        .read(&source("producer"), Position::START, 4)
        .expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the log's delivery is read"
    );
    drop(handle);
    case.remove();
}

/// `header` with the checksum the engine computes over its first 24 bytes, as 32-bit words in the byte order
/// that the magic's low bit names, stored big-endian.
fn sealed(mut header: [u8; 32]) -> [u8; 32] {
    let big = header[3] & 1 == 1;
    let word = |bytes: &[u8]| {
        let bytes: [u8; 4] = bytes.try_into().expect("four bytes");
        if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    };
    let (mut first, mut second) = (0_u32, 0_u32);
    for pair in header[..24].as_chunks::<8>().0 {
        first = first.wrapping_add(word(&pair[..4])).wrapping_add(second);
        second = second.wrapping_add(word(&pair[4..])).wrapping_add(first);
    }
    header[24..28].copy_from_slice(&first.to_be_bytes());
    header[28..].copy_from_slice(&second.to_be_bytes());
    header
}

/// A log past the count that 536-byte frames give is counted by its header's page size where the engine
/// accepts the header and it names the main file's page size, so a healthy log of larger pages opens until its
/// frames pass `MAX_FRAMES`. The case makes its log without writing its bytes: the engine writes the header and
/// the delivery's frames of a 1,024-byte-page file, and `set_len` extends the log with a hole that reads as
/// zeros, where the engine's recovery stops at the first frame whose checksum fails. The pages are 1,024 bytes
/// so the longest log, about 4.5 TB, stays under the 16 TiB file limit of ext4 with 4 KiB blocks.
#[test]
fn a_long_log_is_counted_by_the_page_size_its_valid_header_shares_with_the_main_file() {
    let mut case = case("frame-header-page");
    let (dir, log) = logged(&mut case, 1_024, &[arrival("a")]);
    let frames = std::fs::read(&log).expect("read the log");
    let genuine: [u8; 32] = frames[..32].try_into().expect("a header");
    assert_eq!(
        sealed(genuine),
        genuine,
        "the case's checksum is the engine's"
    );
    let frame = 1_024 + 24;
    let admitted = 32 + super::MAX_FRAMES * frame + frame - 1;
    assert!(
        (admitted - 32) / 536 > super::MAX_FRAMES,
        "the log passes the bound of 536-byte frames"
    );
    let index = || std::fs::read(super::sidecar(&dir.join(FILE_NAME), "-shm")).ok();
    let mut cases = vec![
        (genuine, admitted + 1, "a frame past the bound"),
        (genuine, 32 + (1 << 32) * frame, "2^32 frames"),
    ];
    for (at, what) in [(3, "magic"), (7, "format version"), (11, "page size")] {
        let mut header = genuine;
        header[at] ^= 0x40;
        cases.push((sealed(header), admitted, what));
    }
    let mut header = genuine;
    header[8..12].copy_from_slice(&512_u32.to_be_bytes());
    cases.push((sealed(header), admitted, "512-byte pages"));
    let mut header = genuine;
    header[31] ^= 1;
    cases.push((header, admitted, "checksum"));
    for (header, length, what) in cases {
        let mut bytes = frames.clone();
        bytes[..32].copy_from_slice(&header);
        std::fs::write(&log, &bytes).expect("write the log's header");
        set_len(&log, length);
        let before = (entries(&dir), index());
        assert_eq!(
            IntakeSpool::open(&dir).map(drop),
            Err(OpenError::Failed {
                step: super::CHECK,
                code: 0
            }),
            "a log with another {what} is refused"
        );
        assert_eq!(
            (entries(&dir), index()),
            before,
            "the refusal keeps every name, length and index byte"
        );
        assert_eq!(
            prefix(&log, frames.len()),
            bytes,
            "the refusal keeps the log's bytes"
        );
    }
    std::fs::write(&log, &frames).expect("restore the log");
    set_len(&log, admitted);
    let handle = IntakeSpool::open(&dir).expect("a log within the bound of its own frames opens");
    let batch = handle
        .read(&source("producer"), Position::START, 4)
        .expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the log's delivery is read"
    );
    drop(handle);
    case.remove();
}

/// The spool's own writes keep the log within what `open` admits. Under an open handle, a log of `INDEX_FRAMES`
/// whole frames, and one a single frame short of room for the file's pages and `GROWTH` more, refuses an append
/// and an advancing acknowledgement with `LOG_FULL` and keeps its length, and one a single frame short of room
/// for the pages and twice `GROWTH` refuses an append, while a reader's snapshot holds back the checkpoint that
/// would truncate the log; a log at each write's room takes it. The log is made as in
/// `a_long_log_is_counted_by_the_page_size_its_valid_header_shares_with_the_main_file`, with no bytes written.
#[test]
fn a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    for parent in [None, Some(std::ffi::OsStr::from_bytes(b"\xff"))] {
        let mut case = case("log-room");
        let (dir, log) = match parent {
            None => laid_log(paged(&mut case, 1_024)),
            Some(name) => {
                // A parent whose name holds a byte that is no UTF-8.
                let parent = case.dir(case.path().join(name));
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&parent)
                    .expect("make the parent");
                let dir = case.dir(parent.join("spool"));
                case.file(dir.join(super::LOCK_FILE));
                case.database(dir.join(FILE_NAME));
                laid_log(paged_at(unlaid_at(dir), 1_024))
            }
        };
        log_room(&dir, &log);
        case.remove();
    }
}

/// The checks of the test above on the spool at `dir`, whose log is `log`.
fn log_room(dir: &Path, log: &Path) {
    let frame = 1_024 + 24;
    let length = |frames: u64| 32 + frames * frame + frame - 1;
    set_len(log, length(INDEX_FRAMES));
    let handle = IntakeSpool::open(dir).expect("a log at the bound opens");
    handle
        .append(&source("producer"), &arrival("a"))
        .expect("append behind the open");
    // A reader's snapshot holds back the checkpoint that would truncate the log, within a short busy timeout.
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(Duration::from_millis(20))
        .expect("shorten the busy timeout");
    let reader = other(dir, Duration::from_secs(5));
    reader.execute_batch("BEGIN").expect("begin a read");
    let count: i64 = reader
        .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
        .expect("hold a snapshot");
    assert_eq!(count, 1, "the reader sees the delivery");
    let room = |handle: &IntakeSpool, growth: u64| {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        let pages: i64 = connection
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("read the page count");
        INDEX_FRAMES - u64::try_from(pages).expect("a count") - growth
    };
    let name = source("producer");
    let full = tod_core::port_error::PortError::new(PortErrorKind::Unavailable, super::LOG_FULL);
    for (frames, what) in [
        (INDEX_FRAMES, "at the bound"),
        (
            room(&handle, super::GROWTH) + 1,
            "one frame short of an ack's room",
        ),
    ] {
        set_len(log, length(frames));
        assert_eq!(
            handle.append(&name, &arrival("b")),
            Err(full.clone()),
            "append {what}"
        );
        assert_eq!(
            handle.ack(&name, at(BASE + 1)),
            Err(full.clone()),
            "ack {what}"
        );
        let kept = std::fs::metadata(log).expect("metadata").len();
        assert_eq!(
            kept,
            length(frames),
            "the refusals keep the log's length {what}"
        );
        assert_eq!(
            handle.last(&name),
            Ok(at(BASE + 1)),
            "no position issued {what}"
        );
        assert_eq!(
            handle.acked(&name),
            Ok(at(BASE)),
            "no acknowledgement {what}"
        );
    }
    set_len(log, length(room(&handle, 2 * super::GROWTH) + 1));
    assert_eq!(
        handle.append(&name, &arrival("b")),
        Err(full.clone()),
        "append one frame short of its room"
    );
    assert_eq!(handle.last(&name), Ok(at(BASE + 1)), "no position issued");
    set_len(log, length(room(&handle, super::GROWTH)));
    handle
        .ack(&name, at(BASE + 1))
        .expect("an ack one write under the bound");
    set_len(log, length(room(&handle, 2 * super::GROWTH)));
    let taken = handle
        .append(&name, &arrival("b"))
        .expect("an append one write under the bound");
    assert_eq!(taken, at(BASE + 2));
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("b")],
        "the taken writes are read"
    );
    set_len(log, length(INDEX_FRAMES));
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Err(full.clone()),
        "append at the bound once more"
    );
    drop((reader, handle));
    assert!(super::absent(log), "the last close removes the log");
    let handle = IntakeSpool::open(dir).expect("open after the last close");
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Ok(at(BASE + 3)),
        "the same append takes the next position"
    );
    handle
        .ack(&name, at(BASE + 2))
        .expect("the ack goes through");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("c")],
        "the appended delivery is read"
    );
    drop(handle);
}

/// A write that meets a full log runs a checkpoint that truncates the log and goes through once no reader holds
/// a snapshot, while another live handle stays open; while a reader's snapshot holds the checkpoint back, the
/// write answers `LOG_FULL`. The log is made as in `log_room`.
#[test]
fn a_full_log_is_truncated_and_the_write_goes_through_beside_an_idle_handle() {
    let mut case = case("log-reclaim");
    let (dir, log) = logged(&mut case, 1_024, &[]);
    let frame = 1_024 + 24;
    let full_length = 32 + super::MAX_FRAMES * frame + frame - 1;
    let handle = IntakeSpool::open(&dir).expect("open");
    let idle = IntakeSpool::open(&dir).expect("open a second handle");
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(Duration::from_millis(20))
        .expect("shorten the busy timeout");
    let name = source("producer");
    let full = tod_core::port_error::PortError::new(PortErrorKind::Unavailable, super::LOG_FULL);
    handle
        .append(&name, &arrival("a"))
        .expect("append behind the open");
    set_len(&log, full_length);
    let reader = other(&dir, Duration::from_secs(5));
    reader.execute_batch("BEGIN").expect("begin a read");
    let count: i64 = reader
        .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
        .expect("hold a snapshot");
    assert_eq!(count, 1, "the reader sees the delivery");
    assert_eq!(
        (
            handle.append(&name, &arrival("b")),
            handle.ack(&name, at(BASE + 1))
        ),
        (Err(full.clone()), Err(full.clone())),
        "a reader's snapshot holds the checkpoint back"
    );
    assert_eq!(
        std::fs::metadata(&log).expect("metadata").len(),
        full_length,
        "the log keeps its length"
    );
    drop(reader);
    assert_eq!(
        handle.append(&name, &arrival("b")),
        Ok(at(BASE + 2)),
        "the append goes through after the checkpoint"
    );
    assert!(
        std::fs::metadata(&log).expect("metadata").len() < full_length,
        "the checkpoint truncated the log"
    );
    set_len(&log, full_length);
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "the acknowledgement goes through after the checkpoint"
    );
    assert_eq!(
        (idle.last(&name), idle.acked(&name)),
        (Ok(at(BASE + 2)), Ok(at(BASE + 1))),
        "the idle handle stays open and reads both writes"
    );
    let batch = idle.read(&name, Position::START, 4).expect("read");
    assert_eq!(batch.arrivals(), [arrival("b")], "the delivery stands");
    drop((handle, idle));
    case.remove();
}

/// An append that the frame bound admits leaves room to acknowledge it. With the handle's bound lowered to the
/// file's pages and twice `GROWTH` beside an empty log, an append of a full payload takes a position and the next
/// append answers `FILE_FULL`; after the last close, a new handle under the same bound acknowledges the delivery
/// and releases it.
/// After acknowledgement, appends on both the reopened handle and the hooked handle return `FILE_FULL`. The
/// hooked append executes exactly one `BEGIN` and skips checkpointing.
#[test]
fn an_append_at_the_bound_leaves_room_to_acknowledge_it() {
    let mut case = case("drain-room");
    let (dir, created) = spool(&mut case);
    drop(created);
    let lowered = |bound: Option<u64>| {
        let mut handle = IntakeSpool::open(&dir).expect("open");
        let bound = bound.unwrap_or(pragma(&handle, "page_count") + 2 * super::GROWTH);
        handle.frames = bound;
        (handle, bound)
    };
    let (handle, bound) = lowered(None);
    let name = source("producer");
    let key = DeliveryKey::new("full").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let full = Arrival::new(key, kind, Vec::new(), vec![7; MAX_BODY_LEN]);
    assert_eq!(
        handle.append(&name, &full),
        Ok(at(BASE + 1)),
        "the append at the bound"
    );
    assert_eq!(
        handle.append(&name, &arrival("b")),
        file_full(),
        "the next append crosses the bound"
    );
    drop(handle);
    let (handle, _) = lowered(Some(bound));
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "the acknowledgement fits"
    );
    assert_eq!(
        handle.acked(&name),
        Ok(at(BASE + 1)),
        "the position is acknowledged"
    );
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(batch.arrivals(), [], "the delivery is released");
    assert_eq!(
        handle.append(&name, &arrival("b")),
        file_full(),
        "the page count alone still refuses an append after the acknowledgement"
    );
    let (mut hooked, statements) = counted(&dir, Duration::from_millis(20));
    (hooked.frames, hooked.budget) = (bound, 1);
    assert_eq!(
        hooked.append(&name, &arrival("b")),
        file_full(),
        "the page count alone refuses an append on a hooked handle"
    );
    assert_eq!(
        (
            statements.begins.load(Ordering::Relaxed),
            statements.counts(),
            statements.freelist.load(Ordering::Relaxed),
            statements.writes.load(Ordering::Relaxed),
        ),
        (1, [0, 0, 0], 0, 0),
        "the refused append begins one write and runs no checkpoint, free-list or write statement"
    );
    assert_eq!(hooked.last(&name), Ok(at(BASE + 1)), "no position issued");
    drop((hooked, handle));
    case.remove();
}

/// With an empty log, a file of `APPEND_CUTOFF` pages leaves twice `GROWTH` frames under the frame bound.
const APPEND_CUTOFF: u32 = 268_386_270;
/// With an empty log, a file of `ACK_CUTOFF` pages leaves `GROWTH` frames under the frame bound.
const ACK_CUTOFF: u32 = 268_394_462;
const _: () = assert!(super::MAX_FRAMES - 2 * super::GROWTH == APPEND_CUTOFF as u64);
const _: () = assert!(super::MAX_FRAMES - super::GROWTH == ACK_CUTOFF as u64);

/// `Sparse` uses the retained descriptor to attempt to truncate the main file to zero bytes on drop, including
/// during unwinding.
struct Sparse(File);

impl Drop for Sparse {
    fn drop(&mut self) {
        drop(self.0.set_len(0));
    }
}

/// `grow` writes `pages` into the header's page count, four bytes at offset 28 of the main file at `path`, and
/// sets the file's sparse length to that many pages of 512 bytes, so the engine sees `pages` pages. The free-list
/// count keeps its value, so the added pages count as used. If allocation grows by more than 1 MiB, `grow` drops
/// `Sparse` to attempt truncation, then panics with the final allocated byte count.
fn grow(path: &Path, pages: u32) -> Sparse {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("open the main file");
    let mut size = [0; 2];
    file.read_exact_at(&mut size, 16)
        .expect("read the header's page size");
    assert_eq!(u16::from_be_bytes(size), 512, "grow plants 512-byte pages");
    let sparse = Sparse(file);
    let meta = |sparse: &Sparse| sparse.0.metadata().expect("read the metadata");
    let before = meta(&sparse).blocks() * 512;
    let kept = |sparse: Sparse| {
        let after = meta(&sparse).blocks() * 512;
        if after > before + (1 << 20) {
            drop(sparse);
            panic!(
                "the file system gave the sparse length {after} allocated bytes; the case needs a file system that keeps holes"
            );
        }
        sparse
    };
    let probe = meta(&sparse).len() + (64 << 20);
    sparse
        .0
        .set_len(probe)
        .expect("lengthen the file by a probe");
    let sparse = kept(sparse);
    sparse
        .0
        .write_all_at(&pages.to_be_bytes(), 28)
        .expect("write the header's page count");
    sparse
        .0
        .set_len(u64::from(pages) * 512)
        .expect("lengthen the file with a hole");
    kept(sparse)
}

fn pragma(handle: &IntakeSpool, name: &str) -> u64 {
    let kept = handle.lock();
    let connection = kept.as_ref().expect("a live connection");
    let found: i64 = connection
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .expect("read the pragma");
    u64::try_from(found).expect("a count")
}

fn file_full() -> Result<Position, tod_core::port_error::PortError> {
    Err(tod_core::port_error::PortError::new(
        PortErrorKind::Unavailable,
        super::FILE_FULL,
    ))
}

/// The used-page budget applies across handles. The 520-byte payload makes the append allocate one page.
#[test]
fn a_spool_at_its_budget_refuses_an_append_and_runs_no_checkpoint() {
    let mut case = case("at-budget");
    let (dir, handle) = small_pages(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let path = dir.join(FILE_NAME);
    let sparse = grow(&path, 4_194_303);
    let second = IntakeSpool::open(&dir).expect("a second handle opens under the budget");
    let (mut hooked, statements) = counted(&dir, Duration::from_millis(20));
    let used = || pragma(&second, "page_count") - pragma(&second, "freelist_count");
    assert_eq!(
        used(),
        4_194_303,
        "the used pages stand one under the budget"
    );
    let seen = || {
        (
            statements.begins.load(Ordering::Relaxed),
            statements.counts(),
            statements.freelist.load(Ordering::Relaxed),
            statements.writes.load(Ordering::Relaxed),
        )
    };
    let key = DeliveryKey::new("page").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let page = Arrival::new(key, kind, Vec::new(), vec![7; 520]);
    assert_eq!(
        hooked.append(&name, &page),
        Ok(at(BASE + 2)),
        "an append of one page under the budget"
    );
    let writes = statements.writes.load(Ordering::Relaxed);
    assert!(writes > 0, "the hook counts the append's write statements");
    assert_eq!(
        (seen(), statements.take()),
        ((1, [0, 0, 0], 0, writes), vec!["BEGIN", "page_count"]),
        "the append under the budget: one BEGIN, no checkpoint statement, no free-list reading"
    );
    assert_eq!(used(), 4_194_304, "the append allocated one page");
    let log = super::sidecar(&path, "-wal");
    let length = || std::fs::metadata(&log).expect("the log stands").len();
    let before = length();
    let full = Err(tod_core::port_error::PortError::new(
        PortErrorKind::Unavailable,
        "the spool's file has reached its size budget",
    ));
    statements.take();
    assert_eq!(
        hooked.append(&name, &arrival("b")),
        full,
        "an append at the budget on the hooked handle"
    );
    assert_eq!(
        (seen(), statements.take()),
        (
            (2, [0, 0, 0], 1, writes),
            vec!["BEGIN", "page_count", "freelist_count"]
        ),
        "the refused append reads both counts inside its write: two BEGINs in all, no checkpoint or write statement"
    );
    assert_eq!(
        second.append(&name, &arrival("b")),
        full,
        "an append at the budget on the second handle"
    );
    assert_eq!(
        pragma(&hooked, "main.wal_checkpoint(NOOP)"),
        0,
        "the NOOP reading is not busy"
    );
    assert_eq!(
        seen(),
        (2, [1, 0, 0], 1, writes),
        "the control row: the hook counts a checkpoint statement"
    );
    full_log(&mut hooked, 2 * super::GROWTH);
    let reserve = pragma(&second, "page_count") + 2 * super::GROWTH;
    assert_eq!(
        super::within(&path, 512, length(), reserve, hooked.frames),
        Ok(false),
        "the log has no room for an append's reserve"
    );
    statements.take();
    assert_eq!(
        hooked.append(&name, &arrival("b")),
        full,
        "an append at the budget beside a full log"
    );
    assert_eq!(
        (seen(), statements.take()),
        (
            (3, [1, 0, 0], 2, writes),
            vec!["BEGIN", "page_count", "freelist_count"]
        ),
        "the refused append beside a full log: three BEGINs in all and no truncating checkpoint or write statement"
    );
    hooked.frames = super::MAX_FRAMES;
    assert_eq!(length(), before, "the refusals keep the log's length");
    assert_eq!(
        (hooked.last(&name), second.last(&name)),
        (Ok(at(BASE + 2)), Ok(at(BASE + 2))),
        "no position issued"
    );
    let batch = hooked.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a"), page],
        "the refused handle reads"
    );
    let (begins, counts, freelist, _) = seen();
    statements.take();
    assert_eq!(
        hooked.ack(&name, at(BASE + 1)),
        Ok(()),
        "the refused handle acknowledges"
    );
    let (after, kept, read, _) = seen();
    assert_eq!(
        ((after, kept, read), statements.take()),
        ((begins + 1, counts, freelist), vec!["BEGIN", "page_count"]),
        "the acknowledgement at the budget: one more BEGIN, no free-list count, no auto-vacuum or secure-delete reading"
    );
    assert_eq!(
        hooked.acked(&name),
        Ok(at(BASE + 1)),
        "the acknowledged position"
    );
    assert_eq!(hooked.left(&name), Ok((1 << 20) - 2), "the positions left");
    let freelist = statements.freelist.load(Ordering::Relaxed);
    statements.deny(Some("freelist_count"));
    assert_eq!(
        hooked.ack(&name, at(BASE + 2)),
        Ok(()),
        "an advancing acknowledgement beside a denied free-list reading"
    );
    assert_eq!(
        statements.freelist.load(Ordering::Relaxed),
        freelist,
        "the acknowledgement reads no free-list count"
    );
    assert_eq!(
        (hooked.acked(&name), second.acked(&name)),
        (Ok(at(BASE + 2)), Ok(at(BASE + 2))),
        "the second acknowledgement moved the cursor to B + 2, read on both handles"
    );
    let stood = i64::try_from(BASE + 2).expect("fits");
    assert_eq!(
        stored_rows(&dir),
        (vec![(b"producer".to_vec(), stood, stood)], Vec::new()),
        "the stored cursor stands at B + 2 and the second acknowledgement deleted the last delivery row"
    );
    assert_eq!(
        hooked.append(&name, &arrival("b")),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            "check the log's room failed with code 23"
        )),
        "a denied free-list reading at the budget"
    );
    assert_eq!(
        statements.freelist.load(Ordering::Relaxed),
        freelist + 1,
        "the append reached the free-list reading"
    );
    assert_eq!(
        hooked.last(&name),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            "the spool handle closed after an engine error"
        )),
        "the failed reading closed the handle"
    );
    assert_eq!(second.last(&name), Ok(at(BASE + 2)), "no position issued");
    drop((hooked, second, sparse));
    case.remove();
}

/// Acknowledgements move the deleted deliveries' pages to the free list, so the used pages fall under the
/// budget while the page count stays.
#[test]
fn a_drained_spool_appends_again() {
    let mut case = case("drained");
    let (_, mut handle) = small_pages(&mut case);
    let name = source("producer");
    handle.budget = pragma(&handle, "page_count") + 16;
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let filled = |key: &str| {
        let key = DeliveryKey::new(key).expect("a valid key");
        Arrival::new(key, kind.clone(), Vec::new(), vec![7; 4 * 508])
    };
    let (refused, answer) = (1..=16)
        .map(|count| (count, handle.append(&name, &filled(&format!("k{count}")))))
        .find(|(_, answer)| answer.is_err())
        .expect("an append is refused within 16 appends");
    assert_eq!(answer, file_full(), "the refusal");
    let pages = pragma(&handle, "page_count");
    assert!(
        pages - pragma(&handle, "freelist_count") >= handle.budget,
        "the used pages stand at the budget"
    );
    for through in 1..refused {
        handle
            .ack(&name, at(BASE + through))
            .expect("an acknowledgement");
    }
    assert!(
        pragma(&handle, "freelist_count") > 0,
        "the acknowledgements freed pages"
    );
    let budget = handle.budget;
    assert!(
        pages - pragma(&handle, "freelist_count") < budget,
        "the used pages stand under the budget that refused"
    );
    assert_eq!(
        handle.append(&name, &filled("again")),
        Ok(at(BASE + refused)),
        "an append after the acknowledgements, at the budget that refused"
    );
    assert_eq!(
        pragma(&handle, "page_count"),
        pages,
        "the page count stands where it stood at the refusal"
    );
    let used = pages - pragma(&handle, "freelist_count");
    assert!(
        pages >= used + 4,
        "the free list holds an append's four pages"
    );
    handle.budget = used;
    assert_eq!(
        handle.append(&name, &filled("more")),
        file_full(),
        "an append at a budget of the used pages beside a nonempty free list"
    );
    assert_eq!(
        (handle.last(&name), pragma(&handle, "page_count")),
        (Ok(at(BASE + refused)), pages),
        "the refusal issues no position and keeps the page count"
    );
    handle.budget = used + 1;
    assert_eq!(
        handle.append(&name, &filled("more")),
        Ok(at(BASE + refused + 1)),
        "an append one used page under the budget"
    );
    assert_eq!(
        pragma(&handle, "page_count"),
        pages,
        "the page count stands where it stood at the refusal"
    );
    drop(handle);
    case.remove();
}

/// `IntakeSpool::open` preserves read access at page counts where `append` returns `FILE_FULL`, and
/// `ack` still releases the stored delivery.
#[test]
fn a_file_between_the_two_cutoffs_opens_and_drains() {
    let full = file_full();
    for pages in [4_194_305, APPEND_CUTOFF + 1, ACK_CUTOFF, ACK_CUTOFF + 1] {
        let mut case = case("between-cutoffs");
        let (dir, handle) = small_pages(&mut case);
        let (name, peer) = (source("producer"), source("peer"));
        handle.append(&name, &arrival("a")).expect("append");
        handle.append(&peer, &arrival("p")).expect("append");
        handle.append(&peer, &arrival("q")).expect("append");
        drop(handle);
        let sparse = grow(&dir.join(FILE_NAME), pages);
        let mut handle = IntakeSpool::open(&dir).expect("the file opens");
        assert_eq!(
            pragma(&handle, "page_count"),
            u64::from(pages),
            "the engine reads the planted count"
        );
        let batch = handle.read(&name, Position::START, 4).expect("read");
        assert_eq!(
            batch.arrivals(),
            [arrival("a")],
            "the stored delivery at {pages} pages"
        );
        assert_eq!(
            handle.append(&name, &arrival("b")),
            full,
            "an append at {pages} pages"
        );
        assert_eq!(
            handle.last(&name),
            Ok(at(BASE + 1)),
            "no position issued at {pages} pages"
        );
        let charge = u64::from(pages).min(255_852_544) + 8_192;
        assert_eq!(
            log_frames(&dir.join(FILE_NAME), 512).unwrap_or(0),
            0,
            "the log holds no frame at {pages} pages"
        );
        handle.frames = charge - 1;
        assert_eq!(
            handle.ack(&name, at(BASE + 1)),
            Err(tod_core::port_error::PortError::new(
                PortErrorKind::Unavailable,
                super::LOG_FULL
            )),
            "an acknowledgement beside a frame bound one frame under its charge at {pages} pages"
        );
        assert_eq!(
            (handle.acked(&name), handle.last(&name)),
            (Ok(at(BASE)), Ok(at(BASE + 1))),
            "the refused acknowledgement moved no position at {pages} pages"
        );
        let batch = handle.read(&name, Position::START, 4).expect("read");
        assert_eq!(
            batch.arrivals(),
            [arrival("a")],
            "the delivery stays pending at {pages} pages"
        );
        handle.frames = charge;
        assert_eq!(
            handle.ack(&name, at(BASE + 1)),
            Ok(()),
            "an advancing acknowledgement at {pages} pages"
        );
        handle.frames = super::MAX_FRAMES;
        let batch = handle.read(&name, Position::START, 4).expect("read");
        assert_eq!(
            batch.arrivals(),
            [],
            "the delivery is released at {pages} pages"
        );
        let batch = handle.read(&peer, Position::START, 4).expect("read");
        assert_eq!(
            batch.arrivals(),
            [arrival("p"), arrival("q")],
            "the other source's deliveries stay stored at {pages} pages"
        );
        assert!(
            pragma(&handle, "page_count") >= u64::from(pages),
            "the page count stands at {pages} or above"
        );
        assert_eq!(
            pragma(&handle, "freelist_count"),
            0,
            "the free list at {pages} pages"
        );
        drop(handle);
        let handle = IntakeSpool::open(&dir).expect("the file opens again");
        assert_eq!(
            handle.acked(&name),
            Ok(at(BASE + 1)),
            "the acknowledged position stands at {pages} pages"
        );
        assert_eq!(
            handle.append(&name, &arrival("b")),
            full,
            "an append after the new open at {pages} pages"
        );
        assert_eq!(
            handle.ack(&peer, at(BASE + 2)),
            Ok(()),
            "one acknowledgement of the other source's two deliveries at {pages} pages"
        );
        let batch = handle.read(&peer, Position::START, 4).expect("read");
        assert_eq!(
            batch.arrivals(),
            [],
            "the other source's deliveries are released at {pages} pages"
        );
        drop((handle, sparse));
        let left = std::fs::metadata(dir.join(FILE_NAME)).expect("the main file stands");
        assert_eq!(
            left.len(),
            0,
            "the guard cut the main file to no length at {pages} pages"
        );
        case.remove();
    }
}

#[test]
fn an_acknowledgement_of_the_largest_deliveries_writes_fewer_frames_than_its_charge() {
    let mut case = case("largest-ack");
    let (dir, handle) = small_pages(&mut case);
    assert_eq!(
        pragma(&handle, "secure_delete"),
        0,
        "the bound of 244 frames rests on secure delete being off"
    );
    let name = source("producer");
    let subject = SubjectId::mint(Timestamp::from_millis(NOW), 7).expect("a subject");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    for key in ["w", "x", "y", "z"] {
        let key = DeliveryKey::new(key).expect("a valid key");
        let subjects = vec![subject; MAX_SUBJECTS];
        let largest = Arrival::new(key, kind.clone(), subjects, vec![7; MAX_BODY_LEN]);
        handle
            .append(&name, &largest)
            .expect("an append at both size bounds");
    }
    let truncated: (i64, i64, i64) = handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .expect("truncate the log");
    assert_eq!(truncated, (0, 0, 0), "the log is truncated");
    let positions: Vec<i64> = (1..=4)
        .map(|offset| i64::try_from(BASE + offset).expect("fits"))
        .collect();
    assert_eq!(
        stored_rows(&dir).1,
        positions,
        "the four deliveries stand before the acknowledgement"
    );
    handle
        .ack(&name, at(BASE + 4))
        .expect("the acknowledgement of the four deliveries");
    let frames = log_frames(&dir.join(FILE_NAME), 512).expect("the log stands");
    assert!(
        frames <= 4 * 244,
        "the acknowledgement left {frames} frames in the log"
    );
    let last = i64::try_from(BASE + 4).expect("fits");
    assert_eq!(
        stored_rows(&dir),
        (vec![(b"producer".to_vec(), last, last)], Vec::new()),
        "the acknowledgement moved the cursor to the fourth position and deleted the four deliveries"
    );
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [],
        "the acknowledgement released the four"
    );
    assert!(
        pragma(&handle, "freelist_count") >= 4 * 4_000,
        "the acknowledgement freed the deliveries' overflow pages"
    );
    drop(handle);
    case.remove();
}

#[test]
fn the_hook_counts_a_checkpoint_that_names_no_mode() {
    let mut case = case("bare-checkpoint");
    let (dir, created) = small_pages(&mut case);
    drop(created);
    let (hooked, statements) = counted(&dir, Duration::from_millis(20));
    assert_eq!(
        pragma(&hooked, "main.WAL_CHECKPOINT"),
        0,
        "a checkpoint that names no mode, its name in capitals"
    );
    assert_eq!(
        statements.other.load(Ordering::Relaxed),
        1,
        "the hook counts the checkpoint in its other mode"
    );
    drop(hooked);
    case.remove();
}

#[test]
fn a_peer_commit_before_the_write_lock_meets_the_budget_under_it() {
    let mut case = case("peer-commit");
    let (dir, peer) = small_pages(&mut case);
    let name = source("producer");
    peer.append(&name, &arrival("a")).expect("append");
    let peer = Arc::new(peer);
    let (mut hooked, statements) = counted(&dir, Duration::from_millis(20));
    let key = DeliveryKey::new("page").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let page = Arrival::new(key, kind, Vec::new(), vec![7; 520]);
    let answers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let commit = |at_begin: u64| {
        let (peer, answers) = (Arc::clone(&peer), Arc::clone(&answers));
        let (name, page) = (name.clone(), page.clone());
        statements.on_begin(at_begin, move || {
            let answer = peer.append(&name, &page);
            answers.lock().expect("the answers' lock").push(answer);
        });
    };
    let used = |peer: &IntakeSpool| pragma(peer, "page_count") - pragma(peer, "freelist_count");
    let seen = || {
        (
            statements.begins.load(Ordering::Relaxed),
            statements.counts(),
            statements.writes.load(Ordering::Relaxed),
        )
    };
    hooked.budget = used(&peer) + 1;
    commit(1);
    assert_eq!(
        hooked.append(&name, &arrival("b")),
        file_full(),
        "the append meets the peer's page under its write lock"
    );
    assert_eq!(
        *answers.lock().expect("the answers' lock"),
        [Ok(at(BASE + 2))],
        "the peer's append committed at the append's BEGIN"
    );
    assert_eq!(
        seen(),
        (1, [0, 0, 0], 0),
        "the refused append: one BEGIN, no checkpoint statement and no write statement"
    );
    assert_eq!(
        hooked.last(&name),
        Ok(at(BASE + 2)),
        "the peer's position is the last"
    );
    hooked.budget = used(&peer) + 1;
    full_log(&mut hooked, 2 * super::GROWTH);
    commit(3);
    assert_eq!(
        hooked.append(&name, &arrival("c")),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            super::LOG_FULL
        )),
        "the retry behind the truncation meets the peer's page and answers LOG_FULL"
    );
    assert_eq!(
        *answers.lock().expect("the answers' lock"),
        [Ok(at(BASE + 2)), Ok(at(BASE + 3))],
        "the peer's append committed at the retry's BEGIN"
    );
    assert_eq!(
        seen(),
        (3, [0, 0, 1], 0),
        "two more BEGINs around one truncating checkpoint, three in all, and no write statement"
    );
    assert_eq!(
        hooked.last(&name),
        Ok(at(BASE + 3)),
        "the peer's position is the last"
    );
    hooked.frames = super::MAX_FRAMES;
    assert_eq!(
        hooked.append(&name, &arrival("c")),
        file_full(),
        "a fresh append at the budget"
    );
    assert_eq!(
        seen(),
        (4, [0, 0, 1], 0),
        "the fresh append: one more BEGIN, four in all, and no further checkpoint statement"
    );
    hooked.budget = super::BUDGET;
    full_log(&mut hooked, 2 * super::GROWTH);
    let edit = other(&dir, Duration::from_secs(5));
    let stored = name.clone();
    statements.on_begin(6, move || {
        edit.execute(
            "UPDATE source SET acked = 1 WHERE name = ?1",
            [stored.as_str().as_bytes()],
        )
        .expect("store an acknowledged position under the base");
    });
    let closed = |detail| {
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            detail,
        ))
    };
    assert_eq!(
        hooked.append(&name, &arrival("c")),
        closed("the source's stored deliveries are damaged"),
        "the retry behind the truncation meets a damaged source and answers damage"
    );
    assert_eq!(
        seen(),
        (6, [0, 0, 2], 0),
        "two more BEGINs around one more truncating checkpoint, six in all, and no write statement"
    );
    assert_eq!(
        hooked.last(&name),
        closed("the spool handle closed after an engine error"),
        "the retry's damage closed the handle"
    );
    drop((hooked, peer));
    case.remove();
}

#[test]
fn file_full_answers_ahead_of_a_failed_read_of_the_logs_metadata() {
    let mut case = case("full-before-metadata");
    let (dir, created) = small_pages(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    let unreadable = case.path().join("n".repeat(256));
    let error = std::fs::symlink_metadata(super::sidecar(&unreadable, "-wal"))
        .expect_err("the name is too long to read");
    assert!(
        !matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
        "the fixture's error is of another kind: {error:?}"
    );
    FAIL_METADATA.set(Some(super::sidecar(&unreadable, "-wal")));
    let pages = pragma(&created, "page_count");
    let rows = [
        ("used pages", pages, super::MAX_FRAMES),
        ("page count", super::BUDGET, pages + 2 * super::GROWTH - 1),
    ];
    for (cause, budget, frames) in rows {
        let (mut hooked, statements) = counted(&dir, Duration::from_millis(20));
        (hooked.path, hooked.budget, hooked.frames) = (unreadable.clone(), budget, frames);
        assert_eq!(
            hooked.append(&name, &arrival("b")),
            file_full(),
            "the {cause} answer FILE_FULL ahead of the log's metadata"
        );
        assert_eq!(
            (
                statements.begins.load(Ordering::Relaxed),
                statements.counts()
            ),
            (1, [0, 0, 0]),
            "the {cause}: one BEGIN and no checkpoint statement"
        );
        assert_eq!(
            hooked.last(&name),
            Ok(at(BASE + 1)),
            "the {cause}: the handle answers and no position issued"
        );
        drop(hooked);
    }
    let (mut hooked, _) = counted(&dir, Duration::from_millis(20));
    hooked.path = unreadable;
    let failed = hooked
        .append(&name, &arrival("b"))
        .expect_err("the log's metadata cannot be read");
    assert_eq!(
        failed.kind(),
        PortErrorKind::Unavailable,
        "the control: the append fails at the log's metadata"
    );
    assert!(
        failed.detail().contains("read the spool's metadata"),
        "the control's step: {failed:?}"
    );
    assert_eq!(
        hooked.last(&name),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            "the spool handle closed after an engine error"
        )),
        "the control closes the handle"
    );
    drop(hooked);
    let shadow = case.path().join("shadow");
    let link = case.file(super::sidecar(&shadow, "-wal"));
    std::os::unix::fs::symlink("t".repeat(600), link)
        .expect("lay a log name whose header cannot be opened");
    for (budget, refused) in [(pages, true), (super::BUDGET, false)] {
        let (mut hooked, statements) = counted(&dir, Duration::from_millis(20));
        (hooked.path, hooked.budget) = (shadow.clone(), budget);
        hooked.frames = pages + 2 * super::GROWTH;
        let answer = hooked.append(&name, &arrival("b"));
        if refused {
            assert_eq!(
                answer,
                file_full(),
                "the used pages answer FILE_FULL ahead of the log's header"
            );
            assert_eq!(
                (
                    statements.begins.load(Ordering::Relaxed),
                    statements.counts()
                ),
                (1, [0, 0, 0]),
                "the used pages ahead of the header: one BEGIN and no checkpoint statement"
            );
            assert_eq!(
                hooked.last(&name),
                Ok(at(BASE + 1)),
                "the handle answers after FILE_FULL"
            );
        } else {
            let failed = answer.expect_err("the log's header cannot be read");
            assert_eq!(
                (failed.kind(), failed.detail().starts_with(super::HEADER)),
                (PortErrorKind::Unavailable, true),
                "the control: the append fails at the log's header: {failed:?}"
            );
            assert_eq!(
                hooked.last(&name),
                Err(tod_core::port_error::PortError::new(
                    PortErrorKind::Unavailable,
                    "the spool handle closed after an engine error"
                )),
                "the header's control closes the handle"
            );
        }
        drop(hooked);
    }
    assert_eq!(created.last(&name), Ok(at(BASE + 1)), "no position issued");
    drop(created);
    case.remove();
}

#[test]
fn a_free_list_count_at_or_above_the_page_count_is_damage() {
    use std::os::unix::fs::FileExt;
    let mut case = case("impossible-free-list");
    let (dir, handle) = small_pages(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let pages: u32 = 4_194_304;
    let sparse = grow(&dir.join(FILE_NAME), pages);
    let damage = Err(tod_core::port_error::PortError::new(
        PortErrorKind::Unavailable,
        "check the log's room failed with code 11",
    ));
    let rows = [
        (0, file_full()),
        (pages - 4, damage.clone()),
        (pages - 1, damage.clone()),
        (pages, damage.clone()),
        (pages + 1, damage.clone()),
        (0x8000_0000, damage.clone()),
        (u32::MAX, damage),
    ];
    for (free, answer) in rows {
        sparse
            .0
            .write_all_at(&free.to_be_bytes(), 36)
            .expect("write the header's free-list count");
        let handle = IntakeSpool::open(&dir).expect("the file opens");
        assert_eq!(
            handle.append(&name, &arrival("b")),
            answer,
            "an append at {pages} pages beside a free-list count of {free}"
        );
        let state = if free == 0 {
            Ok(at(BASE + 1))
        } else {
            Err(tod_core::port_error::PortError::new(
                PortErrorKind::Unavailable,
                "the spool handle closed after an engine error",
            ))
        };
        assert_eq!(
            handle.last(&name),
            state,
            "the handle beside a free-list count of {free}"
        );
        drop(handle);
        let reader = IntakeSpool::open(&dir).expect("the file opens again");
        assert_eq!(
            reader.last(&name),
            Ok(at(BASE + 1)),
            "no position issued beside a free-list count of {free}"
        );
        drop(reader);
    }
    drop(sparse);
    case.remove();
}

#[test]
fn the_capped_charge_holds_on_a_plain_file_with_one_row_a_position() {
    let pages = ACK_CUTOFF;
    assert_ne!(
        (pages - 2) % 103,
        0,
        "the planted page count is no pointer-map page of a file with 512-byte pages"
    );
    let capped = 255_852_544 + 8_192;
    let log_full = Err(tod_core::port_error::PortError::new(
        PortErrorKind::Unavailable,
        super::LOG_FULL,
    ));
    let rows: [(&str, &str, &str, &str, u64); 5] = [
        (
            "secure delete",
            "",
            "PRAGMA secure_delete = 1",
            "secure_delete",
            1,
        ),
        (
            "auto-vacuum",
            "PRAGMA auto_vacuum = FULL",
            "",
            "auto_vacuum",
            1,
        ),
        (
            "incremental auto-vacuum",
            "PRAGMA auto_vacuum = INCREMENTAL",
            "",
            "auto_vacuum",
            2,
        ),
        (
            "fast secure delete",
            "",
            "PRAGMA secure_delete = FAST",
            "secure_delete",
            2,
        ),
        ("a repeated row", "", "", "auto_vacuum", 0),
    ];
    for (row, before, after, setting, value) in rows {
        let mut case = case("capped-charge");
        let dir = unlaid(&mut case);
        let connection = connect(&dir.join(FILE_NAME)).expect("connect");
        connection
            .execute_batch(&format!("PRAGMA page_size = 512; {before}"))
            .expect("set the page size");
        let base = i64::try_from(BASE).expect("fits");
        let handle =
            IntakeSpool::lay(connection, &dir, base, &File::sync_all, None, None).expect("lay");
        let name = source("producer");
        handle.append(&name, &arrival("a")).expect("append");
        drop(handle);
        if row == "a repeated row" {
            let raw = other(&dir, Duration::from_secs(5));
            raw.execute_batch(
                "DROP INDEX delivery_position; INSERT INTO delivery SELECT * FROM delivery;
                 CREATE INDEX delivery_position ON delivery (source, position);",
            )
            .expect("repeat the delivery's row");
            drop(raw);
            layout_text(&dir);
        }
        let sparse = grow(&dir.join(FILE_NAME), pages);
        let mut handle = IntakeSpool::open(&dir).expect("the file opens");
        assert_eq!(
            pragma(&handle, "page_count"),
            u64::from(pages),
            "{row}: the engine reads the planted count"
        );
        if !after.is_empty() {
            handle
                .lock()
                .as_ref()
                .expect("a live connection")
                .execute_batch(after)
                .expect("set the pragma");
        }
        assert_eq!(
            pragma(&handle, setting),
            value,
            "{row}: the handle's connection reads {setting}"
        );
        if row == "fast secure delete" {
            handle.frames = capped - 1;
            assert_eq!(
                handle.ack(&name, at(BASE + 1)),
                log_full,
                "{row}: a frame bound one frame under the capped charge"
            );
        }
        handle.frames = capped;
        let answer = handle.ack(&name, at(BASE + 1));
        if row == "a repeated row" {
            assert_eq!(
                answer,
                Err(tod_core::port_error::PortError::new(
                    PortErrorKind::Unavailable,
                    "the source's stored deliveries are damaged"
                )),
                "{row}: more covered rows than positions is damage"
            );
            assert_eq!(
                handle.acked(&name),
                Err(tod_core::port_error::PortError::new(
                    PortErrorKind::Unavailable,
                    "the spool handle closed after an engine error"
                )),
                "{row}: the next call on the handle answers a closed handle"
            );
            assert!(
                handle.lock().is_none(),
                "{row}: the damage closed the handle"
            );
            drop(handle);
            let read = other(&dir, Duration::from_secs(5));
            let rows: (i64, i64) = read
                .query_row(
                    "SELECT (SELECT acked FROM source), (SELECT count(*) FROM delivery)",
                    [],
                    |found| Ok((found.get(0)?, found.get(1)?)),
                )
                .expect("read the rows");
            assert_eq!(rows, (base, 2), "{row}: the cursor and both rows stand");
            drop(read);
        } else if row == "fast secure delete" {
            assert_eq!(
                answer,
                Ok(()),
                "{row}: the acknowledgement takes the capped charge"
            );
            assert_eq!(
                handle.acked(&name),
                Ok(at(BASE + 1)),
                "{row}: the cursor moved"
            );
            drop(handle);
        } else {
            assert_eq!(
                answer, log_full,
                "{row}: the acknowledgement takes the page count's charge"
            );
            assert_eq!(
                handle.acked(&name),
                Ok(at(BASE)),
                "{row}: the cursor stands"
            );
            let charge = u64::from(pages) + 8_192;
            handle.frames = charge - 1;
            assert_eq!(
                handle.ack(&name, at(BASE + 1)),
                log_full,
                "{row}: a frame bound one frame under the page count's charge"
            );
            handle.frames = charge;
            assert_eq!(
                handle.ack(&name, at(BASE + 1)),
                Ok(()),
                "{row}: the acknowledgement passes at the page count's charge"
            );
            assert_eq!(
                handle.acked(&name),
                Ok(at(BASE + 1)),
                "{row}: the cursor moved"
            );
            drop(handle);
        }
        drop(sparse);
        case.remove();
    }
}

#[test]
fn a_large_auto_vacuum_file_acknowledges_its_next_delivery() {
    for mode in ["FULL", "INCREMENTAL"] {
        let mut case = case("vacuum-drain");
        let dir = unlaid(&mut case);
        let path = dir.join(FILE_NAME);
        let db = connect(&path).expect("connect");
        db.execute_batch(&format!(
            "PRAGMA page_size = 512; PRAGMA auto_vacuum = {mode}"
        ))
        .expect("set the file format");
        let handle = IntakeSpool::lay(
            db,
            &dir,
            BASE.try_into().unwrap(),
            &File::sync_all,
            None,
            None,
        )
        .expect("lay");
        let name = source("producer");
        let delivery = arrival("a");
        let position = handle.append(&name, &delivery).expect("append");
        drop(handle);
        let sparse = grow(&path, ACK_CUTOFF + 1);
        let mut handle = IntakeSpool::open(&dir).expect("open");
        assert_eq!(
            pragma(&handle, "auto_vacuum"),
            if mode == "FULL" { 1 } else { 2 }
        );
        assert_eq!(pragma(&handle, "page_count"), u64::from(ACK_CUTOFF + 1));
        assert_eq!(log_frames(&path, 512).unwrap_or(0), 0);
        assert_eq!(
            handle.read(&name, Position::START, 1).unwrap().arrivals(),
            [delivery]
        );
        let frames = handle.frames;
        handle.frames = 255_852_544 + 8_192 - 1;
        assert_eq!(
            handle.ack(&name, position).unwrap_err().detail(),
            super::LOG_FULL
        );
        assert_eq!(handle.acked(&name), Ok(at(BASE)));
        handle.frames = frames;
        assert_eq!(
            handle.ack(&name, position),
            Ok(()),
            "{mode}: drain one delivery"
        );
        drop(handle);
        let handle = IntakeSpool::open(&dir).expect("reopen");
        assert_eq!(handle.acked(&name), Ok(position));
        assert!(
            handle
                .read(&name, Position::START, 1)
                .unwrap()
                .arrivals()
                .is_empty()
        );
        drop((handle, sparse));
        case.remove();
        if mode == "FULL" {
            full_vacuum_relocation();
        }
    }
}

/// Under full auto-vacuum, committing one acknowledgement relocates live pages into the prepared free slots.
/// The spool frees the slots under incremental vacuum. After dropping `handle`, the test sets the header's
/// mode word to full through `sparse.0`.
fn full_vacuum_relocation() {
    use std::os::unix::fs::FileExt;
    let mut case = case("vacuum-relocation");
    let dir = unlaid(&mut case);
    let path = dir.join(FILE_NAME);
    let db = connect(&path).expect("connect");
    db.execute_batch("PRAGMA page_size = 512; PRAGMA auto_vacuum = INCREMENTAL")
        .expect("set the file format");
    let handle = IntakeSpool::lay(
        db,
        &dir,
        BASE.try_into().unwrap(),
        &File::sync_all,
        None,
        None,
    )
    .expect("lay");
    let (name, filler) = (source("producer"), source("filler"));
    let position = handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let sparse = grow(&path, ACK_CUTOFF + 1);
    let mut handle = IntakeSpool::open(&dir).expect("open");
    // Raising `budget` and `frames` admits both deliveries after `grow` takes the page count above
    // `ACK_CUTOFF`. The second delivery keeps live pages beyond the slots freed by acknowledging the first.
    (handle.budget, handle.frames) = (u64::MAX, u64::MAX);
    let large = |key: &str| {
        let key = DeliveryKey::new(key).expect("a valid key");
        let kind = EventKind::new("failure-bundle").expect("a valid kind");
        Arrival::new(key, kind, Vec::new(), vec![7; 60_000])
    };
    let freed = handle.append(&filler, &large("x")).expect("append");
    handle.append(&filler, &large("y")).expect("append");
    assert_eq!(
        handle.ack(&filler, freed),
        Ok(()),
        "release the first large delivery under incremental vacuum"
    );
    let free = pragma(&handle, "freelist_count");
    assert!(free >= 100, "the release left {free} free pages at rest");
    drop(handle);
    sparse
        .0
        .write_all_at(&[0; 4], 64)
        .expect("set the header's vacuum mode to full");
    let mut handle = IntakeSpool::open(&dir).expect("open");
    let pages = pragma(&handle, "page_count");
    assert_eq!(
        (
            pragma(&handle, "auto_vacuum"),
            pragma(&handle, "freelist_count")
        ),
        (1, free),
        "full vacuum beside the free pages at rest"
    );
    assert!(
        pages > u64::from(ACK_CUTOFF) + free,
        "the file stands past the cutoff by more than its free pages: {pages}"
    );
    assert_eq!(log_frames(&path, 512).unwrap_or(0), 0);
    let frames = handle.frames;
    handle.frames = 255_852_544 + 8_192 - 1;
    assert_eq!(
        handle.ack(&name, position).unwrap_err().detail(),
        super::LOG_FULL
    );
    assert_eq!(
        (handle.acked(&name), pragma(&handle, "freelist_count")),
        (Ok(at(BASE)), free),
        "the refused acknowledgement moved no position and no page"
    );
    handle.frames = 255_852_544 + 8_192;
    assert_eq!(
        handle.ack(&name, position),
        Ok(()),
        "drain one delivery beside {free} free pages at rest"
    );
    handle.frames = frames;
    let written = log_frames(&path, 512).expect("the log stands");
    assert_eq!(
        pragma(&handle, "freelist_count"),
        0,
        "the commit emptied the free list"
    );
    assert!(
        pragma(&handle, "page_count") <= pages - free,
        "the commit cut the file by its {free} free pages or more"
    );
    assert!(
        written > free,
        "the commit wrote a live page into each free slot: {written} frames beside {free} free pages"
    );
    assert!(
        written <= 8 * free,
        "the commit left {written} frames in the log; the charge counts 8 frames for each of the {free} free pages"
    );
    drop(handle);
    let handle = IntakeSpool::open(&dir).expect("reopen");
    assert_eq!(handle.acked(&name), Ok(position));
    assert!(
        handle
            .read(&name, Position::START, 1)
            .unwrap()
            .arrivals()
            .is_empty()
    );
    assert_eq!(
        handle.read(&filler, Position::START, 4).unwrap().arrivals(),
        [large("y")],
        "the moved delivery reads back"
    );
    drop((handle, sparse));
    case.remove();
}

/// Past `ACK_CUTOFF` pages a file with auto-vacuum takes the derived charge 44,739,243 + 8 * (f + (n + 1) * 8,192)
/// for an acknowledgement of n deliveries, with f the free-list count under full vacuum and 0 under incremental
/// vacuum. Both files retain free pages, so `f = 0` under incremental vacuum distinguishes the charge from the
/// actual free-list count.
#[test]
fn a_large_auto_vacuum_file_reserves_the_derived_charge_above_its_floor() {
    use std::os::unix::fs::FileExt;
    const FLOOR: u64 = 255_852_544;
    const FENCED: u64 = 3_222;
    const LIMIT: u64 = 3_412;
    let cutoff = u64::from(ACK_CUTOFF);
    assert_eq!(derived(0, FENCED), 255_961_771);
    assert!(derived(0, LIMIT - 1) <= cutoff && cutoff < derived(0, LIMIT));
    let log_full = Err(tod_core::port_error::PortError::new(
        PortErrorKind::Unavailable,
        super::LOG_FULL,
    ));
    let large = |key: &str| {
        let key = DeliveryKey::new(key).expect("a valid key");
        let kind = EventKind::new("failure-bundle").expect("a valid kind");
        Arrival::new(key, kind, Vec::new(), vec![7; 60_000])
    };
    let (fenced, wide, limit) = (source("fenced"), source("wide"), source("limit"));
    let filler = source("filler");
    for mode in ["FULL", "INCREMENTAL"] {
        let mut case = case("derived-charge");
        let dir = unlaid(&mut case);
        let path = dir.join(FILE_NAME);
        let db = connect(&path).expect("connect");
        db.execute_batch("PRAGMA page_size = 512; PRAGMA auto_vacuum = INCREMENTAL")
            .expect("set the file format");
        let base = BASE.try_into().unwrap();
        drop(IntakeSpool::lay(db, &dir, base, &File::sync_all, None, None).expect("lay"));
        let sparse = grow(&path, ACK_CUTOFF + 1);
        let mut handle = IntakeSpool::open(&dir).expect("open");
        (handle.budget, handle.frames) = (u64::MAX, u64::MAX);
        handle
            .lock()
            .as_ref()
            .expect("a live connection")
            .execute_batch("PRAGMA synchronous = OFF")
            .expect("turn the sync of the plant's appends off");
        for (name, count) in [(&fenced, FENCED), (&wide, LIMIT), (&limit, LIMIT)] {
            for _ in 0..count {
                handle.append(name, &arrival("a")).expect("append");
            }
            assert_eq!(handle.last(name), Ok(at(BASE + count)));
        }
        let freed = handle.append(&filler, &large("x")).expect("append");
        handle.append(&filler, &large("y")).expect("append");
        assert_eq!(handle.ack(&filler, freed), Ok(()));
        let free = pragma(&handle, "freelist_count");
        assert!(free >= 100, "the release left {free} free pages at rest");
        drop(handle);
        if mode == "FULL" {
            sparse
                .0
                .write_all_at(&[0; 4], 64)
                .expect("set the header's vacuum mode to full");
        }
        let mut handle = IntakeSpool::open(&dir).expect("open");
        let (vacuum, counted) = if mode == "FULL" { (1, free) } else { (2, 0) };
        assert_eq!(
            (
                pragma(&handle, "auto_vacuum"),
                pragma(&handle, "freelist_count"),
                log_frames(&path, 512).unwrap_or(0)
            ),
            (vacuum, free, 0),
            "{mode}: the vacuum mode and the free pages at rest, beside an empty log"
        );
        let (charge, pages) = (derived(counted, FENCED), pragma(&handle, "page_count"));
        assert!(
            FLOOR < charge && charge < pages,
            "{mode}: the derived charge {charge} stands above its floor and under the {pages} pages"
        );
        handle.frames = charge + 8_192 - 1;
        assert_eq!(
            handle.ack(&fenced, at(BASE + FENCED)),
            log_full,
            "{mode}: one frame under the derived charge of {FENCED} deliveries beside {counted} counted free pages"
        );
        assert_eq!(
            (handle.acked(&fenced), pragma(&handle, "freelist_count")),
            (Ok(at(BASE)), free),
            "{mode}: the refused acknowledgement moved no position and no page"
        );
        handle.frames = charge + 8_192;
        assert_eq!(
            handle.ack(&fenced, at(BASE + FENCED)),
            Ok(()),
            "{mode}: at the derived charge of {FENCED} deliveries beside {counted} counted free pages"
        );
        assert_eq!(handle.acked(&fenced), Ok(at(BASE + FENCED)));
        drop(handle);
        let handle = IntakeSpool::open(&dir).expect("open");
        assert_eq!(
            (handle.frames, log_frames(&path, 512).unwrap_or(0)),
            (super::MAX_FRAMES, 0),
            "{mode}: the handle's own frame bound beside an empty log"
        );
        assert_eq!(
            handle.ack(&limit, at(BASE + LIMIT)),
            log_full,
            "{mode}: one acknowledgement of {LIMIT} deliveries beside an empty log"
        );
        assert_eq!(
            (handle.acked(&limit), log_frames(&path, 512).unwrap_or(0)),
            (Ok(at(BASE)), 0),
            "{mode}: the refusal moved no position and wrote no frame"
        );
        assert_eq!(
            handle.ack(&limit, at(BASE + LIMIT - 1)),
            Ok(()),
            "{mode}: one acknowledgement of one delivery fewer than {LIMIT}"
        );
        drop(handle);
        let mut handle = IntakeSpool::open(&dir).expect("open");
        let pages = pragma(&handle, "page_count");
        assert!(
            cutoff < pages && pages < derived(0, LIMIT),
            "{mode}: the derived charge of {LIMIT} deliveries stands above the {pages} pages, past the cutoff"
        );
        handle.frames = pages + 8_192 - 1;
        assert_eq!(
            handle.ack(&wide, at(BASE + LIMIT)),
            log_full,
            "{mode}: one frame under the page count's charge, which caps the derived charge of {LIMIT} deliveries"
        );
        assert_eq!(handle.acked(&wide), Ok(at(BASE)));
        handle.frames = pages + 8_192;
        assert_eq!(
            handle.ack(&wide, at(BASE + LIMIT)),
            Ok(()),
            "{mode}: at the page count's charge, which caps the derived charge of {LIMIT} deliveries"
        );
        drop(handle);
        let handle = IntakeSpool::open(&dir).expect("open");
        assert_eq!(
            (
                handle.acked(&fenced),
                handle.acked(&wide),
                handle.acked(&limit)
            ),
            (
                Ok(at(BASE + FENCED)),
                Ok(at(BASE + LIMIT)),
                Ok(at(BASE + LIMIT - 1))
            ),
            "{mode}: the three cursors stand behind a new open"
        );
        assert_eq!(
            handle.read(&limit, Position::START, 4).unwrap().arrivals(),
            [arrival("a")],
            "{mode}: the delivery past the acknowledged ones reads"
        );
        assert_eq!(
            handle.read(&filler, Position::START, 4).unwrap().arrivals(),
            [large("y")],
            "{mode}: the large delivery behind the freed pages reads back"
        );
        drop((handle, sparse));
        case.remove();
    }
    planted_free_list_limit();
}

fn derived(free: u64, covered: u64) -> u64 {
    44_739_243 + 8 * (free + (covered + 1) * 8_192)
}

fn planted_free_list_limit() {
    use std::os::unix::fs::FileExt;
    const LAST: u32 = 27_940_518;
    let cutoff = u64::from(ACK_CUTOFF);
    assert!(derived(u64::from(LAST), 1) <= cutoff && cutoff < derived(u64::from(LAST) + 1, 1));
    let fault = tod_core::port_error::PortError::new;
    let rows = [
        (
            "FULL",
            LAST + 1,
            Err(fault(PortErrorKind::Unavailable, super::LOG_FULL)),
            Ok(at(BASE)),
        ),
        (
            "FULL",
            LAST,
            Err(fault(
                PortErrorKind::OutcomeUnknown,
                "commit the write failed with code 11",
            )),
            Err(fault(
                PortErrorKind::Unavailable,
                "the spool handle closed after an engine error",
            )),
        ),
        ("INCREMENTAL", LAST + 1, Ok(()), Ok(at(BASE + 1))),
    ];
    for (mode, planted, answer, cursor) in rows {
        let mut case = case("free-list-limit");
        let dir = unlaid(&mut case);
        let path = dir.join(FILE_NAME);
        let db = connect(&path).expect("connect");
        db.execute_batch(&format!(
            "PRAGMA page_size = 512; PRAGMA auto_vacuum = {mode}"
        ))
        .expect("set the file format");
        let base = BASE.try_into().unwrap();
        let handle = IntakeSpool::lay(db, &dir, base, &File::sync_all, None, None).expect("lay");
        let name = source("producer");
        let position = handle.append(&name, &arrival("a")).expect("append");
        drop(handle);
        let sparse = grow(&path, ACK_CUTOFF + 1);
        sparse
            .0
            .write_all_at(&planted.to_be_bytes(), 36)
            .expect("write the header's free-list count");
        let handle = IntakeSpool::open(&dir).expect("open");
        assert_eq!(
            (
                pragma(&handle, "auto_vacuum"),
                pragma(&handle, "page_count"),
                pragma(&handle, "freelist_count"),
                handle.frames,
                log_frames(&path, 512).unwrap_or(0)
            ),
            (
                if mode == "FULL" { 1 } else { 2 },
                cutoff + 1,
                u64::from(planted),
                super::MAX_FRAMES,
                0
            ),
            "{mode}: the engine reads the planted counts, beside the handle's own frame bound and an empty log"
        );
        assert_eq!(
            handle.ack(&name, position),
            answer,
            "{mode}: an acknowledgement of one delivery beside a free-list count of {planted}"
        );
        assert_eq!(
            handle.acked(&name),
            cursor,
            "{mode}: the handle and its cursor behind the answer beside a free-list count of {planted}"
        );
        if planted > LAST && mode == "FULL" {
            assert_eq!(
                log_frames(&path, 512).unwrap_or(0),
                0,
                "{mode}: the refused acknowledgement wrote no frame"
            );
        }
        drop((handle, sparse));
        case.remove();
    }
}

#[test]
fn an_acknowledgement_runs_its_added_statements_only_above_the_constant() {
    let rows = [
        (255_852_544, vec!["BEGIN", "page_count"]),
        (
            255_852_545,
            vec!["BEGIN", "page_count", "auto_vacuum", "secure_delete"],
        ),
    ];
    let mut selects = Vec::new();
    for (pages, events) in rows {
        let mut case = case("added-statements");
        let (dir, handle) = small_pages(&mut case);
        let name = source("producer");
        handle.append(&name, &arrival("a")).expect("append");
        drop(handle);
        let sparse = grow(&dir.join(FILE_NAME), pages);
        let (hooked, statements) = counted(&dir, Duration::from_millis(20));
        assert_eq!(
            pragma(&hooked, "page_count"),
            u64::from(pages),
            "the engine reads the planted count"
        );
        statements.take();
        let before = statements.selects.load(Ordering::Relaxed);
        assert_eq!(
            hooked.ack(&name, at(BASE + 1)),
            Ok(()),
            "an advancing acknowledgement at {pages} pages"
        );
        assert_eq!(
            statements.take(),
            events,
            "the acknowledgement's BEGIN and pragma readings at {pages} pages"
        );
        selects.push(statements.selects.load(Ordering::Relaxed) - before);
        drop((hooked, sparse));
        case.remove();
    }
    assert!(
        selects[0] < selects[1],
        "the count of covered rows adds a SELECT above 255,852,544 pages alone: {selects:?}"
    );
}

#[test]
fn at_the_budget_damage_and_exhausted_answer_ahead_of_file_full() {
    let mut case = case("budget-order");
    let (dir, created) = spool(&mut case);
    let pages = pragma(&created, "page_count");
    drop(created);
    let (name, done, broken) = (source("producer"), source("done"), source("broken"));
    let top = i64::try_from(BASE + (1 << 20)).expect("fits");
    let edit = other(&dir, Duration::from_secs(5));
    edit.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2), (?3, ?2, 1)",
        params![done.as_str().as_bytes(), top, broken.as_str().as_bytes()],
    )
    .expect("store an exhausted source and a damaged one");
    drop(edit);
    let answer = |kind, detail| Err(tod_core::port_error::PortError::new(kind, detail));
    let rows = [
        ("used pages", pages, super::MAX_FRAMES),
        ("page count", super::BUDGET, pages + 2 * super::GROWTH - 1),
    ];
    for (cause, budget, frames) in rows {
        let mut handle = IntakeSpool::open(&dir).expect("open");
        (handle.budget, handle.frames) = (budget, frames);
        assert_eq!(
            handle.append(&name, &arrival("a")),
            file_full(),
            "the {cause}: a source with positions left answers FILE_FULL"
        );
        assert_eq!(
            handle.append(&broken, &arrival("a")),
            answer(
                PortErrorKind::Unavailable,
                "the source's stored deliveries are damaged"
            ),
            "the {cause}: a damaged source answers damage ahead of FILE_FULL"
        );
        assert_eq!(
            handle.last(&name),
            answer(
                PortErrorKind::Unavailable,
                "the spool handle closed after an engine error"
            ),
            "the {cause}: damage closed the handle"
        );
        drop(handle);
        let mut handle = IntakeSpool::open(&dir).expect("open");
        (handle.budget, handle.frames) = (budget, frames);
        assert_eq!(
            handle.append(&name, &arrival("a")),
            file_full(),
            "the {cause}: the second handle answers FILE_FULL for a source with positions left"
        );
        assert_eq!(
            handle.append(&done, &arrival("a")),
            answer(PortErrorKind::Refused, super::EXHAUSTED),
            "the {cause}: an exhausted source answers EXHAUSTED ahead of FILE_FULL"
        );
        assert_eq!(
            (handle.last(&done), handle.last(&name)),
            (Ok(at(BASE + (1 << 20))), Ok(at(BASE))),
            "the {cause}: the handle goes on and no position issued"
        );
        drop(handle);
    }
    case.remove();
}

#[test]
fn a_page_count_past_the_cutoff_refuses_an_append_under_the_budget() {
    use std::os::unix::fs::FileExt;
    for (pages, refused) in [(APPEND_CUTOFF, false), (APPEND_CUTOFF + 1, true)] {
        let mut case = case("past-cutoff");
        let (dir, handle) = small_pages(&mut case);
        let name = source("producer");
        handle.append(&name, &arrival("a")).expect("append");
        drop(handle);
        let sparse = grow(&dir.join(FILE_NAME), pages);
        sparse
            .0
            .write_all_at(&(pages - 4_194_303).to_be_bytes(), 36)
            .expect("write the header's free-list count");
        let second = IntakeSpool::open(&dir).expect("the file opens");
        let counts = (
            pragma(&second, "page_count"),
            pragma(&second, "freelist_count"),
        );
        assert_eq!(
            (counts.0, counts.0 - counts.1),
            (u64::from(pages), 4_194_303),
            "the used pages stand one under the budget at {pages} pages"
        );
        let (hooked, statements) = counted(&dir, Duration::from_millis(20));
        let before = stored_rows(&dir);
        let answer = hooked.append(&name, &arrival("b"));
        let read = statements.freelist.load(Ordering::Relaxed);
        let writes = statements.writes.load(Ordering::Relaxed);
        if refused {
            assert_eq!(
                (answer, read, statements.counts()),
                (file_full(), 0, [0, 0, 0]),
                "the page count alone refuses at {pages} pages: no free-list reading and no checkpoint statement"
            );
            assert_eq!(
                (
                    writes,
                    hooked.last(&name),
                    second.last(&name),
                    stored_rows(&dir) == before
                ),
                (0, Ok(at(BASE + 1)), Ok(at(BASE + 1)), true),
                "the refused append at {pages} pages ran no write statement, issued no position on either handle and left the stored rows as they stood"
            );
        } else {
            assert_eq!(
                (answer, read),
                (Ok(at(BASE + 2)), 1),
                "an append passes at {pages} pages behind one free-list reading"
            );
            assert!(
                writes > 0,
                "the control row: the hook counts the passing append's write statements at {pages} pages"
            );
            assert_ne!(
                stored_rows(&dir),
                before,
                "the control row: the passing append changed the stored rows at {pages} pages"
            );
        }
        drop((hooked, second, sparse));
        case.remove();
    }
}

#[test]
fn a_file_of_the_layouts_five_pages_is_sound_at_the_budget() {
    let mut case = case("layout-pages");
    let (_, mut handle) = spool(&mut case);
    let name = source("producer");
    assert_eq!(
        (
            pragma(&handle, "page_count"),
            pragma(&handle, "freelist_count")
        ),
        (5, 0),
        "a new spool holds the layout's five pages and no free page"
    );
    handle.budget = 5;
    assert_eq!(
        handle.append(&name, &arrival("a")),
        file_full(),
        "an append at a budget of the five used pages"
    );
    assert_eq!(
        handle.last(&name),
        Ok(at(BASE)),
        "the handle goes on and no position issued"
    );
    handle.budget = 6;
    assert_eq!(
        handle.append(&name, &arrival("a")),
        Ok(at(BASE + 1)),
        "an append one used page under the budget"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_acknowledgement_that_widens_the_source_row_on_a_full_leaf_takes_two_pages() {
    const FILLER: usize = 40;
    const SHORT: std::ops::Range<i64> = 2..58;
    let mut case = case("widened-row");
    let dir = unlaid(&mut case);
    let connection = connect(&dir.join(FILE_NAME)).expect("connect");
    connection
        .execute_batch("PRAGMA page_size = 512")
        .expect("set the page size");
    let base: i64 = 7 << 20;
    let handle =
        IntakeSpool::lay(connection, &dir, base, &File::sync_all, None, None).expect("lay");
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let edge: i64 = 8 << 20;
    let raw = other(&dir, Duration::from_secs(5));
    raw.execute("UPDATE delivery SET position = ?1", [edge])
        .expect("move the delivery to the last position");
    raw.execute(
        "UPDATE source SET last = ?1, acked = ?2",
        params![edge, edge - 1],
    )
    .expect("move the source's positions");
    let free = || {
        let pages: Vec<(String, i64)> = raw
            .prepare("SELECT pagetype, unused FROM dbstat WHERE name = 'source'")
            .expect("prepare")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("read the source table's pages");
        assert_eq!(pages.len(), 1, "the source table is one page");
        assert_eq!(pages[0].0, "leaf", "the source table's root is a leaf");
        pages[0].1
    };
    let filler = |index: usize, length: usize| {
        let mut name = vec![b'a' + u8::try_from(index / 26).expect("a letter"), b'a'];
        name[1] += u8::try_from(index % 26).expect("a letter");
        name.resize(length, b'x');
        raw.execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
            params![name, base + 1],
        )
        .expect("insert a filler row");
    };
    let before = free();
    filler(0, FILLER);
    let cell = before - free() - 2 - i64::try_from(FILLER).expect("a length");
    for index in 1..26 * 26 {
        let length = free() - 2 - cell;
        if SHORT.contains(&length) {
            filler(index, usize::try_from(length).expect("a length"));
            break;
        }
        filler(index, FILLER);
    }
    assert_eq!(free(), 0, "the source table's root leaf is full");
    let pages: i64 = raw
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("read the page count");
    let listed: i64 = raw
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .expect("read the free-list count");
    assert_eq!(listed, 0, "the free list is empty");
    drop(raw);
    let limited = |spare: i64| {
        let handle = IntakeSpool::open(&dir).expect("open");
        let limit = pragma(&handle, &format!("max_page_count = {}", pages + spare));
        assert_eq!(i64::try_from(limit), Ok(pages + spare), "the page limit");
        handle
    };
    let handle = limited(1);
    assert_eq!(
        handle.ack(&name, at(8 << 20)),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            "set the acknowledged position failed with code 13"
        )),
        "one allocatable page is short of the split"
    );
    assert_eq!(
        handle.last(&name),
        Err(tod_core::port_error::PortError::new(
            PortErrorKind::Unavailable,
            "the spool handle closed after an engine error"
        )),
        "the engine error closed the handle"
    );
    drop(handle);
    let source_row = |acked: i64| Some((b"producer".to_vec(), edge, acked));
    let (sources, positions) = stored_rows(&dir);
    assert_eq!(
        (
            sources.into_iter().find(|row| row.0 == b"producer"),
            positions
        ),
        (source_row(edge - 1), vec![edge]),
        "the failed acknowledgement moved no position"
    );
    let handle = limited(2);
    assert_eq!(
        handle.ack(&name, at(8 << 20)),
        Ok(()),
        "two allocatable pages"
    );
    assert_eq!(
        pragma(&handle, "page_count"),
        u64::try_from(pages + 2).expect("a count"),
        "the split took two pages"
    );
    drop(handle);
    let (sources, positions) = stored_rows(&dir);
    assert_eq!(
        (
            sources.into_iter().find(|row| row.0 == b"producer"),
            positions
        ),
        (source_row(edge), Vec::new()),
        "the acknowledgement moved the cursor and deleted the delivery"
    );
    case.remove();
}

/// A reserve above the bound answers no room before the header's read, so an absent or empty log answers it.
#[test]
fn a_reserve_above_the_bound_answers_before_the_header_is_read() {
    let mut case = case("reserve-only");
    let dir = case.dir(case.path().join("empty"));
    std::fs::create_dir(&dir).expect("make the directory");
    let path = dir.join(FILE_NAME);
    let log = case.file(super::sidecar(&path, "-wal"));
    for (made, what) in [(false, "absent"), (true, "empty")] {
        if made {
            std::fs::write(&log, []).expect("make an empty log");
        }
        let max = super::MAX_FRAMES;
        assert_eq!(
            [max, max + 1].map(|more| super::within(&path, 4_096, 0, more, max)),
            [Ok(true), Ok(false)],
            "a reserve at the bound fits and one past it does not, with the log {what}"
        );
    }
    case.remove();
}

/// `header_page` reads the page size of a header in either byte order, refuses a log whose length changed
/// since `sound` read it, and answers a short or missing log at its own step.
#[test]
fn the_header_read_checks_the_logs_length_and_answers_at_its_own_step() {
    let mut case = case("frame-header-read");
    let (dir, log) = logged(&mut case, 1_024, &[arrival("a")]);
    let frames = std::fs::read(&log).expect("read the log");
    let genuine: [u8; 32] = frames[..32].try_into().expect("a header");
    let mut header = genuine;
    header[3] ^= 1;
    std::fs::write(&log, sealed(header)).expect("write a big-endian header");
    let path = dir.join(FILE_NAME);
    assert_eq!(
        super::header_page(&path, 32),
        Ok(Some(1_024)),
        "the other byte order"
    );
    assert_eq!(
        super::header_page(&path, 33),
        Ok(None),
        "a length that is not the log's"
    );
    std::fs::write(&log, &frames[..31]).expect("write a short header");
    let short = Err(OpenError::Failed {
        step: super::HEADER,
        code: 0,
    });
    assert_eq!(super::header_page(&path, 31), short, "a short header");
    std::fs::remove_file(&log).expect("remove the log");
    let missing = Err(OpenError::Failed {
        step: super::HEADER,
        code: 2,
    });
    assert_eq!(super::header_page(&path, 32), missing, "a log that is gone");
    case.remove();
}

/// A log name that links to a FIFO or to the process's memory, whose own length passes the log header's, is
/// refused at once under either directory lock: no read follows the link, and no error of one reads as busy.
#[test]
fn open_refuses_a_log_that_is_no_regular_file_at_once() {
    let mut case = case("linked-log");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "the close removed the log");
    let fifo = case.file(case.path().join("fifo"));
    mkfifo(&fifo);
    let memory = PathBuf::from("/proc/self/./././././././././././mem");
    for (what, target) in [("a FIFO", &fifo), ("the process's memory", &memory)] {
        std::os::unix::fs::symlink(target, &log).expect("link the log's name");
        let length = std::fs::symlink_metadata(&log).expect("metadata").len();
        assert!(length > 32, "the link's length passes the log header's");
        for holder in [false, true] {
            let held = std::fs::File::open(&dir).expect("open the spool directory");
            if holder {
                held.lock_shared()
                    .expect("hold the lock that live handles hold");
            }
            let (sender, answers) = std::sync::mpsc::channel();
            let opening = dir.clone();
            let opener = std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let answer = IntakeSpool::open(&opening).map(drop);
                sender
                    .send((answer, started.elapsed()))
                    .expect("send the answer");
            });
            let answered = answers.recv_timeout(Duration::from_secs(3));
            if answered.is_err() {
                // A reader that the link took to the FIFO wakes once a writer has opened and closed it.
                drop(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&fifo),
                );
            }
            opener.join().expect("the opener ends");
            let (answer, took) = answered.expect("open answers within three seconds");
            assert_eq!(
                answer,
                Err(OpenError::Failed {
                    step: super::LOG,
                    code: 0
                }),
                "a log linked to {what} is refused (shared holder: {holder})"
            );
            assert!(
                took < Duration::from_secs(2),
                "the refusal comes at once: {took:?}"
            );
            drop(held);
        }
        std::fs::remove_file(&log).expect("remove the link");
    }
    case.remove();
}

/// An entry's name, its inode number, link count and mode, and its bytes.
type Listed = (std::ffi::OsString, (u64, u64, u32), Vec<u8>);

fn listing(dir: &Path) -> Vec<Listed> {
    use std::os::unix::fs::MetadataExt;
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("list the spool directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let kind = entry.file_type().expect("read an entry's type");
            assert!(kind.is_file(), "{:?} is a regular file", entry.file_name());
            let read = entry.metadata().expect("read an entry's metadata");
            let bytes = std::fs::read(entry.path()).expect("read an entry");
            let identity = (read.ino(), read.nlink(), read.mode());
            (entry.file_name(), identity, bytes)
        })
        .collect();
    found.sort();
    found
}

/// `open` refuses a spool whose log or index shares its inode with a file outside the spool's directory as
/// `Failed { step: LOG, code: 0 }` before opening a directory handle or connection. The refusal keeps the linked
/// file's bytes and each entry's name, inode number, link count, mode and bytes in the spool's directory. If the
/// rollback journal has two hard links, or if a rollback journal with one hard link accompanies a log or index
/// with two, `open` returns `Failed { step: "find the spool file without a rollback journal", code: 0 }`.
#[test]
fn open_refuses_a_log_or_an_index_with_a_second_link() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("second-link");
    let log = "find the spool's log as a regular file";
    let journal = "find the spool file without a rollback journal";
    let rows = [
        ("log", "-wal", 8192, None, log),
        ("index", "-shm", 8192, None, log),
        ("empty_log", "-wal", 0, None, log),
        ("empty_index", "-shm", 0, None, log),
        ("index_beside_a_log", "-shm", 8192, Some("-wal"), log),
        ("log_beside_an_index", "-wal", 8192, Some("-shm"), log),
        ("journal", "-journal", 8192, None, journal),
        ("journal_and_log", "-wal", 8192, Some("-journal"), journal),
        ("journal_and_index", "-shm", 8192, Some("-journal"), journal),
    ];
    let three_names = [("three_names_log", "-wal"), ("three_names_index", "-shm")]
        .map(|(name, suffix)| ((name, suffix, 8192, None, log), 3));
    let rows = rows.map(|row| (row, 2)).into_iter().chain(three_names);
    for ((name, suffix, length, beside, step), names) in rows {
        let bytes = vec![0x5a_u8; length];
        let dir = case.spool(name);
        drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
        if let Some(beside) = beside {
            let single = super::sidecar(&dir.join(FILE_NAME), beside);
            File::create_new(&single).expect("make the engine file with one name");
            std::fs::set_permissions(&single, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .expect("set 0600");
        }
        let linked = case.file(case.path().join(format!("{name}-linked")));
        std::fs::write(&linked, &bytes).expect("write the linked file");
        std::fs::set_permissions(&linked, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("set 0600");
        std::fs::hard_link(&linked, super::sidecar(&dir.join(FILE_NAME), suffix))
            .expect("link the engine file's name");
        if names == 3 {
            let third = case.file(case.path().join(format!("{name}-third")));
            std::fs::hard_link(&linked, third).expect("a third name");
        }
        let links = std::fs::metadata(&linked).expect("read the linked file");
        assert_eq!(links.nlink(), names, "{name}: the fixture's count of links");
        let before = listing(&dir);
        let opened = IntakeSpool::open(&dir);
        let found = std::fs::read(&linked).expect("read the linked file");
        assert!(
            found == bytes,
            "{name}: the linked file changed, to {} bytes",
            found.len()
        );
        let refused = OpenError::Failed { step, code: 0 };
        assert_eq!(opened.map(drop), Err(refused.clone()), "{name}");
        let reached = std::cell::Cell::new(0);
        let entered = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                reached.set(reached.get() + 1);
                connect(at)
            },
            |at: &Path| {
                reached.set(reached.get() + 1);
                File::open(at)
            },
            &File::sync_all,
        );
        assert_eq!(
            (entered.map(drop), reached.get()),
            (Err(refused), 0),
            "{name}: no directory handle and no kept connection ahead of the refusal"
        );
        assert_eq!(listing(&dir), before, "{name}");
    }
    case.remove();
}

type AfterMetadata = Option<(PathBuf, Box<dyn FnOnce()>)>;

type Positioned = Option<Vec<(&'static str, u64, usize)>>;

thread_local! {
    static FAIL_METADATA: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static PASS_METADATA: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static AFTER_METADATA: std::cell::RefCell<AfterMetadata> = const { std::cell::RefCell::new(None) };
    static POSITIONED: std::cell::RefCell<Positioned> = const { std::cell::RefCell::new(None) };
    static PROBED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub(super) mod recorded {
    use std::fs::File;

    thread_local! {
        pub(crate) static FAULT: std::cell::Cell<Option<(&'static str, u64, i32)>> =
            const { std::cell::Cell::new(None) };
        pub(crate) static CHANGE: std::cell::Cell<Option<(u64, Change)>> =
            const { std::cell::Cell::new(None) };
    }

    /// `CHANGE` arms the read at its offset: `Flip(at)` flips the low bit of byte `at` of the bytes read, and
    /// `End` reads 16 bytes of a read longer than 16 bytes and answers `UnexpectedEof`.
    #[derive(Clone, Copy)]
    pub(crate) enum Change {
        Flip(usize),
        End,
    }

    fn fault(call: &'static str, offset: u64) -> std::io::Result<()> {
        match FAULT.get() {
            Some(armed) if (armed.0, armed.1) == (call, offset) => {
                Err(std::io::Error::from_raw_os_error(armed.2))
            }
            _ => Ok(()),
        }
    }

    pub(crate) mod unnoted {
        /// Each entry holds a call, its offset, its length and the count of calls that `POSITIONED` held ahead of it.
        type Walked = Option<Vec<(&'static str, u64, usize, usize)>>;

        thread_local! {
            pub(crate) static WALKED: std::cell::RefCell<Walked> =
                const { std::cell::RefCell::new(None) };
            pub(crate) static SEEK_FAULT: std::cell::Cell<Option<rustix::io::Errno>> =
                const { std::cell::Cell::new(None) };
        }

        pub(crate) fn seek(
            log: &std::fs::File,
            to: rustix::fs::SeekFrom,
        ) -> rustix::io::Result<u64> {
            match SEEK_FAULT.get() {
                Some(armed) => Err(armed),
                None => rustix::fs::seek(log, to),
            }
        }

        pub(crate) trait FileExt {
            fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()>;
        }

        impl FileExt for std::fs::File {
            fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
                use super::super::{POSITIONED, lock_at};
                let armed = WALKED.with_borrow(Option::is_some);
                let call = if armed { lock_at("read") } else { "read" };
                super::fault("read", offset)?;
                std::os::unix::fs::FileExt::read_exact_at(self, buf, offset)?;
                let noted = POSITIONED.with_borrow(|calls| calls.as_ref().map_or(0, Vec::len));
                let walked = (call, offset, buf.len(), noted);
                WALKED.with_borrow_mut(|calls| calls.as_mut().map(|calls| calls.push(walked)));
                Ok(())
            }
        }
    }

    pub(crate) trait FileExt {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()>;
        fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()>;
    }

    impl FileExt for File {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
            let call = super::lock_at("read");
            fault("read", offset)?;
            let change = CHANGE.get().filter(|armed| armed.0 == offset);
            if let Some((_, Change::End)) = change
                && buf.len() > 16
            {
                std::os::unix::fs::FileExt::read_exact_at(self, &mut buf[..16], offset)?;
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            std::os::unix::fs::FileExt::read_exact_at(self, buf, offset)?;
            if let Some((_, Change::Flip(at))) = change
                && let Some(byte) = buf.get_mut(at)
            {
                *byte ^= 1;
            }
            super::note((call, offset, buf.len()));
            Ok(())
        }

        fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()> {
            let call = super::lock_at("write");
            fault("write", offset)?;
            std::os::unix::fs::FileExt::write_all_at(self, buf, offset)?;
            super::note((call, offset, buf.len()));
            Ok(())
        }
    }
}

const READ_LOCKED: &str = "read under the write lock";
const WRITE_LOCKED: &str = "write under the write lock";

/// The zero busy timeout lets `lock_at` sample write-lock contention before the file operation.
fn lock_at(call: &'static str) -> &'static str {
    let Some(dir) = PROBED.with_borrow(Clone::clone) else {
        return call;
    };
    let probe = other(&dir, Duration::ZERO).execute_batch("BEGIN IMMEDIATE");
    match (call, probe) {
        ("read", Err(error)) if super::busy(&error) => READ_LOCKED,
        ("write", Err(error)) if super::busy(&error) => WRITE_LOCKED,
        (_, Ok(())) => "call beside a free write lock",
        (_, Err(_)) => "call beside a failed probe",
    }
}

fn under_lock(calls: Vec<(&'static str, u64, usize)>) -> Vec<(&'static str, u64, usize)> {
    let locked = |(call, at, length)| match call {
        "read" => (READ_LOCKED, at, length),
        "write" => (WRITE_LOCKED, at, length),
        call => (call, at, length),
    };
    calls.into_iter().map(locked).collect()
}

fn note(call: (&'static str, u64, usize)) {
    POSITIONED.with_borrow_mut(|calls| calls.as_mut().map(|calls| calls.push(call)));
}

fn positioned() -> Vec<(&'static str, u64, usize)> {
    POSITIONED.replace(Some(Vec::new())).unwrap_or_default()
}

/// `pieces` returns the expected log I/O sequence for `rewrite`.
fn pieces(end: u64, page: u64) -> Vec<(&'static str, u64, usize)> {
    let frame = page + 24;
    let most = (1 << 20) / frame * frame;
    let mut calls = vec![("read", 0, 32), ("write", 0, 32)];
    for at in (32..end).step_by(usize::try_from(most).expect("a piece")) {
        let length = usize::try_from((end - at).min(most)).expect("a piece");
        calls.extend([("read", at, length), ("write", at, length)]);
    }
    calls
}

/// `firsts` returns the expected 12-byte read of each whole frame between `from` and `to`.
fn firsts(from: u64, to: u64, page: u64) -> Vec<(&'static str, u64, usize)> {
    let whole = (to - from) / (page + 24);
    let each = |frame| ("read", from + frame * (page + 24), 12);
    (0..whole).map(each).collect()
}

pub(super) fn symlink_metadata(path: &Path) -> std::io::Result<std::fs::Metadata> {
    stand_in(path, || std::fs::symlink_metadata(path))
}

pub(super) fn stand_in<T>(
    path: &Path,
    read: impl FnOnce() -> std::io::Result<T>,
) -> std::io::Result<T> {
    before_read(path);
    let armed = FAIL_METADATA.with_borrow(|fail| fail.as_deref() == Some(path));
    if armed && PASS_METADATA.get() > 0 {
        PASS_METADATA.set(PASS_METADATA.get() - 1);
        return read();
    }
    if FAIL_METADATA.with_borrow_mut(|fail| fail.take_if(|at| at == path).is_some()) {
        return Err(std::io::Error::from_raw_os_error(5));
    }
    let found = read();
    let after = AFTER_METADATA.with_borrow_mut(|after| after.take_if(|(at, _)| at == path));
    if let Some((_, after)) = after {
        after();
    }
    found
}

#[test]
fn open_reports_a_failed_index_metadata_read() {
    let mut case = case("index-metadata-error");
    let (dir, created) = spool(&mut case);
    drop(created);
    let index = dir
        .canonicalize()
        .expect("the spool path")
        .join("spool.db-shm");
    FAIL_METADATA.set(Some(index));
    assert_eq!(
        IntakeSpool::open(&dir).map(drop),
        Err(OpenError::Failed {
            step: "read the spool's metadata",
            code: 5,
        })
    );
    case.remove();
}

#[test]
fn a_second_link_is_two_names_or_more() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("second-link-count");
    let names = ["one", "two", "three"].map(|name| case.file(case.path().join(name)));
    let held = File::create_new(&names[0]).expect("make the file");
    let counted = |links: u64| {
        let found = held.metadata().expect("read the held file");
        assert_eq!(found.nlink(), links, "the fixture's count of links");
        super::has_second_link(&found)
    };
    assert!(!counted(1));
    std::fs::hard_link(&names[0], &names[1]).expect("a second name");
    assert!(counted(2));
    std::fs::hard_link(&names[0], &names[2]).expect("a third name");
    assert!(counted(3));
    for name in &names {
        std::fs::remove_file(name).expect("remove a name");
    }
    assert!(!counted(0));
    case.remove();
}

#[test]
fn sound_refuses_an_index_of_another_kind_with_two_names() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("second-link-fifo");
    let dir = case.spool("spool");
    drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
    let fifo = case.file(case.path().join("fifo"));
    mkfifo(&fifo);
    let file = dir.join(FILE_NAME);
    let index = super::sidecar(&file, "-shm");
    std::fs::hard_link(&fifo, &index).expect("link the index's name");
    let found = std::fs::symlink_metadata(&index).expect("read the index's metadata");
    assert_eq!(
        (found.is_file(), found.nlink()),
        (false, 2),
        "a FIFO with two names"
    );
    let refused = Err(OpenError::Failed {
        step: super::LOG,
        code: 0,
    });
    assert_eq!(
        super::sound(&file, super::run_user().expect("read the user")),
        refused
    );
    std::fs::remove_file(&index).expect("remove the FIFO's second name");
    let target = case.file(case.path().join("target"));
    File::create_new(&target).expect("make the link's target");
    std::fs::hard_link(&target, case.file(case.path().join("second"))).expect("a second name");
    std::os::unix::fs::symlink(&target, &index).expect("link the index's name");
    let followed = std::fs::metadata(&index).expect("read the link's target");
    assert_eq!(
        (followed.is_file(), followed.nlink()),
        (true, 2),
        "a link to a regular file with two names"
    );
    assert_eq!(
        super::sound(&file, super::run_user().expect("read the user")),
        refused
    );
    case.remove();
}

/// If a callback gives the log or index a second hard link, `open` returns `Failed { step: LOG, code: 0 }`.
/// If the directory-handle callback creates the link, `open` returns the error before opening the kept
/// connection. If the connection callback creates it, `open` returns the error after that one connection opens.
/// The linked file keeps its bytes.
#[test]
fn open_refuses_a_second_link_made_behind_its_first_check() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("second-link-late");
    let bytes = vec![0x5a_u8; 8192];
    let refused = OpenError::Failed {
        step: "find the spool's log as a regular file",
        code: 0,
    };
    let rows = [
        ("log_held", "-wal", false),
        ("index_held", "-shm", false),
        ("log_kept", "-wal", true),
        ("index_kept", "-shm", true),
    ];
    for (name, suffix, kept) in rows {
        let dir = case.spool(name);
        drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
        let linked = case.file(case.path().join(format!("{name}-linked")));
        std::fs::write(&linked, &bytes).expect("write the linked file");
        std::fs::set_permissions(&linked, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("set 0600");
        let engine_file = super::sidecar(&dir.join(FILE_NAME), suffix);
        let link =
            || std::fs::hard_link(&linked, &engine_file).expect("link the engine file's name");
        let planted = std::fs::metadata(&linked).expect("read the linked file");
        let mut expected = listing(&dir);
        let linked_name = engine_file.file_name().expect("the engine file's name");
        let identity = (planted.ino(), 2, planted.mode());
        expected.push((linked_name.to_owned(), identity, bytes.clone()));
        expected.sort();
        let connections = std::cell::Cell::new(0);
        let entered = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                connections.set(connections.get() + 1);
                let connection = connect(at);
                if kept {
                    link();
                }
                connection
            },
            |at: &Path| {
                if !kept {
                    link();
                }
                File::open(at)
            },
            &File::sync_all,
        );
        assert_eq!(
            (entered.map(drop), connections.get()),
            (Err(refused.clone()), usize::from(kept)),
            "{name}: the answer, and the kept connections opened ahead of it"
        );
        let links = std::fs::symlink_metadata(&engine_file)
            .expect("read the engine file's name")
            .nlink();
        assert_eq!(links, 2, "{name}: the callback's link stands");
        let found = std::fs::read(&linked).expect("read the linked file");
        assert!(
            found == bytes,
            "{name}: the linked file changed, to {} bytes",
            found.len()
        );
        assert_eq!(
            listing(&dir),
            expected,
            "{name}: the entries as they stood, with the callback's link"
        );
    }
    case.remove();
}

#[test]
fn open_refuses_a_spool_file_with_a_second_link() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("second-link-main");
    let (dir, created) = spool(&mut case);
    drop(created);
    let file = dir.join(FILE_NAME);
    std::fs::hard_link(&file, case.file(case.path().join("second"))).expect("a second name");
    let links = std::fs::metadata(&file)
        .expect("read the spool file")
        .nlink();
    assert_eq!(links, 2, "the fixture's count of links");
    assert_eq!(
        IntakeSpool::open(&dir).map(drop),
        Err(OpenError::Failed {
            step: super::ONE_NAME,
            code: 0
        })
    );
    case.remove();
}

/// `commit_size` sets the database size that the log's last frame commits to `pages` and recomputes the
/// checksums of every frame, by the byte order that the header's magic names.
fn commit_size(log: &mut [u8], pages: u32) {
    let word = |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().expect("four bytes"));
    let page = usize::try_from(word(&log[8..12])).expect("fits");
    let big = log[3] & 1 == 1;
    let native = |bytes: &[u8]| {
        let bytes = bytes.try_into().expect("four bytes");
        if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    };
    let sum = |(mut first, mut second): (u32, u32), bytes: &[u8]| {
        for pair in bytes.as_chunks::<8>().0 {
            first = first.wrapping_add(native(&pair[..4])).wrapping_add(second);
            second = second.wrapping_add(native(&pair[4..])).wrapping_add(first);
        }
        (first, second)
    };
    let frame = page + 24;
    let count = (log.len() - 32) / frame;
    let mut sums = (word(&log[24..28]), word(&log[28..32]));
    for at in (0..count).map(|index| 32 + index * frame) {
        if at + frame == 32 + count * frame {
            log[at + 4..at + 8].copy_from_slice(&pages.to_be_bytes());
        }
        sums = sum(sum(sums, &log[at..at + 8]), &log[at + 24..at + frame]);
        log[at + 16..at + 20].copy_from_slice(&sums.0.to_be_bytes());
        log[at + 20..at + 24].copy_from_slice(&sums.1.to_be_bytes());
    }
}

/// A log whose last commit names a database of 2^32 - 1 pages passes both size guards, and the engine raises
/// its page limit to that count when it reads the log; the check refuses the count before a checkpoint can
/// extend the main file to it.
#[test]
fn open_refuses_a_log_that_commits_a_page_count_past_the_engines_range() {
    let mut case = case("commit-size");
    let (dir, log) = logged(&mut case, 512, &[arrival("a")]);
    let healthy = std::fs::read(&log).expect("read the log");
    let page = 512 + 24;
    let last = healthy.len() - page;
    let size = u32::from_be_bytes(healthy[last + 4..last + 8].try_into().expect("four bytes"));
    assert!(size > 0, "the log's last frame commits");
    let mut same = healthy.clone();
    commit_size(&mut same, size);
    assert_eq!(
        same, healthy,
        "commit_size recomputes the engine's checksums"
    );
    let main = dir.join(FILE_NAME);
    let length = std::fs::metadata(&main).expect("metadata").len();
    let index = || std::fs::read(super::sidecar(&main, "-shm")).ok();
    let mut wide = healthy.clone();
    commit_size(&mut wide, u32::MAX);
    std::fs::write(&log, &wide).expect("commit a page count past the range");
    let before = (entries(&dir), index());
    let refused = IntakeSpool::open(&dir).map(drop);
    assert_eq!(
        refused,
        Err(OpenError::Failed {
            step: super::CHECK,
            code: 0
        }),
        "a committed page count past 0xFFFF_FFFE is refused"
    );
    assert_eq!(
        (entries(&dir), index()),
        before,
        "the refusal keeps every name, length and index byte"
    );
    assert_eq!(
        std::fs::read(&log).expect("read the log"),
        wide,
        "the refusal keeps the log's bytes"
    );
    assert_eq!(std::fs::metadata(&main).expect("metadata").len(), length);
    std::fs::write(&log, &healthy).expect("restore the log");
    let handle = IntakeSpool::open(&dir).expect("the restored log opens");
    let batch = handle
        .read(&source("producer"), Position::START, 4)
        .expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the log's delivery is read"
    );
    drop(handle);
    case.remove();
}

/// A spool at `dir` laid with 512-byte pages at the base of `now`, with the layout folded into `spool.db` and
/// `later` appended into its log, which its close keeps.
fn later_small(dir: &Path, now: u64) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(dir).expect("make the directory");
    std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700)).expect("set 0700");
    let path = dir.join(FILE_NAME);
    std::fs::write(&path, []).expect("make the empty file");
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).expect("set 0600");
    let connection = connect(&path).expect("connect");
    connection
        .execute_batch("PRAGMA page_size = 512")
        .expect("set 512-byte pages");
    let base = i64::try_from(now << 20).expect("fits");
    let handle = IntakeSpool::lay(connection, dir, base, &File::sync_all, None, None).expect("lay");
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .set_db_config(super::HOLD, true)
        .expect("keep the log at close");
    handle
        .append(&source("producer"), &arrival("later"))
        .expect("append");
}

/// A first open and a join whose log is empty check `spool.db`, and `connect` then moves a later spool's log
/// and index in beside a main file that is empty or whose page count wraps. The kept connection's guards
/// refuse the file before its first read, which would delete the log.
#[test]
fn the_kept_connection_refuses_an_empty_or_wrapped_file_before_its_first_read() {
    let mut case = case("replaced-unsound");
    let rows: [(&str, bool, bool, OpenError); 4] = [
        (
            "first-empty",
            false,
            false,
            OpenError::ApplicationId { found: 0 },
        ),
        (
            "joined-empty",
            true,
            false,
            OpenError::ApplicationId { found: 0 },
        ),
        (
            "first-wrapped",
            false,
            true,
            OpenError::Failed {
                step: super::CHECK,
                code: 0,
            },
        ),
        (
            "joined-wrapped",
            true,
            true,
            OpenError::Failed {
                step: super::CHECK,
                code: 0,
            },
        ),
    ];
    for (label, joining, wrapped, expected) in rows {
        let dir = case.spool(label);
        let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
        if joining {
            let kept = created.lock();
            let connection = kept.as_ref().expect("a live connection");
            connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("empty the live handle's log");
        }
        let live = joining.then_some(created);
        let later = case.spool(&format!("{label}-later"));
        later_small(&later, NOW + 1);
        let path = dir.join(FILE_NAME);
        let log = super::sidecar(&path, "-wal");
        let frames = std::fs::read(super::sidecar(&later.join(FILE_NAME), "-wal")).expect("read");
        assert!(
            frames.len() > 32,
            "the later spool's log holds its delivery"
        );
        let replace = |at: &Path| {
            for suffix in ["", "-wal", "-shm"] {
                let from = super::sidecar(&later.join(FILE_NAME), suffix);
                std::fs::rename(from, super::sidecar(&path, suffix)).expect("move the file");
            }
            set_len(&path, if wrapped { (1 << 32) * 512 } else { 0 });
            super::connect(at)
        };
        let refused =
            IntakeSpool::enter(&dir, replace, |dir: &Path| File::open(dir), &File::sync_all)
                .map(drop);
        assert_eq!(
            refused,
            Err(expected),
            "a {label} open refuses the moved file"
        );
        assert_eq!(
            std::fs::read(&log).expect("the log stands"),
            frames,
            "the {label} refusal keeps the log's name and bytes"
        );
        drop(live);
    }
    case.remove();
}

/// A clean close removes the log. `open` opens its directory handle while the log is absent, and syncs that same
/// handle after the kept connection's first read has made the log again; a joining open syncs its own handle.
#[test]
fn open_syncs_the_directory_handle_it_held_before_the_log_was_made_again() {
    use std::cell::Cell;
    use std::os::fd::AsRawFd;
    let mut case = case("held-directory");
    let (dir, created) = spool(&mut case);
    created
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let opened: Vec<IntakeSpool> = (0..2)
        .map(|_| {
            let (held, synced) = (Cell::new(None), Cell::new(None));
            let hold = |at: &Path| {
                let handle = File::open(at)?;
                held.set(Some((handle.as_raw_fd(), super::absent(&log))));
                Ok(handle)
            };
            let sync = |handle: &File| {
                synced.set(Some((handle.as_raw_fd(), super::absent(&log))));
                handle.sync_all()
            };
            let first = super::absent(&log);
            let opened = IntakeSpool::enter(&dir, connect, hold, &sync).expect("open");
            let (fd, absent) = held.get().expect("open opens a directory handle");
            assert_eq!(
                absent, first,
                "the handle opens before the log is made again"
            );
            assert_eq!(
                synced.get(),
                Some((fd, false)),
                "open syncs that same handle once the log stands"
            );
            opened
        })
        .collect();
    assert!(!super::absent(&log), "the handles keep the log");
    drop(opened);
    case.remove();
}

/// An error of the directory handle's sync refuses `open`, first handle or joiner, and leaves no handle that
/// holds the directory's lock; an error of the handle's own open refuses it too.
#[test]
fn a_failed_sync_of_the_directory_handle_refuses_open() {
    let mut case = case("held-sync-error");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let failed = |_: &File| Err(std::io::Error::from_raw_os_error(5));
    let sync_error = Err(OpenError::Failed {
        step: super::DIR_SYNC,
        code: 5,
    });
    let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &failed);
    assert_eq!(
        refused.map(drop),
        sync_error,
        "a first open refuses a failed sync"
    );
    let probe = File::open(&dir).expect("open the directory");
    probe
        .try_lock()
        .expect("the refused open holds no lock on the directory");
    drop(probe);
    let live = IntakeSpool::open(&dir).expect("open");
    let joined = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &failed);
    assert_eq!(
        joined.map(drop),
        sync_error,
        "a joining open refuses a failed sync"
    );
    let unopened = IntakeSpool::enter(
        &dir,
        connect,
        |_: &Path| Err(std::io::Error::from_raw_os_error(24)),
        &File::sync_all,
    );
    assert_eq!(
        unopened.map(drop),
        Err(OpenError::Failed {
            step: "open the spool directory",
            code: 24
        }),
        "a failed open of the directory handle refuses open"
    );
    assert_eq!(
        live.last(&name),
        Ok(at(BASE + 1)),
        "the live handle goes on"
    );
    drop(live);
    case.remove();
}

/// If a first open makes the log and its directory sync fails, closing the connection removes the log, and the
/// next open recreates the log and syncs the directory. If the log holds frames, the refused open keeps the
/// file and its log byte for byte.
#[test]
fn a_failed_sync_on_a_first_open_takes_the_log_it_made_away() {
    use std::cell::Cell;
    use std::os::unix::ffi::OsStrExt;
    let failed = |_: &File| Err(std::io::Error::from_raw_os_error(5));
    let sync_error = Err(OpenError::Failed {
        step: super::DIR_SYNC,
        code: 5,
    });
    for name in [&b"spool"[..], b"spool-\xff"] {
        let mut case = case("held-sync-fresh-log");
        let dir = case.dir(case.path().join(std::ffi::OsStr::from_bytes(name)));
        case.file(dir.join(super::LOCK_FILE));
        case.database(dir.join(FILE_NAME));
        let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
        let source = source("producer");
        created.append(&source, &arrival("a")).expect("append");
        drop(created);
        let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
        assert!(super::absent(&log), "a clean close removes the log");
        let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &failed);
        assert_eq!(refused.map(drop), sync_error, "the first open refuses");
        assert!(
            super::absent(&log),
            "the log the refused open made leaves with its connection, also where the directory's name is no UTF-8: {}",
            dir.display()
        );
        let made = Cell::new(None);
        let sync = |handle: &File| {
            made.set(Some(!super::absent(&log)));
            handle.sync_all()
        };
        let opened = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync)
            .expect("the next open");
        assert_eq!(
            made.get(),
            Some(true),
            "the next open makes the log again and syncs the directory"
        );
        assert_eq!(
            opened.last(&source),
            Ok(at(BASE + 1)),
            "the delivery stands"
        );
        drop(opened);
        case.remove();
    }
    let name = source("producer");
    let mut case = case("held-sync-framed-log");
    let (dir, log) = logged(&mut case, 512, &[arrival("a")]);
    let main = dir.join(FILE_NAME);
    let (file, frames) = (
        std::fs::read(&main).expect("read"),
        std::fs::read(&log).expect("read"),
    );
    assert!(frames.len() > 32, "the log holds the delivery's frames");
    let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &failed);
    assert_eq!(refused.map(drop), sync_error, "the first open refuses");
    assert_eq!(
        std::fs::read(&main).expect("read"),
        file,
        "the file keeps its bytes"
    );
    assert_eq!(
        std::fs::read(&log).expect("read"),
        frames,
        "the log keeps its bytes"
    );
    let opened = IntakeSpool::open(&dir).expect("open");
    assert_eq!(opened.last(&name), Ok(at(BASE + 1)), "the delivery stands");
    drop(opened);
    case.remove();
}

/// `AtClose` runs its function when the engine frees the SQL function that owns it, which `sqlite3_close`
/// does after it has closed the connection's files.
struct AtClose<F: Fn()>(F);

impl<F: Fn()> Drop for AtClose<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// When the first opener's directory sync fails, the second opener's wait for the opening lock reaches the busy
/// timeout before it can take a handle on the log.
#[test]
fn a_second_opener_gets_no_handle_on_the_log_of_a_first_open_whose_sync_fails() {
    use std::cell::RefCell;
    let mut case = case("held-sync-second-opener");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let second = RefCell::new(None);
    let failed = |_: &File| {
        let made = !super::absent(&log);
        let joined = IntakeSpool::open(&dir).map(|handle| handle.append(&name, &arrival("b")));
        *second.borrow_mut() = Some((made, joined));
        Err(std::io::Error::from_raw_os_error(5))
    };
    let closed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = |at: &Path| {
        let connection = connect(at)?;
        let (seen, dir, log) = (Arc::clone(&closed), dir.clone(), log.clone());
        let close = AtClose(move || {
            let held = File::open(&dir).is_ok_and(|second| {
                matches!(
                    second.try_lock_shared(),
                    Err(std::fs::TryLockError::WouldBlock)
                )
            });
            if let Ok(mut seen) = seen.lock() {
                seen.push((super::absent(&log), held));
            }
        });
        connection
            .create_scalar_function(
                "spool_test_close",
                0,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |_| {
                    let _ = &close;
                    Ok(0_i64)
                },
            )
            .expect("make the function that the close frees");
        Ok(connection)
    };
    let refused = IntakeSpool::enter(&dir, observed, |at: &Path| File::open(at), &failed);
    let (made, joined) = second.take().expect("the first open syncs its handle");
    assert!(made, "the first open's log stands while its sync runs");
    assert_eq!(
        joined,
        Err(OpenError::Failed {
            step: super::LIVE,
            code: 0
        }),
        "the second opener, started inside the failing sync, is refused: no handle, no append"
    );
    assert_eq!(
        refused.map(drop),
        Err(OpenError::Failed {
            step: super::DIR_SYNC,
            code: 5
        }),
        "the first open refuses"
    );
    assert!(
        super::absent(&log),
        "the refused connection closes before the lock's release and takes the log away"
    );
    assert_eq!(
        *closed.lock().expect("the close's record"),
        [(true, true)],
        "at the refused connection's one close the log is gone and a second descriptor's shared try of \
         the directory's lock is refused"
    );
    let opened = IntakeSpool::open(&dir).expect("the next open");
    assert_eq!(opened.last(&name), Ok(at(BASE + 1)), "the delivery stands");
    drop(opened);
    case.remove();
}

#[test]
fn a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_opening_lock() {
    use std::cell::RefCell;
    let mut case = case("join-after-last-close");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(!super::absent(&log), "the live handle keeps the log");
    let live = RefCell::new(Some(created));
    let leave = |at: &Path| {
        drop(live.borrow_mut().take());
        connect(at)
    };
    let second = RefCell::new(None);
    let failed = |_: &File| {
        let joined = IntakeSpool::open(&dir).map(|handle| handle.append(&name, &arrival("b")));
        *second.borrow_mut() = Some(joined);
        Err(std::io::Error::from_raw_os_error(5))
    };
    let refused = IntakeSpool::enter(&dir, leave, |at: &Path| File::open(at), &failed);
    assert!(
        live.borrow().is_none(),
        "the live handle left inside connect"
    );
    assert_eq!(
        second.take().expect("the joiner syncs its handle"),
        Err(OpenError::Failed {
            step: super::LIVE,
            code: 0
        }),
        "the second opener, started inside the joiner's failing sync, is refused: no handle, no append"
    );
    assert_eq!(
        refused.map(drop),
        Err(OpenError::Failed {
            step: super::DIR_SYNC,
            code: 5
        }),
        "the joiner refuses its failed sync"
    );
    assert!(
        super::absent(&log),
        "the log leaves with the refused connection"
    );
    let opened = IntakeSpool::open(&dir).expect("the next open");
    let batch = opened.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the delivery stands alone"
    );
    drop(opened);
    case.remove();
}

#[test]
fn openers_of_a_refused_file_leave_its_file_and_log_bytes() {
    let mut case = case("refused-openers");
    let (dir, created) = spool(&mut case);
    created
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let editor = other(&dir, Duration::from_secs(5));
    let held = created.lock();
    for connection in [&**held.as_ref().expect("a live connection"), &editor] {
        connection
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
    }
    drop(held);
    editor
        .execute("UPDATE base SET position = position + 1", [])
        .expect("move the base off its multiple of 2^20");
    drop((editor, created));
    let path = dir.join(FILE_NAME);
    std::fs::remove_file(super::sidecar(&path, "-shm")).expect("remove the index");
    let beside = |suffix: &str, moment: &str| match std::fs::read(super::sidecar(&path, suffix)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read spool.db{suffix} {moment}: {error}"),
    };
    let files = |moment: &str| {
        let main =
            std::fs::read(&path).unwrap_or_else(|error| panic!("read spool.db {moment}: {error}"));
        [Some(main), beside("-wal", moment), beside("-shm", moment)]
    };
    let stamps = |at: &Path| {
        use std::os::unix::fs::MetadataExt;
        let found = std::fs::symlink_metadata(at).expect("read the directory's stamps");
        [
            (found.mtime(), found.mtime_nsec()),
            (found.ctime(), found.ctime_nsec()),
        ]
    };
    // An entry that an opener creates and removes moves the spool directory's mtime off this earlier instant.
    let earlier = 1_000_000_000;
    let set = |at: &Path| {
        File::open(at)
            .expect("open the directory")
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(earlier))
            .expect("set the directory's modification time");
    };
    set(case.path());
    let probe = case.file(case.path().join("stamp"));
    File::create_new(&probe).expect("make the stamp's file");
    std::fs::remove_file(&probe).expect("remove the stamp's file by name");
    assert_ne!(
        stamps(case.path())[0],
        (earlier.cast_signed(), 0),
        "an entry made and removed moves a directory's modification time off the earlier instant"
    );
    set(&dir);
    let (before, stamped) = (files("before the openers"), stamps(&dir));
    assert_eq!(
        stamped[0],
        (earlier.cast_signed(), 0),
        "the spool directory's modification time stands at the earlier instant"
    );
    assert!(
        before[1].as_ref().is_some_and(|log| log.len() > 32),
        "the log holds frames"
    );
    assert!(
        before[2].is_none(),
        "the index is absent before the openers"
    );
    let end = std::time::Instant::now() + Duration::from_secs(6);
    let openers: Vec<_> = (0..8)
        .map(|_| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let mut answers = 0;
                loop {
                    assert!(IntakeSpool::open(&dir).is_err(), "open refuses the file");
                    answers += 1;
                    if std::time::Instant::now() >= end {
                        return answers;
                    }
                }
            })
        })
        .collect();
    let answers: usize = openers
        .into_iter()
        .map(|opener| opener.join().expect("an opener ends"))
        .sum();
    assert_eq!(
        files("after the openers"),
        before,
        "no opener changes the file, its log or the log's index ({answers} answers)"
    );
    assert_eq!(
        stamps(&dir),
        stamped,
        "no opener makes or removes an entry of the directory ({answers} answers)"
    );
    case.remove();
}

type Action = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Statements {
    noop: AtomicU64,
    full: AtomicU64,
    truncate: AtomicU64,
    other: AtomicU64,
    begins: AtomicU64,
    freelist: AtomicU64,
    writes: AtomicU64,
    selects: AtomicU64,
    order: std::sync::Mutex<Vec<&'static str>>,
    denials: AtomicU64,
    rollback: AtomicBool,
    denied: std::sync::Mutex<Option<&'static str>>,
    at_begin: std::sync::Mutex<Option<(u64, Action)>>,
}

impl Statements {
    fn counts(&self) -> [u64; 3] {
        let other = self.other.load(Ordering::Relaxed);
        assert_eq!(other, 0, "no checkpoint statement runs in another mode");
        [&self.noop, &self.full, &self.truncate].map(|count| count.load(Ordering::Relaxed))
    }

    fn push(&self, event: &'static str) {
        self.order.lock().expect("the order's lock").push(event);
    }

    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.order.lock().expect("the order's lock"))
    }

    fn deny(&self, mode: Option<&'static str>) {
        *self.denied.lock().expect("the denial's lock") = mode;
    }

    fn denies(&self, name: Option<&str>) -> bool {
        name.is_some() && *self.denied.lock().expect("the denial's lock") == name
    }

    fn on_begin(&self, count: u64, action: impl FnOnce() + Send + 'static) {
        *self.at_begin.lock().expect("the action's lock") = Some((count, Box::new(action)));
    }
}

fn counted(dir: &Path, wait: Duration) -> (IntakeSpool, Arc<Statements>) {
    let statements = Arc::new(Statements::default());
    let seen = Arc::clone(&statements);
    let handle = IntakeSpool::adopt(
        other(dir, wait),
        &dir.join(FILE_NAME),
        None,
        None,
        &File::sync_all,
    )
    .expect("adopt the connection");
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .authorizer(Some(move |context: AuthContext<'_>| {
            match context.action {
                AuthAction::Pragma {
                    pragma_name,
                    pragma_value,
                } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                    let mode = pragma_value.map(str::to_ascii_uppercase);
                    let (count, event) = match mode.as_deref() {
                        Some("NOOP") => (&seen.noop, "NOOP"),
                        Some("FULL") => (&seen.full, "FULL"),
                        Some("TRUNCATE") => (&seen.truncate, "TRUNCATE"),
                        _ => (&seen.other, "other"),
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    seen.push(event);
                    if seen.denies(mode.as_deref()) {
                        seen.denials.fetch_add(1, Ordering::Relaxed);
                        return Authorization::Deny;
                    }
                }
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("freelist_count") =>
                {
                    seen.freelist.fetch_add(1, Ordering::Relaxed);
                    seen.push("freelist_count");
                    if seen.denies(Some("freelist_count")) {
                        return Authorization::Deny;
                    }
                }
                AuthAction::Pragma { pragma_name, .. } => {
                    let read = ["page_count", "auto_vacuum", "secure_delete"]
                        .into_iter()
                        .find(|name| pragma_name.eq_ignore_ascii_case(name));
                    if let Some(name) = read {
                        seen.push(name);
                    }
                }
                AuthAction::Select => {
                    seen.selects.fetch_add(1, Ordering::Relaxed);
                }
                AuthAction::Insert {
                    table_name: "source" | "delivery",
                }
                | AuthAction::Update {
                    table_name: "source" | "delivery",
                    ..
                }
                | AuthAction::Delete {
                    table_name: "source" | "delivery",
                } => {
                    seen.writes.fetch_add(1, Ordering::Relaxed);
                }
                AuthAction::Transaction {
                    operation: TransactionOperation::Begin,
                } => {
                    let count = seen.begins.fetch_add(1, Ordering::Relaxed) + 1;
                    seen.push("BEGIN");
                    let mut slot = seen.at_begin.lock().expect("the action's lock");
                    if slot.as_ref().is_some_and(|(at, _)| *at == count) {
                        let (_, action) = slot.take().expect("the action");
                        drop(slot);
                        action();
                    }
                }
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } if seen.rollback.load(Ordering::Relaxed) => {
                    seen.denials.fetch_add(1, Ordering::Relaxed);
                    return Authorization::Deny;
                }
                _ => {}
            }
            Authorization::Allow
        }))
        .expect("install the authorizer");
    (handle, statements)
}

fn frames(dir: &Path) -> (i64, i64) {
    let reading = other(dir, Duration::from_secs(5));
    let (busy, log, copied): (i64, i64, i64) = reading
        .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .expect("read the log's frames");
    assert_eq!(busy, 0, "the reading answers its counts");
    (log, copied)
}

fn reader(dir: &Path) -> Connection {
    let reader = other(dir, Duration::from_secs(5));
    reader.execute_batch("BEGIN").expect("begin a read");
    reader
        .query_row("SELECT count(*) FROM delivery", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("hold a snapshot");
    reader
}

fn fill(handle: &mut IntakeSpool) {
    full_log(handle, super::GROWTH);
}

fn full_log(handle: &mut IntakeSpool, reserve: u64) {
    let (page, pages) = (pragma(handle, "page_size"), pragma(handle, "page_count"));
    let frames = log_frames(&handle.path, page).expect("the log stands");
    assert!(frames > 0, "the log holds frames");
    handle.frames = pages + reserve + frames - 1;
}

fn log_frames(path: &Path, page: u64) -> Option<u64> {
    let log = std::fs::metadata(super::sidecar(path, "-wal")).ok()?;
    Some(log.len().saturating_sub(32) / (page + 24))
}

#[test]
fn a_checkpoint_beside_a_reader_behind_the_log_copies_nothing() {
    let mut case = case("held-checkpoint");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_millis(20));
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    let (snapshot, copied) = frames(&dir);
    let reader = reader(&dir);
    handle.append(&name, &arrival("b")).expect("append");
    let (log, _) = frames(&dir);
    assert!(
        copied < snapshot && snapshot < log,
        "the reader's snapshot stands above the copied count and below the log's last frame"
    );
    handle.threshold = u64::try_from(log).expect("a count");
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Ok(at(BASE + 3)),
        "the write under test answers its position"
    );
    assert_eq!(
        statements.counts(),
        [1, 1, 0],
        "the reading and the checkpoint ran"
    );
    assert_eq!(
        frames(&dir).1,
        copied,
        "the held-back checkpoint copies nothing"
    );
    assert_eq!(
        handle.last(&name),
        Ok(at(BASE + 3)),
        "the handle answers its next call"
    );
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        (batch.arrivals(), handle.acked(&name)),
        (
            &[arrival("a"), arrival("b"), arrival("c")][..],
            Ok(at(BASE))
        ),
        "the handle reads every delivery beside the uncopied log"
    );
    assert_eq!(
        statements.counts(),
        [1, 1, 0],
        "a call that commits nothing runs no reading and no checkpoint"
    );
    drop(reader);
    handle.append(&name, &arrival("d")).expect("append");
    assert_eq!(
        statements.counts(),
        [2, 2, 0],
        "the next commit checkpoints again"
    );
    let (log, copied) = frames(&dir);
    assert_eq!(
        copied, log,
        "once the reader has ended, the checkpoint copies every frame"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_failed_checkpoint_after_a_commit_answers_the_position_and_keeps_the_handle() {
    let mut case = case("failed-checkpoint");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_millis(20));
    let denials = || statements.denials.load(Ordering::Relaxed);
    let name = source("producer");
    handle.threshold = 1;
    handle.append(&name, &arrival("a")).expect("append");
    statements.deny(Some("NOOP"));
    assert_eq!(
        handle.append(&name, &arrival("b")),
        Ok(at(BASE + 2)),
        "a denied reading: the position"
    );
    assert_eq!(
        (statements.counts(), denials()),
        ([1, 0, 0], 1),
        "the reading was denied, and no checkpoint runs behind that commit"
    );
    assert_eq!(handle.last(&name), Ok(at(BASE + 2)), "the handle is kept");
    statements.deny(Some("FULL"));
    let main = dir.join(FILE_NAME);
    let (_, before) = frames(&dir);
    let saved = std::fs::read(&main).expect("read the main file");
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Ok(at(BASE + 3)),
        "a denied threshold checkpoint: the position"
    );
    assert_eq!(
        (statements.counts(), denials()),
        ([2, 1, 0], 2),
        "the checkpoint was denied"
    );
    stands(&handle, 20, "a denied threshold checkpoint");
    let (log, copied) = frames(&dir);
    assert!(copied < log, "the denied checkpoint copied nothing");
    assert_eq!(
        (
            copied,
            std::fs::read(&main).expect("read the main file") == saved
        ),
        (before, true),
        "the copied count and the main file's bytes stand as they stood before the denied checkpoint's append"
    );
    assert_eq!(handle.last(&name), Ok(at(BASE + 3)), "the handle is kept");
    statements.deny(None);
    handle.append(&name, &arrival("d")).expect("append");
    assert_eq!(statements.counts(), [3, 2, 0], "a later commit checkpoints");
    let (log, copied) = frames(&dir);
    assert_eq!(
        copied, log,
        "once the denial is lifted, the checkpoint copies every frame"
    );
    handle.threshold = u64::MAX;
    handle.append(&name, &arrival("e")).expect("append");
    let (snapshot, copied) = frames(&dir);
    let reader = reader(&dir);
    handle.append(&name, &arrival("f")).expect("append");
    assert!(
        copied < snapshot && snapshot < frames(&dir).0,
        "the reader's snapshot stands above the copied count and below the log's last frame"
    );
    fill(&mut handle);
    let full = tod_core::port_error::PortError::new(PortErrorKind::Unavailable, super::LOG_FULL);
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Err(full),
        "a held-back truncation at a full log"
    );
    assert_eq!(
        statements.counts(),
        [3, 2, 1],
        "the truncating checkpoint ran"
    );
    assert_eq!(
        frames(&dir).1,
        copied,
        "the held-back truncation copies nothing"
    );
    assert_eq!(handle.acked(&name), Ok(at(BASE)), "the handle is kept");
    statements.deny(Some("TRUNCATE"));
    let denied = handle
        .ack(&name, at(BASE + 1))
        .expect_err("a denied truncation");
    assert_eq!(denials(), 3, "the truncation was denied");
    assert_eq!(
        (denied.kind(), denied.detail()),
        (
            PortErrorKind::Unavailable,
            "truncate the log failed with code 23"
        ),
        "a denied truncation answers its step and the engine's code"
    );
    assert_eq!(
        handle.last(&name).expect_err("a closed handle").detail(),
        "the spool handle closed after an engine error",
        "the handle closed"
    );
    drop((reader, handle));
    case.remove();
}

fn stands(handle: &IntakeSpool, wait: i64, what: &str) {
    let kept = handle.lock();
    let connection = kept.as_ref().expect("a live connection");
    assert!(
        !connection.is_interrupted(),
        "no interrupt stands behind {what}"
    );
    let found: i64 = connection
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .expect("read the busy timeout");
    assert_eq!(found, wait, "the busy timeout stands behind {what}");
}

#[test]
fn the_busy_timeout_stands_after_a_checkpoint() {
    let mut case = case("timeout-stands");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_millis(250));
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    stands(&handle, 250, "an append's position");
    assert_eq!(
        handle.ack(&name, at(BASE + 1)),
        Ok(()),
        "an acknowledgement"
    );
    stands(&handle, 250, "an acknowledgement's Ok");
    handle.threshold = 1;
    assert!(
        frames(&dir).0 >= 1,
        "the log holds the threshold's frames ahead of the calls that run no checkpoint"
    );
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let held = handle.append(&name, &arrival("b")).expect_err("held");
    assert_eq!(
        held.detail(),
        "begin the write failed with code 5",
        "a busy lock"
    );
    stands(&handle, 250, "a busy lock");
    let base = i64::try_from(BASE).expect("fits");
    lock.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
        params![b"top".as_slice(), base + (1 << 20)],
    )
    .expect("put a source at its last position");
    lock.execute_batch("COMMIT").expect("release the lock");
    let refused = handle
        .append(&source("top"), &arrival("b"))
        .expect_err("refused");
    assert_eq!(refused.detail(), super::EXHAUSTED, "an exhausted source");
    stands(&handle, 250, "an exhausted source");
    assert_eq!(
        statements.counts(),
        [0, 0, 0],
        "no checkpoint statement ran"
    );
    handle.append(&name, &arrival("b")).expect("append");
    let (log, copied) = frames(&dir);
    assert_eq!(
        (statements.counts(), copied),
        ([1, 1, 0], log),
        "a complete checkpoint"
    );
    stands(&handle, 250, "a complete checkpoint");
    handle.threshold = u64::MAX;
    handle.append(&name, &arrival("c")).expect("append");
    let reader = reader(&dir);
    handle.append(&name, &arrival("d")).expect("append");
    handle.threshold = 1;
    handle.append(&name, &arrival("e")).expect("append");
    assert_eq!(frames(&dir).1, 0, "a held-back checkpoint copies nothing");
    assert_eq!(statements.counts(), [2, 2, 0], "a held-back checkpoint");
    stands(&handle, 250, "a held-back checkpoint");
    fill(&mut handle);
    let full = tod_core::port_error::PortError::new(PortErrorKind::Unavailable, super::LOG_FULL);
    let began = std::time::Instant::now();
    assert_eq!(
        handle.ack(&name, at(BASE + 2)),
        Err(full.clone()),
        "a held-back truncation"
    );
    assert!(
        began.elapsed() >= Duration::from_millis(250),
        "the truncation waits out its busy timeout beside the reader"
    );
    assert_eq!(
        statements.counts(),
        [2, 2, 1],
        "the truncating checkpoint ran"
    );
    stands(&handle, 250, "a held-back truncation");
    assert_eq!(
        handle.ack(&name, at(BASE + 2)),
        Err(full),
        "a second held-back truncation"
    );
    assert_eq!(
        statements.counts(),
        [2, 2, 2],
        "the second truncating checkpoint ran"
    );
    assert_eq!(frames(&dir).1, 0, "the held-back truncations copy nothing");
    let interrupted = handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .is_interrupted();
    assert!(!interrupted, "no interrupt stands behind the last call");
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    drop((reader, lock));
    drop(handle);
    assert!(
        super::absent(&log),
        "the last close copies the uncopied frames and removes the log"
    );
    let opened = IntakeSpool::open(&dir).expect("open after the last close");
    let batch = opened.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("b"), arrival("c"), arrival("d"), arrival("e")],
        "every delivery past the acknowledgement reads back"
    );
    assert_eq!(
        batch.position(),
        at(BASE + 5),
        "the read ends at the last append"
    );
    assert_eq!(
        opened.acked(&name),
        Ok(at(BASE + 1)),
        "the acknowledgement stands"
    );
    drop(opened);
    case.remove();
}

#[test]
fn the_threshold_checkpoint_runs_behind_the_next_commit_that_finds_the_threshold() {
    let mut case = case("threshold");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_secs(5));
    let threshold = 12;
    handle.threshold = threshold;
    let below = i64::try_from(threshold).expect("a count");
    let page: i64 = handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .expect("read the page size");
    let frame = u64::try_from(page).expect("a page size") + 24;
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    let length = || std::fs::metadata(&log).map_or(0, |log| log.len());
    let name = source("producer");
    let mut key = 0;
    let mut append = |handle: &IntakeSpool| {
        key += 1;
        handle
            .append(&name, &arrival(&key.to_string()))
            .expect("append");
    };
    let mut last = 0;
    while length().saturating_sub(32) / frame < threshold {
        append(&handle);
        let (frames, copied) = frames(&dir);
        assert!(
            frames - last < below,
            "the threshold stands above one commit's frames"
        );
        assert_eq!(
            (statements.counts(), copied),
            ([0, 0, 0], 0),
            "no checkpoint runs below the threshold"
        );
        last = frames;
    }
    append(&handle);
    let (frames_after, copied) = frames(&dir);
    assert_eq!(
        (statements.counts(), copied),
        ([1, 1, 0], frames_after),
        "the next commit reads the log and checkpoints every frame"
    );
    assert!(
        frames_after >= below,
        "the copied log holds the threshold's frames"
    );
    {
        let mut kept = handle.lock();
        handle
            .copy(kept.as_mut().expect("a live connection"))
            .expect("read the copied log");
    }
    assert_eq!(
        statements.counts(),
        [2, 1, 0],
        "a reading of a log whose frames are all copied runs no checkpoint"
    );
    append(&handle);
    let (frames_after, copied) = frames(&dir);
    assert_eq!(
        statements.counts(),
        [3, 1, 0],
        "the commit after it reads the log alone"
    );
    assert!(
        copied == 0 && 0 < frames_after && frames_after < below,
        "that commit starts the log again: its own frames, all uncopied and fewer than the threshold"
    );
    let live = u64::try_from(frames_after).expect("a count");
    for (threshold, counts, what) in [
        (
            live + 1,
            [4, 1, 0],
            "a reading one frame below the threshold runs no checkpoint",
        ),
        (
            live,
            [5, 2, 0],
            "a reading of exactly the threshold's frames runs the checkpoint",
        ),
    ] {
        handle.threshold = threshold;
        let mut kept = handle.lock();
        handle
            .copy(kept.as_mut().expect("a live connection"))
            .expect("read the log");
        drop(kept);
        assert_eq!(statements.counts(), counts, "{what}");
    }
    let (log, copied) = frames(&dir);
    assert_eq!(
        (log, copied),
        (frames_after, frames_after),
        "the checkpoint at the exact threshold copies every frame"
    );
    let automatic: i64 = handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
        .expect("read the automatic checkpoint's setting");
    assert_eq!(
        automatic, 0,
        "the kept connection runs no automatic checkpoint"
    );
    assert!(
        rusqlite::version_number() >= 3_051_000,
        "the engine has the NOOP mode"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_write_that_waits_gets_the_lock_once_it_is_free_and_the_timeout_stands() {
    let mut case = case("own-tries");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_secs(5));
    let name = source("producer");
    let begins = || statements.begins.load(Ordering::Relaxed);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let start = begins();
    let taken = std::thread::scope(|scope| {
        let append = scope.spawn(|| handle.append(&name, &arrival("a")));
        while begins() < start + 3 && !append.is_finished() {
            std::thread::sleep(super::STEP);
        }
        lock.execute_batch("COMMIT").expect("release the lock");
        append.join().expect("the append ends")
    });
    assert!(
        begins() >= start + 3,
        "two whole tries failed before the lock was free"
    );
    assert_eq!(taken, Ok(at(BASE + 1)), "the waiting write gets the lock");
    handle.threshold = 1;
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let start = begins();
    let acked = std::thread::scope(|scope| {
        let ack = scope.spawn(|| handle.ack(&name, at(BASE + 1)));
        while begins() < start + 3 && !ack.is_finished() {
            std::thread::sleep(super::STEP);
        }
        lock.execute_batch("COMMIT").expect("release the lock");
        ack.join().expect("the acknowledgement ends")
    });
    assert!(
        begins() >= start + 3,
        "two whole tries of the acknowledgement failed before the lock was free"
    );
    assert_eq!(acked, Ok(()), "the waiting acknowledgement gets the lock");
    assert_eq!(
        handle.acked(&name),
        Ok(at(BASE + 1)),
        "the acknowledgement advanced"
    );
    let (log, copied) = frames(&dir);
    assert_eq!(
        (statements.counts(), copied),
        ([1, 1, 0], log),
        "the acknowledgement's commit reads the log and checkpoints every frame"
    );
    let wait = Duration::from_millis(200);
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(wait)
        .expect("shorten the busy timeout");
    let most = u64::try_from(wait.as_micros() / super::STEP.as_micros()).expect("a count") + 1;
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let start = begins();
    let (held, took) = std::thread::scope(|scope| {
        let append = scope.spawn(|| {
            let began = std::time::Instant::now();
            let answer = handle.append(&name, &arrival("b"));
            (answer, began.elapsed())
        });
        while begins() - start <= most && !append.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
        }
        lock.execute_batch("COMMIT").expect("release the lock");
        append.join().expect("the append ends")
    });
    let held = held.expect_err("a lock held past the busy timeout");
    assert_eq!(
        (held.kind(), held.detail()),
        (
            PortErrorKind::Unavailable,
            "begin the write failed with code 5"
        ),
        "a lock held past the busy timeout answers busy"
    );
    assert!(took >= wait, "the write tried for its whole busy timeout");
    assert!(
        begins() - start <= most,
        "the write makes no more tries than its timeout holds"
    );
    assert_eq!(
        handle.last(&name),
        Ok(at(BASE + 1)),
        "the handle answers its next call"
    );
    drop((lock, handle));
    case.remove();
}

#[test]
fn a_late_directory_lock_is_refused_before_validation() {
    let mut case = case("late-directory-lock");
    let (dir, created) = spool(&mut case);
    drop(created);
    let probe = File::open(&dir).unwrap();
    let start = std::time::Instant::now();
    let now = || match probe.try_lock() {
        Ok(()) => {
            probe.unlock().unwrap();
            start
        }
        Err(std::fs::TryLockError::WouldBlock) => start + super::BUSY_TIMEOUT,
        Err(error) => panic!("probe the directory lock: {error}"),
    };
    let result = IntakeSpool::enter_then(
        &dir,
        connect,
        |dir| File::open(dir),
        &File::sync_all,
        now,
        |_, _| panic!("the directory lock was free"),
    );
    assert_eq!(
        result.map(drop),
        Err(OpenError::io(super::LIVE)(
            std::fs::TryLockError::WouldBlock.into()
        ))
    );
    probe.try_lock().expect("refusal releases the directory");
    case.remove();
}

#[test]
fn a_late_gate_lock_is_refused() {
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    let result = super::until(
        || elapsed.get(),
        || {
            elapsed.set(super::BUSY_TIMEOUT + super::RETRY);
            Ok(())
        },
    );
    assert_eq!(
        result,
        Err(OpenError::io(super::LIVE)(
            std::fs::TryLockError::WouldBlock.into()
        ))
    );
}

#[test]
fn an_open_lock_retry_requires_time_left_after_the_wait() {
    use super::{BUSY_TIMEOUT, RETRY};
    for (remaining, after, sleep, retry) in [
        (RETRY / 2, BUSY_TIMEOUT, Some(RETRY / 2), false),
        (RETRY / 2, BUSY_TIMEOUT + RETRY, Some(RETRY / 2), false),
        (RETRY * 2, BUSY_TIMEOUT - RETRY, Some(RETRY), true),
        (Duration::ZERO, BUSY_TIMEOUT, None, false),
    ] {
        let elapsed = std::cell::Cell::new(BUSY_TIMEOUT - remaining);
        let slept = std::cell::Cell::new(None);
        let allowed = super::wait_to_retry(
            || elapsed.get(),
            |duration| {
                slept.set(Some(duration));
                elapsed.set(after);
            },
        );
        assert_eq!(allowed, retry, "elapsed after the wait: {after:?}");
        assert_eq!(slept.get(), sleep);
    }
}

#[test]
fn a_second_opener_is_held_while_a_log_s_maker_finishes_its_open() {
    use std::cell::RefCell;
    use std::sync::Mutex;
    type Second = Option<(
        Result<Result<Position, tod_core::port_error::PortError>, OpenError>,
        Duration,
    )>;
    let mut case = case("held-opener");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    let path = dir.join(FILE_NAME);
    let log = super::sidecar(&path, "-wal");
    let parked = case.file(super::sidecar(&path, "-wal-parked"));
    let live = RefCell::new(Some(created));
    let second: Arc<Mutex<Second>> = Arc::default();
    let join = |at: &Path| {
        let Some(created) = live.borrow_mut().take() else {
            return connect(at);
        };
        std::fs::hard_link(&log, &parked).expect("park a link to the log");
        drop(created);
        assert!(
            super::absent(&log),
            "the last handle's close removes the log"
        );
        std::fs::hard_link(&parked, &log).expect("put the parked log back at its name");
        std::fs::remove_file(&parked).expect("remove the parked name");
        let mut connection = connect(at)?;
        let (dir, name, second) = (dir.clone(), name.clone(), Arc::clone(&second));
        let mut fired = false;
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if !fired && matches!(context.action, AuthAction::Read { .. }) {
                    fired = true;
                    let began = std::time::Instant::now();
                    let opened = IntakeSpool::open(&dir);
                    let took = began.elapsed();
                    let appended = opened.map(|handle| handle.append(&name, &arrival("b")));
                    *second.lock().expect("the second opener's slot") = Some((appended, took));
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        Ok(connection)
    };
    let refused = std::cell::Cell::new(None);
    let sync = |handle: &File| {
        let gate = File::open(dir.join(super::LOCK_FILE));
        let held = |gate: File| matches!(gate.try_lock(), Err(std::fs::TryLockError::WouldBlock));
        refused.set(Some(gate.is_ok_and(held)));
        handle.sync_all()
    };
    let joined =
        IntakeSpool::enter(&dir, join, |at: &Path| File::open(at), &sync).expect("the join");
    let (answer, took) = second
        .lock()
        .expect("the second opener's slot")
        .take()
        .expect("the second opener ran inside the joiner's first read");
    assert_eq!(
        answer,
        Err(OpenError::Failed {
            step: super::LIVE,
            code: 0
        }),
        "the second opener, started inside the joiner's first read, gets no handle"
    );
    assert!(
        took >= super::BUSY_TIMEOUT,
        "the second opener waits its busy timeout at the opening lock"
    );
    assert_eq!(
        refused.get(),
        Some(true),
        "the opening lock stands through the joiner's sync"
    );
    let opened = IntakeSpool::open(&dir).expect("a new open once the join has returned");
    let batch = opened.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival("a")],
        "the first delivery stands alone"
    );
    drop((opened, joined));
    case.remove();
}

fn kinds(dir: &Path) -> Vec<(std::ffi::OsString, bool, bool)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("list the directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let kind = entry.file_type().expect("a kind");
            (entry.file_name(), kind.is_file(), kind.is_symlink())
        })
        .collect();
    found.sort();
    found
}

#[test]
fn a_directory_without_a_usable_opening_lock_opens_one_handle_at_a_time() {
    use std::os::unix::fs::PermissionsExt;
    let refused = Err(OpenError::Failed {
        step: super::LIVE,
        code: 0,
    });
    let serves = |handle: &IntakeSpool, expected: &[Arrival]| {
        let name = source("producer");
        let taken = handle.append(&name, &arrival("a")).expect("append");
        let batch = handle.read(&name, Position::START, 8).expect("read");
        assert_eq!(
            (batch.arrivals(), batch.position()),
            (expected, taken),
            "the handle reads its append behind the earlier deliveries"
        );
        handle.ack(&name, taken).expect("ack");
        assert_eq!(handle.acked(&name), Ok(taken), "the handle acknowledges");
        let automatic: i64 = handle
            .lock()
            .as_ref()
            .expect("a live connection")
            .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
            .expect("read the automatic checkpoint's setting");
        assert_eq!(
            automatic, 0,
            "the handle's connection runs no automatic checkpoint"
        );
    };
    let refuses = |dir: &Path, what: &str| {
        let began = std::time::Instant::now();
        assert_eq!(IntakeSpool::open(dir).map(drop), refused, "{what}");
        assert!(
            began.elapsed() >= super::BUSY_TIMEOUT,
            "{what} waits its busy timeout"
        );
    };
    let seed = |created: &IntakeSpool| {
        created
            .append(&source("producer"), &arrival("old"))
            .expect("append before the fallback open")
    };
    let reads = |handle: &IntakeSpool, old: Position| {
        let batch = handle
            .read(&source("producer"), Position::START, 8)
            .expect("read");
        assert_eq!(
            (batch.arrivals(), batch.position()),
            (&[arrival("old")][..], old),
            "the fallback handle reads the earlier handle's delivery at its position"
        );
    };
    let removed = || {
        let mut case = case("lock-removed");
        let (dir, created) = spool(&mut case);
        let old = seed(&created);
        drop(created);
        let lock = dir.join(super::LOCK_FILE);
        std::fs::remove_file(&lock).expect("remove spool.lock by name");
        let before = kinds(&dir);
        let first = IntakeSpool::open(&dir).expect("open without spool.lock");
        reads(&first, old);
        serves(&first, &[arrival("old"), arrival("a")]);
        refuses(&dir, "a second open beside it");
        assert!(super::absent(&lock), "open makes no spool.lock");
        std::fs::write(&lock, []).expect("put a regular spool.lock at the name");
        std::fs::set_permissions(&lock, PermissionsExt::from_mode(0o600)).expect("set 0600");
        refuses(&dir, "a second open under the opening lock");
        drop(first);
        drop(IntakeSpool::open(&dir).expect("a second open once the first closed"));
        std::fs::remove_file(&lock).expect("remove the case's spool.lock");
        assert_eq!(
            kinds(&dir),
            before,
            "the directory's entries stand as they were"
        );
        case.remove();
    };
    let linked = || {
        let mut case = case("lock-linked");
        let (dir, created) = spool(&mut case);
        let old = seed(&created);
        drop(created);
        let lock = dir.join(super::LOCK_FILE);
        let target = case.file(case.path().join("lock-target"));
        std::fs::write(&target, []).expect("make a regular file");
        std::fs::remove_file(&lock).expect("remove spool.lock by name");
        std::os::unix::fs::symlink(&target, &lock).expect("link to a regular file");
        let before = kinds(&dir);
        let first = IntakeSpool::open(&dir).expect("open beside a link at the name");
        reads(&first, old);
        serves(&first, &[arrival("old"), arrival("a")]);
        refuses(&dir, "a second open beside it");
        drop(first);
        drop(IntakeSpool::open(&dir).expect("a second open once the first closed"));
        assert_eq!(
            kinds(&dir),
            before,
            "the directory's entries stand as they were"
        );
        case.remove();
    };
    let nested = || {
        let mut case = case("lock-directory");
        let (dir, created) = spool(&mut case);
        let old = seed(&created);
        drop(created);
        let lock = dir.join(super::LOCK_FILE);
        std::fs::remove_file(&lock).expect("remove spool.lock by name");
        std::fs::create_dir(&lock).expect("put a directory at the name");
        let before = kinds(&dir);
        let first = IntakeSpool::open(&dir).expect("open beside a directory at the name");
        reads(&first, old);
        serves(&first, &[arrival("old"), arrival("a")]);
        refuses(&dir, "a second open beside it");
        drop(first);
        drop(IntakeSpool::open(&dir).expect("a second open once the first closed"));
        assert_eq!(
            kinds(&dir),
            before,
            "the directory's entries stand as they were"
        );
        std::fs::remove_dir(&lock).expect("remove the case's directory at the name");
        case.remove();
    };
    let after = || {
        let mut case = case("lock-removed-after");
        let (dir, created) = spool(&mut case);
        drop(created);
        let lock = dir.join(super::LOCK_FILE);
        let mut before = kinds(&dir);
        before.retain(|(name, _, _)| name.as_os_str() != super::LOCK_FILE);
        let first = IntakeSpool::open(&dir).expect("open under spool.lock");
        serves(&first, &[arrival("a")]);
        std::fs::remove_file(&lock).expect("remove spool.lock by name");
        refuses(&dir, "a second open beside it");
        drop(first);
        drop(IntakeSpool::open(&dir).expect("a second open once the first closed"));
        assert_eq!(
            kinds(&dir),
            before,
            "the directory's entries stand as they were"
        );
        case.remove();
    };
    let logged = || {
        let mut case = case("lock-removed-log-kept");
        let (dir, created) = spool(&mut case);
        created
            .lock()
            .as_ref()
            .expect("a live connection")
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
        let old = seed(&created);
        drop(created);
        let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
        assert!(
            std::fs::metadata(&log).is_ok_and(|log| log.len() > 32),
            "the earlier delivery stands in the log"
        );
        let lock = dir.join(super::LOCK_FILE);
        std::fs::remove_file(&lock).expect("remove spool.lock by name");
        let engine = |found: &mut Vec<(std::ffi::OsString, bool, bool)>| {
            found.retain(|(name, _, _)| {
                let name = name.to_string_lossy();
                !name.ends_with("-wal") && !name.ends_with("-shm")
            });
        };
        let mut before = kinds(&dir);
        engine(&mut before);
        let first = IntakeSpool::open(&dir).expect("open without spool.lock beside a log");
        reads(&first, old);
        serves(&first, &[arrival("old"), arrival("a")]);
        refuses(&dir, "a second open beside it");
        drop(first);
        drop(IntakeSpool::open(&dir).expect("a second open once the first closed"));
        let mut after = kinds(&dir);
        engine(&mut after);
        assert_eq!(after, before, "the directory's entries stand as they were");
        case.remove();
    };
    std::thread::scope(|scope| {
        let rows = [
            scope.spawn(removed),
            scope.spawn(linked),
            scope.spawn(nested),
            scope.spawn(after),
            scope.spawn(logged),
        ];
        for row in rows {
            row.join().expect("a row passes");
        }
    });
}

/// `record_locks` returns `(mode, start, end)` for each POSIX lock that `/proc/self/fdinfo` lists under a
/// descriptor of this process whose device and inode are those of `path`.
fn record_locks(path: &Path) -> Vec<(String, String, String)> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::symlink_metadata(path).expect("read the file's metadata");
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc/self/fd").expect("list the process's descriptors") {
        let entry = entry.expect("a descriptor's entry");
        let Ok(open) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if (open.dev(), open.ino()) != (file.dev(), file.ino()) {
            continue;
        }
        let info = std::fs::read_to_string(Path::new("/proc/self/fdinfo").join(entry.file_name()))
            .expect("read the descriptor's lock lines");
        for line in info.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if let ["lock:", _, "POSIX", _, mode, _, _, start, end] = fields[..] {
                found.push((mode.to_owned(), start.to_owned(), end.to_owned()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_lock_file_with_a_second_hard_link_admits_one_handle_and_the_engine_keeps_its_lock_on_the_main_file()
 {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut case = case("lock-hard-linked");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    let old = created
        .append(&name, &arrival("old"))
        .expect("append before the link");
    drop(created);
    let path = dir.join(FILE_NAME);
    let lock = dir.join(super::LOCK_FILE);
    let shared = |when: &str| {
        let second = File::open(&dir).expect("open the spool directory");
        match second.try_lock_shared() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("try the directory's lock {when}: {error}")
            }
        }
    };
    let exclusive = |when: &str| {
        let second = File::open(&dir).expect("open the spool directory");
        match second.try_lock() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("try the directory's lock exclusively {when}: {error}")
            }
        }
    };
    let entries = || {
        let mut found: Vec<_> = std::fs::read_dir(&dir)
            .expect("list the directory")
            .map(|entry| {
                let entry = entry.expect("an entry");
                let found = entry.metadata().expect("the entry's metadata");
                (
                    entry.file_name(),
                    found.is_file(),
                    found.ino(),
                    found.nlink(),
                )
            })
            .collect();
        found.sort();
        found
    };
    let refused = || {
        IntakeSpool::enter_then(
            &dir,
            connect,
            |at: &Path| File::open(at),
            &File::sync_all,
            std::time::Instant::now,
            |_, _| false,
        )
        .map(drop)
    };
    let unlocked = record_locks(&path);
    let gated = IntakeSpool::open(&dir).expect("open under a lock file of one link");
    let engine = record_locks(&path);
    assert!(
        unlocked.is_empty() && !engine.is_empty() && shared("beside the gated handle"),
        "under a lock file of one link the handle shares the directory's lock, and the process's \
         descriptors show the engine's lock on the main file beside the handle alone: {unlocked:?}, {engine:?}"
    );
    assert!(
        !exclusive("beside the gated handle"),
        "the gated handle holds the lock it shares: a second descriptor's exclusive try is refused"
    );
    drop(gated);
    assert!(
        exclusive("behind the gated handle's drop"),
        "the dropped handle was the lock's holder"
    );
    std::fs::remove_file(&lock).expect("remove spool.lock by name");
    std::fs::hard_link(&path, &lock)
        .expect("put a second name of spool.db at the lock file's name");
    let before = (entries(), std::fs::read(&path).expect("read the main file"));
    assert_eq!(
        IntakeSpool::open(&dir).map(drop),
        Err(OpenError::Failed {
            step: super::ONE_NAME,
            code: 0
        }),
        "a second name of spool.db at the lock file's name is refused at the one-name step"
    );
    assert_eq!(
        (
            record_locks(&path),
            (entries(), std::fs::read(&path).expect("read the main file"))
        ),
        (Vec::new(), before),
        "the refusal leaves no lock of the process on the main file, and the entries and the bytes as found"
    );
    std::fs::remove_file(&lock).expect("remove the second name of spool.db");
    std::fs::write(&lock, []).expect("put a regular spool.lock at the name");
    std::fs::set_permissions(&lock, PermissionsExt::from_mode(0o600)).expect("set 0600");
    let spare = case.file(case.path().join("spare-lock"));
    std::fs::hard_link(&lock, &spare).expect("give the lock file a second name");
    let before = (entries(), std::fs::read(&path).expect("read the main file"));
    let first = IntakeSpool::open(&dir).expect("open beside the linked lock file");
    assert_eq!(
        record_locks(&path),
        engine,
        "the engine's lock on the main file stands behind the open's return"
    );
    assert!(
        !shared("beside the first handle"),
        "the handle keeps the directory's lock exclusive"
    );
    assert_eq!(
        refused(),
        Err(OpenError::Failed {
            step: super::LIVE,
            code: 0
        }),
        "a second open beside the handle is refused at the directory's lock"
    );
    let batch = first.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (batch.arrivals(), batch.position(), record_locks(&path)),
        (&[arrival("old")][..], old, engine.clone()),
        "the handle reads the earlier handle's delivery, and the engine's lock stands behind the refused open"
    );
    drop(first);
    assert_eq!(
        (entries(), std::fs::read(&path).expect("read the main file")),
        before,
        "the open, the read and the close changed no entry of the directory and no byte of the main file"
    );
    let next = IntakeSpool::open(&dir).expect("a second open once the first closed");
    let taken = next.append(&name, &arrival("a")).expect("append");
    let batch = next.read(&name, Position::START, 8).expect("read");
    assert_eq!(
        (batch.arrivals(), batch.position()),
        (&[arrival("old"), arrival("a")][..], taken),
        "the handle reads its append behind the earlier delivery"
    );
    next.ack(&name, taken).expect("ack");
    assert_eq!(
        (next.acked(&name), record_locks(&path)),
        (Ok(taken), engine.clone()),
        "the handle acknowledges, and the engine's lock stands behind its writes"
    );
    drop(next);
    assert_eq!(
        entries(),
        before.0,
        "the directory's entries stand as they were"
    );
    let before = entries();
    let third = IntakeSpool::open(&dir).expect("open beside a lock file with a spare name");
    assert!(
        !shared("beside the third handle"),
        "a lock file on an inode of its own with a second link admits one handle too"
    );
    assert_eq!(third.last(&name), Ok(taken), "the third handle serves");
    drop(third);
    assert_eq!(
        entries(),
        before,
        "the directory's entries stand as they were"
    );
    case.remove();
}

#[test]
fn a_join_beside_a_shared_holder_with_no_log_opens_no_connection() {
    let mut case = case("join-no-log");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let held = File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold the lock that live handles hold");
    let connections = std::cell::Cell::new(0);
    let counting = |at: &Path| {
        connections.set(connections.get() + 1);
        connect(at)
    };
    let mut retries = 0;
    let refused = IntakeSpool::enter_then(
        &dir,
        counting,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| {
            retries += 1;
            held.unlock().expect("release the case's shared hold");
            let second = File::open(&dir).expect("open the spool directory again");
            second
                .try_lock()
                .expect("the refused join released its lock");
            drop(second);
            held.lock_shared().expect("take the shared hold again");
            false
        },
    );
    assert_eq!(
        (refused.map(drop), retries, connections.get()),
        (
            Err(OpenError::Failed {
                step: super::LIVE,
                code: 0
            }),
            1,
            0
        ),
        "a join that finds no log answers the live lock's step at its first declined retry, with no kept connection"
    );
    assert!(super::absent(&log), "the declined join makes no log");
    drop(held);
    let opened = IntakeSpool::open(&dir).expect("open once the holder has left");
    assert_eq!(
        opened.last(&source("idle")),
        Ok(at(BASE)),
        "the spool serves"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_join_refuses_a_spool_file_on_another_inode_than_the_one_it_began_with() {
    let mut case = case("join-replaced-inode");
    let (dir, created) = spool(&mut case);
    created
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let path = dir.join(FILE_NAME);
    let copy = case.file(super::sidecar(&path, "-copy"));
    let replaced = std::cell::Cell::new(false);
    let replace = |at: &Path| {
        if !replaced.replace(true) {
            std::fs::copy(&path, &copy).expect("copy spool.db");
            std::fs::rename(&copy, &path).expect("put the copy at the file's name");
        }
        connect(at)
    };
    let refused = IntakeSpool::enter_then(
        &dir,
        replace,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| false,
    );
    assert!(
        replaced.get(),
        "the copy took the file's name inside the join's connect"
    );
    assert_eq!(
        refused.map(drop),
        Err(OpenError::Failed {
            step: super::CHECK,
            code: 0
        }),
        "a join refuses a spool.db whose bytes are equal and whose inode is another"
    );
    drop(created);
    case.remove();
}

#[test]
fn a_first_open_keeps_the_directory_exclusive_through_its_sync_and_shares_it_at_its_return() {
    let mut case = case("exclusive-through-sync");
    let (dir, created) = spool(&mut case);
    drop(created);
    let shared = |when: &str| {
        let second = File::open(&dir).expect("open the spool directory");
        match second.try_lock_shared() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("try the directory's lock {when}: {error}")
            }
        }
    };
    let inside = std::cell::Cell::new(None);
    let sync = |handle: &File| {
        inside.set(Some(shared("inside the sync")));
        handle.sync_all()
    };
    let exclusive = |when: &str| {
        let second = File::open(&dir).expect("open the spool directory");
        match second.try_lock() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("try the directory's lock exclusively {when}: {error}")
            }
        }
    };
    let opened =
        IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync).expect("open");
    assert_eq!(
        (inside.get(), shared("behind the open")),
        (Some(false), true),
        "a second descriptor's shared try is refused inside the first open's sync and passes once the open has returned"
    );
    assert!(
        !exclusive("behind the open"),
        "the returned handle holds the lock it shares: a second descriptor's exclusive try is refused"
    );
    drop(opened);
    assert!(
        exclusive("behind the handle's drop"),
        "the dropped handle was the lock's holder"
    );
    case.remove();
}

#[test]
fn a_first_open_without_a_usable_opening_lock_syncs_the_directory_once() {
    let mut case = case("fallback-sync");
    let (dir, created) = spool(&mut case);
    drop(created);
    std::fs::remove_file(dir.join(super::LOCK_FILE)).expect("remove spool.lock by name");
    let synced = std::cell::Cell::new(0);
    let sync = |handle: &File| {
        synced.set(synced.get() + 1);
        handle.sync_all()
    };
    let opened = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync)
        .expect("open without spool.lock");
    assert_eq!(
        (synced.get(), opened.last(&source("idle"))),
        (1, Ok(at(BASE))),
        "the open syncs the directory's handle once and its handle serves"
    );
    drop(opened);
    let failing = |_: &File| Err(std::io::Error::from_raw_os_error(5));
    let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &failing);
    assert_eq!(
        refused.map(drop),
        Err(OpenError::Failed {
            step: super::DIR_SYNC,
            code: 5
        }),
        "a failed sync of the directory's handle refuses the open"
    );
    let retries = std::cell::Cell::new(0);
    let next = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| {
            retries.set(retries.get() + 1);
            false
        },
    );
    assert_eq!(
        (next.map(drop), retries.get()),
        (Ok(()), 0),
        "the refused open released the directory's lock: the next open takes it at its first try"
    );
    case.remove();
}

#[test]
fn a_handle_that_fails_without_a_usable_opening_lock_releases_the_directory() {
    let mut case = case("fallback-failed-handle");
    let (dir, created) = spool(&mut case);
    drop(created);
    std::fs::remove_file(dir.join(super::LOCK_FILE)).expect("remove spool.lock by name");
    let free = |when: &str| {
        let second = File::open(&dir).expect("open the spool directory");
        match second.try_lock() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("try the directory's lock {when}: {error}")
            }
        }
    };
    let handle = IntakeSpool::open(&dir).expect("open without spool.lock");
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    assert!(
        !free("beside the live handle"),
        "the live handle holds the directory's lock"
    );
    other(&dir, Duration::from_secs(5))
        .execute("DELETE FROM source", [])
        .expect("delete the source row beside its delivery");
    let failed = handle.last(&name).expect_err("the planted damage");
    assert_eq!(
        failed.detail(),
        "the source's stored deliveries are damaged",
        "the planted damage fails the handle"
    );
    assert!(
        free("beside the failed handle"),
        "the failed handle released the directory's lock"
    );
    drop(handle);
    case.remove();
}

#[test]
fn create_makes_the_lock_file_between_the_directory_handles_open_and_its_first_sync() {
    use std::os::unix::fs::PermissionsExt;
    let mut case = case("lock-before-sync");
    let dir = case.spool("spool");
    let parent = case.path().canonicalize().expect("the parent's path");
    let (socket, _peer) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    let opened = std::cell::Cell::new(None);
    let failed = IntakeSpool::make(&dir, Timestamp::from_millis(NOW), |path| {
        if path == parent {
            return File::open(path);
        }
        opened.set(Some(super::absent(&path.join(super::LOCK_FILE))));
        Ok(File::from(std::os::fd::OwnedFd::from(socket.try_clone()?)))
    });
    assert_eq!(
        (failed.map(drop), opened.get()),
        (
            Err(OpenError::Failed {
                step: super::DIR_SYNC,
                code: 22
            }),
            Some(true)
        ),
        "create opens the directory's handle while spool.lock is absent and stops at that handle's first sync"
    );
    let lock = std::fs::symlink_metadata(dir.join(super::LOCK_FILE))
        .expect("spool.lock stands when the first directory sync runs");
    assert!(
        lock.is_file() && lock.len() == 0 && lock.permissions().mode() & 0o777 == 0o600,
        "spool.lock is an empty regular file of mode 0600 at the first directory sync"
    );
    case.remove();
}

#[test]
fn create_answers_the_step_of_a_file_it_cannot_make() {
    for (name, step) in [
        (super::LOCK_FILE, "create the spool's lock file"),
        (FILE_NAME, "create the spool file"),
    ] {
        let mut case = case("making-refused");
        let dir = case.spool("spool");
        let parent = case.path().canonicalize().expect("the parent's path");
        let planted = std::cell::Cell::new(false);
        let failed = IntakeSpool::make(&dir, Timestamp::from_millis(NOW), |path| {
            if path != parent {
                std::fs::write(path.join(name), b"planted").expect("put an entry at the name");
                planted.set(true);
            }
            File::open(path)
        });
        assert!(
            planted.get(),
            "the entry stood at the name before create made its files"
        );
        assert_eq!(
            failed.map(drop),
            Err(OpenError::Failed { step, code: 17 }),
            "create answers the making of {name} with the system's code for an existing entry"
        );
        assert_eq!(
            std::fs::read(dir.join(name)).expect("read the entry"),
            b"planted",
            "create leaves the entry it met at {name}"
        );
        case.remove();
    }
}

/// A failed sync of the directory handle refuses `open`, first handle or joiner, at its first call: a sync
/// function that fails once and passes after is called once, and its error is the answer.
#[test]
fn a_failed_directory_sync_at_open_is_answered_without_a_second_sync() {
    let mut case = case("held-sync-once");
    let (dir, created) = spool(&mut case);
    drop(created);
    fn once(calls: &AtomicU64) -> impl Fn(&File) -> std::io::Result<()> + '_ {
        move |handle: &File| {
            if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            handle.sync_all()
        }
    }
    let sync_error = Err(OpenError::Failed {
        step: "sync the spool directory",
        code: 5,
    });
    let first = AtomicU64::new(0);
    let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &once(&first));
    assert_eq!(
        (refused.map(drop), first.load(Ordering::Relaxed)),
        (sync_error.clone(), 1),
        "a first open answers the failed sync and syncs once"
    );
    let live = IntakeSpool::open(&dir).expect("open");
    let joiner = AtomicU64::new(0);
    let joined = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &once(&joiner));
    assert_eq!(
        (joined.map(drop), joiner.load(Ordering::Relaxed)),
        (sync_error, 1),
        "a joining open answers the failed sync and syncs once"
    );
    drop(live);
    case.remove();
}

#[test]
fn a_refused_setting_of_the_automatic_checkpoint_fails_the_adoption() {
    let mut case = case("autocheckpoint-refused");
    let (dir, created) = spool(&mut case);
    drop(created);
    let denied = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&denied);
    let mut connection = other(&dir, Duration::from_secs(5));
    connection
        .authorizer(Some(move |context: AuthContext<'_>| match context.action {
            AuthAction::Pragma { pragma_name, .. }
                if pragma_name.eq_ignore_ascii_case("wal_autocheckpoint") =>
            {
                seen.fetch_add(1, Ordering::Relaxed);
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }))
        .expect("install the authorizer");
    let refused = IntakeSpool::adopt(
        connection,
        &dir.join(FILE_NAME),
        None,
        None,
        &File::sync_all,
    );
    assert_eq!(
        refused.map(drop),
        Err(OpenError::Failed {
            step: "turn the automatic checkpoint off",
            code: 23
        }),
        "a refused setting answers its step and the engine's code"
    );
    assert_eq!(
        denied.load(Ordering::Relaxed),
        1,
        "the denial was reached once"
    );
    case.remove();
    let mut case = self::case("autocheckpoint-refused-open");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let denied = Arc::new(AtomicU64::new(0));
    let steps = Arc::new(std::sync::Mutex::new(Vec::new()));
    let deny = |at: &Path| {
        let (seen, steps) = (Arc::clone(&denied), Arc::clone(&steps));
        let mut connection = connect(at)?;
        connection
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("wal_autocheckpoint") =>
                {
                    seen.fetch_add(1, Ordering::Relaxed);
                    steps.lock().expect("the steps' lock").push("setting");
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            }))
            .expect("install the authorizer");
        Ok(connection)
    };
    let synced = std::cell::Cell::new(0);
    let sync = |handle: &File| {
        synced.set(synced.get() + 1);
        steps.lock().expect("the steps' lock").push("sync");
        handle.sync_all()
    };
    let refused = IntakeSpool::enter(&dir, deny, |at: &Path| File::open(at), &sync);
    assert_eq!(
        (
            refused.map(drop),
            denied.load(Ordering::Relaxed),
            synced.get()
        ),
        (
            Err(OpenError::Failed {
                step: "turn the automatic checkpoint off",
                code: 23
            }),
            1,
            1
        ),
        "an open's refused setting answers its step behind the checked sync of the log it made"
    );
    assert_eq!(
        *steps.lock().expect("the steps' lock"),
        ["sync", "setting"],
        "the open tries the setting once its directory sync has returned"
    );
    let opened = IntakeSpool::open(&dir).expect("the next open");
    assert_eq!(
        opened.last(&source("producer")),
        Ok(at(BASE)),
        "the spool serves"
    );
    drop(opened);
    case.remove();
}

#[test]
fn a_full_log_write_whose_rollback_fails_answers_log_full_and_closes_the_handle() {
    for row in ["rollback-append", "rollback-ack"] {
        let mut case = case(row);
        let (dir, created) = spool(&mut case);
        drop(created);
        let (mut handle, statements) = counted(&dir, Duration::from_millis(20));
        let name = source("producer");
        handle.append(&name, &arrival("a")).expect("append");
        fill(&mut handle);
        let acknowledging = row == "rollback-ack";
        if !acknowledging {
            handle.frames += super::GROWTH;
        }
        statements.rollback.store(true, Ordering::Relaxed);
        let answer = if acknowledging {
            handle.ack(&name, at(BASE + 1)).map(drop)
        } else {
            handle.append(&name, &arrival("b")).map(drop)
        };
        let answer = answer.expect_err("a full log whose rollback is denied");
        assert_eq!(
            (answer.kind(), answer.detail()),
            (PortErrorKind::Unavailable, super::LOG_FULL),
            "{row}: the failed rollback preserves the full-log detail"
        );
        assert_eq!(
            (
                statements.counts(),
                statements.denials.load(Ordering::Relaxed) >= 1
            ),
            ([0, 0, 0], true),
            "{row}: the rollback was denied and no checkpoint statement ran"
        );
        assert!(handle.lock().is_none(), "{row}: the handle closed");
        drop(handle);
        let opened = IntakeSpool::open(&dir).expect("open again");
        assert_eq!(
            (opened.last(&name), opened.acked(&name)),
            (Ok(at(BASE + 1)), Ok(at(BASE))),
            "{row}: no position moved"
        );
        drop(opened);
        case.remove();
    }
    let row = "rollback-budget";
    let mut case = case(row);
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_millis(20));
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    handle.budget = pragma(&handle, "page_count");
    assert_eq!(
        pragma(&handle, "freelist_count"),
        0,
        "{row}: the used pages stand at the lowered budget"
    );
    assert_eq!(
        (handle.append(&name, &arrival("b")), handle.last(&name)),
        (file_full(), Ok(at(BASE + 1))),
        "{row}: the control: behind an allowed rollback the refused handle goes on"
    );
    let writes = statements.writes.load(Ordering::Relaxed);
    statements.rollback.store(true, Ordering::Relaxed);
    let answer = handle
        .append(&name, &arrival("b"))
        .expect_err("an append at the budget whose rollback is denied");
    assert_eq!(
        (answer.kind(), answer.detail()),
        (PortErrorKind::Unavailable, super::FILE_FULL),
        "{row}: the failed rollback preserves the size budget's detail"
    );
    assert_eq!(
        (
            statements.counts(),
            statements.denials.load(Ordering::Relaxed),
            statements.writes.load(Ordering::Relaxed)
        ),
        ([0, 0, 0], 1, writes),
        "{row}: the rollback was denied once, and no checkpoint or write statement ran"
    );
    assert!(handle.lock().is_none(), "{row}: the handle closed");
    drop(handle);
    let opened = IntakeSpool::open(&dir).expect("open again");
    assert_eq!(
        (opened.last(&name), opened.acked(&name)),
        (Ok(at(BASE + 1)), Ok(at(BASE))),
        "{row}: no position moved"
    );
    drop(opened);
    case.remove();
}

/// `two_commits` closes the spool and returns its directory and the log length after delivery `a`, before the
/// second commit.
fn two_commits(case: &mut Scratch, ack: bool) -> (PathBuf, u64) {
    let (dir, mut handle) = spool(case);
    handle.threshold = u64::MAX;
    let name = source("producer");
    handle.append(&name, &arrival("first")).expect("append");
    {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        let busy: i64 = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .expect("fold the first delivery into the file");
        assert_eq!(busy, 0, "the truncating checkpoint completes");
        connection
            .set_db_config(super::HOLD, true)
            .expect("keep the log at close");
    }
    handle.append(&name, &arrival("a")).expect("append");
    let saved = log_length(&dir);
    if ack {
        handle.ack(&name, at(BASE + 1)).expect("acknowledge");
    } else {
        handle.append(&name, &arrival("b")).expect("append");
    }
    drop(handle);
    assert!(
        log_length(&dir) > saved,
        "the second commit stands past the saved length behind the close"
    );
    (dir, saved)
}

fn second_commit(ack: bool) -> (Position, Position, Vec<Arrival>) {
    if ack {
        (at(BASE + 2), at(BASE + 1), vec![arrival("a")])
    } else {
        let deliveries = vec![arrival("first"), arrival("a"), arrival("b")];
        (at(BASE + 3), at(BASE), deliveries)
    }
}

fn account(handle: &IntakeSpool) -> (Position, Position, Vec<Arrival>) {
    let name = source("producer");
    let batch = handle.read(&name, Position::START, 8).expect("read");
    let (last, acked) = (handle.last(&name), handle.acked(&name));
    (
        last.expect("last"),
        acked.expect("acked"),
        batch.arrivals().to_vec(),
    )
}

fn log_length(dir: &Path) -> u64 {
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    std::fs::symlink_metadata(log)
        .expect("the log stands")
        .len()
}

fn files(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    let main = dir.join(FILE_NAME);
    let log = super::sidecar(&main, "-wal");
    let read = |path: &Path| std::fs::read(path).expect("read the file");
    (read(&main), read(&log))
}

fn synced(handle: &File, dir: &Path) -> (&'static str, u64) {
    use std::os::unix::fs::MetadataExt;
    let found = handle.metadata().expect("read the synced file");
    let log = std::fs::symlink_metadata(super::sidecar(&dir.join(FILE_NAME), "-wal"));
    let same = |log: &std::fs::Metadata| (log.dev(), log.ino()) == (found.dev(), found.ino());
    let name = match &log {
        _ if found.is_dir() => "directory",
        Ok(log) if same(log) => "log",
        _ => "another file",
    };
    (name, log.map_or(0, |log| log.len()))
}

type Calls = std::cell::RefCell<Vec<(&'static str, u64)>>;

fn recording<'a>(calls: &'a Calls, dir: &'a Path) -> impl Fn(&File) -> std::io::Result<()> + 'a {
    move |handle: &File| {
        calls.borrow_mut().push(synced(handle, dir));
        handle.sync_all()
    }
}

fn pragmas(
    at: &Path,
    mut judge: impl FnMut(&str, Option<&str>) -> Authorization + Send + 'static,
) -> Result<Connection, OpenError> {
    watching(at, move |action| match action {
        AuthAction::Pragma {
            pragma_name,
            pragma_value,
        } => judge(pragma_name, pragma_value),
        _ => Authorization::Allow,
    })
}

fn watching(
    at: &Path,
    mut judge: impl FnMut(AuthAction<'_>) -> Authorization + Send + 'static,
) -> Result<Connection, OpenError> {
    let mut connection = connect(at)?;
    connection
        .busy_timeout(Duration::ZERO)
        .expect("set a zero busy timeout");
    let judged = move |context: AuthContext<'_>| judge(context.action);
    connection
        .authorizer(Some(judged))
        .expect("install the authorizer");
    Ok(connection)
}

fn checkpoint_pragma(pragma: &str) -> bool {
    pragma.eq_ignore_ascii_case("wal_checkpoint")
}

fn checkpoint_mode(pragma: &str, value: Option<&str>, mode: &str) -> bool {
    checkpoint_pragma(pragma) && value.is_some_and(|value| value.eq_ignore_ascii_case(mode))
}

fn counting(
    count: &Arc<AtomicU64>,
    deny: bool,
) -> impl Fn(&Path) -> Result<Connection, OpenError> + use<> {
    let count = Arc::clone(count);
    move |at: &Path| {
        let seen = Arc::clone(&count);
        pragmas(at, move |pragma, value| {
            if !checkpoint_pragma(pragma) {
                return Authorization::Allow;
            }
            seen.fetch_add(1, Ordering::Relaxed);
            if deny && checkpoint_mode(pragma, value, "truncate") {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        })
    }
}

/// `settled` waits until all conflicting locks on the spool directory clear.
fn settled(dir: &Path) {
    let probe = File::open(dir).expect("open the spool directory");
    probe.lock().expect("take the directory's lock");
    probe.unlock().expect("release the directory's lock");
}

const HELD: &str = "under the exclusive lock";
const SHARED: &str = "beside no exclusive lock";

fn lock_seen(dir: &Path) -> &'static str {
    let probe = File::open(dir).expect("open the spool directory");
    match probe.try_lock_shared() {
        Ok(()) => {
            probe.unlock().expect("release the probe's lock");
            SHARED
        }
        Err(std::fs::TryLockError::WouldBlock) => HELD,
        Err(std::fs::TryLockError::Error(_)) => "beside a failed lock probe",
    }
}

fn gate_seen(dir: &Path) -> &'static str {
    let probe = File::open(dir.join(super::LOCK_FILE)).expect("open the opening lock's file");
    match probe.try_lock_shared() {
        Ok(()) => {
            probe.unlock().expect("release the probe's lock");
        }
        Err(std::fs::TryLockError::WouldBlock) => return "under the opening lock",
        Err(std::fs::TryLockError::Error(_)) => return "beside a failed gate probe",
    }
    match probe.try_lock() {
        Ok(()) => {
            probe.unlock().expect("release the probe's lock");
            "beside no opening lock"
        }
        Err(std::fs::TryLockError::WouldBlock) => "beside a shared opening lock",
        Err(std::fs::TryLockError::Error(_)) => "beside a failed gate probe",
    }
}

const OWN_SHARED: &str = "under the opener's shared lock";

/// `holder` is the case's one other lock on the spool directory. While it is released, a refused exclusive
/// probe beside an admitted shared probe shows a shared lock that the opener holds.
fn opener_seen(dir: &Path, holder: &File) -> &'static str {
    use std::fs::TryLockError;
    let refused = |exclusive: bool| {
        let probe = File::open(dir).expect("open the spool directory");
        let tried = if exclusive {
            probe.try_lock()
        } else {
            probe.try_lock_shared()
        };
        match tried {
            Ok(()) => {
                probe.unlock().expect("release the probe's lock");
                Some(false)
            }
            Err(TryLockError::WouldBlock) => Some(true),
            Err(TryLockError::Error(_)) => None,
        }
    };
    holder.unlock().expect("release the fixture's lock");
    let seen = match (refused(false), refused(true)) {
        (Some(false), Some(true)) => OWN_SHARED,
        (Some(true), Some(true)) => "under the opener's exclusive lock",
        (Some(false), Some(false)) => "beside no lock of the opener",
        _ => "beside a failed lock probe",
    };
    holder
        .try_lock_shared()
        .expect("hold the directory's lock shared again");
    seen
}

#[derive(Debug, PartialEq)]
enum ImageLock {
    Exclusive,
    NoLockFile,
    Shared,
}

fn opened_image(ack: bool, lock: ImageLock) {
    let mut case = case("open-image");
    let (dir, saved) = two_commits(&mut case, ack);
    let found = log_length(&dir);
    let holder = File::open(&dir).expect("open the spool directory");
    let (held, gated) = match lock {
        ImageLock::Exclusive => {
            settled(&dir);
            (HELD, true)
        }
        ImageLock::NoLockFile => {
            std::fs::remove_file(dir.join(super::LOCK_FILE))
                .expect("remove the opening lock's file");
            (HELD, false)
        }
        ImageLock::Shared => {
            holder
                .try_lock_shared()
                .expect("hold the directory's lock shared");
            (SHARED, true)
        }
    };
    let (calls, locks) = (Calls::default(), std::cell::RefCell::new(Vec::new()));
    let recorded = recording(&calls, &dir);
    let sync = |handle: &File| {
        let gate = if gated {
            gate_seen(&dir)
        } else {
            "no lock file"
        };
        locks.borrow_mut().push((lock_seen(&dir), gate));
        recorded(handle)
    };
    let handle =
        IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync).expect("open");
    stands(&handle, 5_000, "the open's step");
    let leg = format!("acknowledged {ack}, {lock:?}");
    assert_eq!(
        calls.take(),
        [("directory", found), ("log", found), ("log", 0)],
        "{leg}: the directory's sync, then the log's at its length and the emptied log's"
    );
    let gate = if gated {
        "under the opening lock"
    } else {
        "no lock file"
    };
    assert_eq!(
        locks.take(),
        [(held, gate), (held, gate), (held, gate)],
        "{leg}: the locks at each sync"
    );
    if lock == ImageLock::NoLockFile {
        assert!(
            lock_seen(&dir) == HELD && super::absent(&dir.join(super::LOCK_FILE)),
            "the open without a usable lock file keeps the directory's lock exclusive"
        );
    }
    let image = case.image(&dir, saved, "image");
    let imaged = IntakeSpool::open(&image).expect("the image opens");
    assert_eq!(
        account(&imaged),
        second_commit(ack),
        "{leg}: the image holds the second commit"
    );
    drop(imaged);
    assert_eq!(log_length(&dir), 0, "{leg}: the open emptied the log");
    assert_eq!(
        account(&handle),
        second_commit(ack),
        "{leg}: the handle reads the same rows"
    );
    drop((handle, holder));
    case.remove();
}

#[test]
fn an_open_under_the_exclusive_lock_leaves_the_logs_commits_in_the_image() {
    for (ack, lock) in [
        (false, ImageLock::Exclusive),
        (true, ImageLock::Exclusive),
        (false, ImageLock::NoLockFile),
    ] {
        opened_image(ack, lock);
    }
}

#[test]
fn an_open_under_the_shared_lock_whose_check_passed_leaves_the_logs_commits_in_the_image() {
    opened_image(false, ImageLock::Shared);
}

#[test]
fn an_open_under_the_shared_lock_holds_its_own_lock_through_the_step() {
    use std::sync::Mutex;
    let mut case = case("shared-own-lock");
    let (dir, _) = two_commits(&mut case, false);
    let found = log_length(&dir);
    let holder = Arc::new(File::open(&dir).expect("open the spool directory"));
    holder
        .try_lock_shared()
        .expect("hold the directory's lock shared");
    let events = Arc::new(Mutex::new(Vec::new()));
    let (seen, at_dir, fixture) = (Arc::clone(&events), dir.clone(), Arc::clone(&holder));
    let hooked = move |at: &Path| {
        let (seen, dir, holder) = (Arc::clone(&seen), at_dir.clone(), Arc::clone(&fixture));
        pragmas(at, move |pragma, _| {
            if checkpoint_pragma(pragma) {
                let event = ("checkpoint", opener_seen(&dir, &holder), log_length(&dir));
                seen.lock().expect("the events' lock").push(event);
            }
            Authorization::Allow
        })
    };
    let sync = |handle: &File| {
        let (name, length) = synced(handle, &dir);
        let event = (name, opener_seen(&dir, &holder), length);
        events.lock().expect("the events' lock").push(event);
        handle.sync_all()
    };
    let handle = IntakeSpool::enter(&dir, hooked, |at: &Path| File::open(at), &sync)
        .expect("open under the shared lock");
    let record = std::mem::take(&mut *events.lock().expect("the events' lock"));
    assert_eq!(
        record,
        [
            ("directory", OWN_SHARED, found),
            ("log", OWN_SHARED, found),
            ("checkpoint", OWN_SHARED, found),
            ("log", OWN_SHARED, 0),
        ],
        "with the fixture's lock released, the opener's shared lock refuses an exclusive probe at each point"
    );
    assert_eq!(
        account(&handle),
        second_commit(false),
        "the deliveries read back"
    );
    drop((handle, holder));
    case.remove();
}

#[test]
fn a_busy_step_answers_busy_at_its_step_and_the_next_open_runs_it_again() {
    for (writer, leg) in [(false, "beside a reader"), (true, "beside a writer")] {
        let mut case = case("busy-step");
        let (dir, _) = two_commits(&mut case, false);
        let before = files(&dir);
        let peer = std::cell::RefCell::new(None);
        let statements = Arc::new(AtomicU64::new(0));
        let counted = counting(&statements, false);
        let started = |at: &Path| {
            let kept = counted(at)?;
            let other = other(&dir, Duration::ZERO);
            other
                .set_db_config(super::HOLD, true)
                .expect("keep the log at the peer's close");
            if writer {
                other
                    .execute_batch("BEGIN IMMEDIATE")
                    .expect("take the write lock");
            } else {
                other.execute_batch("BEGIN").expect("begin a read");
                other
                    .query_row("SELECT count(*) FROM delivery", [], |row| {
                        row.get::<_, i64>(0)
                    })
                    .expect("read at the log's end");
            }
            *peer.borrow_mut() = Some(other);
            Ok(kept)
        };
        let hold = |at: &Path| File::open(at);
        let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
        let sync = recording(&calls, &dir);
        let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
        let past = std::time::UNIX_EPOCH + Duration::from_secs(1 << 30);
        let time = || std::fs::metadata(&log).and_then(|found| found.modified());
        File::options()
            .write(true)
            .open(&log)
            .and_then(|log| log.set_modified(past))
            .expect("set the log's modification time");
        let refused = IntakeSpool::enter(&dir, started, hold, &sync);
        let busy = OpenError::Failed {
            step: "empty the spool's log",
            code: 5,
        };
        assert_eq!(refused.map(drop), Err(busy), "{leg}: the busy answer");
        assert_eq!(
            statements.load(Ordering::Relaxed),
            if writer { 0 } else { 1 },
            "{leg}: the refused open compiles the truncating statement where it took the write lock alone"
        );
        let length = u64::try_from(before.1.len()).expect("a length");
        let synced = if writer {
            &[][..]
        } else {
            &[("log", length)][..]
        };
        assert_eq!(
            calls.take(),
            [&[("directory", length)][..], synced].concat(),
            "{leg}: the refused open syncs the directory, and the log where it took the write lock"
        );
        let after = files(&dir);
        assert_eq!(after.1, before.1, "{leg}: the log keeps its bytes");
        assert_eq!(
            time().expect("read the log's time") == past,
            writer,
            "{leg}: the refused open writes the log where it took the write lock alone"
        );
        assert_eq!(
            after.0 == before.0,
            writer,
            "{leg}: the file changes beside the reader alone"
        );
        drop(peer.take());
        assert_eq!(
            files(&dir).1,
            before.1,
            "{leg}: the log stands behind the peer"
        );
        let handle =
            IntakeSpool::enter(&dir, counting(&count, false), hold, &sync).expect("the next open");
        assert_eq!(
            (count.load(Ordering::Relaxed), calls.take()),
            (1, vec![("directory", length), ("log", length), ("log", 0)]),
            "{leg}: the next open runs the step again and empties the log"
        );
        assert_eq!(
            log_length(&dir),
            0,
            "{leg}: the log holds 0 bytes behind the open"
        );
        assert_eq!(
            account(&handle),
            second_commit(false),
            "{leg}: the deliveries read back"
        );
        drop(handle);
        case.remove();
    }
}

#[test]
fn the_step_prepares_no_checkpoint_beside_an_absent_or_empty_log_and_syncs_one_that_stood() {
    let mut case = case("step-gate");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let sync = recording(&calls, &dir);
    let hold = |at: &Path| File::open(at);
    settled(&dir);
    let opened = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync)
        .expect("open beside an absent log");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (0, vec![("directory", 0)]),
        "beside an absent log: no checkpoint statement, and the directory's sync alone"
    );
    drop(opened);
    assert!(super::absent(&log), "a clean close removes the log");
    let peer = other(&dir, Duration::ZERO);
    peer.execute_batch("BEGIN IMMEDIATE")
        .expect("take the write lock");
    assert_eq!(
        log_length(&dir),
        0,
        "the peer's first read made an empty log"
    );
    settled(&dir);
    let opened = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync)
        .expect("open beside an empty log and a held write lock");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (0, vec![("directory", 0), ("log", 0)]),
        "beside an empty log that stood: no checkpoint statement, and one sync of the log"
    );
    drop((peer, opened));
    case.remove();
}

#[test]
fn a_joining_open_runs_no_step() {
    for (appended, late, leg) in [
        (true, false, "beside a log with bytes"),
        (false, false, "beside an empty log"),
        (
            false,
            true,
            "beside an empty log that gains a commit behind the check",
        ),
    ] {
        let mut case = case("joining-open");
        let (dir, created) = spool(&mut case);
        let name = source("producer");
        let live = if appended {
            created.append(&name, &arrival("a")).expect("append");
            created
        } else {
            drop(created);
            IntakeSpool::open(&dir).expect("a first open beside an absent log")
        };
        let before = files(&dir);
        assert_eq!(
            before.1.is_empty(),
            !appended,
            "{leg}: the live handle's log"
        );
        let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
        let sync = recording(&calls, &dir);
        let hold = |at: &Path| File::open(at);
        let counted = counting(&count, false);
        let behind = std::cell::RefCell::new(before);
        let connected = |file: &Path| {
            if late {
                live.append(&name, &arrival("late"))
                    .expect("append behind the check");
                *behind.borrow_mut() = files(&dir);
            }
            counted(file)
        };
        let joined = IntakeSpool::enter(&dir, connected, hold, &sync).expect("a joining open");
        assert_eq!(
            count.load(Ordering::Relaxed),
            0,
            "{leg}: no checkpoint statement"
        );
        let length = log_length(&dir);
        assert_eq!(
            calls.take(),
            [("directory", length)],
            "{leg}: the directory's sync alone"
        );
        assert_eq!(
            files(&dir),
            behind.take(),
            "{leg}: the file and the log keep their bytes"
        );
        if late {
            assert!(
                length > 0,
                "{leg}: the late commit's frames stand in the log"
            );
            assert_eq!(
                joined.last(&name),
                Ok(at(BASE + 1)),
                "{leg}: the joining handle reads the late commit"
            );
        }
        drop((joined, live));
        case.remove();
    }
}

fn reopens(dir: &Path, checkpoints: u64, record: &[(&'static str, u64)], leg: &str) {
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let sync = recording(&calls, dir);
    settled(dir);
    let hold = |at: &Path| File::open(at);
    let handle =
        IntakeSpool::enter(dir, counting(&count, false), hold, &sync).expect("the next open");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (checkpoints, record.to_vec()),
        "{leg}: the next open's step"
    );
    assert_eq!(log_length(dir), 0, "{leg}: the next open empties the log");
    assert_eq!(
        account(&handle),
        second_commit(false),
        "{leg}: the deliveries read back"
    );
}

#[test]
fn a_denied_checkpoint_refuses_the_open_at_the_step_and_copies_no_frame() {
    let mut case = case("denied-step");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let count = Arc::new(AtomicU64::new(0));
    let hold = |at: &Path| File::open(at);
    let calls = Calls::default();
    let sync = recording(&calls, &dir);
    let refused = IntakeSpool::enter(&dir, counting(&count, true), hold, &sync);
    let denied = OpenError::Failed {
        step: "empty the spool's log",
        code: 23,
    };
    assert_eq!(
        (refused.map(drop), count.load(Ordering::Relaxed)),
        (Err(denied), 1),
        "the denied truncating statement refuses the open"
    );
    let length = u64::try_from(before.1.len()).expect("a length");
    assert_eq!(
        calls.take(),
        [("directory", length), ("log", length)],
        "the refused open syncs the directory and the log at its length"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    reopens(
        &dir,
        1,
        &[("directory", length), ("log", length), ("log", 0)],
        "the denied statement",
    );
    case.remove();
}

#[test]
fn the_step_runs_behind_the_directory_sync_under_the_exclusive_lock_and_syncs_the_emptied_log() {
    use std::sync::Mutex;
    for fails in [false, true] {
        let mut case = case("step-order");
        let (dir, _) = two_commits(&mut case, false);
        let found = log_length(&dir);
        let past = std::time::UNIX_EPOCH + Duration::from_secs(1 << 30);
        let set_log_time_back = || {
            let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
            let log = File::options().write(true).open(log).expect("open the log");
            log.set_modified(past)
                .expect("set the log's modification time");
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let (seen, at_dir) = (Arc::clone(&events), dir.clone());
        let hooked = move |at: &Path| {
            let (seen, dir) = (Arc::clone(&seen), at_dir.clone());
            pragmas(at, move |pragma, value| {
                let name = if checkpoint_mode(pragma, value, "noop") {
                    "reading"
                } else if checkpoint_pragma(pragma) {
                    "checkpoint"
                } else if pragma.eq_ignore_ascii_case("synchronous") {
                    "sync level"
                } else {
                    return Authorization::Allow;
                };
                let event = (name, lock_seen(&dir), log_length(&dir));
                seen.lock().expect("the events' lock").push(event);
                Authorization::Allow
            })
        };
        let refuse = std::cell::Cell::new(fails.then_some(found));
        let sync = |handle: &File| {
            let (name, length) = synced(handle, &dir);
            let time = |file: &File| file.metadata().and_then(|found| found.modified());
            let name = match name {
                "log" if time(handle).expect("read the log's time") == past => "unwritten log",
                name => name,
            };
            let event = (name, lock_seen(&dir), length);
            events.lock().expect("the events' lock").push(event);
            if name == "log" && refuse.get() == Some(length) {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            handle.sync_all()
        };
        let record = || std::mem::take(&mut *events.lock().expect("the events' lock"));
        settled(&dir);
        set_log_time_back();
        let opened = IntakeSpool::enter(&dir, &hooked, |at: &Path| File::open(at), &sync);
        let order = [
            ("sync level", HELD, found),
            ("sync level", HELD, found),
            ("directory", HELD, found),
            ("log", HELD, found),
            ("checkpoint", HELD, found),
            ("log", HELD, 0),
        ];
        if !fails {
            assert_eq!(record(), order, "the step's order");
            drop(opened.expect("open"));
            case.remove();
            continue;
        }
        let failed = OpenError::Failed {
            step: "sync the spool's log",
            code: 5,
        };
        assert_eq!(
            (opened.map(drop), record(), log_length(&dir)),
            (Err(failed.clone()), order[..4].to_vec(), found),
            "a failed first sync of the log refuses the open ahead of the checkpoint"
        );
        refuse.set(Some(0));
        settled(&dir);
        set_log_time_back();
        let opened = IntakeSpool::enter(&dir, &hooked, |at: &Path| File::open(at), &sync);
        assert_eq!(
            (opened.map(drop), record()),
            (Err(failed.clone()), order.to_vec()),
            "a failed sync of the emptied log refuses the open"
        );
        settled(&dir);
        let again = IntakeSpool::enter(&dir, &hooked, |at: &Path| File::open(at), &sync);
        let retried = [
            ("sync level", HELD, 0),
            ("sync level", HELD, 0),
            ("directory", HELD, 0),
            ("log", HELD, 0),
        ];
        assert_eq!(
            (again.map(drop), record()),
            (Err(failed), retried.to_vec()),
            "a failed sync of the emptied log that stood refuses the next open with no checkpoint"
        );
        let calls = Calls::default();
        let sync = recording(&calls, &dir);
        settled(&dir);
        let handle = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync)
            .expect("the next open");
        assert_eq!(
            calls.take(),
            [("directory", 0), ("log", 0)],
            "the next open syncs the emptied log that stood"
        );
        assert_eq!(
            account(&handle),
            second_commit(false),
            "the deliveries read back"
        );
        drop(handle);
        case.remove();
    }
}

#[test]
fn a_log_cut_short_of_its_counted_frames_under_the_lock_refuses_the_open_and_copies_no_frame() {
    let mut case = case("cut-log");
    let (dir, _) = two_commits(&mut case, false);
    let found = log_length(&dir);
    let main = std::fs::read(dir.join(FILE_NAME)).expect("read the spool file");
    let (cut, at_log) = (found - 100, super::sidecar(&dir.join(FILE_NAME), "-wal"));
    let behind = Arc::new(AtomicU64::new(0));
    let (counted, armed) = (Arc::clone(&behind), Arc::new(AtomicBool::new(false)));
    let synced = Arc::clone(&armed);
    let hooked = move |at: &Path| {
        let (log, counted, read) = (at_log.clone(), Arc::clone(&counted), Arc::clone(&synced));
        let mut short = false;
        watching(at, move |action| {
            match action {
                AuthAction::Pragma { pragma_name, .. }
                    if short && checkpoint_pragma(pragma_name) =>
                {
                    counted.fetch_add(1, Ordering::Relaxed);
                }
                AuthAction::Transaction {
                    operation: TransactionOperation::Begin,
                } if read.swap(false, Ordering::Relaxed) => {
                    short = true;
                    set_len(&log, cut);
                }
                _ => {}
            }
            Authorization::Allow
        })
    };
    let calls = Calls::default();
    let recorded = recording(&calls, &dir);
    let sync = |handle: &File| {
        if handle.metadata().is_ok_and(|found| found.is_dir()) {
            armed.store(true, Ordering::Relaxed);
        }
        recorded(handle)
    };
    settled(&dir);
    PROBED.set(Some(dir.clone()));
    drop(positioned());
    let refused = IntakeSpool::enter(&dir, hooked, |at: &Path| File::open(at), &sync).map(drop);
    PROBED.set(None);
    let short = OpenError::Failed {
        step: "compare the log with the engine's index",
        code: 0,
    };
    assert_eq!(
        (refused, calls.take()),
        (Err(short), vec![("directory", found)]),
        "a log cut short of its admitted frames at the step's BEGIN refuses the open at the comparison"
    );
    assert_eq!(
        (behind.load(Ordering::Relaxed), positioned()),
        (0, vec![]),
        "no checkpoint statement is compiled behind the cut, and the step makes no positioned call of the log"
    );
    assert_eq!(
        (
            std::fs::read(dir.join(FILE_NAME)).expect("read the spool file"),
            log_length(&dir)
        ),
        (main, cut),
        "the spool file keeps its bytes and no checkpoint ran on the log"
    );
    case.remove();
}

#[test]
fn a_first_open_writes_the_log_again_under_the_write_lock_ahead_of_its_checkpoint() {
    use std::sync::Mutex;
    let mut case = case("second-write");
    let (dir, _) = two_commits(&mut case, false);
    let key = DeliveryKey::new("large").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let large = Arrival::new(key, kind, Vec::new(), vec![7; MAX_BODY_LEN]);
    let mut peer = short(&dir);
    peer.threshold = u64::MAX;
    for _ in 0..5 {
        peer.append(&source("producer"), &large)
            .expect("append a delivery longer than a piece");
    }
    let held = peer
        .lock()
        .as_ref()
        .map(|kept| kept.set_db_config(super::HOLD, true));
    held.expect("a live connection")
        .expect("keep the log at the peer's close");
    drop(peer);
    let frames = log_length(&dir);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    set_len(&log, frames + 65_536 + 24);
    let found = log_length(&dir);
    let planted = std::fs::read(&log).expect("read the log");
    assert!(
        frames > 5 << 20,
        "the log's frames span more than five pieces"
    );
    let written = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let (seen, at_dir) = (Arc::clone(&events), dir.clone());
    let hooked = move |at: &Path| {
        let (seen, dir) = (Arc::clone(&seen), at_dir.clone());
        watching(at, move |action| {
            let name = match action {
                AuthAction::Transaction { operation } => match operation {
                    TransactionOperation::Begin => "BEGIN",
                    TransactionOperation::Rollback => "ROLLBACK",
                    _ => "another transaction statement",
                },
                AuthAction::Pragma {
                    pragma_name,
                    pragma_value,
                } if checkpoint_pragma(pragma_name) => {
                    match pragma_value.map(str::to_ascii_uppercase).as_deref() {
                        Some("NOOP") => "reading",
                        Some("TRUNCATE") => "truncating statement",
                        _ => "another checkpoint",
                    }
                }
                _ => return Authorization::Allow,
            };
            if name == "BEGIN" {
                note(("BEGIN", 0, 0));
            }
            let event = (name, log_length(&dir));
            seen.lock().expect("the events' lock").push(event);
            Authorization::Allow
        })
    };
    let sync = |handle: &File| {
        let (name, length) = synced(handle, &dir);
        let name = match name {
            "directory" => {
                drop(positioned());
                PROBED.set(Some(dir.clone()));
                name
            }
            "log" if length == found => {
                PROBED.set(None);
                *written.lock().expect("the calls' lock") = positioned();
                let probe = other(&dir, Duration::ZERO).execute_batch("BEGIN IMMEDIATE");
                match (probe, std::fs::read(&log).expect("read the log") == planted) {
                    (_, false) => "log with other bytes",
                    (Err(error), true) if super::busy(&error) => "log under the write lock",
                    (Ok(()), true) => "log beside a free write lock",
                    (Err(_), true) => "log beside a failed probe",
                }
            }
            name => name,
        };
        events
            .lock()
            .expect("the events' lock")
            .push((name, length));
        handle.sync_all()
    };
    settled(&dir);
    let handle = IntakeSpool::enter(&dir, hooked, |at: &Path| File::open(at), &sync)
        .expect("open beside a log that holds bytes");
    let record = std::mem::take(&mut *events.lock().expect("the events' lock"));
    let from = record
        .iter()
        .position(|(name, _)| *name == "directory")
        .expect("the open syncs the directory");
    assert_eq!(
        record[from..],
        [
            ("directory", found),
            ("BEGIN", found),
            ("log under the write lock", found),
            ("ROLLBACK", found),
            ("truncating statement", found),
            ("log", 0),
        ],
        "the directory's sync, the write lock, the log's sync at its length, the lock's release, then the checkpoint"
    );
    let written = std::mem::take(&mut *written.lock().expect("the calls' lock"));
    let mut calls = pieces(frames, 4_096);
    calls.splice(1..1, firsts(frames, found, 4_096));
    assert_eq!(
        written,
        [vec![("BEGIN", 0, 0)], under_lock(calls)].concat(),
        "from the directory's sync to the log's sync: BEGIN, then the header's read, the first 12 bytes of each \
         whole frame of the zeros behind the count, the header's write and each piece of whole frames read and \
         written back at its own offset, with the write lock held ahead of each call"
    );
    let (_, acked, mut deliveries) = second_commit(false);
    deliveries.extend(std::iter::repeat_n(large, 5));
    let (last, read_acked, read) = account(&handle);
    let brief = |arrivals: &[Arrival]| {
        let each = |arrival: &Arrival| (arrival.key().as_str().to_owned(), arrival.payload().len());
        arrivals.iter().map(each).collect::<Vec<_>>()
    };
    assert_eq!(
        (last, read_acked, brief(&read), read == deliveries),
        (at(BASE + 8), acked, brief(&deliveries), true),
        "the handle reads back the second commit's deliveries and the five that span the pieces: the positions, \
         each key with its payload's length, and whether every delivery equals the appended one"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_refused_statement_or_sync_of_the_write_refuses_the_open_and_runs_no_checkpoint() {
    use std::sync::Mutex;
    let denied = OpenError::Failed {
        step: super::EMPTY,
        code: 23,
    };
    let failed = OpenError::Failed {
        step: super::LOG_SYNC,
        code: 5,
    };
    let all = ["page size", "BEGIN", "log", "ROLLBACK"];
    for (fault, fails, answer, seen) in [
        ("page size", false, &denied, &all[..1]),
        ("BEGIN", false, &denied, &all[..2]),
        ("ROLLBACK", false, &denied, &all[..]),
        ("log", true, &failed, &all[..]),
        ("ROLLBACK", true, &failed, &all[..]),
    ] {
        let leg = format!("{fault} refused, the log's sync failing {fails}");
        let mut case = case("write-refused");
        let (dir, _) = two_commits(&mut case, false);
        let before = files(&dir);
        let found = u64::try_from(before.1.len()).expect("a length");
        let events = Arc::new(Mutex::new(Vec::new()));
        let (noted, armed) = (Arc::clone(&events), Arc::new(AtomicBool::new(false)));
        let arming = Arc::clone(&armed);
        let hooked = move |at: &Path| {
            let (noted, armed) = (Arc::clone(&noted), Arc::clone(&arming));
            watching(at, move |action| {
                let name = match action {
                    AuthAction::Pragma {
                        pragma_name,
                        pragma_value,
                    } if checkpoint_mode(pragma_name, pragma_value, "noop") => "reading",
                    AuthAction::Pragma { pragma_name, .. } if checkpoint_pragma(pragma_name) => {
                        "checkpoint"
                    }
                    AuthAction::Pragma { pragma_name, .. }
                        if pragma_name.eq_ignore_ascii_case("page_size") =>
                    {
                        "page size"
                    }
                    AuthAction::Transaction { operation } => match operation {
                        TransactionOperation::Begin => "BEGIN",
                        TransactionOperation::Rollback => "ROLLBACK",
                        _ => "another transaction statement",
                    },
                    _ => return Authorization::Allow,
                };
                if !armed.load(Ordering::Relaxed) {
                    return Authorization::Allow;
                }
                noted.lock().expect("the events' lock").push(name);
                if name == fault {
                    Authorization::Deny
                } else {
                    Authorization::Allow
                }
            })
        };
        let sync = |handle: &File| {
            match synced(handle, &dir).0 {
                "directory" => armed.store(true, Ordering::Relaxed),
                "log" => {
                    events.lock().expect("the events' lock").push("log");
                    if fails {
                        return Err(std::io::Error::from_raw_os_error(5));
                    }
                }
                _ => {}
            }
            handle.sync_all()
        };
        settled(&dir);
        let refused = IntakeSpool::enter(&dir, hooked, |at: &Path| File::open(at), &sync);
        assert_eq!(
            (
                refused.map(drop),
                events.lock().expect("the events' lock").clone()
            ),
            (Err(answer.clone()), seen.to_vec()),
            "{leg}: the answer, and the write's statements and syncs from the directory's sync on"
        );
        assert_eq!(
            files(&dir),
            before,
            "{leg}: the file and the log keep their bytes"
        );
        reopens(
            &dir,
            1,
            &[("directory", found), ("log", found), ("log", 0)],
            &leg,
        );
        case.remove();
    }
}

#[test]
fn rewrite_writes_the_counted_frames_at_a_large_page_and_answers_its_failed_calls() {
    let key = DeliveryKey::new("large").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    let large = Arrival::new(key, kind, Vec::new(), vec![7; MAX_BODY_LEN]);
    let mut case = case("rewrite-direct");
    let (dir, log) = logged(&mut case, 8_192, &[large]);
    let extent = std::fs::metadata(&log).expect("read the log").len();
    set_len(&log, extent + 65_536 + 24);
    let before = files(&dir);
    let mut connection = other(&dir, Duration::ZERO);
    let begins = Arc::new(AtomicU64::new(0));
    let begun = Arc::clone(&begins);
    let counted = move |context: AuthContext<'_>| {
        let begin = TransactionOperation::Begin;
        if matches!(context.action, AuthAction::Transaction { operation } if operation == begin) {
            begun.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    };
    connection
        .authorizer(Some(counted))
        .expect("install the authorizer");
    connection
        .set_db_config(super::HOLD, true)
        .expect("keep the log at close");
    let calls = std::cell::RefCell::new(Vec::new());
    let sync = |handle: &File| {
        calls.borrow_mut().push(positioned());
        handle.sync_all()
    };
    let opened = |read: bool, write: bool| {
        let file = File::options().read(read).write(write).open(&log);
        file.expect("open the log")
    };
    let failed = OpenError::Failed {
        step: super::LOG_SYNC,
        code: 9,
    };
    let spool = dir.join(FILE_NAME);
    let single = case.path().join("single.db");
    let single = case.database(single);
    let one = Connection::open(&single).expect("open a database of one table");
    one.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0; CREATE TABLE t (x); \
         PRAGMA wal_checkpoint(TRUNCATE); INSERT INTO t VALUES (1)",
    )
    .expect("commit one frame into an emptied log");
    let shares = (super::Share::take(&spool), super::Share::take(&single));
    assert!(
        shares.0.is_some() && shares.1.is_some(),
        "a share of each file whose index a leg reads"
    );
    let single_log = super::sidecar(&single, "-wal");
    let whole = std::fs::metadata(&single_log)
        .expect("read the one-frame log")
        .len();
    assert_eq!(
        whole,
        32 + 24 + 4096,
        "the log holds its header and one frame"
    );
    set_len(&single_log, whole - 100);
    let short = OpenError::Failed {
        step: super::COMPARE,
        code: 0,
    };
    let one_frame = File::options().read(true).write(true).open(&single_log);
    let behind = firsts(extent, extent + 65_536 + 24, 8_192);
    let mut calls_of_a_pass = pieces(extent, 8_192);
    calls_of_a_pass.splice(1..1, behind.clone());
    for (on, file, descriptor, answer, synced, after, leg) in [
        (
            &connection,
            &spool,
            opened(true, true),
            Ok(()),
            vec![calls_of_a_pass],
            vec![],
            "a descriptor that reads and writes",
        ),
        (
            &connection,
            &spool,
            opened(true, false),
            Err(failed.clone()),
            vec![],
            [vec![("read", 0, 32)], behind].concat(),
            "a descriptor that refuses writes",
        ),
        (
            &connection,
            &spool,
            opened(false, true),
            Err(failed),
            vec![],
            vec![],
            "a descriptor that refuses reads",
        ),
        (
            &one,
            &single,
            one_frame.expect("open the one-frame log"),
            Err(short),
            vec![],
            vec![],
            "a log cut short of its one admitted frame",
        ),
    ] {
        drop(positioned());
        let share = if file == &spool { &shares.0 } else { &shares.1 };
        assert_eq!(
            (
                super::rewrite(on, share.as_ref(), file, &descriptor, &sync),
                calls.take(),
                positioned()
            ),
            (answer, synced, after),
            "{leg}: the answer, the calls ahead of each sync, and the calls behind the last"
        );
        assert!(on.is_autocommit(), "{leg}: no transaction stays open");
    }
    assert_eq!(
        begins.swap(0, Ordering::Relaxed),
        3,
        "each of the three calls on the spool's connection compiled BEGIN IMMEDIATE once"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    drop((connection, one, shares));
    case.remove();
}

#[test]
fn a_writer_that_takes_the_lock_behind_the_write_holds_the_checkpoint_back() {
    use std::sync::Mutex;
    let mut case = case("busy-checkpoint");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let found = u64::try_from(before.1.len()).expect("a length");
    let peer = Arc::new(Mutex::new(None));
    let (held, at_dir) = (Arc::clone(&peer), dir.clone());
    let started = move |at: &Path| {
        let (held, dir) = (Arc::clone(&held), at_dir.clone());
        pragmas(at, move |pragma, value| {
            if checkpoint_mode(pragma, value, "truncate") {
                let writer = other(&dir, Duration::ZERO);
                writer
                    .set_db_config(super::HOLD, true)
                    .expect("keep the log at the peer's close");
                writer
                    .execute_batch("BEGIN IMMEDIATE")
                    .expect("take the write lock ahead of the checkpoint");
                *held.lock().expect("the peer's lock") = Some(writer);
            }
            Authorization::Allow
        })
    };
    let calls = Calls::default();
    let sync = recording(&calls, &dir);
    settled(&dir);
    let refused = IntakeSpool::enter(&dir, started, |at: &Path| File::open(at), &sync);
    let busy = OpenError::Failed {
        step: super::EMPTY,
        code: 5,
    };
    assert_eq!(
        refused.map(drop),
        Err(busy),
        "the busy answer at the checkpoint"
    );
    let writer = peer.lock().expect("the peer's lock").take();
    assert!(
        writer.is_some(),
        "the peer took the write lock at the truncating statement"
    );
    assert_eq!(
        calls.take(),
        [("directory", found), ("log", found)],
        "the refused open syncs the directory and the log at its length"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    drop(writer);
    reopens(
        &dir,
        1,
        &[("directory", found), ("log", found), ("log", 0)],
        "behind the writer",
    );
    case.remove();
}

#[test]
fn the_write_waits_for_a_writer_under_the_kept_connections_busy_handler() {
    use std::sync::Mutex;
    let mut case = case("write-waits");
    let (dir, _) = two_commits(&mut case, false);
    let found = log_length(&dir);
    let held = Arc::new(AtomicU64::new(0));
    let writer = Arc::new(Mutex::new(None));
    let (seen, slot, at_dir) = (Arc::clone(&held), Arc::clone(&writer), dir.clone());
    let started = move |at: &Path| {
        let (seen, read, leaving) = (Arc::clone(&seen), Arc::clone(&slot), Arc::clone(&slot));
        let mut kept = pragmas(at, move |pragma, value| {
            let holds = read.lock().expect("the writer's lock").is_some();
            if checkpoint_mode(pragma, value, "noop") && holds {
                seen.fetch_add(1, Ordering::Relaxed);
            }
            Authorization::Allow
        })?;
        let leaves = move |_| leaving.lock().expect("the writer's lock").take().is_some();
        kept.busy_handler(Some(leaves))
            .expect("install the busy handler");
        let writer = other(&at_dir, Duration::ZERO);
        writer
            .set_db_config(super::HOLD, true)
            .expect("keep the log at the writer's close");
        writer
            .execute_batch("BEGIN IMMEDIATE")
            .expect("take the write lock");
        *slot.lock().expect("the writer's lock") = Some(writer);
        Ok(kept)
    };
    let calls = Calls::default();
    let sync = recording(&calls, &dir);
    settled(&dir);
    let opened = IntakeSpool::enter(&dir, started, |at: &Path| File::open(at), &sync);
    let left = writer.lock().expect("the writer's lock").is_none();
    assert_eq!(
        (
            opened.as_ref().map(drop),
            held.load(Ordering::Relaxed),
            left,
            calls.take()
        ),
        (
            Ok(()),
            0,
            true,
            vec![("directory", found), ("log", found), ("log", 0)]
        ),
        "beside a writer that holds the write lock ahead of the step, BEGIN IMMEDIATE runs under the kept \
         connection's busy handler, the writer leaves inside it, and the open writes, syncs and empties the log"
    );
    let handle = opened.expect("the open beside a writer that leaves");
    assert_eq!(
        account(&handle),
        second_commit(false),
        "the deliveries read back"
    );
    drop(handle);
    case.remove();
}

#[test]
fn the_step_refuses_a_log_whose_entry_changes_behind_its_check() {
    #[derive(Clone, Copy, PartialEq)]
    enum Plant {
        Link,
        SecondName,
        Moved,
        LogsSecondName,
        Absent,
    }
    for (plant, length, leg) in [
        (Plant::Link, 4096, "a link to another file"),
        (Plant::SecondName, 4096, "a second name of another file"),
        (Plant::Moved, 4096, "another file moved to the log's name"),
        (Plant::Moved, 0, "an empty file moved to the log's name"),
        (Plant::LogsSecondName, 0, "a second name of the log"),
        (Plant::Absent, 4096, "no entry at the log's name"),
    ] {
        let mut case = case("step-swapped");
        let (dir, _) = two_commits(&mut case, false);
        let found = log_length(&dir);
        let main = dir.canonicalize().expect("the spool path").join(FILE_NAME);
        let log = super::sidecar(&main, "-wal");
        let moved = case.file(case.path().join("log-moved"));
        let target = case.file(case.path().join("target"));
        let named = case.file(case.path().join("log-named"));
        std::fs::write(&target, vec![9; length]).expect("write the other file");
        let past = std::time::UNIX_EPOCH + Duration::from_secs(1 << 30);
        let time = |path: &Path| std::fs::metadata(path).and_then(|found| found.modified());
        for file in [&target, &log] {
            File::options()
                .write(true)
                .open(file)
                .and_then(|file| file.set_modified(past))
                .expect("set the file's time");
        }
        let planted = files(&dir).1;
        let before = std::fs::read(&main).expect("read the file");
        let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
        let armed = std::cell::Cell::new(false);
        let sync = |handle: &File| {
            calls.borrow_mut().push(synced(handle, &dir));
            if !armed.replace(true) {
                let (at, moved, target, named) =
                    (log.clone(), moved.clone(), target.clone(), named.clone());
                let swap = move || {
                    let planted = match plant {
                        Plant::LogsSecondName => std::fs::hard_link(&at, &named),
                        _ => std::fs::rename(&at, &moved).and_then(|()| match plant {
                            Plant::Link => std::os::unix::fs::symlink(&target, &at),
                            Plant::SecondName => std::fs::hard_link(&target, &at),
                            Plant::Absent => Ok(()),
                            _ => std::fs::rename(&target, &at),
                        }),
                    };
                    planted.expect("change the entry at the log's name");
                };
                AFTER_METADATA.set(Some((log.clone(), Box::new(swap))));
            }
            handle.sync_all()
        };
        settled(&dir);
        let hold = |at: &Path| File::open(at);
        let refused = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync);
        let entry = match plant {
            Plant::Absent => OpenError::Failed {
                step: super::LOG_SYNC,
                code: 2,
            },
            _ => OpenError::Failed {
                step: super::LOG,
                code: 0,
            },
        };
        assert_eq!(
            (refused.map(drop), count.load(Ordering::Relaxed)),
            (Err(entry), 0),
            "{leg}: refused at the log's entry, or at its open where the entry left, with no checkpoint statement"
        );
        assert!(
            AFTER_METADATA.with_borrow(Option::is_none),
            "{leg}: the entry changed behind the step's check"
        );
        assert_eq!(
            calls.take(),
            [("directory", found)],
            "{leg}: the directory's sync alone"
        );
        let (kept, bytes) = match plant {
            Plant::Link | Plant::SecondName | Plant::Absent => (&target, vec![9; length]),
            Plant::Moved => (&log, vec![9; length]),
            Plant::LogsSecondName => (&log, planted),
        };
        assert_eq!(
            (
                std::fs::read(kept).expect("read the file at its name"),
                time(kept).expect("read the file's time") == past,
            ),
            (bytes, true),
            "{leg}: the file the step did not take keeps its bytes and its time"
        );
        assert_eq!(
            std::fs::read(&main).expect("read the file"),
            before,
            "{leg}: the file keeps its bytes"
        );
        if plant == Plant::LogsSecondName {
            std::fs::remove_file(&named).expect("remove the log's second name");
        } else if plant == Plant::Absent {
            assert!(
                super::absent(&log),
                "{leg}: the step's open made no file at the log's name"
            );
            std::fs::rename(&moved, &log).expect("put the log back");
        } else {
            std::fs::remove_file(&log).expect("remove the planted name");
            std::fs::rename(&moved, &log).expect("put the log back");
        }
        reopens(
            &dir,
            1,
            &[("directory", found), ("log", found), ("log", 0)],
            leg,
        );
        case.remove();
    }
}

#[test]
fn the_step_refuses_a_log_with_a_second_name_or_a_link_at_the_logs_name() {
    use std::cell::Cell;
    enum Plant {
        SecondName,
        Link,
        DanglingLink,
        Removed,
    }
    for (plant, shared, leg) in [
        (Plant::SecondName, false, "a second name"),
        (Plant::Link, false, "a link at the log's name"),
        (
            Plant::DanglingLink,
            false,
            "a dangling link at the log's name",
        ),
        (Plant::Removed, false, "no entry at the log's name"),
        (Plant::Removed, true, "no entry at the log's name, shared"),
    ] {
        let mut case = case("step-entry");
        let (dir, _) = two_commits(&mut case, false);
        let found = log_length(&dir);
        let main = dir.join(FILE_NAME);
        let log = super::sidecar(&main, "-wal");
        let second = case.file(case.path().join("log-moved"));
        let absent = case.path().join("absent");
        let holder = File::open(&dir).expect("open the spool directory");
        if shared {
            holder
                .try_lock_shared()
                .expect("hold the directory's lock shared");
        } else {
            settled(&dir);
        }
        let before = std::fs::read(&main).expect("read the file");
        let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
        let planted = Cell::new(false);
        let sync = |handle: &File| {
            calls.borrow_mut().push(synced(handle, &dir));
            if !planted.replace(true) {
                match plant {
                    Plant::SecondName => std::fs::hard_link(&log, &second)?,
                    Plant::Link => {
                        std::fs::rename(&log, &second)?;
                        std::os::unix::fs::symlink(&main, &log)?;
                    }
                    Plant::DanglingLink => {
                        std::fs::rename(&log, &second)?;
                        std::os::unix::fs::symlink(&absent, &log)?;
                    }
                    Plant::Removed => std::fs::rename(&log, &second)?,
                }
            }
            handle.sync_all()
        };
        let hold = |at: &Path| File::open(at);
        let refused = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync);
        let entry = OpenError::Failed {
            step: super::LOG,
            code: 0,
        };
        assert_eq!(
            (refused.map(drop), count.load(Ordering::Relaxed)),
            (Err(entry), 0),
            "{leg}: refused at the log's entry with no checkpoint statement"
        );
        assert!(planted.get(), "{leg}: the sync planted the entry");
        assert_eq!(
            calls.take(),
            [("directory", found)],
            "{leg}: the directory's sync alone"
        );
        assert!(
            super::absent(&absent),
            "{leg}: the dangling link's target is absent"
        );
        assert_eq!(
            std::fs::read(&main).expect("read the file"),
            before,
            "{leg}: the file keeps its bytes"
        );
        drop(holder);
        case.remove();
    }
}

#[test]
fn a_first_open_of_a_file_in_the_rollback_journal_mode_runs_no_step() {
    let mut case = case("rollback-mode");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let switched = other(&dir, Duration::ZERO);
    let mode: String = switched
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .expect("leave the log's mode");
    assert_eq!(mode, "delete", "the file takes the rollback journal mode");
    drop(switched);
    let main = dir.join(FILE_NAME);
    let (log, journal) = (
        super::sidecar(&main, "-wal"),
        super::sidecar(&main, "-journal"),
    );
    assert!(
        super::absent(&log) && super::absent(&journal),
        "neither a log nor a journal stands"
    );
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let sync = recording(&calls, &dir);
    settled(&dir);
    let handle = IntakeSpool::enter(
        &dir,
        counting(&count, false),
        |at: &Path| File::open(at),
        &sync,
    )
    .expect("open the file in the rollback journal mode");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (0, vec![("directory", 0)]),
        "no checkpoint statement, and the directory's sync alone"
    );
    assert!(super::absent(&log), "the open makes no log");
    let batch = handle.read(&name, Position::START, 2).expect("read");
    assert_eq!(
        (handle.last(&name), batch.arrivals()),
        (Ok(at(BASE + 1)), std::slice::from_ref(&arrival("a"))),
        "the delivery reads back"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_first_open_of_a_rollback_mode_file_beside_a_log_whose_header_fails_its_checksum_is_refused_each_time()
 {
    let mut case = case("rollback-changed-log");
    let (dir, created) = spool(&mut case);
    created
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    drop(created);
    let switched = other(&dir, Duration::ZERO);
    let mode: String = switched
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .expect("leave the log's mode");
    assert_eq!(mode, "delete", "the file takes the rollback journal mode");
    drop(switched);
    let log = log_of(&dir);
    assert!(super::absent(&log), "no log stands");
    std::fs::write(&log, [7; 4096]).expect("make a log of 4,096 bytes of 7");
    std::fs::set_permissions(&log, std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .expect("set 0600");
    let before = files(&dir);
    assert_eq!(
        (&before.0[18..20], &before.1[..]),
        (&[1, 1][..], &[7; 4096][..]),
        "a rollback-mode header beside the made log"
    );
    for open in ["the first open", "the second open"] {
        assert_eq!(
            (IntakeSpool::open(&dir).map(drop), files(&dir)),
            (Err(REFUSAL), before.clone()),
            "{open}: the refusal at the comparison, and the spool file and the log keep their bytes"
        );
    }
    case.remove();
}

#[test]
fn an_open_under_the_shared_lock_syncs_no_log_that_its_step_finds_empty() {
    let mut case = case("shared-emptied");
    let (dir, _) = two_commits(&mut case, false);
    let holder = File::open(&dir).expect("open the spool directory");
    holder
        .try_lock_shared()
        .expect("hold the directory's lock shared");
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let sync = recording(&calls, &dir);
    let counted = counting(&count, false);
    let connected = |file: &Path| {
        let peer = other(&dir, Duration::ZERO);
        peer.set_db_config(super::HOLD, true)
            .expect("keep the log at the peer's close");
        let busy: i64 = peer
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .expect("empty the log behind the check");
        assert_eq!(busy, 0, "the peer's truncating checkpoint completes");
        drop(peer);
        assert_eq!(
            log_length(&dir),
            0,
            "the peer left an empty log behind the check"
        );
        counted(file)
    };
    let handle = IntakeSpool::enter(&dir, connected, |at: &Path| File::open(at), &sync)
        .expect("the open under the shared lock");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (0, vec![("directory", 0)]),
        "no checkpoint statement, and no sync of the empty log"
    );
    assert_eq!(
        account(&handle),
        second_commit(false),
        "the deliveries read back"
    );
    drop((handle, holder));
    case.remove();
}

#[test]
fn a_refused_read_of_the_busy_timeout_refuses_the_open_at_the_step() {
    for (late, leg) in [
        (false, "ahead of the statement"),
        (true, "behind the truncation"),
    ] {
        let mut case = case("step-timeout");
        let (dir, _) = two_commits(&mut case, false);
        let before = files(&dir);
        let denying = |file: &Path| {
            let mut truncated = false;
            pragmas(file, move |pragma, value| {
                truncated |= checkpoint_mode(pragma, value, "truncate");
                if pragma.eq_ignore_ascii_case("busy_timeout") && (truncated || !late) {
                    Authorization::Deny
                } else {
                    Authorization::Allow
                }
            })
        };
        let calls = Calls::default();
        let sync = recording(&calls, &dir);
        settled(&dir);
        let refused = IntakeSpool::enter(&dir, denying, |at: &Path| File::open(at), &sync);
        let timeout = OpenError::Failed {
            step: super::TIMEOUT,
            code: 23,
        };
        assert_eq!(refused.map(drop), Err(timeout), "{leg}: the refusal");
        let length = u64::try_from(before.1.len()).expect("a length");
        assert_eq!(
            calls.take(),
            [("directory", length), ("log", length)],
            "{leg}: the refused open syncs the directory and the log at its length"
        );
        if late {
            assert_eq!(log_length(&dir), 0, "{leg}: the step truncated the log");
            reopens(&dir, 0, &[("directory", 0), ("log", 0)], leg);
        } else {
            assert_eq!(
                files(&dir),
                before,
                "{leg}: the file and the log keep their bytes"
            );
            reopens(
                &dir,
                1,
                &[("directory", length), ("log", length), ("log", 0)],
                leg,
            );
        }
        case.remove();
    }
}

#[test]
fn a_failed_read_of_the_logs_entry_refuses_the_open_at_the_step() {
    let mut case = case("step-entry-read");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let resolved = dir.canonicalize().expect("the spool path");
    let log = super::sidecar(&resolved.join(FILE_NAME), "-wal");
    let calls = Calls::default();
    let recorded = recording(&calls, &dir);
    let sync = |handle: &File| {
        if handle.metadata()?.is_dir() {
            FAIL_METADATA.set(Some(log.clone()));
        }
        recorded(handle)
    };
    settled(&dir);
    let refused = IntakeSpool::enter(&dir, connect, |at: &Path| File::open(at), &sync);
    let failed = OpenError::Failed {
        step: "read the spool's metadata",
        code: 5,
    };
    assert_eq!(refused.map(drop), Err(failed), "the refusal");
    assert!(
        FAIL_METADATA.with_borrow(Option::is_none),
        "the step's read consumed the armed failure"
    );
    let length = u64::try_from(before.1.len()).expect("a length");
    assert_eq!(
        calls.take(),
        [("directory", length)],
        "the refused open syncs the directory alone"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    reopens(
        &dir,
        1,
        &[("directory", length), ("log", length), ("log", 0)],
        "the failed read",
    );
    case.remove();
}

#[test]
fn an_owed_step_without_the_directory_handle_refuses_the_open() {
    let mut case = case("owed-unlocked");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    for owed in [super::Owed::Made, super::Owed::Bytes, super::Owed::Stood] {
        let main = dir.join(FILE_NAME);
        let connection = other(&dir, Duration::ZERO);
        let refused = IntakeSpool::admit(
            connection,
            &main,
            &mut None,
            None,
            &File::sync_all,
            true,
            owed,
        );
        let live = OpenError::Failed {
            step: super::LIVE,
            code: 0,
        };
        assert_eq!(refused.map(drop), Err(live), "an owed step needs the lock");
    }
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    case.remove();
}

#[test]
fn the_step_syncs_the_log_it_opened_ahead_of_the_checkpoint_beside_another_file_at_its_name() {
    use std::os::unix::fs::MetadataExt;
    let mut case = case("step-descriptor");
    let (dir, _) = two_commits(&mut case, false);
    let length = log_length(&dir);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    let moved = case.file(case.path().join("log-moved"));
    let identity = |file: &std::fs::Metadata| (file.dev(), file.ino());
    let opened = identity(&std::fs::symlink_metadata(&log).expect("the log stands"));
    let (at_log, at_moved) = (log.clone(), moved.clone());
    let replacing = move |file: &Path| {
        let (log, moved) = (at_log.clone(), at_moved.clone());
        let mut truncated = false;
        pragmas(file, move |pragma, value| {
            if checkpoint_pragma(pragma) {
                truncated = checkpoint_mode(pragma, value, "truncate");
            } else if truncated && pragma.eq_ignore_ascii_case("busy_timeout") {
                truncated = false;
                std::fs::rename(&log, &moved).expect("move the emptied log away");
                File::create_new(&log).expect("put another file at the log's name");
            }
            Authorization::Allow
        })
    };
    let synced = std::cell::RefCell::new(Vec::new());
    let sync = |handle: &File| {
        let found = handle.metadata()?;
        if !found.is_dir() {
            let named = std::fs::symlink_metadata(&log)?;
            let event = (
                identity(&found) == opened,
                identity(&named) == opened,
                found.len(),
            );
            synced.borrow_mut().push(event);
            if identity(&named) != opened {
                std::fs::rename(&moved, &log)?;
            }
        }
        handle.sync_all()
    };
    settled(&dir);
    let handle = IntakeSpool::enter(&dir, replacing, |at: &Path| File::open(at), &sync)
        .expect("open beside a replaced entry");
    assert_eq!(
        synced.take(),
        [(true, true, length), (true, false, 0)],
        "the log's sync at its length, then the emptied log's, while another file stands at the log's name"
    );
    assert_eq!(
        account(&handle),
        second_commit(false),
        "the deliveries read back"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_failed_read_of_the_logs_entry_ahead_of_the_kept_connection_refuses_the_open() {
    let mut case = case("stood-read");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let resolved = dir.canonicalize().expect("the spool path");
    let log = super::sidecar(&resolved.join(FILE_NAME), "-wal");
    let hold = |at: &Path| {
        PASS_METADATA.set(1);
        FAIL_METADATA.set(Some(log.clone()));
        File::open(at)
    };
    let (connections, calls) = (std::cell::Cell::new(0), Calls::default());
    let connected = |file: &Path| {
        connections.set(connections.get() + 1);
        connect(file)
    };
    let sync = recording(&calls, &dir);
    settled(&dir);
    let refused = IntakeSpool::enter(&dir, connected, hold, &sync);
    let failed = OpenError::Failed {
        step: "read the spool's metadata",
        code: 5,
    };
    assert_eq!(refused.map(drop), Err(failed), "the refusal");
    assert!(
        FAIL_METADATA.with_borrow(Option::is_none) && PASS_METADATA.get() == 0,
        "the check's read of the entry passed and the open's next read of it failed"
    );
    assert_eq!(
        (connections.get(), calls.take()),
        (0, vec![]),
        "the refused open opens no kept connection and syncs nothing"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    let length = u64::try_from(before.1.len()).expect("a length");
    reopens(
        &dir,
        1,
        &[("directory", length), ("log", length), ("log", 0)],
        "the failed read ahead of the kept connection",
    );
    case.remove();
}

#[test]
fn a_first_open_empties_a_log_that_gains_bytes_behind_its_read_of_an_absent_entry() {
    let mut case = case("made-bytes");
    let (dir, created) = spool(&mut case);
    let name = source("producer");
    created.append(&name, &arrival("a")).expect("append");
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    assert!(super::absent(&log), "a clean close removes the log");
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let sync = recording(&calls, &dir);
    let counted = counting(&count, false);
    let filled = std::cell::Cell::new(0);
    let connected = |file: &Path| {
        let peer = short(&dir);
        peer.append(&name, &arrival("b"))
            .expect("commit behind the open's read of the log's entry");
        peer.lock()
            .as_ref()
            .expect("a live connection")
            .set_db_config(super::HOLD, true)
            .expect("keep the log at the peer's close");
        drop(peer);
        filled.set(log_length(&dir));
        counted(file)
    };
    settled(&dir);
    let handle = IntakeSpool::enter(&dir, connected, |at: &Path| File::open(at), &sync)
        .expect("open beside a log that another client filled");
    let length = filled.get();
    assert!(length > 0, "the peer's commit stands in the log");
    assert_eq!(
        (count.load(Ordering::Relaxed), calls.take()),
        (1, vec![("directory", length), ("log", length), ("log", 0)]),
        "the checkpoint statement, the directory's sync, the log's and the emptied log's"
    );
    assert_eq!(log_length(&dir), 0, "the open emptied the log");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        (handle.last(&name), batch.arrivals()),
        (Ok(at(BASE + 2)), &[arrival("a"), arrival("b")][..]),
        "both deliveries read back"
    );
    drop(handle);
    case.remove();
}

#[test]
fn an_open_empties_a_log_that_holds_its_header_alone() {
    for (shared, length) in [(false, 32), (true, 32), (false, 31)] {
        let mut case = case("header-only");
        let (dir, _) = two_commits(&mut case, false);
        set_len(&super::sidecar(&dir.join(FILE_NAME), "-wal"), length);
        let holder = File::open(&dir).expect("open the spool directory");
        if shared {
            holder
                .try_lock_shared()
                .expect("hold the directory's lock shared");
        } else {
            settled(&dir);
        }
        let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
        let sync = recording(&calls, &dir);
        let hold = |at: &Path| File::open(at);
        drop(positioned());
        let handle = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync)
            .expect("open beside a log of its header or less");
        let leg = format!("shared {shared}, a log of {length} bytes");
        assert_eq!(
            (count.load(Ordering::Relaxed), calls.take(), positioned()),
            (
                1,
                vec![("directory", length), ("log", 0)],
                if length < 32 {
                    vec![]
                } else {
                    vec![("read", 0, 32)]
                }
            ),
            "{leg}: the checkpoint statement, the directory's sync and the emptied log's, and of the log the header's \
             read alone where the log holds 32 bytes"
        );
        assert_eq!(log_length(&dir), 0, "{leg}: the open emptied the log");
        assert_eq!(
            account(&handle),
            (at(BASE + 1), at(BASE), vec![arrival("first")]),
            "{leg}: the delivery that the file holds reads back"
        );
        drop((handle, holder));
        case.remove();
    }
}

const LOG_DENIED: &str = "the log refused its open";

fn observed_log_denial(output: Option<&std::process::Output>) -> bool {
    output.is_some_and(|output| {
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains(&format!("{LOG_DENIED}\n"))
    })
}

#[test]
fn a_missing_rerun_is_not_evidence_of_a_denied_log_open() {
    assert!(!observed_log_denial(None));
}

#[test]
fn a_log_that_refuses_its_open_refuses_the_open_at_the_logs_sync() {
    use std::os::unix::fs::PermissionsExt;
    let rerun = std::env::var_os(UNPRIVILEGED).is_some();
    if rerun {
        println!("{STARTED}");
    }
    let mut case = case("log-unreadable");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    let mode = std::fs::symlink_metadata(&log)
        .expect("the log stands")
        .permissions();
    let (count, calls) = (Arc::new(AtomicU64::new(0)), Calls::default());
    let recorded = recording(&calls, &dir);
    let denied = std::cell::Cell::new(false);
    let sync = |handle: &File| {
        std::fs::set_permissions(&log, PermissionsExt::from_mode(0o000))?;
        denied.set(File::open(&log).is_err());
        recorded(handle)
    };
    settled(&dir);
    let hold = |at: &Path| File::open(at);
    let opened = IntakeSpool::enter(&dir, counting(&count, false), hold, &sync).map(drop);
    if denied.get() {
        std::fs::set_permissions(&log, mode).expect("restore the log's mode");
        let failed = OpenError::Failed {
            step: "sync the spool's log",
            code: 13,
        };
        let length = u64::try_from(before.1.len()).expect("a length");
        assert_eq!(
            (opened, count.load(Ordering::Relaxed), calls.take()),
            (Err(failed), 0, vec![("directory", length)]),
            "the refusal, with no checkpoint statement and the directory's sync alone"
        );
        assert_eq!(files(&dir), before, "the file and the log keep their bytes");
        reopens(
            &dir,
            1,
            &[("directory", length), ("log", length), ("log", 0)],
            "the log's refused open",
        );
        case.remove();
        if rerun {
            println!("{LOG_DENIED}");
        }
        return;
    }
    case.remove();
    assert!(
        !rerun && privileged(),
        "the log's mode refuses its open to an unprivileged run"
    );
    let output =
        unprivileged("tests::a_log_that_refuses_its_open_refuses_the_open_at_the_logs_sync");
    assert!(
        observed_log_denial(output.as_ref()),
        "the unprivileged run must observe the denied log open: {output:?}"
    );
}

#[test]
fn a_first_handles_failed_check_that_is_not_busy_asks_for_no_further_try() {
    let mut case = case("check-no-retry");
    let (dir, created) = spool(&mut case);
    drop(created);
    let edit = other(&dir, Duration::ZERO);
    edit.execute("UPDATE base SET position = 1", [])
        .expect("store a base below the first");
    drop(edit);
    settled(&dir);
    let mut asked = 0;
    let refused = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| {
            asked += 1;
            false
        },
    );
    let failed = OpenError::Failed {
        step: super::CHECK,
        code: 0,
    };
    assert_eq!(
        (refused.map(drop), asked),
        (Err(failed), 0),
        "under the exclusive lock the check's answer returns at once"
    );
    case.remove();
}

#[test]
fn read_takes_a_delivery_at_the_length_budget_and_refuses_one_byte_more() {
    let mut case = case("row-budget-edge");
    let (dir, handle) = spool(&mut case);
    // The budget is the limit of 1,024 less 8 and the source's 9 bytes; the key and the kind take 133 of it.
    for (name, payload, fits) in [("exactlyat", 874, true), ("onebeyond", 875, false)] {
        let name = source(name);
        let event = Arrival::new(
            DeliveryKey::new(&"k".repeat(128)).expect("valid key"),
            EventKind::new("event").expect("valid kind"),
            Vec::new(),
            vec![42; payload],
        );
        handle.append(&name, &event).expect("append");
        let limited = IntakeSpool::open(&dir).expect("open");
        limited
            .lock()
            .as_ref()
            .expect("live connection")
            .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1024)
            .expect("lower the read limit");
        let read = limited.read(&name, Position::START, 1);
        if fits {
            let batch = read.expect("a delivery of 1,007 bytes is within the budget");
            assert_eq!(batch.arrivals(), [event], "the delivery at the budget");
        } else {
            let error = read.expect_err("a delivery of 1,008 bytes is past the budget");
            assert_eq!(
                (error.kind(), error.detail()),
                (
                    PortErrorKind::Unavailable,
                    "read the deliveries failed with code 18"
                ),
                "the delivery one byte past the budget"
            );
        }
    }
    drop(handle);
    case.remove();
}

#[test]
fn open_takes_a_main_file_of_the_engines_last_page_count() {
    let mut case = case("page-count-edge");
    let (dir, handle) = small_pages(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    drop(handle);
    let path = dir.join(FILE_NAME);
    let length = std::fs::metadata(&path).expect("metadata").len();
    set_len(&path, 0xFFFF_FFFE * 512);
    let handle = IntakeSpool::open(&dir).expect("a main file of 0xFFFF_FFFE pages opens");
    let batch = handle.read(&name, Position::START, 4).expect("read");
    assert_eq!(batch.arrivals(), [arrival("a")], "the delivery stands");
    drop(handle);
    set_len(&path, length);
    case.remove();
}

#[test]
fn the_size_check_runs_in_no_view_of_the_spool_file() {
    let mut case = case("size-check-direct");
    let (dir, created) = spool(&mut case);
    drop(created);
    let handle = IntakeSpool::open(&dir).expect("open");
    let edit = other(&dir, Duration::ZERO);
    edit.execute_batch("CREATE VIEW sized AS SELECT spool_check_size(1, 1, 0, 0, 0, 0, 0) AS fits")
        .expect("store a view that calls the size check");
    drop(edit);
    {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        let refused = connection
            .query_row("SELECT fits FROM sized", [], |row| row.get::<_, bool>(0))
            .expect_err("the view's call is refused");
        assert!(
            refused
                .to_string()
                .contains("unsafe use of spool_check_size"),
            "the engine refuses the size check inside a stored view: {refused}"
        );
        let direct =
            connection.query_row("SELECT spool_check_size(1, 1, 0, 0, 0, 0, 0)", [], |row| {
                row.get::<_, bool>(0)
            });
        assert_eq!(direct, Ok(true), "a top-level statement calls it");
    }
    drop(handle);
    case.remove();
}

#[test]
fn the_kept_connection_lists_the_size_check_as_deterministic() {
    /// The engine's bits for a deterministic function and for one that a top-level statement alone calls.
    const DETERMINISTIC: i64 = 0x800;
    const DIRECT_ONLY: i64 = 0x8_0000;
    let mut case = case("size-check-flags");
    let (dir, created) = spool(&mut case);
    drop(created);
    let handle = IntakeSpool::open(&dir).expect("open");
    {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        let mut listed = Vec::new();
        connection
            .pragma_query(None, "function_list", |row| {
                if row.get::<_, String>("name")? == "spool_check_size" {
                    listed.push((row.get::<_, i64>("narg")?, row.get::<_, i64>("flags")?));
                }
                Ok(())
            })
            .expect("read the function list");
        assert_eq!(
            listed,
            [(7, DETERMINISTIC | DIRECT_ONLY)],
            "PRAGMA function_list holds the size check once, deterministic and direct-only"
        );
    }
    drop(handle);
    case.remove();
}

fn index_of(dir: &Path) -> PathBuf {
    super::sidecar(&dir.join(FILE_NAME), "-shm")
}

fn owner_of(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .expect("read the owner")
        .uid()
}

#[test]
fn the_repair_refuses_an_index_with_a_different_owner() {
    let mut case = case("index-owner");
    let index = case.file(case.path().join("index"));
    File::create_new(&index).expect("create index");
    set_mode(&index, 0o400);
    let planted = observed(&index).expect("the planted index");
    let other_owner = owner_of(&index) ^ 1;
    assert_eq!(
        super::index_owner_only(&index, other_owner),
        Err(OpenError::Failed {
            step: super::LOG,
            code: 1
        })
    );
    assert_eq!(observed(&index), Some(planted));
    case.remove();
}

fn set_mode(path: &Path, bits: u32) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::Permissions::from_mode(bits);
    std::fs::set_permissions(path, mode).expect("set the mode");
}

fn set_index_mode(dir: &Path, bits: u32) {
    set_mode(&index_of(dir), bits);
}

type Observed = ((u64, u64), u64, u64, u32);

fn observed(path: &Path) -> Option<Observed> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    match std::fs::symlink_metadata(path) {
        Ok(found) => {
            let mode = found.permissions().mode() & 0o777;
            Some(((found.dev(), found.ino()), found.nlink(), found.len(), mode))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read the entry {}: {error}", path.display()),
    }
}

fn emptied(dir: &Path, bits: u32) {
    set_len(&index_of(dir), 0);
    set_index_mode(dir, bits);
}

fn reopened(dir: &Path, row: &str) -> Observed {
    let handle = IntakeSpool::open(dir).unwrap_or_else(|error| panic!("{row}: open: {error}"));
    let name = source("producer");
    let recovered = handle.read(&name, Position::START, 8).expect("read");
    let position = recovered.position();
    assert_eq!(position, at(BASE + 2), "{row}: recovered read position");
    assert_eq!(
        (
            handle.last(&name).expect("last"),
            handle.acked(&name).expect("acked"),
            recovered.arrivals().to_vec()
        ),
        second_commit(true),
        "{row}: every delivery reads"
    );
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Ok(at(BASE + 3)),
        "{row}"
    );
    let next = handle.read(&name, position, 8).expect("resume read");
    assert_eq!(
        (next.arrivals(), next.position()),
        (&[arrival("c")][..], at(BASE + 3)),
        "{row}"
    );
    let found = observed(&index_of(dir)).expect("the index stands behind the open");
    drop(handle);
    found
}

const MODES_HELD: &str = "the planted modes held";

fn modes_bypassed() -> bool {
    let mut case = case("mode-probe");
    let probe = case.file(case.path().join("probe"));
    File::create_new(&probe).expect("make the probe");
    set_mode(&probe, 0o600);
    File::open(&probe).expect("open the probe at 0600");
    set_mode(&probe, 0o000);
    let bypassed = match File::open(&probe) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => false,
        Err(error) => panic!("open the probe at 0000: {error}"),
    };
    case.remove();
    bypassed
}

fn with_modes_bound(test: &str, body: impl FnOnce()) {
    use std::os::unix::fs::MetadataExt;
    let rerun = std::env::var_os(UNPRIVILEGED).is_some();
    if rerun {
        println!("{STARTED}");
    }
    let marker = || {
        let image = std::fs::metadata("/proc/self/exe").expect("read the running image");
        format!("{MODES_HELD} {test} {}:{}\n", image.dev(), image.ino())
    };
    if modes_bypassed() {
        assert!(!rerun, "the rerun of {test} opens a file at mode 0000");
        let held = marker();
        let output = unprivileged(test);
        let passed = output.as_ref().is_some_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains(&held)
        });
        assert!(
            passed,
            "a run of {test} that the modes bind passes in this image: {output:?}"
        );
        return;
    }
    body();
    if rerun {
        print!("{}", marker());
    }
}

#[test]
fn a_first_open_beside_no_log_or_an_empty_log_sets_0600_on_an_empty_index_and_appends() {
    let test =
        "tests::a_first_open_beside_no_log_or_an_empty_log_sets_0600_on_an_empty_index_and_appends";
    with_modes_bound(test, || {
        for log_stands in [false, true] {
            for bits in [0o400, 0o200, 0o000] {
                let row = format!("{bits:03o}, a log standing: {log_stands}");
                let mut case = case("masked-index-no-log");
                let (dir, created) = spool(&mut case);
                drop(created);
                let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
                let stood = (observed(&log), observed(&index_of(&dir)));
                assert_eq!(stood, (None, None), "{row}: no log and no index stand");
                if log_stands {
                    File::create_new(&log).expect("make an empty log");
                    set_mode(&log, 0o600);
                }
                let pin = File::create_new(index_of(&dir)).expect("make an empty index");
                set_index_mode(&dir, bits);
                let planted = observed(&index_of(&dir)).expect("the planted index");
                let length = observed(&log).map(|log| log.2);
                assert_eq!(
                    length,
                    log_stands.then_some(0),
                    "{row}: the log ahead of the open"
                );
                settled(&dir);
                let handle =
                    IntakeSpool::open(&dir).unwrap_or_else(|error| panic!("{row}: {error}"));
                let found = observed(&index_of(&dir)).expect("the index stands");
                assert_eq!(
                    (found.0, found.3),
                    (planted.0, 0o600),
                    "{row}: the same index at 0600"
                );
                let appended = handle.append(&source("producer"), &arrival("a"));
                assert_eq!(
                    appended,
                    Ok(at(BASE + 1)),
                    "{row}: an append through the handle"
                );
                drop(handle);
                drop(pin);
                case.remove();
            }
        }
    });
}

#[test]
fn a_first_open_sets_0600_on_an_empty_index_and_keeps_an_index_with_bytes() {
    let test = "tests::a_first_open_sets_0600_on_an_empty_index_and_keeps_an_index_with_bytes";
    with_modes_bound(test, || {
        for (row, bits, empty) in [
            ("a sound index", 0o600, false),
            ("the engine's index at 0644", 0o644, false),
            ("an empty index at 0400", 0o400, true),
            ("an empty index at 0200", 0o200, true),
            ("an empty index at 0000", 0o000, true),
        ] {
            let mut case = case("masked-index");
            let (dir, _) = two_commits(&mut case, true);
            let pin = File::open(index_of(&dir)).expect("hold the index's file");
            if empty {
                emptied(&dir, bits);
            } else {
                set_index_mode(&dir, bits);
            }
            let planted = observed(&index_of(&dir)).expect("the planted index");
            assert_eq!(planted.2 == 0, empty, "{row}");
            settled(&dir);
            let found = reopened(&dir, row);
            let expected = if empty { 0o600 } else { bits };
            assert_eq!(
                (found.0, found.3),
                (planted.0, expected),
                "{row}: the index's file and mode behind the open"
            );
            drop(pin);
            case.remove();
        }
    });
}

#[test]
fn a_first_open_beside_a_main_file_at_0700_repairs_an_empty_index_and_the_engine_sets_its_mode() {
    let mut case = case("main-file-at-0700");
    let (dir, _) = two_commits(&mut case, true);
    emptied(&dir, 0o400);
    set_mode(&dir.join(FILE_NAME), 0o700);
    settled(&dir);
    let index = index_of(&dir);
    let seen = std::cell::RefCell::new(Vec::new());
    let entered = IntakeSpool::enter(
        &dir,
        |at: &Path| {
            seen.borrow_mut()
                .push(observed(&index).map(|found| (found.2, found.3)));
            connect(at)
        },
        |at: &Path| File::open(at),
        &File::sync_all,
    );
    let handle = entered.expect("open beside a main file at 0700");
    assert_eq!(
        account(&handle),
        second_commit(true),
        "every delivery reads"
    );
    let name = source("producer");
    assert_eq!(handle.append(&name, &arrival("c")), Ok(at(BASE + 3)));
    let mode = observed(&index).expect("the index stands").3;
    assert_eq!(mode, 0o700, "the engine's attach sets the main file's mode");
    drop(handle);
    assert_eq!(
        seen.into_inner(),
        [Some((0, 0o600))],
        "the kept connection opens beside the index empty at 0600"
    );
    case.remove();
}

#[test]
fn an_open_under_the_shared_lock_leaves_an_empty_index_at_a_masked_mode() {
    let test = "tests::an_open_under_the_shared_lock_leaves_an_empty_index_at_a_masked_mode";
    with_modes_bound(test, || {
        let mut case = case("shared-masked-index");
        let (dir, _) = two_commits(&mut case, true);
        let pin = File::open(index_of(&dir)).expect("hold the index's file");
        emptied(&dir, 0o200);
        let planted = observed(&index_of(&dir)).expect("the planted index");
        let log = files(&dir).1;
        settled(&dir);
        let held = File::open(&dir).expect("open the spool directory");
        held.lock_shared()
            .expect("hold the directory's lock shared");
        let answer = IntakeSpool::open(&dir).map(drop);
        let refused = OpenError::Failed {
            step: super::CHECK,
            code: rusqlite::ffi::SQLITE_CANTOPEN,
        };
        assert_eq!(
            answer,
            Err(refused),
            "the engine cannot open the index at 0200"
        );
        assert_eq!(
            observed(&index_of(&dir)),
            Some((planted.0, 1, 0, 0o200)),
            "the same index stays empty at 0200"
        );
        assert_eq!(files(&dir).1, log, "the log keeps its bytes");
        drop(held);
        drop(pin);
        case.remove();
    });
}

#[test]
fn open_refuses_an_index_that_is_no_regular_file() {
    irregular_indices(true, |dir| {
        assert_eq!(
            IntakeSpool::open(dir).map(drop),
            Err(OpenError::Failed {
                step: super::LOG,
                code: 0,
            })
        );
    });
}

#[test]
fn the_repair_preserves_irregular_index_entries() {
    irregular_indices(false, |dir| {
        assert_eq!(
            super::index_owner_only(&index_of(dir), owner_of(&dir.join(FILE_NAME))),
            Ok(())
        );
    });
}

fn irregular_indices(then_repair: bool, check: impl Fn(&Path)) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let mut case = case("irregular-index");
    let (dir, _) = two_commits(&mut case, true);
    let index = index_of(&dir);
    std::fs::remove_file(&index).expect("remove the index that the writer kept");
    let target = case.file(case.path().join("target"));
    File::create_new(&target).expect("make the link's target");
    set_mode(&target, 0o400);
    let absent = case.path().join("absent");
    let log = files(&dir).1;
    let fifo = |bits: u32| {
        mkfifo(&index);
        set_index_mode(&dir, 0o600);
        let both = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&index);
        let ends = both.expect("hold both ends of the FIFO");
        set_index_mode(&dir, bits);
        Some(ends)
    };
    let directory = || {
        std::fs::create_dir(&index).expect("make a directory");
        None
    };
    let link = |to: &Path| {
        symlink(to, &index).expect("link the index's name");
        None
    };
    let rows: [(&str, &dyn Fn() -> Option<File>); 5] = [
        ("a FIFO at 0600", &|| fifo(0o600)),
        ("a FIFO at 0400", &|| fifo(0o400)),
        ("a directory", &directory),
        ("a link", &|| link(&target)),
        ("a dangling link", &|| link(&absent)),
    ];
    let entry = || {
        let found = std::fs::symlink_metadata(&index).expect("read the entry");
        let link = found.is_symlink().then(|| {
            let text = std::fs::read_link(&index).expect("read the link's text");
            let target = match std::fs::metadata(&index) {
                Ok(to) => Some((to.dev(), to.ino(), to.permissions().mode() & 0o7777)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => panic!("read the link's target: {error}"),
            };
            (text, target)
        });
        let mode = found.permissions().mode() & 0o7777;
        (found.file_type(), mode, (found.dev(), found.ino()), link)
    };
    for (row, plant) in rows {
        let ends = plant();
        let before = entry();
        check(&dir);
        assert_eq!(entry(), before, "{row}: the entry stands with its mode");
        assert_eq!(files(&dir).1, log, "{row}: the log keeps its bytes");
        if then_repair {
            let owner = owner_of(&dir.join(FILE_NAME));
            assert_eq!(
                super::index_owner_only(&index, owner),
                Ok(()),
                "{row}: the repair"
            );
            assert_eq!(entry(), before, "{row}: the repair leaves the entry");
        }
        drop(ends);
        if before.0.is_dir() {
            std::fs::remove_dir(&index).expect("remove the directory");
        } else {
            std::fs::remove_file(&index).expect("remove the entry");
        }
    }
    case.remove();
}

type Armed = Option<(PathBuf, u32, Box<dyn FnOnce()>)>;

thread_local! {
    static BEFORE_READ: std::cell::RefCell<Armed> = const { std::cell::RefCell::new(None) };
}

fn before_read(path: &Path) {
    let due = BEFORE_READ.with_borrow_mut(|armed| {
        let (at, passed, _) = armed.as_mut()?;
        if at.as_path() != path {
            return None;
        }
        if *passed > 0 {
            *passed -= 1;
            return None;
        }
        armed.take().map(|(_, _, change)| change)
    });
    if let Some(change) = due {
        change();
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Same,
    Another,
    Bytes,
    FiveBytes,
    Link,
    Vanish,
}

#[test]
fn the_repair_s_second_read_sets_the_mode_of_the_same_empty_file_alone() {
    use std::io::Write;
    let mut case = case("index-second-read");
    let index = case.file(case.path().join("spool.db-shm"));
    let other = case.file(case.path().join("other"));
    let second = case.file(case.path().join("second"));
    for (change, expected) in [
        (Change::Same, Some((1, 0, 0o600))),
        (Change::Another, Some((1, 0, 0o400))),
        (Change::Bytes, Some((1, 1, 0o400))),
        (Change::FiveBytes, Some((1, 5, 0o400))),
        (Change::Link, Some((2, 0, 0o400))),
        (Change::Vanish, None),
    ] {
        let mut made = File::create_new(&index).expect("make an empty index");
        set_mode(&index, 0o400);
        let first = observed(&index).expect("the first read");
        let replacement = matches!(change, Change::Another).then(|| {
            let pin = File::create_new(&other).expect("make another file");
            set_mode(&other, 0o400);
            (pin, observed(&other).expect("the replacement").0)
        });
        let (at, aside, link) = (index.clone(), other.clone(), second.clone());
        let made_change: Box<dyn FnOnce()> = match change {
            Change::Same => Box::new(|| {}),
            Change::Another => Box::new(move || {
                std::fs::rename(&aside, &at).expect("replace the index");
            }),
            Change::Bytes => Box::new(move || made.write_all(b"i").expect("give it one byte")),
            Change::FiveBytes => {
                Box::new(move || made.write_all(b"index").expect("give it five bytes"))
            }
            Change::Link => Box::new(move || std::fs::hard_link(&at, &link).expect("link")),
            Change::Vanish => Box::new(move || std::fs::remove_file(&at).expect("remove")),
        };
        BEFORE_READ.set(Some((index.clone(), 1, made_change)));
        assert_eq!(
            super::index_owner_only(&index, owner_of(case.path())),
            Ok(()),
            "{change:?}"
        );
        let ran = BEFORE_READ.with_borrow(Option::is_none);
        assert!(ran, "{change:?}: the change ran ahead of the second read");
        let id = replacement.as_ref().map_or(first.0, |(_, id)| *id);
        let expected = expected.map(|(links, len, mode)| (id, links, len, mode));
        assert_eq!(
            observed(&index),
            expected,
            "{change:?}: the entry at the index's name"
        );
        if matches!(change, Change::Bytes) {
            assert_eq!(std::fs::read(&index).expect("read the grown index"), b"i");
        }
        if matches!(change, Change::FiveBytes) {
            let held = std::fs::read(&index).expect("read the grown index");
            assert_eq!(held, b"index", "{change:?}: the index's five bytes");
        }
        for name in [&index, &second] {
            if observed(name).is_some() {
                std::fs::remove_file(name).expect("remove the row's file");
            }
        }
    }
    case.remove();
}

#[test]
fn the_repair_leaves_a_named_pipe_at_a_masked_mode() {
    let mut case = case("index-named-pipe");
    let index = case.file(case.path().join("spool.db-shm"));
    mkfifo(&index);
    set_mode(&index, 0o400);
    let planted = observed(&index).expect("the planted pipe");
    assert_eq!(
        super::index_owner_only(&index, owner_of(case.path())),
        Ok(()),
        "a named pipe at 0400"
    );
    assert_eq!(observed(&index), Some(planted), "the same pipe at 0400");
    case.remove();
}

#[test]
fn the_repair_makes_one_read_of_an_index_at_0600_or_with_bytes_and_changes_nothing() {
    for (row, length, bits) in [
        ("an index of one byte at 0644", 1, 0o644),
        ("an empty index at 0600", 0, 0o600),
    ] {
        let mut case = case("index-left");
        let index = case.file(case.path().join("spool.db-shm"));
        File::create_new(&index).expect("make an empty index");
        set_len(&index, length);
        set_mode(&index, bits);
        let planted = observed(&index).expect("the planted index");
        assert_eq!((planted.2, planted.3), (length, bits), "{row}");
        PASS_METADATA.set(1);
        FAIL_METADATA.set(Some(index.clone()));
        assert_eq!(
            super::index_owner_only(&index, owner_of(case.path())),
            Ok(()),
            "{row}"
        );
        let unfired = FAIL_METADATA.take();
        assert_eq!(
            (PASS_METADATA.get(), unfired.as_deref()),
            (0, Some(index.as_path())),
            "{row}: one read of the index, and the failure armed for a second stays armed"
        );
        assert_eq!(observed(&index), Some(planted), "{row}: the same index");
        case.remove();
    }
}

#[test]
fn a_failed_read_of_the_repair_leaves_the_index_s_mode() {
    for passed in [0, 1] {
        let mut case = case("index-read-fails");
        let index = case.file(case.path().join("spool.db-shm"));
        File::create_new(&index).expect("make an empty index");
        set_mode(&index, 0o400);
        PASS_METADATA.set(passed);
        FAIL_METADATA.set(Some(index.clone()));
        let failed = OpenError::Failed {
            step: "read the spool's metadata",
            code: 5,
        };
        let row = format!("the read behind {passed} passed reads fails");
        assert_eq!(
            super::index_owner_only(&index, owner_of(case.path())),
            Err(failed),
            "{row}"
        );
        let fired = FAIL_METADATA.with_borrow(Option::is_none) && PASS_METADATA.get() == 0;
        assert!(fired, "{row}: the failure fired");
        let found = observed(&index).map(|found| (found.2, found.3));
        assert_eq!(found, Some((0, 0o400)), "{row}: the index's mode");
        case.remove();
    }
}

#[test]
fn a_first_open_whose_repair_read_fails_answers_the_failure_and_keeps_the_index_s_mode() {
    for (passed, opened, bits, read) in [
        (1, 0, 0o400, "the repair's first read"),
        (2, 0, 0o400, "the repair's second read"),
        (3, 1, 0o600, "the kept connection's read of the entries"),
    ] {
        let row = format!("{read}, behind {passed} passed reads under the lock");
        let mut case = case("index-read-fails-in-open");
        let (dir, _) = two_commits(&mut case, true);
        emptied(&dir, 0o400);
        settled(&dir);
        let before = files(&dir);
        let index = index_of(&dir.canonicalize().expect("the spool path"));
        let kept = std::cell::Cell::new(0);
        let entered = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                kept.set(kept.get() + 1);
                connect(at)
            },
            |at: &Path| {
                PASS_METADATA.set(passed);
                FAIL_METADATA.set(Some(index.clone()));
                File::open(at)
            },
            &File::sync_all,
        );
        let failed = OpenError::Failed {
            step: "read the spool's metadata",
            code: 5,
        };
        assert_eq!(entered.map(drop), Err(failed), "{row}");
        let fired = FAIL_METADATA.with_borrow(Option::is_none) && PASS_METADATA.get() == 0;
        assert!(fired, "{row}: the failure fired");
        assert_eq!(kept.get(), opened, "{row}: the kept connections opened");
        let found = observed(&index).map(|found| (found.2, found.3));
        assert_eq!(
            found,
            Some((0, bits)),
            "{row}: the index stays empty at {bits:03o}"
        );
        assert_eq!(
            files(&dir),
            before,
            "{row}: the file and the log keep their bytes"
        );
        case.remove();
    }
}

#[test]
fn open_answers_a_failure_of_the_repair_s_second_read_and_of_the_kept_connection_s_read() {
    for (passed, bits, row) in [
        (3, 0o400, "the repair's second read fails"),
        (
            4,
            0o600,
            "the kept connection's first read of the entries fails",
        ),
    ] {
        let mut case = case("index-read-fails-in-public-open");
        let (dir, _) = two_commits(&mut case, true);
        emptied(&dir, 0o400);
        settled(&dir);
        let index = index_of(&dir.canonicalize().expect("the spool path"));
        PASS_METADATA.set(passed);
        FAIL_METADATA.set(Some(index.clone()));
        let answer = IntakeSpool::open(&dir).map(drop);
        let failed = OpenError::Failed {
            step: "read the spool's metadata",
            code: 5,
        };
        assert_eq!(answer, Err(failed), "{row}");
        let fired = FAIL_METADATA.with_borrow(Option::is_none) && PASS_METADATA.get() == 0;
        assert!(fired, "{row}: the read after {passed} passed reads failed");
        let found = observed(&index).map(|found| (found.2, found.3));
        assert_eq!(found, Some((0, bits)), "{row}: the index's length and mode");
        case.remove();
    }
}

#[test]
fn a_first_open_sets_the_index_s_mode_ahead_of_the_kept_connection() {
    for bits in [0o400, 0o700] {
        let mut case = case("index-ahead-of-kept");
        let (dir, _) = two_commits(&mut case, true);
        let pin = File::open(index_of(&dir)).expect("hold the index's file");
        emptied(&dir, bits);
        let planted = observed(&index_of(&dir)).expect("the planted index");
        settled(&dir);
        let index = index_of(&dir);
        let seen = std::cell::RefCell::new(Vec::new());
        let entered = IntakeSpool::enter(
            &dir,
            |at: &Path| {
                seen.borrow_mut().push(observed(&index));
                connect(at)
            },
            |at: &Path| File::open(at),
            &File::sync_all,
        );
        let handle = entered.expect("open beside the masked index");
        assert_eq!(
            account(&handle),
            second_commit(true),
            "{bits:03o}: every delivery reads"
        );
        drop(handle);
        drop(pin);
        assert_eq!(
            seen.into_inner(),
            [Some((planted.0, 1, 0, 0o600))],
            "{bits:03o}: the kept connection opens beside the same index empty at 0600"
        );
        case.remove();
    }
}

#[test]
fn a_first_open_sets_0600_on_an_empty_log_and_an_empty_index_ahead_of_the_kept_connection() {
    let mut case = case("masked-log-and-index");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = super::sidecar(&dir.join(FILE_NAME), "-wal");
    let index = index_of(&dir);
    let pins = [(&log, 0o400), (&index, 0o200)].map(|(name, bits)| {
        let pin = File::create_new(name).expect("make an empty file");
        set_mode(name, bits);
        pin
    });
    let planted = [&log, &index].map(|name| observed(name).expect("a planted file"));
    assert_eq!(
        planted.map(|file| (file.1, file.2, file.3)),
        [(1, 0, 0o400), (1, 0, 0o200)],
        "an empty log at 0400 and an empty index at 0200"
    );
    settled(&dir);
    let seen = std::cell::RefCell::new(Vec::new());
    let entered = IntakeSpool::enter(
        &dir,
        |at: &Path| {
            seen.borrow_mut().push([observed(&log), observed(&index)]);
            connect(at)
        },
        |at: &Path| File::open(at),
        &File::sync_all,
    );
    let handle = entered.expect("open beside an empty log and an empty index at masked modes");
    assert_eq!(
        seen.into_inner(),
        [planted.map(|file| Some((file.0, 1, 0, 0o600)))],
        "the kept connection opens beside the same log and the same index, each empty at 0600"
    );
    let name = source("producer");
    assert_eq!(handle.append(&name, &arrival("a")), Ok(at(BASE + 1)));
    let read = handle.read(&name, Position::START, 8).expect("read");
    assert_eq!(read.arrivals(), &[arrival("a")][..], "the delivery reads");
    let stand = [&log, &index].map(|name| observed(name).map(|file| (file.0, file.3)));
    assert_eq!(
        stand,
        planted.map(|file| Some((file.0, 0o600))),
        "the same two files stand at 0600 behind the append"
    );
    drop(handle);
    drop(pins);
    case.remove();
}

#[test]
fn an_open_whose_check_fails_under_the_shared_lock_leaves_an_empty_index_at_its_mode() {
    let mut case = case("index-behind-a-failed-check");
    let (dir, created) = spool(&mut case);
    drop(created);
    let edit = other(&dir, Duration::ZERO);
    edit.execute("UPDATE base SET position = 1", [])
        .expect("store a base below the first");
    drop(edit);
    let pin = File::create_new(index_of(&dir)).expect("make an empty index");
    set_index_mode(&dir, 0o400);
    let planted = observed(&index_of(&dir)).expect("the planted index");
    settled(&dir);
    let held = File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold the directory's lock shared");
    let refused = IntakeSpool::enter_then(
        &dir,
        connect,
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| false,
    );
    let failed = OpenError::Failed {
        step: super::CHECK,
        code: 0,
    };
    assert_eq!(
        refused.map(drop),
        Err(failed),
        "the check's answer under the shared lock"
    );
    assert_eq!(
        observed(&index_of(&dir)),
        Some(planted),
        "the same index stays empty at 0400"
    );
    drop(held);
    drop(pin);
    case.remove();
}

#[test]
fn an_open_whose_check_answers_busy_under_the_shared_lock_leaves_an_empty_index_at_its_mode() {
    let mut case = case("index-behind-a-busy-check");
    let (dir, _) = two_commits(&mut case, true);
    let pin = File::open(index_of(&dir)).expect("hold the index's file");
    emptied(&dir, 0o400);
    let planted = observed(&index_of(&dir)).expect("the planted index");
    settled(&dir);
    let holder = other(&dir, Duration::ZERO);
    holder
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN IMMEDIATE")
        .expect("hold the file's lock beside no index");
    assert_eq!(
        observed(&index_of(&dir)),
        Some(planted),
        "the holder leaves the index"
    );
    let held = File::open(&dir).expect("open the spool directory");
    held.lock_shared()
        .expect("hold the directory's lock shared");
    let refused = IntakeSpool::enter_then(
        &dir,
        |at: &Path| {
            let connection = connect(at)?;
            connection
                .busy_timeout(Duration::ZERO)
                .expect("wait for no lock");
            Ok(connection)
        },
        |at: &Path| File::open(at),
        &File::sync_all,
        std::time::Instant::now,
        |_, _| false,
    );
    let busy = OpenError::Failed {
        step: super::CHECK,
        code: rusqlite::ffi::SQLITE_BUSY,
    };
    assert_eq!(
        refused.map(drop),
        Err(busy),
        "the join's answer beside the holder"
    );
    assert_eq!(
        observed(&index_of(&dir)),
        Some(planted),
        "the same index stays empty at 0400"
    );
    drop(held);
    drop(holder);
    drop(pin);
    case.remove();
}

#[test]
fn a_first_open_that_the_locked_check_refuses_leaves_an_empty_index_at_its_mode() {
    let mut case = case("index-behind-a-refused-check");
    let (dir, bytes) = hot_foreign(&mut case);
    let pin = File::open(index_of(&dir)).expect("hold the index's file");
    emptied(&dir, 0o400);
    let planted = observed(&index_of(&dir)).expect("the planted index");
    settled(&dir);
    let before = bytes();
    let kept = std::cell::Cell::new(0);
    let entered = IntakeSpool::enter(
        &dir,
        |at: &Path| {
            kept.set(kept.get() + 1);
            connect(at)
        },
        |at: &Path| File::open(at),
        &File::sync_all,
    );
    assert_eq!(
        entered.map(drop),
        Err(OpenError::ApplicationId { found: 7 }),
        "the locked check refuses the log's application id"
    );
    assert_eq!(kept.get(), 0, "no kept connection opens");
    assert_eq!(
        observed(&index_of(&dir)),
        Some((planted.0, 1, 0, 0o400)),
        "the same index stays empty at 0400"
    );
    assert_eq!(
        bytes(),
        before,
        "the file, the log and the index keep their bytes"
    );
    drop(pin);
    case.remove();
}

#[test]
fn a_refusal_or_a_busy_or_full_answer_whose_transaction_ended_leaves_the_handle_alive() {
    let mut case = case("alive-behind-busy-and-full");
    let (dir, created) = spool(&mut case);
    drop(created);
    let mut handle = short(&dir);
    let name = source("producer");
    let ended = |handle: &IntakeSpool| {
        let kept = handle.lock();
        kept.as_ref().is_some_and(|kept| kept.is_autocommit())
    };
    assert_eq!(handle.append(&name, &arrival("a")), Ok(at(BASE + 1)));
    let key = DeliveryKey::new("long").expect("a key");
    let kind = EventKind::new("failure-bundle").expect("a kind");
    let long = Arrival::new(key, kind, Vec::new(), vec![0; MAX_BODY_LEN + 1]);
    let refused = handle
        .append(&name, &long)
        .expect_err("a payload past the bound");
    assert_eq!(refused.kind(), PortErrorKind::Refused, "a refusal");
    assert!(!handle.is_dead(), "a refusal leaves the handle alive");
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let busy = handle
        .append(&name, &arrival("b"))
        .expect_err("the write lock is held");
    assert_eq!(
        (busy.kind(), busy.detail()),
        (
            PortErrorKind::Unavailable,
            "begin the write failed with code 5"
        ),
        "a busy answer"
    );
    assert!(!handle.is_dead(), "a busy answer leaves the handle alive");
    lock.execute_batch("COMMIT").expect("release the lock");
    drop(lock);
    assert_eq!(
        handle.append(&name, &arrival("b")),
        Ok(at(BASE + 2)),
        "behind the busy answer the next call is served"
    );
    fill(&mut handle);
    handle.frames += super::GROWTH;
    let snapshot = reader(&dir);
    let full = tod_core::port_error::PortError::new(PortErrorKind::Unavailable, super::LOG_FULL);
    assert_eq!(
        handle.append(&name, &arrival("c")),
        Err(full),
        "a full-log answer"
    );
    assert!(ended(&handle), "the full-log answer's transaction ended");
    assert!(
        !handle.is_dead(),
        "a full-log answer leaves the handle alive"
    );
    drop(snapshot);
    assert_eq!(
        handle.last(&name),
        Ok(at(BASE + 2)),
        "behind the full-log answer the next call is served"
    );
    handle.frames = super::MAX_FRAMES;
    handle.budget = pragma(&handle, "page_count");
    assert_eq!(
        handle.append(&name, &arrival("d")),
        file_full(),
        "a full-file answer"
    );
    assert!(ended(&handle), "the full-file answer's transaction ended");
    assert!(
        !handle.is_dead(),
        "a full-file answer leaves the handle alive"
    );
    assert_eq!(
        handle.last(&name),
        Ok(at(BASE + 2)),
        "behind the full-file answer the next call is served"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_failed_commit_leaves_the_handle_dead_behind_a_further_call() {
    let mut case = case("dead-behind-commit");
    let (_, handle) = spool(&mut case);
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
    let answer = handle
        .append(&name, &arrival("refused"))
        .expect_err("the hook refuses the commit");
    assert_eq!(answer.kind(), PortErrorKind::OutcomeUnknown, "{answer}");
    assert!(
        !refuse.load(Ordering::Relaxed),
        "the hook refused one commit"
    );
    assert!(handle.is_dead(), "a failed commit leaves the handle dead");
    assert!(
        unavailable(handle.last(&name)),
        "a further call answers unavailable"
    );
    assert!(
        handle.is_dead(),
        "the handle stays dead behind a further call"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_commit_whose_threshold_checkpoint_cannot_read_the_busy_timeout_leaves_the_handle_dead() {
    for (denied, leg) in [(2, "ahead of the checkpoint"), (3, "behind the restore")] {
        let mut case = case("dead-behind-timeout-read");
        let (_, mut handle) = spool(&mut case);
        let name = source("producer");
        handle.threshold = 1;
        assert_eq!(handle.append(&name, &arrival("a")), Ok(at(BASE + 1)));
        let reads = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&reads);
        handle
            .lock()
            .as_mut()
            .expect("a live connection")
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::Pragma { pragma_name, .. }
                    if pragma_name.eq_ignore_ascii_case("busy_timeout")
                        && seen.fetch_add(1, Ordering::Relaxed) + 1 == denied =>
                {
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            }))
            .expect("install the authorizer");
        assert_eq!(
            handle.append(&name, &arrival("b")),
            Ok(at(BASE + 2)),
            "{leg}: the commit stands and the call answers its position"
        );
        assert_eq!(
            reads.load(Ordering::Relaxed),
            denied,
            "{leg}: the reads of the busy timeout up to the denied one"
        );
        assert!(handle.is_dead(), "{leg}: the handle reads dead");
        assert!(
            unavailable(handle.last(&name)),
            "{leg}: a further call answers unavailable"
        );
        drop(handle);
        case.remove();
    }
}

#[test]
fn is_dead_answers_during_a_call_in_flight_and_reads_the_call_s_end_behind_it() {
    use std::sync::mpsc;

    let mut case = case("dead-behind-call-in-flight");
    let (_, handle) = spool(&mut case);
    let handle = Arc::new(handle);
    let name = source("producer");
    let (inside, held) = mpsc::channel();
    let (release, go) = mpsc::channel::<()>();
    let go = std::sync::Mutex::new(go);
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(move || {
            inside.send(()).expect("the case waits for the call");
            go.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv()
                .expect("the case releases the call");
            true
        }))
        .expect("install the commit hook");
    let (calling, refused) = (Arc::clone(&handle), name.clone());
    let call = std::thread::spawn(move || calling.append(&refused, &arrival("in flight")));
    held.recv_timeout(Duration::from_secs(10))
        .expect("the call holds the handle inside its commit");
    let reading = Arc::clone(&handle);
    let during = turns::call(move || reading.is_dead()).within();
    release.send(()).expect("the call goes on");
    let answer = call.join().expect("the call returns");
    let behind = handle.is_dead();
    assert_eq!(
        answer.map_err(|error| error.kind()),
        Err(PortErrorKind::OutcomeUnknown),
        "the refused commit closes the handle"
    );
    assert_eq!(
        (during, behind),
        (false, true),
        "is_dead reads false inside the call that closes the handle and true behind its return"
    );
    drop(handle);
    case.remove();
}

struct Stepped {
    opened: Result<IntakeSpool, OpenError>,
    record: Vec<(&'static str, u64)>,
    syncs: Vec<(&'static str, u64)>,
    logged: Option<Vec<u8>>,
    peer: Option<Connection>,
}

fn stepped(
    dir: &Path,
    peer: bool,
    at_sync: impl FnOnce(),
    at: impl FnMut(&'static str) + Send + 'static,
) -> Stepped {
    use std::sync::Mutex;
    let (record, state) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AtomicU64::new(0)),
    );
    let at = Arc::new(Mutex::new(at));
    let (held, logged, syncs) = (
        std::cell::RefCell::new(None),
        std::cell::RefCell::new(None),
        std::cell::RefCell::new(Vec::new()),
    );
    let hooked = |file: &Path| {
        let (seen, state, at) = (Arc::clone(&record), Arc::clone(&state), Arc::clone(&at));
        let kept = watching(file, move |action| {
            let name = match action {
                AuthAction::Transaction { operation } => match operation {
                    TransactionOperation::Begin => "BEGIN",
                    TransactionOperation::Rollback => "ROLLBACK",
                    _ => "another transaction statement",
                },
                AuthAction::Pragma { pragma_name, .. } if checkpoint_pragma(pragma_name) => {
                    "checkpoint"
                }
                _ => return Authorization::Allow,
            };
            let armed = state.load(Ordering::Relaxed) >= 1;
            let first = name == "BEGIN"
                && state
                    .compare_exchange(1, 2, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok();
            if armed {
                seen.lock().expect("the record's lock").push((name, 0));
            }
            if first || state.load(Ordering::Relaxed) == 2 {
                (at.lock().expect("the hook's lock"))(name);
            }
            Authorization::Allow
        })?;
        if peer {
            let other = other(dir, Duration::ZERO);
            other
                .set_db_config(super::HOLD, true)
                .expect("keep the log at the peer's close");
            other
                .query_row("SELECT count(*) FROM delivery", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("the peer's first read");
            *held.borrow_mut() = Some(other);
        }
        Ok(kept)
    };
    let at_sync = std::cell::Cell::new(Some(at_sync));
    let sync = |handle: &File| {
        let (name, length) = synced(handle, dir);
        syncs.borrow_mut().push((name, length));
        if name == "directory"
            && state
                .compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            if let Some(at_sync) = at_sync.take() {
                at_sync();
            }
        } else if state.load(Ordering::Relaxed) == 2 {
            record
                .lock()
                .expect("the record's lock")
                .push((name, length));
        }
        if name == "log" && length > 0 && logged.borrow().is_none() {
            *logged.borrow_mut() = Some(std::fs::read(log_of(dir)).expect("read the log"));
        }
        handle.sync_all()
    };
    settled(dir);
    drop(positioned());
    let opened = IntakeSpool::enter(dir, hooked, |at: &Path| File::open(at), &sync);
    let record = std::mem::take(&mut *record.lock().expect("the record's lock"));
    Stepped {
        opened,
        record,
        syncs: syncs.take(),
        logged: logged.take(),
        peer: held.take(),
    }
}

const REFUSAL: OpenError = OpenError::Failed {
    step: "compare the log with the engine's index",
    code: 0,
};

fn producer_reads(handle: &IntakeSpool) -> Vec<Arrival> {
    let batch = handle.read(&source("producer"), Position::START, 16);
    batch.expect("read").arrivals().to_vec()
}

fn refused_open(dir: &Path, open: Stepped, files: (&[u8], &[u8]), read: &[Arrival], leg: &str) {
    kept_open(dir, open, files, leg);
    let later = IntakeSpool::open(dir).expect("the later open");
    assert_eq!(
        producer_reads(&later),
        read,
        "{leg}: the later open's deliveries"
    );
    drop(later);
}

fn kept_open(dir: &Path, open: Stepped, (main, log): (&[u8], &[u8]), leg: &str) {
    assert_eq!(
        (open.opened.map(drop), open.record),
        (Err(REFUSAL), vec![("BEGIN", 0), ("ROLLBACK", 0)]),
        "{leg}: the comparison refuses the open, and from the step's BEGIN on the kept connection prepares \
         ROLLBACK alone, with no sync and no checkpoint statement"
    );
    assert!(
        open.peer.is_none(),
        "{leg}: the case's peer is taken back ahead of the files' read"
    );
    assert_eq!(
        files(dir),
        (main.to_vec(), log.to_vec()),
        "{leg}: the spool file keeps its bytes and the log holds the bytes that the step read"
    );
}

fn passed_open(dir: &Path, open: Stepped, length: u64, read: &[Arrival], leg: &str) -> IntakeSpool {
    let record = [
        ("BEGIN", 0),
        ("log", length),
        ("ROLLBACK", 0),
        ("checkpoint", 0),
        ("log", 0),
    ];
    let handle = open.opened.expect("the open passes");
    assert_eq!(
        (open.record, log_length(dir)),
        (record.to_vec(), 0),
        "{leg}: the step syncs the log at its length under the write lock, then the checkpoint empties it"
    );
    assert_eq!(
        producer_reads(&handle),
        read,
        "{leg}: the handle's deliveries"
    );
    handle
}

fn once(stop: impl FnOnce() + Send + 'static) -> impl FnMut(&'static str) + Send + 'static {
    let mut stop = Some(stop);
    move |_| {
        if let Some(stop) = stop.take() {
            stop();
        }
    }
}

fn overwrite(log: &Path, bytes: &[u8]) {
    use std::os::unix::fs::FileExt;
    let file = File::options().write(true).open(log).expect("open the log");
    file.write_all_at(bytes, 0)
        .expect("write the device's copy over the log");
}

fn device(dir: &Path, kept: u64) -> Vec<u8> {
    let mut copy = files(dir).1;
    copy[usize::try_from(kept).expect("a length")..].fill(0);
    copy
}

fn log_of(dir: &Path) -> PathBuf {
    super::sidecar(&dir.join(FILE_NAME), "-wal")
}

fn mebibyte(marker: u8) -> Arrival {
    let key = DeliveryKey::new("large").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    Arrival::new(key, kind, Vec::new(), vec![marker; MAX_BODY_LEN])
}

fn long_log(case: &mut Scratch) -> (PathBuf, u64) {
    let (dir, _) = two_commits(case, false);
    let mut peer = short(&dir);
    peer.threshold = u64::MAX;
    let mut ahead = 0;
    for marker in 7..10 {
        ahead = log_length(&dir);
        peer.append(&source("producer"), &mebibyte(marker))
            .expect("append a delivery of 1 MiB");
    }
    let held = peer
        .lock()
        .as_ref()
        .map(|kept| kept.set_db_config(super::HOLD, true));
    held.expect("a live connection")
        .expect("keep the log at the peer's close");
    drop(peer);
    (dir, ahead)
}

fn long_reads(count: u8) -> Vec<Arrival> {
    let mut read = vec![arrival("first"), arrival("a"), arrival("b")];
    read.extend((7..7 + count).map(mebibyte));
    read
}

#[test]
fn a_first_open_refuses_a_log_whose_last_append_the_device_lacks_and_copies_no_frame() {
    let mut case = case("dropped-append");
    let (dir, saved) = two_commits(&mut case, false);
    let (main, copy) = (files(&dir).0, device(&dir, saved));
    let (log, image) = (log_of(&dir), copy.clone());
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    let read = [arrival("first"), arrival("a")];
    refused_open(&dir, open, (&main, &copy), &read, "a drop of b");
    case.remove();
}

#[test]
fn a_first_open_passes_a_log_that_holds_the_admitted_frames_at_the_same_stop() {
    let mut case = case("kept-append");
    let (dir, _) = two_commits(&mut case, false);
    let (log, image, length) = (log_of(&dir), files(&dir).1, log_length(&dir));
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    let read = [arrival("first"), arrival("a"), arrival("b")];
    drop(passed_open(&dir, open, length, &read, "no drop"));
    case.remove();
}

#[test]
fn a_first_open_refuses_a_long_log_whose_device_copy_ends_inside_the_third_piece() {
    let mut case = case("dropped-piece");
    let (dir, ahead) = long_log(&mut case);
    let most = (1 << 20) / 4_120 * 4_120;
    assert!(
        (32 + 2 * most..32 + 3 * most).contains(&ahead) && log_length(&dir) > 32 + 3 * most,
        "the last delivery starts inside the third piece of a log of four pieces"
    );
    let (main, copy) = (files(&dir).0, device(&dir, ahead));
    let (log, image) = (log_of(&dir), copy.clone());
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    refused_open(
        &dir,
        open,
        (&main, &copy),
        &long_reads(2),
        "a drop in the third piece",
    );
    case.remove();
}

#[test]
fn a_first_open_passes_a_long_log_and_writes_each_piece_of_whole_frames_back_once() {
    let mut case = case("kept-pieces");
    let (dir, _) = long_log(&mut case);
    let (before, length) = (files(&dir).1, log_length(&dir));
    let open = stepped(&dir, false, || {}, |_| {});
    let logged = open.logged.clone();
    let handle = passed_open(&dir, open, length, &long_reads(3), "a long log");
    assert_eq!(
        (logged, positioned()),
        (Some(before), pieces(length, 4_096)),
        "the log's bytes at the step's sync are those of before the open, and the step reads and writes the \
         header, then each piece of whole frames once"
    );
    drop(handle);
    case.remove();
}

#[test]
fn a_first_open_beside_a_peer_that_keeps_the_index_refuses_a_dropped_append() {
    let mut case = case("dropped-peer");
    let (dir, saved) = two_commits(&mut case, false);
    let (main, copy) = (files(&dir).0, device(&dir, saved));
    let (log, image) = (log_of(&dir), copy.clone());
    let stop = once(move || overwrite(&log, &image));
    let mut open = stepped(&dir, true, || {}, stop);
    assert_eq!(
        open.opened.as_ref().map(drop),
        Err(&REFUSAL),
        "beside the peer the comparison refuses the open"
    );
    let peer = open.peer.take().expect("the peer stands");
    let leave = |_: &dyn Fn() -> Duration, _: &OpenError| false;
    let hold = |at: &Path| File::open(at);
    let next = IntakeSpool::enter_then(
        &dir,
        connect,
        hold,
        &File::sync_all,
        std::time::Instant::now,
        leave,
    );
    let busy = OpenError::Failed {
        step: super::CHECK,
        code: 5,
    };
    assert_eq!(
        next.map(drop),
        Err(busy),
        "while the peer stands the next open stops at its check"
    );
    drop(peer);
    refused_open(
        &dir,
        open,
        (&main, &copy),
        &[arrival("first"), arrival("a")],
        "beside a peer",
    );
    case.remove();
}

#[test]
fn a_first_open_beside_a_peer_that_keeps_the_index_passes_the_admitted_frames() {
    let mut case = case("kept-peer");
    let (dir, _) = two_commits(&mut case, false);
    let length = log_length(&dir);
    let mut open = stepped(&dir, true, || {}, |_| {});
    let peer = open.peer.take().expect("the peer stands");
    let read = [arrival("first"), arrival("a"), arrival("b")];
    let handle = passed_open(&dir, open, length, &read, "beside a peer");
    drop((handle, peer));
    case.remove();
}

fn summed(big: bool, (mut first, mut second): (u32, u32), bytes: &[u8]) -> (u32, u32) {
    let word = |at: usize| {
        let four = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        if big {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        }
    };
    for at in (0..bytes.len()).step_by(8) {
        first = first.wrapping_add(word(at)).wrapping_add(second);
        second = second.wrapping_add(word(at + 4)).wrapping_add(first);
    }
    (first, second)
}

/// `made_log` builds one frame under a checksummed log header with the engine's magic and a page size of 4,096.
fn made_log() -> Vec<u8> {
    let mut log = vec![5; 32 + 4_120];
    log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
    log[8..12].copy_from_slice(&4_096_u32.to_be_bytes());
    let (first, second) = summed(false, (0, 0), &log[..24]);
    log[24..28].copy_from_slice(&first.to_be_bytes());
    log[28..32].copy_from_slice(&second.to_be_bytes());
    log
}

fn chained(log: &[u8], page: usize) -> bool {
    let big = log[3] & 1 == 1;
    let stored = |at: usize| u32::from_be_bytes([log[at], log[at + 1], log[at + 2], log[at + 3]]);
    let mut sum = summed(big, (0, 0), &log[..24]);
    let mut holds = sum == (stored(24), stored(28));
    for (number, frame) in log[32..].chunks(page + 24).enumerate() {
        sum = summed(big, summed(big, sum, &frame[..8]), &frame[24..]);
        let at = 32 + number * (page + 24);
        holds &= frame[8..16] == log[16..24] && sum == (stored(at + 16), stored(at + 20));
    }
    holds
}

#[test]
fn a_first_open_refuses_a_turned_back_writes_frames_at_an_appends_place() {
    let mut case = case("turned-back");
    let (dir, mut handle) = spool(&mut case);
    handle.threshold = u64::MAX;
    let name = source("producer");
    let kept = |handle: &IntakeSpool, sql: &str| {
        let kept = handle.lock();
        let connection = kept.as_ref().expect("a live connection");
        connection
            .execute_batch(sql)
            .expect("run the case's statements");
    };
    handle.append(&name, &arrival("a")).expect("append");
    let after = log_length(&dir);
    kept(
        &handle,
        "PRAGMA cache_size = 1; PRAGMA cache_spill = 1; BEGIN IMMEDIATE",
    );
    {
        let held = handle.lock();
        let connection = held.as_ref().expect("a live connection");
        connection
            .execute(
                "INSERT INTO delivery (source, position, key, kind, subjects, payload) \
                 VALUES (x'00', 1, x'00', x'00', x'', ?1)",
                [vec![9_u8; 65_536]],
            )
            .expect("write 64 KiB inside the transaction");
    }
    let turned = std::fs::read(log_of(&dir)).expect("read the log");
    kept(&handle, "ROLLBACK; PRAGMA cache_size = -2000");
    handle.append(&name, &arrival("b")).expect("append");
    let held = handle
        .lock()
        .as_ref()
        .map(|kept| kept.set_db_config(super::HOLD, true));
    held.expect("a live connection")
        .expect("keep the log at close");
    drop(handle);
    let main = files(&dir).0;
    assert!(
        log_length(&dir) == u64::try_from(turned.len()).expect("a length")
            && u64::try_from(turned.len()).expect("a length") > after
            && chained(&turned, 4_096),
        "the turned-back write's frames span b's, and the device's copy chains under the log header's salts"
    );
    let (log, image) = (log_of(&dir), turned.clone());
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    refused_open(
        &dir,
        open,
        (&main, &turned),
        &[arrival("a")],
        "a turned-back write",
    );
    case.remove();
}

#[test]
fn a_first_open_refuses_a_log_header_of_other_salts_whose_checksum_holds() {
    let mut case = case("other-salts");
    let (dir, _) = two_commits(&mut case, false);
    let (main, mut copy) = files(&dir);
    let big = copy[3] & 1 == 1;
    moved(&mut copy, &[(12, u32::MAX), (16, 1), (20, 1)]);
    let sum = |log: &[u8]| summed(big, (0, 0), &log[..24]);
    assert_eq!(
        sum(&copy),
        sum(&files(&dir).1),
        "the header's checkpoint number one lower and each salt one higher leave its checksum"
    );
    let (log, image) = (log_of(&dir), copy.clone());
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    assert_eq!(
        positioned(),
        [("read", 0, 32)],
        "the step reads the log's header alone and writes nothing ahead of the refusal"
    );
    refused_open(
        &dir,
        open,
        (&main, &copy),
        &[arrival("first")],
        "other salts",
    );
    case.remove();
}

#[test]
fn a_first_open_refuses_an_index_whose_name_is_gone_at_the_step_and_the_next_open_runs_it() {
    let mut case = case("index-gone");
    let (dir, _) = two_commits(&mut case, false);
    let (before, length) = (files(&dir), log_length(&dir));
    let index = index_of(&dir);
    let open = stepped(
        &dir,
        false,
        || std::fs::remove_file(&index).expect("remove the index's name"),
        |_| {},
    );
    assert_eq!(
        (open.opened.map(drop), open.record, open.syncs),
        (
            Err(REFUSAL),
            vec![("BEGIN", 0), ("ROLLBACK", 0)],
            vec![("directory", length)]
        ),
        "the comparison refuses the open with no checkpoint statement and the directory's sync alone"
    );
    assert_eq!(files(&dir), before, "the file and the log keep their bytes");
    let read = [arrival("first"), arrival("a"), arrival("b")];
    let open = stepped(&dir, false, || {}, |_| {});
    drop(passed_open(&dir, open, length, &read, "the next open"));
    case.remove();
}

#[test]
fn the_comparison_refuses_index_header_copies_that_differ_and_reads_the_header_alone_at_a_count_of_0()
 {
    let mut case = case("index-copies");
    let file = case.database(case.path().join("made.db"));
    std::fs::write(&file, b"made").expect("write the made file");
    let (index, log) = (super::sidecar(&file, "-shm"), super::sidecar(&file, "-wal"));
    let planted = made_log();
    std::fs::write(&log, &planted).expect("write a log of one frame");
    let share = super::Share::take(&file).expect("a share of the made file");
    let descriptor = File::options().read(true).write(true).open(&log);
    let descriptor = descriptor.expect("open the log");
    let syncs = std::cell::Cell::new(0);
    let sync = |handle: &File| {
        syncs.set(syncs.get() + 1);
        handle.sync_all()
    };
    for (first, second, copied, answer, leg) in [
        (
            made(0),
            made(0),
            0_u32,
            Ok(()),
            "equal copies at a count of 0",
        ),
        (
            made(0),
            made(1),
            0,
            Err(REFUSAL),
            "copies that differ at a count of 0",
        ),
        (
            made(1),
            made(0),
            0,
            Err(REFUSAL),
            "copies that differ at a count of 1",
        ),
        (
            made(0),
            recounted(made(0), 1),
            0,
            Err(REFUSAL),
            "copies that differ in the count's word alone at a count of 0",
        ),
        (
            made(1),
            recounted(made(1), 0),
            0,
            Err(REFUSAL),
            "copies that differ in the count's word alone at a count of 1",
        ),
        (
            made(0),
            made(0),
            1,
            Ok(()),
            "equal copies at a count of 0 under a copied count of 1",
        ),
        (
            vec![0; 48],
            vec![0; 48],
            0,
            Err(REFUSAL),
            "a header of zeros",
        ),
        (
            unset(made(0)),
            unset(made(0)),
            0,
            Err(REFUSAL),
            "equal copies whose initialization byte is unset",
        ),
        (
            unsummed(made(0)),
            unsummed(made(0)),
            0,
            Err(REFUSAL),
            "equal copies whose own checksum differs",
        ),
        (
            second_word(made(0)),
            second_word(made(0)),
            0,
            Err(REFUSAL),
            "equal copies whose own checksum differs in its second word alone",
        ),
        (
            versioned(made(0), 3_007_001),
            versioned(made(0), 3_007_001),
            0,
            Err(REFUSAL),
            "equal copies whose version word is 3007001 under a checksum over that word",
        ),
    ] {
        let mut header = vec![0; 136];
        header[..48].copy_from_slice(&first);
        header[48..96].copy_from_slice(&second);
        header[96..100].copy_from_slice(&copied.to_ne_bytes());
        std::fs::write(&index, &header).expect("write the made index");
        drop(positioned());
        let read = if answer.is_ok() {
            vec![("read", 0, 32), ("read", 32, 12)]
        } else {
            vec![]
        };
        assert_eq!(
            (
                super::compare(Some(&share), &file, &descriptor, 4_120, &sync),
                syncs.replace(0),
                positioned(),
                std::fs::read(&log).expect("read the log")
            ),
            (answer, 0, read, planted.clone()),
            "{leg}: the answer, with no sync, the reads of the header and of the frame's first 12 bytes where the \
             comparison passes and the log's bytes unchanged"
        );
    }
    let equal = [made(0), made(0), vec![0; 40]].concat();
    std::fs::write(&index, &equal).expect("write the made index");
    let kept = super::Share::take(&file).expect("a second share of the made file");
    assert_eq!(
        (
            super::compare(None, &file, &descriptor, 4_120, &sync),
            syncs.replace(0),
            positioned()
        ),
        (Err(REFUSAL), 0, vec![]),
        "a call with no share refuses beside the shares that keep the file's entry"
    );
    drop(kept);
    let differ = [made(0), made(1), vec![0; 40]].concat();
    std::fs::write(&index, &differ).expect("write copies that differ");
    std::fs::remove_file(&index).expect("remove the made index's name");
    std::fs::write(&index, &equal).expect("write a new index at the name");
    assert_eq!(
        (
            super::compare(Some(&share), &file, &descriptor, 4_120, &sync),
            syncs.replace(0),
            positioned()
        ),
        (Ok(()), 0, vec![("read", 0, 32), ("read", 32, 12)]),
        "a new file at the index's name answers by its own header, where the held descriptor reads copies that differ"
    );
    drop((descriptor, share));
    case.remove();
}

#[test]
fn at_a_count_of_0_the_comparison_reads_a_made_log_header_and_refuses_it_where_it_fails_its_checksum()
 {
    let mut case = case("header-sum-0");
    let file = case.database(case.path().join("made.db"));
    std::fs::write(&file, b"made").expect("write the made file");
    let (index, log) = (super::sidecar(&file, "-shm"), super::sidecar(&file, "-wal"));
    let equal = [made(0), made(0), vec![0; 40]].concat();
    std::fs::write(&index, &equal).expect("write the made index");
    let planted = made_log();
    let mut changed = planted.clone();
    changed[24] ^= 1;
    let mut zeroed = planted.clone();
    zeroed[24..32].fill(0);
    std::fs::write(&log, &planted).expect("write a log of one frame");
    let share = super::Share::take(&file).expect("a share of the made file");
    let descriptor = File::options().read(true).write(true).open(&log);
    let descriptor = descriptor.expect("open the log");
    let syncs = std::cell::Cell::new(0);
    let sync = |handle: &File| {
        syncs.set(syncs.get() + 1);
        handle.sync_all()
    };
    let failed = |code| {
        Err(OpenError::Failed {
            step: "sync the spool's log",
            code,
        })
    };
    for (fault, change, answer, leg) in [
        (Some(("read", 0, 5)), None, failed(5), "a refused read"),
        (
            None,
            Some((0, recorded::Change::End)),
            failed(0),
            "a read that ends behind 16 bytes",
        ),
    ] {
        recorded::FAULT.set(fault);
        recorded::CHANGE.set(change);
        drop(positioned());
        let compared = super::compare(Some(&share), &file, &descriptor, 4_120, &sync);
        recorded::FAULT.set(None);
        recorded::CHANGE.set(None);
        assert_eq!(
            (
                compared,
                syncs.replace(0),
                positioned(),
                std::fs::read(&log).expect("read the log")
            ),
            (answer, 0, vec![], planted.clone()),
            "{leg} at a count of 0: the system's error, with no sync, no completed call on the log and the log's \
             bytes unchanged"
        );
    }
    for (bytes, answer, behind, leg) in [
        (planted, Ok(()), &[("read", 32, 12)][..], "a whole header"),
        (changed, Err(REFUSAL), &[], "byte 24 changed"),
        (zeroed, Err(REFUSAL), &[], "a stored checksum of zeros"),
    ] {
        std::fs::write(&log, &bytes).expect("write the log");
        drop(positioned());
        assert_eq!(
            (
                super::compare(Some(&share), &file, &descriptor, 4_120, &sync),
                syncs.replace(0),
                positioned(),
                std::fs::read(&log).expect("read the log")
            ),
            (answer, 0, [&[("read", 0, 32)], behind].concat(), bytes),
            "{leg} at a count of 0: the answer, with no sync, the reads of the header and, behind a whole one, of the \
             frame's first 12 bytes, and the log's bytes unchanged"
        );
    }
    drop((descriptor, share));
    case.remove();
}

fn made(count: u32) -> Vec<u8> {
    let mut copy = vec![0; 48];
    copy[..4].copy_from_slice(&3_007_000_u32.to_ne_bytes());
    copy[12] = 1;
    copy[16..20].copy_from_slice(&count.to_ne_bytes());
    let (first, second) = summed(cfg!(target_endian = "big"), (0, 0), &copy[..40]);
    copy[40..44].copy_from_slice(&first.to_ne_bytes());
    copy[44..48].copy_from_slice(&second.to_ne_bytes());
    copy
}

fn recounted(mut copy: Vec<u8>, count: u32) -> Vec<u8> {
    copy[16..20].copy_from_slice(&count.to_ne_bytes());
    copy
}

fn unset(mut copy: Vec<u8>) -> Vec<u8> {
    copy[12] = 0;
    let (first, second) = summed(cfg!(target_endian = "big"), (0, 0), &copy[..40]);
    copy[40..44].copy_from_slice(&first.to_ne_bytes());
    copy[44..48].copy_from_slice(&second.to_ne_bytes());
    copy
}

fn unsummed(mut copy: Vec<u8>) -> Vec<u8> {
    copy[40] ^= 1;
    copy
}

fn second_word(mut copy: Vec<u8>) -> Vec<u8> {
    copy[44] ^= 1;
    copy
}

fn versioned(mut copy: Vec<u8>, version: u32) -> Vec<u8> {
    copy[..4].copy_from_slice(&version.to_ne_bytes());
    let (first, second) = summed(cfg!(target_endian = "big"), (0, 0), &copy[..40]);
    copy[40..44].copy_from_slice(&first.to_ne_bytes());
    copy[44..48].copy_from_slice(&second.to_ne_bytes());
    copy
}

#[test]
fn a_first_open_refuses_a_copied_count_above_the_admitted_count() {
    use std::os::unix::fs::FileExt;
    use std::sync::Mutex;
    let mut case = case("copied-above");
    let (dir, _) = two_commits(&mut case, false);
    let before = files(&dir);
    let kept = Arc::new(Mutex::new(None));
    let (held, index) = (Arc::clone(&kept), index_of(&dir));
    let stop = once(move || {
        let file = File::options().read(true).write(true).open(&index);
        let file = file.expect("open the index");
        let mut count = [0; 4];
        file.read_exact_at(&mut count, 16)
            .expect("read the admitted count");
        let above = u32::from_ne_bytes(count) + 1;
        file.write_all_at(&above.to_ne_bytes(), 96)
            .expect("write the copied count");
        *held.lock().expect("the descriptor's lock") = Some(file);
    });
    let open = stepped(&dir, false, || {}, stop);
    assert_eq!(
        positioned(),
        [],
        "the step reads and writes nothing of the log ahead of the refusal"
    );
    let read = [arrival("first"), arrival("a"), arrival("b")];
    refused_open(
        &dir,
        open,
        (&before.0, &before.1),
        &read,
        "a copied count above",
    );
    drop(kept.lock().expect("the descriptor's lock").take());
    case.remove();
}

#[test]
fn a_first_open_beside_an_index_that_admits_no_frame_under_other_salts_reads_the_header_alone() {
    use std::os::unix::fs::FileExt;
    use std::sync::Mutex;
    let mut case = case("restarted-index");
    let (dir, _) = two_commits(&mut case, false);
    let (old, length) = (files(&dir).1, log_length(&dir));
    let kept = Arc::new(Mutex::new(None));
    let (held, at_dir) = (Arc::clone(&kept), dir.clone());
    let stop = once(move || {
        let holder = other(&at_dir, Duration::ZERO);
        let truncated: i64 = holder
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .expect("run a truncating checkpoint");
        overwrite(&log_of(&at_dir), &old);
        let index = File::open(index_of(&at_dir)).expect("open the index");
        let mut header = [0; 40];
        index
            .read_exact_at(&mut header, 0)
            .expect("read the index header");
        let seen = (
            truncated,
            u32::from_ne_bytes([header[16], header[17], header[18], header[19]]),
        );
        *held.lock().expect("the holder's lock") =
            Some((holder, index, seen, header[32..40] != old[16..24]));
    });
    let open = stepped(&dir, false, || {}, stop);
    let (holder, index, seen, other_salts) = kept
        .lock()
        .expect("the holder's lock")
        .take()
        .expect("the stop ran");
    assert_eq!(
        (seen, other_salts),
        ((0, 0), true),
        "the holder's checkpoint completes and leaves a count of 0 under index salts unlike the log header's"
    );
    let handle = open.opened.expect("the open passes");
    assert_eq!(
        (open.record, log_length(&dir), positioned()),
        (
            vec![("BEGIN", 0), ("ROLLBACK", 0), ("checkpoint", 0), ("log", 0)],
            0,
            [vec![("read", 0, 32)], firsts(32, length, 4_096)].concat()
        ),
        "no sync of the log under the write lock, and of the log the reads of the header and of each frame's first \
         12 bytes; the checkpoint empties the log"
    );
    let read = [arrival("first"), arrival("a"), arrival("b")];
    assert_eq!(producer_reads(&handle), read, "the handle's deliveries");
    drop((handle, holder, index));
    case.remove();
}

#[test]
fn a_first_open_refuses_a_log_header_read_with_a_changed_checksum_and_writes_nothing() {
    for byte in [24, 31] {
        let mut case = case("changed-read");
        let (dir, _) = two_commits(&mut case, false);
        let before = files(&dir);
        recorded::CHANGE.set(Some((0, recorded::Change::Flip(byte))));
        let open = stepped(&dir, false, || {}, |_| {});
        recorded::CHANGE.set(None);
        let leg = format!("byte {byte} of the header read");
        assert_eq!(
            positioned(),
            [("read", 0, 32)],
            "{leg}: the step reads the header alone"
        );
        let read = [arrival("first"), arrival("a"), arrival("b")];
        refused_open(&dir, open, (&before.0, &before.1), &read, &leg);
        case.remove();
    }
}

#[test]
fn a_first_open_at_a_count_of_0_refuses_a_log_header_that_fails_its_checksum_and_answers_a_failed_read()
 {
    let mut case = case("changed-header");
    let (dir, _) = two_commits(&mut case, false);
    let old = files(&dir).1;
    let mut changed = old[..32].to_vec();
    changed[24] ^= 1;
    overwrite(&log_of(&dir), &changed);
    let before = files(&dir);
    let failed = |code| OpenError::Failed {
        step: "sync the spool's log",
        code,
    };
    let end = Some((0, recorded::Change::End));
    for (leg, fault, change, answer, calls) in [
        (
            "the header's read",
            None,
            None,
            REFUSAL,
            vec![("read", 0, 32)],
        ),
        (
            "a refused read",
            Some(("read", 0, 5)),
            None,
            failed(5),
            vec![],
        ),
        (
            "a read that ends behind 16 bytes",
            None,
            end,
            failed(0),
            vec![],
        ),
    ] {
        recorded::FAULT.set(fault);
        recorded::CHANGE.set(change);
        let open = stepped(&dir, false, || {}, |_| {});
        recorded::FAULT.set(None);
        recorded::CHANGE.set(None);
        assert_eq!(
            (open.opened.map(drop), open.record, positioned()),
            (Err(answer), vec![("BEGIN", 0), ("ROLLBACK", 0)], calls),
            "{leg}: the answer, BEGIN and ROLLBACK alone from the step's BEGIN on, and the positioned calls of the log"
        );
        assert_eq!(
            files(&dir),
            before,
            "{leg}: the spool file and the log keep their bytes"
        );
    }
    overwrite(&log_of(&dir), &old[..32]);
    let length = log_length(&dir);
    let open = stepped(&dir, false, || {}, |_| {});
    let read = [arrival("first"), arrival("a"), arrival("b")];
    drop(passed_open(
        &dir,
        open,
        length,
        &read,
        "the header written back",
    ));
    case.remove();
}

#[cfg(target_os = "linux")]
fn shared(dir: &Path) -> (usize, usize, usize) {
    use std::os::unix::fs::MetadataExt;
    let path = std::fs::canonicalize(dir)
        .expect("the spool path")
        .join(FILE_NAME);
    let found = std::fs::symlink_metadata(&path).expect("read the spool file's metadata");
    let list = super::INDEXES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = list.get(&(found.dev(), found.ino()));
    let kept = entry.is_some_and(|entry| entry.index.is_some());
    let index = super::sidecar(&path, "-shm");
    let gone = super::sidecar(&index, " (deleted)");
    let links = std::fs::read_dir("/proc/self/fd")
        .expect("list the process's descriptors")
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| *target == index || *target == gone)
        .count();
    (usize::from(entry.is_some()), usize::from(kept), links)
}

#[cfg(target_os = "linux")]
#[test]
fn the_shared_descriptor_on_the_index_closes_with_the_last_handle_and_behind_a_refusal() {
    use std::sync::Mutex;
    let mut first = case("shared-descriptor");
    let (dir, _) = two_commits(&mut first, false);
    let handle = IntakeSpool::open(&dir).expect("an open that runs the step");
    assert_eq!(
        shared(&dir),
        (1, 1, 2),
        "beside the handle: one entry, its descriptor, and two links"
    );
    drop(handle);
    assert_eq!(shared(&dir), (0, 0, 0), "behind the handle's drop");
    first.remove();
    let mut case = case("shared-descriptor-refused");
    let (dir, saved) = two_commits(&mut case, false);
    let (log, image, at_dir) = (log_of(&dir), device(&dir, saved), dir.clone());
    let counts = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&counts);
    let mut stop = once(move || overwrite(&log, &image));
    let open = stepped(
        &dir,
        false,
        || {},
        move |name| match name {
            "ROLLBACK" => seen.lock().expect("the counts' lock").push(shared(&at_dir)),
            name => stop(name),
        },
    );
    assert_eq!(
        open.opened.map(drop),
        Err(REFUSAL),
        "the comparison refuses the open"
    );
    assert_eq!(
        (
            counts.lock().expect("the counts' lock").clone(),
            shared(&dir)
        ),
        (vec![(1, 1, 2)], (0, 0, 0)),
        "at the step's ROLLBACK one entry, its descriptor and two links; behind the refusal none"
    );
    case.remove();
}

#[cfg(target_os = "linux")]
#[test]
fn a_handle_that_ran_no_step_keeps_its_locks_on_the_index_behind_another_handles_step() {
    let mut case = case("kept-locks");
    let (dir, created) = spool(&mut case);
    drop(created);
    let first = IntakeSpool::open(&dir).expect("a first open beside no log");
    assert_eq!(
        shared(&dir),
        (1, 0, 1),
        "a first handle that ran no step: its share, no descriptor of the crate, and the engine's link"
    );
    first
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let (index, path) = (index_of(&dir), dir.join(FILE_NAME));
    let byte = vec![("READ".to_owned(), "128".to_owned(), "128".to_owned())];
    assert_eq!(
        record_locks(&index),
        byte,
        "ahead: the process's shared byte on the index"
    );
    drop(IntakeSpool::open(&dir).expect("a joining open"));
    assert_eq!(
        record_locks(&index),
        byte,
        "between: behind the joiner's drop"
    );
    let live = &mut Some(File::open(&dir).expect("open the spool directory"));
    let second = IntakeSpool::admit(
        connect(&path).expect("connect"),
        &path,
        live,
        None,
        &File::sync_all,
        false,
        super::Owed::Bytes,
    )
    .expect("a second handle that runs the step");
    assert_eq!(
        log_length(&dir),
        0,
        "the second handle's step emptied the log"
    );
    drop(second);
    assert_eq!(
        record_locks(&index),
        byte,
        "behind: the second handle's drop"
    );
    assert_eq!(
        producer_reads(&first),
        [arrival("a")],
        "the first handle reads its delivery"
    );
    drop(first);
    assert_eq!(
        shared(&dir),
        (0, 0, 0),
        "behind the first handle's drop no entry and no link"
    );
    case.remove();
}

#[test]
fn a_first_open_refuses_a_log_whose_earlier_page_differs_behind_a_whole_last_frame() {
    let mut case = case("earlier-page");
    let (dir, _) = two_commits(&mut case, false);
    let (main, mut copy) = files(&dir);
    copy[32 + 24 + 100] ^= 0xff;
    let (log, image) = (log_of(&dir), copy.clone());
    let stop = once(move || overwrite(&log, &image));
    let open = stepped(&dir, false, || {}, stop);
    assert_eq!(
        (open.opened.map(drop), open.record),
        (Err(REFUSAL), vec![("BEGIN", 0), ("ROLLBACK", 0)]),
        "a changed byte in the page of a's first frame: the comparison refuses the open with no sync and no checkpoint"
    );
    assert!(files(&dir) == (main.clone(), copy.clone()), "both files");
    let later = IntakeSpool::open(&dir).map(drop);
    let refused = Err(OpenError::CommitsBehindFailingFrame);
    assert_eq!(later, refused, "the later open, whose index lacks a and b");
    assert!(files(&dir) == (main, copy), "both files behind it");
    case.remove();
}

#[test]
fn a_first_open_passes_a_copied_count_that_the_engine_set_equal_to_the_admitted_count() {
    use std::os::unix::fs::FileExt;
    use std::sync::Mutex;
    let mut case = case("copied-equal");
    let (dir, _) = two_commits(&mut case, false);
    let length = log_length(&dir);
    let kept = Arc::new(Mutex::new(None));
    let (held, at_dir) = (Arc::clone(&kept), dir.clone());
    let stop = once(move || {
        let holder = other(&at_dir, Duration::ZERO);
        holder
            .set_db_config(super::HOLD, true)
            .expect("keep the log at the holder's close");
        let copied: (i64, i64, i64) = holder
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("run a passive checkpoint");
        let index = File::open(index_of(&at_dir)).expect("open the index");
        let mut header = [0; 100];
        index
            .read_exact_at(&mut header, 0)
            .expect("read the index header");
        let word = |at: usize| {
            u32::from_ne_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        *held.lock().expect("the holder's lock") =
            Some((holder, index, copied, (word(16), word(96))));
    });
    let open = stepped(&dir, false, || {}, stop);
    let (holder, index, copied, (admitted, counted)) = kept
        .lock()
        .expect("the holder's lock")
        .take()
        .expect("the stop ran");
    assert!(
        admitted > 0
            && counted == admitted
            && admitted.swap_bytes() > admitted
            && copied == (0, i64::from(admitted), i64::from(admitted)),
        "the holder's checkpoint copies every admitted frame and leaves the copied count equal to the admitted count"
    );
    let read = [arrival("first"), arrival("a"), arrival("b")];
    let handle = passed_open(
        &dir,
        open,
        length,
        &read,
        "a copied count equal to the admitted count",
    );
    drop((handle, holder, index));
    case.remove();
}

#[test]
fn a_first_open_refuses_an_index_name_that_has_a_second_name_or_is_a_symbolic_link() {
    for (name, symbolic, leg) in [
        ("index-second-name", false, "a second name"),
        ("index-symbolic-link", true, "a symbolic link"),
    ] {
        let mut case = case(name);
        let (dir, _) = two_commits(&mut case, false);
        let (before, length, index) = (files(&dir), log_length(&dir), index_of(&dir));
        let aside = dir.join("aside-shm");
        let place = || {
            if symbolic {
                std::fs::rename(&index, &aside).expect("move the index aside");
                std::os::unix::fs::symlink(&aside, &index).expect("link the index's name to it");
            } else {
                std::fs::hard_link(&index, &aside).expect("give the index a second name");
            }
        };
        let open = stepped(&dir, false, place, |_| {});
        assert_eq!(
            (open.opened.map(drop), open.record),
            (Err(REFUSAL), vec![("BEGIN", 0), ("ROLLBACK", 0)]),
            "{leg}: the comparison refuses the open with no sync and no checkpoint statement"
        );
        assert_eq!(
            files(&dir),
            before,
            "{leg}: the file and the log keep their bytes"
        );
        if symbolic {
            std::fs::remove_file(&index).expect("remove the link");
            std::fs::rename(&aside, &index).expect("move the index back");
        } else {
            std::fs::remove_file(&aside).expect("remove the second name");
        }
        let read = [arrival("first"), arrival("a"), arrival("b")];
        let open = stepped(&dir, false, || {}, |_| {});
        drop(passed_open(&dir, open, length, &read, leg));
        case.remove();
    }
}

fn shares(file: &Path) -> Option<usize> {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::symlink_metadata(file).expect("read the spool file's metadata");
    let list = super::INDEXES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    list.get(&(found.dev(), found.ino()))
        .map(|entry| entry.shares)
}

#[test]
fn an_open_holds_its_attempts_share_when_its_kept_connection_opens() {
    let mut case = case("share-ahead");
    let (dir, _) = two_commits(&mut case, false);
    let seen = std::cell::RefCell::new(Vec::new());
    let counted = |file: &Path| {
        seen.borrow_mut().push(shares(file));
        connect(file)
    };
    let first = IntakeSpool::enter(&dir, counted, |at: &Path| File::open(at), &File::sync_all);
    let first = first.expect("a first open beside no handle");
    assert_eq!(
        seen.take(),
        [Some(1)],
        "a first open: the attempt's share alone stands when the kept connection opens"
    );
    let joined = IntakeSpool::enter(&dir, counted, |at: &Path| File::open(at), &File::sync_all);
    let joined = joined.expect("an open that joins the first handle");
    assert_eq!(
        seen.take(),
        [Some(2)],
        "a join: the first handle's share and the attempt's stand when the joining connection opens"
    );
    drop((joined, first));
    assert_eq!(
        shares(&dir.join(FILE_NAME)),
        None,
        "behind both drops no entry"
    );
    case.remove();
}

#[cfg(target_os = "linux")]
#[test]
fn a_handles_share_and_the_crates_descriptor_stand_through_its_connections_close() {
    use std::sync::Mutex;
    let mut case = case("share-at-close");
    let (dir, _) = two_commits(&mut case, false);
    let counts = Arc::new(Mutex::new(Vec::new()));
    let observed = |at: &Path| {
        let connection = connect(at)?;
        let (seen, dir) = (Arc::clone(&counts), dir.clone());
        let close = AtClose(move || {
            let (entry, kept, _) = shared(&dir);
            seen.lock().expect("the counts' lock").push((entry, kept));
        });
        connection
            .create_scalar_function(
                "spool_test_close",
                0,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |_| {
                    let _ = &close;
                    Ok(0_i64)
                },
            )
            .expect("make the function that the close frees");
        Ok(connection)
    };
    let handle = IntakeSpool::enter(&dir, observed, |at: &Path| File::open(at), &File::sync_all);
    let handle = handle.expect("an open that runs the step");
    assert_eq!(
        shared(&dir),
        (1, 1, 2),
        "beside the handle: one entry, its descriptor, and two links"
    );
    drop(handle);
    assert_eq!(
        (
            counts.lock().expect("the counts' lock").clone(),
            shared(&dir)
        ),
        (vec![(1, 1)], (0, 0, 0)),
        "inside the connection's close the entry and the crate's descriptor stand; behind the handle's drop none"
    );
    case.remove();
}

#[cfg(target_os = "linux")]
#[test]
fn a_second_step_reads_through_the_held_descriptor_and_keeps_the_processs_locks_on_the_index() {
    let mut case = case("held-descriptor");
    let (dir, _) = two_commits(&mut case, false);
    let first = IntakeSpool::open(&dir).expect("an open that runs the step");
    first
        .append(&source("producer"), &arrival("c"))
        .expect("append");
    let (index, path) = (index_of(&dir), dir.join(FILE_NAME));
    let byte = vec![("READ".to_owned(), "128".to_owned(), "128".to_owned())];
    assert_eq!(
        (shared(&dir), record_locks(&index)),
        ((1, 1, 2), byte.clone()),
        "ahead: the entry holds the descriptor of the first step, and the process holds its shared byte on the index"
    );
    let live = &mut Some(File::open(&dir).expect("open the spool directory"));
    let second = IntakeSpool::admit(
        connect(&path).expect("connect"),
        &path,
        live,
        None,
        &File::sync_all,
        false,
        super::Owed::Bytes,
    )
    .expect("a second handle that runs the step");
    assert_eq!(
        (log_length(&dir), shared(&dir), record_locks(&index)),
        (0, (1, 1, 2), byte.clone()),
        "behind the second step: the log emptied, one descriptor of the crate, and the shared byte kept"
    );
    drop(second);
    assert_eq!(
        record_locks(&index),
        byte,
        "behind the second handle's drop"
    );
    drop(first);
    assert_eq!(shared(&dir), (0, 0, 0), "behind the first handle's drop");
    case.remove();
}

fn moved(log: &mut [u8], moves: &[(usize, u32)]) {
    let big = log[3] & 1 == 1;
    for &(at, by) in moves {
        let four = [log[at], log[at + 1], log[at + 2], log[at + 3]];
        let word = if big {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        };
        let word = word.wrapping_add(by);
        let bytes = if big {
            word.to_be_bytes()
        } else {
            word.to_le_bytes()
        };
        log[at..at + 4].copy_from_slice(&bytes);
    }
}

fn running(log: &[u8], page: usize) -> (u32, u32) {
    let big = log[3] & 1 == 1;
    let mut sum = summed(big, (0, 0), &log[..24]);
    for frame in log[32..].chunks(page + 24) {
        sum = summed(big, summed(big, sum, &frame[..8]), &frame[24..]);
    }
    sum
}

#[test]
fn a_first_open_refuses_a_log_whose_last_page_differs_in_one_word_of_the_checksum() {
    for (name, moves, same, leg) in [
        (
            "sum-second-word",
            &[(4, 1)][..],
            (true, false),
            "the checksum's second word alone",
        ),
        (
            "sum-first-word",
            &[(8, 1), (4, u32::MAX)][..],
            (false, true),
            "the checksum's first word alone",
        ),
    ] {
        let mut case = case(name);
        let (dir, _) = two_commits(&mut case, false);
        let (main, live) = files(&dir);
        let mut copy = live.clone();
        let moves = moves.iter().map(|&(back, by)| (live.len() - back, by));
        moved(&mut copy, &moves.collect::<Vec<_>>());
        let (was, now) = (running(&live, 4_096), running(&copy, 4_096));
        assert_eq!(
            (was.0 == now.0, was.1 == now.1),
            same,
            "{leg}: the device's copy sums to the live log's checksum in its other word"
        );
        let (log, image) = (log_of(&dir), copy.clone());
        let stop = once(move || overwrite(&log, &image));
        let open = stepped(&dir, false, || {}, stop);
        let read = [arrival("first"), arrival("a")];
        refused_open(&dir, open, (&main, &copy), &read, leg);
        case.remove();
    }
}

#[test]
fn a_first_open_refuses_a_log_header_whose_one_salt_differs_and_whose_checksum_holds() {
    for (name, moves, same, leg) in [
        (
            "first-salt",
            [(8, u32::MAX), (12, 1), (16, 1)],
            (false, true),
            "the first salt alone",
        ),
        (
            "second-salt",
            [(8, 1), (12, u32::MAX - 1), (20, 1)],
            (true, false),
            "the second salt alone",
        ),
    ] {
        let mut case = case(name);
        let (dir, _) = two_commits(&mut case, false);
        let (main, live) = files(&dir);
        let mut copy = live.clone();
        moved(&mut copy, &moves);
        let sum = |log: &[u8]| summed(log[3] & 1 == 1, (0, 0), &log[..24]);
        assert_eq!(
            (
                sum(&copy) == sum(&live),
                copy[16..20] == live[16..20],
                copy[20..24] == live[20..24]
            ),
            (true, same.0, same.1),
            "{leg}: the header's checksum holds and its other salt is the live log's"
        );
        let (log, image) = (log_of(&dir), copy.clone());
        let stop = once(move || overwrite(&log, &image));
        let open = stepped(&dir, false, || {}, stop);
        assert_eq!(
            positioned(),
            [("read", 0, 32)],
            "{leg}: the step reads the log's header alone and writes nothing ahead of the refusal"
        );
        kept_open(&dir, open, (&main, &copy), leg);
        let later = IntakeSpool::open(&dir).map(drop);
        let refused = Err(OpenError::FirstBlockNotAsWritten);
        assert_eq!(later, refused, "{leg}: the later open");
        let kept = files(&dir) == (main, copy);
        assert!(kept, "{leg}: both files behind the later open");
        case.remove();
    }
}

#[test]
fn an_open_holds_its_attempts_share_ahead_of_its_checks_connection() {
    let mut case = case("share-ahead-of-check");
    let (dir, _) = two_commits(&mut case, false);
    let file = std::fs::canonicalize(&dir)
        .expect("the spool path")
        .join(FILE_NAME);
    let seen = std::rc::Rc::new(std::cell::Cell::new(None));
    let (at, read) = (file.clone(), std::rc::Rc::clone(&seen));
    let count: Box<dyn FnOnce()> = Box::new(move || read.set(Some(shares(&at))));
    BEFORE_READ.set(Some((super::sidecar(&file, "-journal"), 1, count)));
    let handle = IntakeSpool::open(&dir).expect("a first open beside no handle");
    assert_eq!(
        seen.get(),
        Some(Some(1)),
        "the attempt's share stands at the check's second read of the journal's entry, ahead of the check's \
         connection"
    );
    drop(handle);
    assert_eq!(shares(&file), None, "behind the drop no entry");
    case.remove();
}

#[test]
fn a_join_cannot_continue_without_its_attempts_share() {
    let mut case = case("missing-attempt-share");
    let (dir, _) = two_commits(&mut case, false);
    let first = IntakeSpool::open(&dir).expect("open the first handle");
    let file = std::fs::canonicalize(&dir).unwrap().join(FILE_NAME);
    let aside = file.with_extension("aside");
    let hold = |dir: &Path| {
        let live = File::open(dir)?;
        std::fs::rename(&file, &aside)?;
        let (from, to) = (aside.clone(), file.clone());
        BEFORE_READ.set(Some((
            file.clone(),
            0,
            Box::new(move || {
                std::fs::rename(from, to).unwrap();
            }),
        )));
        Ok(live)
    };
    let joined = IntakeSpool::enter(&dir, connect, hold, &File::sync_all);
    before_read(&file);
    assert_eq!(joined.map(drop), Err(REFUSAL));
    drop(first);
    case.remove();
}

fn other_order(log: &[u8], page: usize) -> Vec<u8> {
    let mut copy = log.to_vec();
    copy[3] ^= 1;
    let big = copy[3] & 1 == 1;
    let mut sum = summed(big, (0, 0), &copy[..24]);
    copy[24..28].copy_from_slice(&sum.0.to_be_bytes());
    copy[28..32].copy_from_slice(&sum.1.to_be_bytes());
    for at in (32..copy.len()).step_by(page + 24) {
        let frame = &mut copy[at..at + 24 + page];
        sum = summed(big, summed(big, sum, &frame[..8]), &frame[24..]);
        frame[16..20].copy_from_slice(&sum.0.to_be_bytes());
        frame[20..24].copy_from_slice(&sum.1.to_be_bytes());
    }
    copy
}

#[test]
fn a_first_open_passes_a_log_whose_checksum_words_stand_in_the_other_byte_order() {
    let mut case = case("other-order");
    let (dir, _) = two_commits(&mut case, false);
    let live = files(&dir).1;
    let copy = other_order(&live, 4_096);
    assert!(
        copy[3] != live[3]
            && chained(&copy, 4_096)
            && running(&copy, 4_096) != running(&live, 4_096),
        "the log's magic number names the other word order, its frames chain under it, and its checksum is \
         not the live log's"
    );
    overwrite(&log_of(&dir), &copy);
    let length = log_length(&dir);
    let open = stepped(&dir, false, || {}, |_| {});
    let logged = open.logged.clone();
    let read = [arrival("first"), arrival("a"), arrival("b")];
    let handle = passed_open(&dir, open, length, &read, "the other word order");
    assert_eq!(
        logged,
        Some(copy),
        "the log's bytes at the step's sync are those of before the open"
    );
    drop(handle);
    case.remove();
}

fn failed_piece(call: &'static str, code: i32, made: usize) {
    let mut case = case("failed-piece");
    let (dir, _) = long_log(&mut case);
    let most = (1 << 20) / 4_120 * 4_120;
    let (before, length) = (files(&dir), log_length(&dir));
    assert!(
        length > 32 + 2 * most,
        "the log holds more than two pieces of whole frames"
    );
    recorded::FAULT.set(Some((call, 32 + most, code)));
    let open = stepped(&dir, false, || {}, |_| {});
    recorded::FAULT.set(None);
    let failed = OpenError::Failed {
        step: "sync the spool's log",
        code,
    };
    assert_eq!(
        (open.opened.map(drop), open.record, open.syncs, positioned()),
        (
            Err(failed),
            vec![("BEGIN", 0), ("ROLLBACK", 0)],
            vec![("directory", length)],
            pieces(32 + 2 * most, 4_096)[..made].to_vec()
        ),
        "a failed {call} of the second piece: the answer at the log's step with the system's code, no sync of \
         the log and no checkpoint statement, and the positioned calls made ahead of the failed one"
    );
    assert_eq!(
        files(&dir),
        before,
        "a failed {call} of the second piece: the file and the log keep their bytes"
    );
    let open = stepped(&dir, false, || {}, |_| {});
    drop(passed_open(
        &dir,
        open,
        length,
        &long_reads(3),
        "the next open",
    ));
    case.remove();
}

#[test]
fn a_failed_read_of_a_piece_of_frames_refuses_the_open_at_the_logs_step_with_the_systems_code() {
    failed_piece("read", 5, 4);
}

#[test]
fn a_failed_write_of_a_piece_of_frames_refuses_the_open_at_the_logs_step_with_the_systems_code() {
    failed_piece("write", 28, 5);
}

#[test]
fn a_first_open_makes_no_positioned_call_at_the_end_of_the_admitted_frames() {
    let mut case = case("log-end");
    let (dir, _) = two_commits(&mut case, false);
    let length = log_length(&dir);
    recorded::FAULT.set(Some(("read", length, 5)));
    let open = stepped(&dir, false, || {}, |_| {});
    recorded::FAULT.set(None);
    let read = [arrival("first"), arrival("a"), arrival("b")];
    let handle = passed_open(&dir, open, length, &read, "a read armed at the log's end");
    assert_eq!(
        positioned(),
        pieces(length, 4_096),
        "the step's positioned calls end with the write of the last piece"
    );
    drop(handle);
    case.remove();
}

type Profiled = Arc<std::sync::Mutex<Vec<(String, i32, i32)>>>;

fn profiled(connection: &mut Connection) -> Profiled {
    use rusqlite::StatementStatus;
    use rusqlite::trace::{TraceEvent, TraceEventCodes};

    let ran = Profiled::default();
    let sink = Arc::clone(&ran);
    let record = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event {
            let run = statement.get_status(StatementStatus::Run);
            let recompiled = statement.get_status(StatementStatus::RePrepare);
            let mut ran = sink.lock().expect("the trace's record");
            ran.push((statement.sql().into_owned(), run, recompiled));
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(record))
        .expect("install the trace");
    ran
}

fn profile(ran: &Profiled) -> Vec<(String, i32, i32)> {
    std::mem::take(&mut *ran.lock().expect("the trace's record"))
}

fn kept_in_order(handle: &IntakeSpool, ran: &Profiled) {
    use std::collections::BTreeMap;

    for name in ["source-a", "source-b"] {
        let name = source(name);
        let first = handle.append(&name, &arrival("key-1")).expect("append");
        let second = handle.append(&name, &arrival("key-2")).expect("append");
        let read = |after| {
            handle
                .read(&name, after, 8)
                .map(|batch| batch.arrivals().len())
        };
        assert_eq!(read(at(1)), Ok(2));
        handle.ack(&name, first).expect("acknowledge the first");
        assert_eq!(read(first), Ok(1));
        handle.ack(&name, second).expect("acknowledge the second");
        assert_eq!(handle.acked(&name), Ok(second));
        handle.left(&name).expect("the positions left");
        assert_eq!(handle.last(&name), Ok(second));
    }
    let ran = profile(ran);
    let recompiled: Vec<_> = ran.iter().filter(|(_, _, again)| *again != 0).collect();
    assert_eq!(
        recompiled,
        Vec::<&(String, i32, i32)>::new(),
        "recompiled statements"
    );
    let mut runs = BTreeMap::<&str, Vec<i32>>::new();
    for (sql, run, _) in &ran {
        let word = sql.split_whitespace().next().unwrap_or_default();
        if ["SELECT", "INSERT", "UPDATE", "DELETE"].contains(&word) {
            runs.entry(sql).or_default().push(*run);
        }
    }
    for (sql, counted) in &runs {
        let uses = i32::try_from(counted.len().max(2)).expect("a short trace");
        let expected: Vec<i32> = (1..=uses).collect();
        assert_eq!(*counted, expected, "the run counters of {sql}");
    }
    let first = runs.values().next().map(|counted| counted[0]);
    assert_eq!(first, Some(1), "the trace shows the data statements");
    println!("the trace showed {} data texts", runs.len());
}

#[test]
fn the_kept_statements_of_an_adopted_spool_run_with_no_compile_past_their_first_use() {
    let mut case = case("kept-statements");
    let (dir, created) = spool(&mut case);
    drop(created);
    let mut connection = other(&dir, Duration::from_secs(5));
    let ran = profiled(&mut connection);
    let path = dir.join(FILE_NAME);
    let handle = IntakeSpool::adopt(connection, &path, None, None, &File::sync_all)
        .expect("adopt the connection");
    ran.lock().expect("the trace's record").clear();
    kept_in_order(&handle, &ran);
    drop(handle);
    case.remove();
}

#[test]
fn the_kept_statements_of_an_opened_spool_run_with_no_compile_past_their_first_use() {
    let mut case = case("kept-statements-opened");
    let (dir, created) = spool(&mut case);
    drop(created);
    let handle = IntakeSpool::open(&dir).expect("open the spool");
    let ran = profiled(handle.lock().as_mut().expect("a live connection"));
    kept_in_order(&handle, &ran);
    drop(handle);
    case.remove();
}

#[test]
fn a_refused_append_runs_no_write_statement_whatever_its_rollback_does() {
    let mut case = case("refused-append-runs-no-write");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (mut handle, statements) = counted(&dir, Duration::from_millis(20));
    let ran = profiled(handle.lock().as_mut().expect("a live connection"));
    let writes = |ran: &[(String, i32, i32)]| {
        let words = ["INSERT", "UPDATE", "DELETE"];
        let first = |sql: &str| sql.split_whitespace().next().unwrap_or_default().to_owned();
        ran.iter()
            .filter(|(sql, _, _)| words.contains(&first(sql).as_str()))
            .count()
    };
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    assert_eq!(
        writes(&profile(&ran)),
        2,
        "the control: an append runs both inserts"
    );
    handle.budget = pragma(&handle, "page_count");
    for deny in [false, true] {
        statements.rollback.store(deny, Ordering::Relaxed);
        let answer = handle
            .append(&name, &arrival("b"))
            .expect_err("an append at the budget");
        assert_eq!(
            (answer.kind(), answer.detail()),
            (PortErrorKind::Unavailable, super::FILE_FULL),
            "the append at the budget is refused (rollback denied: {deny})"
        );
        let refused = profile(&ran);
        assert!(!refused.is_empty(), "the refused append ran statements");
        assert_eq!(
            writes(&refused),
            0,
            "no write statement ran (rollback denied: {deny})"
        );
    }
    assert!(
        handle.lock().is_none(),
        "the denied rollback closed the handle"
    );
    drop(handle);
    case.remove();
}

mod a_first_block_not_as_written {
    use std::ops::Range;

    use super::*;

    const REFUSED: OpenError = OpenError::FirstBlockNotAsWritten;
    const FRAME: usize = 4_120;

    type Image = (Vec<u8>, Vec<u8>);

    struct Filling {
        first: Image,
        last: Image,
        appended: u64,
        acked: u64,
    }

    fn place(frame: usize) -> usize {
        32 + frame * FRAME
    }

    fn live(log: &[u8]) -> usize {
        let frames = log[32..].as_chunks::<FRAME>().0.iter();
        frames
            .take_while(|frame| frame[8..16] == log[16..24])
            .count()
    }

    mod salts {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/sqlite/fillings.rs"
        ));
    }

    fn fillings(case: &mut Scratch, acks: bool) -> (PathBuf, Vec<Filling>) {
        let dir = case.spool("spool");
        let handle = IntakeSpool::create_sole(&dir, Timestamp::from_millis(NOW));
        let mut handle = handle.expect("create");
        salts::before_three_fillings(handle.lock().as_ref().unwrap(), &log_of(&dir));
        let name = source("producer");
        let append = |handle: &IntakeSpool, count: &mut u64| {
            *count += 1;
            let appended = handle.append(&name, &arrival("a"));
            assert_eq!(appended, Ok(at(BASE + *count)), "an append of the case");
        };
        let (mut appended, mut acked) = (0, 0);
        let mut fillings: Vec<Filling> = Vec::new();
        for (filling, more) in [8, 6, 2].into_iter().enumerate() {
            handle.threshold = u64::MAX;
            if acks && filling > 0 {
                for _ in 0..3 {
                    acked += 1;
                    handle.ack(&name, at(BASE + acked)).expect("acknowledge");
                }
            } else {
                append(&handle, &mut appended);
            }
            let first = files(&dir);
            if let Some(earlier) = fillings.last() {
                let salt =
                    |log: &[u8]| u32::from_be_bytes(*log[16..].first_chunk().expect("a salt"));
                let next = salt(&earlier.last.1).wrapping_add(1);
                assert_eq!(salt(&first.1), next, "the log started anew");
            }
            for left in (0..more).rev() {
                if left == 0 && filling < 2 {
                    handle.threshold = 1;
                }
                append(&handle, &mut appended);
            }
            let last = files(&dir);
            fillings.push(Filling {
                first,
                last,
                appended,
                acked,
            });
        }
        drop(handle);
        (dir, fillings)
    }

    fn lay(dir: &Path, main: &[u8], log: &[u8]) {
        for (path, bytes) in [(dir.join(FILE_NAME), main), (log_of(dir), log)] {
            std::fs::write(path, bytes).expect("lay a file of the image");
        }
    }

    type Read = (&'static str, u64, usize);
    type Open<'a> = &'a dyn Fn(&Path) -> Result<IntakeSpool, OpenError>;

    #[track_caller]
    fn refuses(dir: &Path, main: &[u8], log: &[u8], what: &str) -> Vec<Read> {
        let syncs = Calls::default();
        let sync = recording(&syncs, dir);
        let recorded = |dir: &Path| IntakeSpool::enter(dir, connect, |at| File::open(at), &sync);
        let opens: [Open<'_>; 3] = [&IntakeSpool::open, &IntakeSpool::open_sole, &recorded];
        let calls = opens.map(|open| {
            lay(dir, main, log);
            drop(positioned());
            assert_eq!(open(dir).map(drop), Err(REFUSED), "{what}");
            let kept = files(dir);
            assert!(kept.0 == main, "the spool file keeps its bytes: {what}");
            assert!(kept.1 == log, "the log keeps its bytes: {what}");
            positioned()
        });
        let synced = [("directory", log.len() as u64)];
        assert_eq!(syncs.take(), synced, "no sync of the log: {what}");
        let [open, sole, recorded] = calls;
        assert!(
            open == sole && open == recorded,
            "each open's calls: {what}"
        );
        assert_eq!(open[0], ("read", 0, 32), "the header: {what}");
        let frame = |call: &Read| (call.0, call.2) == ("read", 12);
        assert!(
            open.len() > 1 && open[1..].iter().all(frame),
            "{open:?}: {what}"
        );
        open
    }

    #[test]
    fn a_header_of_zeros_ahead_of_numbered_frames_is_refused() {
        let text = "the first block of the spool's log does not stand as it was written; copy the data directory aside \
                    with the service stopped and run no word on this root";
        assert_eq!(REFUSED.to_string(), text, "the whole text");
        let mut case = case("first-block-zeros");
        let (dir, fillings) = fillings(&mut case, false);
        let (main, log) = &fillings[2].last;
        for lost in [32, 4_096] {
            let mut log = log.clone();
            log[..lost].fill(0);
            refuses(&dir, main, &log, &format!("{lost} zero bytes"));
        }
        case.remove();
    }

    #[test]
    fn the_header_of_an_earlier_filling_is_refused() {
        let mut case = case("first-block-earlier");
        let (dir, fillings) = fillings(&mut case, false);
        let (main, present) = &fillings[2].last;
        let (cut, left) = (place(live(present)), present.len());
        assert!(cut < left, "an earlier filling behind the live end");
        for (age, length) in [(1, cut), (1, left), (2, cut)] {
            let mut log = present[..length].to_vec();
            log[..4_096].copy_from_slice(&fillings[2 - age].last.1[..4_096]);
            let what = format!("{age} old, {length} of {left} bytes");
            refuses(&dir, main, &log, &what);
        }
        case.remove();
    }

    #[test]
    fn earlier_frames_admitted_under_their_header_are_refused_with_no_write_ahead() {
        let mut case = case("first-block-admitted");
        let (dir, fillings) = fillings(&mut case, false);
        let (main, present) = &fillings[2].last;
        for age in [1, 2] {
            let earlier = &fillings[2 - age].first.1;
            let own = place(live(earlier));
            let mut log = present[..place(live(present))].to_vec();
            assert!(own < log.len(), "frames of the present filling behind");
            log[..own].copy_from_slice(&earlier[..own]);
            let calls = refuses(&dir, main, &log, &format!("{age} old"));
            let first = ("read", own as u64, 12);
            assert_eq!(calls[1..], [first], "the frame behind the count, {age} old");
        }
        case.remove();
    }

    #[test]
    fn a_failed_read_of_a_frames_first_bytes_answers_at_the_logs_sync_step() {
        let mut case = case("first-block-failed-read");
        let (dir, fillings) = fillings(&mut case, false);
        let (main, log) = &fillings[2].last;
        let behind = place(live(log));
        assert!(
            behind + FRAME <= log.len(),
            "a whole frame behind the count"
        );
        let mut zeroed = log.clone();
        zeroed[..32].fill(0);
        for (log, frame) in [(&zeroed, 32), (log, behind)] {
            lay(&dir, main, log);
            drop(positioned());
            recorded::FAULT.set(Some(("read", frame as u64, 5)));
            let opened = IntakeSpool::open(&dir).map(drop);
            recorded::FAULT.set(None);
            let (step, code) = ("sync the spool's log", 5);
            let failed = Err(OpenError::Failed { step, code });
            assert_eq!(opened, failed, "a refused read at {frame}");
            assert_eq!(positioned(), [("read", 0, 32)], "the header's read alone");
            let kept = files(&dir);
            assert!(kept.0 == *main && kept.1 == *log, "both files' bytes");
        }
        case.remove();
    }

    #[test]
    fn a_newer_frame_is_refused_behind_the_salts() {
        let mut case = case("first-block-order");
        let file = case.database(case.path().join("made.db"));
        std::fs::write(&file, b"made").expect("write the made file");
        let beside = |suffix| super::super::sidecar(&file, suffix);
        let mut log = made_log();
        log.extend([5; FRAME]);
        log[place(1) + 11] += 1;
        std::fs::write(beside("-wal"), &log).expect("write the made log");
        let share = super::super::Share::take(&file).expect("a share of the made file");
        let descriptor = File::options().read(true).write(true).open(beside("-wal"));
        let descriptor = descriptor.expect("open the log");
        let sync = |_: &File| panic!("a sync of the log");
        let first = |frame| ("read", place(frame) as u64, 12);
        for (count, salt, answer, behind) in [
            (1, 5, REFUSED, vec![first(1)]),
            (1, 9, REFUSAL, vec![]),
            (0, 9, REFUSED, vec![first(0), first(1)]),
        ] {
            let mut copy = made(count);
            copy[32..40].fill(salt);
            let copy = versioned(copy, 3_007_000);
            let index = [&copy[..], &copy, &[0; 40]].concat();
            std::fs::write(beside("-shm"), index).expect("write the index");
            drop(positioned());
            let compared = super::super::compare(Some(&share), &file, &descriptor, 4_120, &sync);
            let what = format!("a count of {count}, salts of {salt}");
            assert_eq!(compared, Err(answer), "{what}");
            assert_eq!(
                positioned(),
                [vec![("read", 0, 32)], behind].concat(),
                "{what}"
            );
            let kept = std::fs::read(beside("-wal"));
            assert!(
                kept.is_ok_and(|kept| kept == log),
                "the log's bytes: {what}"
            );
        }
        drop((descriptor, share));
        case.remove();
    }

    #[test]
    fn a_log_of_31_bytes_passes_at_a_count_of_0_and_is_refused_above_it() {
        let mut case = case("first-block-short");
        let file = case.database(case.path().join("made.db"));
        std::fs::write(&file, b"made").expect("write the made file");
        let beside = |suffix| super::super::sidecar(&file, suffix);
        let log = made_log()[..31].to_vec();
        std::fs::write(beside("-wal"), &log).expect("write the made log");
        let share = super::super::Share::take(&file).expect("a share of the made file");
        let descriptor = File::options().read(true).write(true).open(beside("-wal"));
        let descriptor = descriptor.expect("open the log");
        let sync = |_: &File| panic!("a sync of the log");
        for (count, answer) in [(0, Ok(())), (1, Err(REFUSAL)), (2, Err(REFUSAL))] {
            let copy = made(count);
            let index = [&copy[..], &copy, &[0; 40]].concat();
            std::fs::write(beside("-shm"), index).expect("write the index");
            drop(positioned());
            let compared = super::super::compare(Some(&share), &file, &descriptor, 4_120, &sync);
            let what = format!("a count of {count}");
            assert_eq!(compared, answer, "{what}");
            assert!(positioned().is_empty(), "a positioned call: {what}");
            let kept = std::fs::read(beside("-wal"));
            assert!(
                kept.is_ok_and(|kept| kept == log),
                "the log's bytes: {what}"
            );
        }
        drop((descriptor, share));
        case.remove();
    }

    #[test]
    fn no_tail_of_a_log_that_starts_anew_is_refused() {
        for acks in [false, true] {
            let mut case = case("first-block-tails");
            let (dir, fillings) = fillings(&mut case, acks);
            for start in [1, 2] {
                let (ahead, anew) = (&fillings[start - 1], &fillings[start].first.1);
                let (main, stood) = &ahead.last;
                let count = live(anew);
                assert!(count > 2, "{count} frames in the first commits");
                let opens = |log: &[u8], what: &str| {
                    lay(&dir, main, log);
                    let what = format!("{what}; start {start}; acknowledgements: {acks}");
                    let handle = IntakeSpool::open_sole(&dir);
                    let handle = handle.unwrap_or_else(|error| panic!("{what}: {error}"));
                    let name = source("producer");
                    let (last, acked) = (handle.last(&name), handle.acked(&name));
                    let (last, acked) = (last.expect("last"), acked.expect("acked"));
                    let held =
                        |frames: &usize| log.get(..place(*frames)) == Some(&anew[..place(*frames)]);
                    let whole = (1..=count).take_while(held);
                    let marked = |frames: &usize| anew[place(*frames - 1) + 4..][..4] != [0; 4];
                    let commits = whole.filter(marked).count() as u64;
                    let (appends, acknowledged) = if acks { (0, commits) } else { (commits, 0) };
                    let stands = (ahead.appended + appends, ahead.acked + acknowledged);
                    let stands = (at(BASE + stands.0), at(BASE + stands.1));
                    assert_eq!((last, acked), stands, "{commits} commits whole: {what}");
                    let batch = handle.read(&name, Position::START, 64).expect("read");
                    let left = last.get() - acked.get();
                    assert_eq!(
                        batch.arrivals().len() as u64,
                        left,
                        "the deliveries: {what}"
                    );
                    assert!(
                        batch.arrivals().iter().all(|read| *read == arrival("a")),
                        "each delivery reads whole: {what}"
                    );
                };
                let over = |writes: &[Range<usize>]| {
                    let mut log = stood.clone();
                    for bytes in writes {
                        log[bytes.clone()].copy_from_slice(&anew[bytes.clone()]);
                    }
                    log
                };
                let frames = (0..count).flat_map(|frame| {
                    let page = place(frame) + 24;
                    [place(frame)..page, page..place(frame + 1)]
                });
                let writes: Vec<_> = std::iter::once(0..32).chain(frames).collect();
                for written in 0..=writes.len() {
                    opens(&over(&writes[..written]), &format!("{written} writes"));
                }
                for frame in 0..count {
                    let alone = over(&[0..32, place(frame)..place(frame + 1)]);
                    opens(&alone, &format!("frame {frame} alone"));
                    let others = over(&[0..place(frame), place(frame + 1)..place(count)]);
                    opens(&others, &format!("all but frame {frame}"));
                }
                for length in [0, 1, 31, 32, place(1) - 1] {
                    opens(&anew[..length], &format!("{length} bytes"));
                }
            }
            case.remove();
        }
    }

    #[test]
    fn the_test_refuses_a_numbered_frame_1_to_65_536_fillings_above_its_header() {
        const SIZE: usize = 536;
        const MAGIC: u32 = 0x377f_0682;
        let mut case = case("first-block-window");
        let path = case.file(case.path().join("log"));
        let judged = |[magic, page, salt]: [u32; 3], count: usize, frames: &[[u32; 2]]| {
            let partial = 32 + SIZE * frames.len();
            let mut log = vec![0; partial + SIZE - 1];
            for (at, word) in [(0, magic), (8, page), (16, salt)] {
                log[at..at + 4].copy_from_slice(&word.to_be_bytes());
            }
            for (frame, [number, first]) in frames.iter().enumerate() {
                let at = 32 + frame * SIZE;
                log[at..at + 4].copy_from_slice(&number.to_be_bytes());
                log[at + 8..at + 12].copy_from_slice(&first.to_be_bytes());
            }
            log[partial..partial + 12].fill(1);
            std::fs::write(&path, &log).expect("write the made log");
            let header = *log.first_chunk().expect("a header");
            let from = 32 + count * SIZE;
            let file = File::open(&path).expect("open the made log");
            drop(positioned());
            let behind = from as u64..log.len() as u64;
            let answer = super::super::not_as_written(&file, behind, SIZE as u64, &header);
            let reads = positioned();
            let each = firsts(from as u64, partial as u64, SIZE as u64 - 24);
            assert_eq!(reads, each[..reads.len()], "12 bytes a frame");
            (answer.map_err(|error| error.raw_os_error()), reads.len())
        };
        for (salt, first, refused) in [
            (7, 8, true),
            (7, 7 + 65_536, true),
            (7, 7 + 65_537, false),
            (7, 7, false),
            (7, 6, false),
            (u32::MAX, 1, true),
            (0xffff_fff0, 0, false),
        ] {
            let header = [MAGIC, 512, salt];
            let what = format!("{first} behind {salt}");
            assert_eq!(judged(header, 0, &[[1, first]]), (Ok(refused), 1), "{what}");
            let behind = judged(header, 1, &[[1, 8], [1, salt], [256, first], [1, salt]]);
            let reads = if refused { 2 } else { 3 };
            assert_eq!(behind, (Ok(refused), reads), "a count of 1: {what}");
            let unnumbered = judged(header, 0, &[[0, first], [0, first]]);
            assert_eq!(unnumbered, (Ok(false), 2), "no page number: {what}");
        }
        for (magic, page, taken) in [
            (MAGIC, 512, true),
            (MAGIC + 1, 65_536, true),
            (MAGIC - 1, 512, false),
            (MAGIC + 2, 512, false),
            (0, 512, false),
            (MAGIC, 0, false),
            (MAGIC, 256, false),
            (MAGIC, 4_095, false),
            (MAGIC, 131_072, false),
        ] {
            let header = [magic, page, 7];
            let what = format!("the first word {magic:#x}, the page size {page}");
            assert_eq!(judged(header, 0, &[[1, 7]]), (Ok(!taken), 1), "{what}");
            assert_eq!(
                judged(header, 0, &[[0, 7]]),
                (Ok(false), 1),
                "zeros: {what}"
            );
            let above = judged(header, 1, &[[1, 7], [1, 7]]);
            assert_eq!(above, (Ok(false), 1), "a count of 1: {what}");
        }
        recorded::FAULT.set(Some(("read", 32 + SIZE as u64, 5)));
        let failed = judged([MAGIC, 512, 7], 0, &[[1, 7], [1, 8]]);
        recorded::FAULT.set(None);
        assert_eq!(
            failed,
            (Err(Some(5)), 1),
            "a refused read of the second frame"
        );
        case.remove();
    }

    #[test]
    fn a_run_of_zero_frames_is_read_in_pieces_up_to_the_next_frame_that_holds_a_byte() {
        const PIECE: usize = 1 << 20;
        let mut case = case("first-block-zero-run");
        let path = case.file(case.path().join("log"));
        let judged = |frame: usize, length: usize, bytes: &[usize]| {
            let mut log = vec![0; 32 + length];
            log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
            log[8..12].copy_from_slice(&512_u32.to_be_bytes());
            log[19] = 7;
            for at in bytes {
                log[32 + at] = 8;
            }
            let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
            std::fs::write(&path, &log).expect("write the made log");
            let file = File::open(&path).expect("open the made log");
            drop(positioned());
            let answer = super::super::not_as_written(&file, 32..end, frame as u64, &header);
            (answer.map_err(|error| error.kind()), positioned())
        };
        let heads = |frame: usize, frames: Range<usize>| -> Vec<_> {
            frames
                .map(|n| ("read", (32 + n * frame) as u64, 12))
                .collect()
        };
        let piece = |at: usize, length: usize| vec![("read", (32 + at) as u64, length)];
        let newer = |at: usize| vec![at + 3, at + 11];
        let (edge, over) = (1_279 * 1_025, 256 * 1_025 + PIECE);
        assert!(
            edge < over && over <= edge + 3,
            "a page number across two pieces"
        );
        let rows = [
            (
                536,
                300 * 536,
                newer(255 * 536),
                true,
                vec![heads(536, 0..256)],
            ),
            (
                536,
                300 * 536,
                newer(256 * 536),
                true,
                vec![
                    heads(536, 0..256),
                    piece(256 * 536, 44 * 536),
                    heads(536, 256..257),
                ],
            ),
            (
                1_025,
                1_300 * 1_025,
                newer(edge),
                true,
                vec![
                    heads(1_025, 0..256),
                    piece(256 * 1_025, PIECE),
                    piece(over, 1_300 * 1_025 - over),
                    heads(1_025, 1_279..1_280),
                ],
            ),
            (
                536,
                600 * 536,
                [vec![256 * 536 + 500], newer(590 * 536)].concat(),
                true,
                vec![
                    heads(536, 0..256),
                    piece(256 * 536, 344 * 536),
                    heads(536, 256..512),
                    piece(512 * 536, 88 * 536),
                    heads(536, 590..591),
                ],
            ),
            (
                536,
                300 * 536 + 100,
                vec![300 * 536 + 50],
                false,
                vec![heads(536, 0..256), piece(256 * 536, 44 * 536)],
            ),
            (
                536,
                300 * 536,
                vec![],
                false,
                vec![heads(536, 0..256), piece(256 * 536, 44 * 536)],
            ),
            (
                536,
                300 * 536,
                (0..300).map(|n| n * 536 + 11).collect(),
                false,
                vec![heads(536, 0..300)],
            ),
            (
                536,
                500 * 536,
                [vec![200 * 536 + 11], newer(401 * 536)].concat(),
                true,
                vec![heads(536, 0..402)],
            ),
        ];
        for (frame, length, bytes, refused, reads) in rows {
            let (answer, found) = judged(frame, length, &bytes);
            assert_eq!(answer, Ok(refused), "{} bytes of {length}", bytes.len());
            assert!(
                found == reads.concat(),
                "the reads: {} bytes of {length}",
                bytes.len()
            );
        }
        recorded::FAULT.set(Some(("read", 32 + 256 * 536, 5)));
        let (failed, _) = judged(536, 300 * 536, &[]);
        recorded::FAULT.set(None);
        let error = std::io::Error::from_raw_os_error(5).kind();
        assert_eq!(failed, Err(error), "a refused read of a piece");
        case.remove();
    }

    #[test]
    fn past_zeros_passes_a_hole_and_answers_as_where_the_seek_fails() {
        use recorded::unnoted::SEEK_FAULT;
        use std::os::unix::fs::FileExt;
        const MIB: u64 = 1 << 20;
        const DATA: u64 = 70 * MIB + 400_000;
        const LAST: u64 = DATA + 4 * MIB;
        const EDGE: u64 = 70 * MIB + (6 << 16);
        let mut case = case("first-block-hole");
        let path = case.file(case.path().join("log"));
        let passes = |end: u64, writes: &[(u64, &[u8])], answer: u64, read: &[u64]| {
            let start = 4 * MIB;
            std::fs::write(&path, [7; 32]).expect("make the log");
            let file = File::options().read(true).write(true).open(&path);
            let file = file.expect("open the log");
            file.set_len(end + MIB).expect("set the length");
            for (at, bytes) in [&[(start, &[0; 9_000][..])], writes].concat() {
                file.write_all_at(bytes, at).expect("write the log");
            }
            let every = (start..end).step_by(1 << 20);
            let every = every.map(|at| ("read", at, MIB.min(end - at) as usize));
            let every: Vec<_> = every.collect();
            let read: Vec<_> = read.iter().map(|n| every[*n as usize]).collect();
            for (fault, expected) in [(None, read), (Some(rustix::io::Errno::INVAL), every)] {
                SEEK_FAULT.set(fault);
                drop(positioned());
                let walked = super::super::past_zeros(&file, start..end);
                SEEK_FAULT.set(None);
                let walked = walked.expect("read the log");
                assert_eq!(walked, answer, "to {end}; a failed seek: {fault:?}");
                assert_eq!(positioned(), expected, "to {end}; a failed seek: {fault:?}");
            }
        };
        let parts: &[(u64, &[u8])] = &[(DATA, &[0; 1 << 20]), (LAST, &[8])];
        passes(DATA + 9, &[(DATA, &[8])], DATA, &[0, 66]);
        passes(DATA, &[], DATA, &[0]);
        passes(DATA, &[(DATA + (1 << 17), &[8])], DATA, &[0]);
        passes(LAST + 1, parts, LAST, &[0, 66, 67, 70]);
        passes(EDGE, &[(EDGE, &[8])], EDGE, &[0]);
        case.remove();
    }

    #[test]
    fn over_a_log_cut_inside_a_hole_past_zeros_ends_where_the_seek_finds_no_data() {
        use recorded::unnoted::SEEK_FAULT;
        const END: u64 = 32 + (10 << 20);
        let mut case = case("first-block-cut-log");
        let path = case.file(case.path().join("log"));
        std::fs::write(&path, [0; 9_000]).expect("make the log");
        let file = File::options().read(true).write(true).open(&path);
        let file = file.expect("open the log");
        file.set_len(3 << 20).expect("cut the log");
        let asked = rustix::fs::seek(&file, rustix::fs::SeekFrom::Data(32 + (1 << 20)));
        assert_eq!(asked, Err(rustix::io::Errno::NXIO), "a hole to the new end");
        let short = Err(std::io::ErrorKind::UnexpectedEof);
        for (fault, answer) in [(None, Ok(END)), (Some(rustix::io::Errno::INVAL), short)] {
            SEEK_FAULT.set(fault);
            let walked = super::super::past_zeros(&file, 32..END);
            SEEK_FAULT.set(None);
            let walked = walked.map_err(|error| error.kind());
            assert_eq!(walked, answer, "a failed seek: {fault:?}");
        }
        case.remove();
    }

    #[test]
    fn past_zeros_judges_an_answer_at_its_ranges_end_below_the_asked_offset_or_failed() {
        use recorded::unnoted::SEEK_FAULT;
        use std::os::unix::fs::FileExt;
        const MIB: u64 = 1 << 20;
        const DATA: u64 = 3 * MIB + (1 << 19);
        let mut case = case("first-block-answers");
        let path = case.file(case.path().join("log"));
        std::fs::write(&path, [7; 32]).expect("make the log");
        let log = File::options().write(true).read(true).open(&path);
        let log = log.expect("open the log");
        log.write_all_at(&[8], DATA).expect("write the log");
        let judged = |log: &File, end: u64, answer: u64, read: &[u64]| {
            drop(positioned());
            let walked = super::super::past_zeros(log, 32..end).expect("read the log");
            let failed = SEEK_FAULT.get();
            assert_eq!(walked, answer, "to {end}; a failed seek: {failed:?}");
            let read = read.iter().map(|n| 32 + n * MIB);
            let read: Vec<_> = read
                .map(|at| ("read", at, MIB.min(end - at) as usize))
                .collect();
            assert_eq!(positioned(), read, "to {end}; a failed seek: {failed:?}");
        };
        judged(&log, DATA + 1, DATA, &[0, 3]);
        judged(&log, DATA, DATA, &[0]);
        judged(&log, DATA - 1, DATA - 1, &[0]);
        for code in [1, 5, 9, 22, 29, 38, 75, 95, 117] {
            SEEK_FAULT.set(Some(rustix::io::Errno::from_raw_os_error(code)));
            judged(&log, DATA + 1, DATA, &[0, 1, 2, 3]);
        }
        SEEK_FAULT.set(None);
        let zeros = File::open("/dev/zero").expect("open the device");
        let asked = rustix::fs::seek(&zeros, rustix::fs::SeekFrom::Data(2 * MIB));
        assert_eq!(asked, Ok(0), "the device answers below the asked offset");
        recorded::FAULT.set(Some(("read", 0, 5)));
        judged(&zeros, 32 + 3 * MIB, 32 + 3 * MIB, &[0, 1, 2]);
        recorded::FAULT.set(None);
        case.remove();
    }

    #[test]
    fn a_page_number_that_ends_a_piece_is_judged_with_its_salt_in_the_next_piece() {
        const PIECE: usize = 1 << 20;
        let mut case = case("first-block-piece-end");
        let path = case.file(case.path().join("log"));
        let (edge, over) = (1_279 * 1_025, 256 * 1_025 + PIECE);
        assert_eq!(edge + 1, over, "the frame's first byte ends a piece");
        let mut log = vec![0; 32 + 1_300 * 1_025];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[19] = 7;
        log[32 + edge] = 8;
        log[32 + edge + 11] = 8;
        let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
        std::fs::write(&path, &log).expect("write the made log");
        let file = File::open(&path).expect("open the made log");
        drop(positioned());
        let answer = super::super::not_as_written(&file, 32..end, 1_025, &header);
        let answer = answer.map_err(|error| error.kind());
        assert_eq!(
            answer,
            Ok(true),
            "a newer frame whose first byte ends a piece"
        );
        let reads = positioned();
        let behind = [
            ("read", (32 + 256 * 1_025) as u64, PIECE),
            ("read", (32 + edge) as u64, 12),
        ];
        assert_eq!(reads[256..], behind, "one piece, then the frame's 12 bytes");
        case.remove();
    }

    #[test]
    fn a_frame_that_holds_a_byte_starts_the_count_of_zero_frames_anew() {
        let mut case = case("first-block-run-anew");
        let path = case.file(case.path().join("log"));
        let mut log = vec![0; 32 + 400 * 536];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[19] = 7;
        log[32 + 100 * 536 + 11] = 7;
        let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
        std::fs::write(&path, &log).expect("write the made log");
        let file = File::open(&path).expect("open the made log");
        drop(positioned());
        let answer = super::super::not_as_written(&file, 32..end, 536, &header);
        let answer = answer.map_err(|error| error.kind());
        assert_eq!(answer, Ok(false), "a salt and no page number");
        let heads = (0..357).map(|n| ("read", (32 + n * 536) as u64, 12));
        let piece = ("read", (32 + 357 * 536) as u64, 43 * 536);
        let reads: Vec<_> = heads.chain([piece]).collect();
        assert!(
            positioned() == reads,
            "256 zero frames behind the frame that holds a byte"
        );
        case.remove();
    }

    #[test]
    fn the_refusal_leaves_the_spool_files_time_as_it_was() {
        let mut case = case("first-block-file-time");
        let (dir, fillings) = fillings(&mut case, false);
        let (main, present) = &fillings[2].last;
        let mut log = present[..place(live(present))].to_vec();
        log[..4_096].copy_from_slice(&fillings[1].last.1[..4_096]);
        lay(&dir, main, &log);
        let path = dir.join(FILE_NAME);
        let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let file = File::options().write(true).open(&path);
        let file = file.expect("open the spool file");
        file.set_modified(past).expect("set the file's time");
        drop(file);
        assert_eq!(IntakeSpool::open(&dir).map(drop), Err(REFUSED), "refused");
        let kept = files(&dir);
        assert!(kept.0 == *main, "the spool file keeps its bytes");
        assert!(kept.1 == log, "the log keeps its bytes");
        let time = std::fs::metadata(&path).and_then(|found| found.modified());
        assert_eq!(time.ok(), Some(past), "the spool file's time");
        case.remove();
    }
}
