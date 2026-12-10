use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags, TransactionBehavior, TransactionState};

use super::{
    ErrorClass, FILE_NAME, HostClock, OpenError, PENDING_STEPS, Phase, SqliteStore, admit, check,
    layout, migrate, open_file, system_clock, transaction,
};

const SECOND_STEP: &str = "ALTER TABLE record ADD COLUMN later BLOB;
CREATE INDEX record_later ON record (later) WHERE later IS NOT NULL;";

/// SQLite rejects `FAILING_STEP` when the `meta` table already exists.
const FAILING_STEP: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY) STRICT;";

const FREEZING_STEP: &str =
    "CREATE TRIGGER meta_frozen BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT, 'frozen'); END;";

const REPEATABLE_STEP: &str = "CREATE INDEX IF NOT EXISTS record_kind ON record (kind);";

const THIRD_STEP: &str = "CREATE TABLE later (id INTEGER PRIMARY KEY) STRICT;";

const IGNORING_STEP: &str =
    "CREATE TRIGGER meta_kept BEFORE UPDATE ON meta BEGIN SELECT RAISE(IGNORE); END;";

const DEFERRED_VIOLATION: &str = "CREATE TABLE parent (id INTEGER PRIMARY KEY) STRICT;
CREATE TABLE child (parent INTEGER REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED) STRICT;
INSERT INTO child SELECT kind FROM record;";

const MARK: i64 = 777;

fn fresh(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tod-store-sqlite-unit"
    ))
    .join(format!("{name}-{}-{}", std::process::id(), nanos()));
    fs::create_dir_all(dir.parent().expect("the unit tests' directory"))
        .expect("make the unit tests' directory");
    fs::create_dir(&dir).expect("make the test's own directory");
    for owned in [dir.parent().expect("the unit tests' directory"), &dir] {
        fs::set_permissions(owned, fs::Permissions::from_mode(0o700)).expect("set 0700");
    }
    dir.join("store")
}

fn remove(dir: &std::path::Path) {
    fs::remove_dir_all(dir).expect("remove the test's directory");
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos()
}

fn clock() -> HostClock {
    Arc::new(system_clock)
}

fn connect(dir: &std::path::Path) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open the store file")
}

type Row = (i64, Vec<u8>, i64, Vec<u8>);

type State = (Vec<layout::SchemaRow>, i64, (i64, i64, i64, i64));

fn state(connection: &Connection) -> State {
    (
        layout::schema_rows(connection, i64::MAX).expect("schema"),
        connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user_version"),
        connection
            .query_row(
                "SELECT id, layout, form_level, clock_mark FROM meta",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("meta"),
    )
}

fn rows(connection: &Connection) -> Vec<Row> {
    let mut statement = connection
        .prepare("SELECT kind, key, version, body FROM record ORDER BY kind, key")
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the rows")
}

fn store_with_rows(name: &str) -> (PathBuf, Vec<Row>) {
    let dir = fresh(name);
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let inner = store.inner.lock().expect("lock");
    inner
        .connection
        .execute_batch(
            "INSERT INTO record (kind, key, version, body) VALUES
               (1, x'01', 1, x'aa'), (2, x'0203', 4, x'bbcc'), (11, x'ff', 9, x'');
             UPDATE meta SET clock_mark = 777;",
        )
        .expect("insert rows");
    let held = rows(&inner.connection);
    drop(inner);
    drop(store);
    (dir, held)
}

#[test]
fn a_second_step_moves_a_store_that_holds_rows() {
    let (dir, held) = store_with_rows("second-step");
    let steps = [layout::STEPS[0], SECOND_STEP];
    let store = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("move to layout 2");
    let inner = store.inner.lock().expect("lock");
    assert_eq!(rows(&inner.connection), held, "bodies and versions stay");
    let (schema, user_version, meta) = state(&inner.connection);
    assert_eq!((user_version, meta), (2, (1, 2, 1, MARK)));
    assert_eq!(schema, layout::scratch_rows(&steps).expect("scratch"));
    drop(inner);
    drop(store);

    let again = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("reopen at 2");
    drop(again);
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("the shorter step list"),
        OpenError::NewerLayout { found: 2, known: 1 }
    );
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_failing_last_step_leaves_the_store_as_it_was() {
    let (dir, held) = store_with_rows("failing-step");
    let before = state(&connect(&dir));
    let steps = [layout::STEPS[0], SECOND_STEP, FAILING_STEP];
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a failing step"),
        OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Other,
            code: 1,
        }
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(before.2, (1, 1, 1, MARK));
    assert_eq!(rows(&connection), held);
    drop(connection);
    SqliteStore::open(&dir, clock()).expect("the store still opens at layout 1");
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_lowered_synchronous_setting_reads_back_full() {
    let dir = fresh("synchronous");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = connect(&dir);
    connection
        .execute_batch("PRAGMA synchronous = OFF; PRAGMA read_uncommitted = ON;")
        .expect("lower synchronous and allow uncommitted reads");
    let store = SqliteStore::from_connection(connection, clock()).expect("from_connection");
    let inner = store.inner.lock().expect("lock");
    let read = |pragma: &str| -> i64 {
        inner
            .connection
            .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .expect("read the setting")
    };
    assert_eq!((read("synchronous"), read("read_uncommitted")), (2, 0));
    drop(inner);
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn open_sets_the_busy_timeout_and_from_connection_keeps_it() {
    let dir = fresh("busy");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let settings = |store: &SqliteStore| -> [i64; 4] {
        let inner = store.inner.lock().expect("lock");
        [
            "busy_timeout",
            "cache_size",
            "max_page_count",
            "wal_autocheckpoint",
        ]
        .map(|pragma| {
            inner
                .connection
                .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
                .expect("read the setting")
        })
    };
    let opened = SqliteStore::open(&dir, clock()).expect("open");
    assert_eq!(
        settings(&opened)[0],
        5000,
        "the returned handle's busy timeout"
    );
    let connection = connect(&dir);
    connection
        .busy_timeout(std::time::Duration::from_millis(30))
        .expect("set a short timeout");
    connection
        .execute_batch(
            "PRAGMA cache_size = -1234; PRAGMA max_page_count = 54321; PRAGMA wal_autocheckpoint = 77;",
        )
        .expect("set the cache size, the page limit and the checkpoint size");
    let handed = SqliteStore::from_connection(connection, clock()).expect("from_connection");
    assert_eq!(settings(&handed), [30, -1234, 54321, 77]);
    drop((opened, handed));
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn an_engine_code_takes_the_class_of_its_primary_code() {
    for (codes, class) in [
        (&[5, 6, 261, 517][..], ErrorClass::Busy),
        (&[13][..], ErrorClass::Full),
        (&[10, 266, 3338][..], ErrorClass::Io),
        (&[11, 267, 26][..], ErrorClass::Corrupt),
        (&[0, 1, 19, 2067][..], ErrorClass::Other),
    ] {
        for &code in codes {
            assert_eq!(ErrorClass::of_code(code), class, "code {code}");
        }
    }
    let engine = |code| {
        OpenError::engine("a step")(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            Some("an engine message".to_owned()),
        ))
    };
    assert_eq!(engine(26), OpenError::Damaged { code: 26 });
    assert_eq!(engine(267), OpenError::Damaged { code: 267 });
    assert_eq!(
        engine(517),
        OpenError::Failed {
            step: "a step",
            class: ErrorClass::Busy,
            code: 517
        }
    );
    assert!(!engine(10).to_string().contains("an engine message"));
    let io = |code| OpenError::io("a step")(std::io::Error::from_raw_os_error(code));
    for (code, class) in [(28, ErrorClass::Full), (2, ErrorClass::Io)] {
        assert_eq!(
            io(code),
            OpenError::Failed {
                step: "a step",
                class,
                code
            }
        );
    }
    for kind in [
        std::io::ErrorKind::StorageFull,
        std::io::ErrorKind::QuotaExceeded,
    ] {
        assert_eq!(
            OpenError::io("a step")(std::io::Error::from(kind)),
            OpenError::Failed {
                step: "a step",
                class: ErrorClass::Full,
                code: 0
            }
        );
    }
    let foreign = |found| OpenError::ApplicationId { found }.to_string();
    assert!(foreign(-5).contains("id 0xfffffffb "), "{}", foreign(-5));
    assert!(foreign(7).contains("id 0x7 "), "{}", foreign(7));
}

#[test]
fn a_refused_meta_write_leaves_the_store_as_it_was() {
    let (dir, held) = store_with_rows("freezing-step");
    let before = state(&connect(&dir));
    let steps = [layout::STEPS[0], SECOND_STEP, FREEZING_STEP];
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a refused meta write"),
        OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Other,
            code: 1811,
        }
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_refused_store_with_a_pending_step_stays_unmoved() {
    let (dir, held) = store_with_rows("refused-pending");
    connect(&dir)
        .execute_batch("DROP INDEX record_delivery")
        .expect("drop an index");
    let before = state(&connect(&dir));
    let steps = [layout::STEPS[0], SECOND_STEP];
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a changed schema"),
        OpenError::Schema
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn migrate_judges_the_store_under_the_write_lock() {
    let (dir, _) = store_with_rows("recheck");
    let three = [layout::STEPS[0], REPEATABLE_STEP, THIRD_STEP];
    let two = [layout::STEPS[0], REPEATABLE_STEP];
    drop(SqliteStore::with_steps(connect(&dir), clock(), &three).expect("move to layout 3"));
    let stale = connect(&dir);
    assert_eq!(
        migrate(&stale, &two),
        Err(OpenError::NewerLayout { found: 3, known: 2 })
    );
    assert!(stale.is_autocommit());
    let moved = state(&connect(&dir));
    assert_eq!((moved.1, moved.2), (3, (1, 3, 1, MARK)));
    let found = migrate(&stale, &three).map(|meta| (meta.layout, meta.level));
    assert_eq!(found, Ok((3, 1)), "the store already at layout 3 needs no step");
    assert_eq!(state(&connect(&dir)), moved);
    drop(stale);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_failed_check_ends_its_read_transaction() {
    let dir = fresh("check-transaction");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = connect(&dir);
    connection
        .execute_batch("PRAGMA application_id = 7")
        .expect("a foreign id");
    let refusal = transaction(
        &connection,
        TransactionBehavior::Deferred,
        "run the checks",
        |guard| check(guard, layout::STEPS),
    );
    assert_eq!(refusal, Err(OpenError::ApplicationId { found: 7 }));
    assert!(connection.is_autocommit());
    assert!(matches!(
        connection.transaction_state(None::<&str>),
        Ok(TransactionState::None)
    ));
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn admit_refuses_a_connection_with_an_active_statement() {
    let dir = fresh("active-statement");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = connect(&dir);
    for sql in ["SELECT id FROM meta", "SELECT 1 UNION ALL SELECT 2"] {
        let mut statement = connection.prepare(sql).expect("prepare");
        let mut stepped = statement.query([]).expect("query");
        stepped.next().expect("step").expect("a row");
        assert!(connection.is_autocommit() && connection.is_busy(), "{sql}");
        assert_eq!(admit(&connection), Err(OpenError::InTransaction), "{sql}");
    }
    assert_eq!(admit(&connection), Ok(()));
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn admit_rolls_back_a_refused_transaction_at_synchronous_full() {
    let dir = fresh("refused-transaction");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = connect(&dir);
    connection
        .execute_batch(
            "PRAGMA synchronous = OFF; BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;",
        )
        .expect("stage a write at synchronous OFF");
    assert_eq!(admit(&connection), Err(OpenError::InTransaction));
    assert!(connection.is_autocommit());
    let level: i64 = connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read synchronous");
    assert_eq!(level, 2);
    assert_eq!(
        state(&connect(&dir)).2,
        (1, 1, 1, 0),
        "the staged write is gone"
    );
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn from_connection_refuses_a_connection_with_a_temp_object() {
    let (dir, held) = store_with_rows("temp-object");
    let before = state(&connect(&dir));
    for steps in [layout::STEPS, &[layout::STEPS[0], SECOND_STEP][..]] {
        let connection = connect(&dir);
        connection
            .execute_batch(
                "CREATE TEMP TABLE meta (id INTEGER PRIMARY KEY, layout INTEGER, clock_mark INTEGER);
                 INSERT INTO temp.meta VALUES (1, 1, 99999999999999);",
            )
            .expect("make a temp meta table");
        assert_eq!(
            SqliteStore::with_steps(connection, clock(), steps).expect_err("a temp object"),
            OpenError::Failed {
                step: "check the temporary schema",
                class: ErrorClass::Other,
                code: 0,
            }
        );
    }
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_step_whose_marker_write_takes_no_effect_rolls_back() {
    let (dir, held) = store_with_rows("ignored-marker");
    let before = state(&connect(&dir));
    let steps = [layout::STEPS[0], IGNORING_STEP];
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("an ignored update"),
        OpenError::Meta
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn a_refused_commit_leaves_the_store_as_it_was() {
    let (dir, held) = store_with_rows("refused-commit");
    let before = state(&connect(&dir));
    let steps = [layout::STEPS[0], DEFERRED_VIOLATION];
    let connection = connect(&dir);
    connection
        .execute_batch("PRAGMA foreign_keys = ON")
        .expect("turn on foreign keys");
    assert_eq!(
        migrate(&connection, &steps),
        Err(OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Other,
            code: 787,
        })
    );
    assert!(connection.is_autocommit());
    drop(connection);
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn open_file_creates_no_file() {
    let dir = fresh("no-create");
    fs::create_dir(&dir).expect("make the store directory");
    let path = dir.join(FILE_NAME);
    let refusal = open_file(&path).expect_err("a missing file");
    assert!(
        matches!(refusal, OpenError::Failed { step: "open the store file", code, .. } if code & 0xff == 14),
        "{refusal:?}"
    );
    assert!(!path.exists());
    remove(dir.parent().expect("the test's directory"));
}

fn subject(draw: u128) -> tod_core::ports::record_store::Record {
    use tod_core::records::{CompartmentId, ScopeId, Subject, SubjectId, SubjectKind, Timestamp};
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    tod_core::ports::record_store::Record::Subject(Subject::new(
        id,
        kind,
        scope,
        CompartmentId::of(scope),
        at,
    ))
}

/// With any result, `commit` leaves the handle's connection with no transaction open and no active statement.
#[test]
fn every_commit_result_leaves_no_transaction_open() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    use tod_core::records::{FencingToken, TaskId, Timestamp};
    let dir = fresh("no-open-transaction");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let held = subject(1);
    let missing =
        TaskId::mint(Timestamp::from_millis(1), 1).expect("an id time inside the id range");
    let cases = [
        (Transaction::new().put(held.clone(), Expect::Absent), Ok(())),
        (
            Transaction::new().put(held.clone(), Expect::Absent),
            Err(CommitError::Conflict(held.key())),
        ),
        (
            Transaction::new().check(held.key(), Expect::Version(7)),
            Err(CommitError::Conflict(held.key())),
        ),
        (
            Transaction::new().fence(missing, FencingToken::INITIAL),
            Err(CommitError::Fenced(missing)),
        ),
        (
            Transaction::new()
                .put(held.clone(), Expect::Absent)
                .put(held.clone(), Expect::Absent),
            Err(CommitError::Invalid),
        ),
        (
            Transaction::new()
                .put(subject(2), Expect::Absent)
                .put(held.clone(), Expect::Version(u64::MAX)),
            Err(CommitError::Conflict(held.key())),
        ),
    ];
    for (transaction, expected) in cases {
        assert_eq!(store.commit(transaction), expected);
        let inner = store.lock();
        assert!(
            inner.connection.is_autocommit() && !inner.connection.is_busy(),
            "{expected:?}"
        );
        assert_eq!(inner.fault, None, "{expected:?} quarantines nothing");
    }
    assert_eq!(
        store.get(&subject(2).key()),
        Ok(None),
        "a refused transaction applies nothing"
    );
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

/// A last clock reading above `i64::MAX` makes a commit `Unavailable` before `BEGIN`, and the handle stays
/// unquarantined.
#[test]
fn a_reading_past_the_engine_integer_begins_nothing() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    use tod_core::records::Timestamp;
    let dir = fresh("reading-past-i64");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let store =
        SqliteStore::open(&dir, Arc::new(|| Timestamp::from_millis(u64::MAX))).expect("open");
    assert_eq!(store.now(), Ok(Timestamp::from_millis(u64::MAX)));
    let transaction = Transaction::new().put(subject(1), Expect::Absent);
    assert_eq!(store.commit(transaction), Err(CommitError::Unavailable));
    assert_eq!(store.fault(), None);
    assert_eq!(store.get(&subject(1).key()), Ok(None));
    let inner = store.lock();
    assert!(inner.connection.is_autocommit());
    drop(inner);
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

/// The summary reads `pending_since` as an unsigned time across the signed boundary: 0, `i64::MAX`, 2^63 and
/// `u64::MAX`, each the least of the source's pending times in turn.
#[test]
fn the_summary_takes_the_least_unsigned_time() {
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, ScopeId,
        SourceId, Timestamp,
    };
    let dir = fresh("unsigned-summary");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let source = SourceId::new("boundary").expect("a valid source");
    let event = |draw: u128, millis: u64| {
        let id = EventId::mint(at, draw).expect("an id time inside the id range");
        let key = DeliveryKey::new(&format!("key-{draw}")).expect("a valid key");
        let kind = EventKind::new("report").expect("a valid label");
        let delivery = DeliveryId::new(source.clone(), key);
        let created = Timestamp::from_millis(millis);
        Record::Event(Event::new(
            id,
            delivery,
            kind,
            ContentHash::of(b"p"),
            scope,
            CompartmentId::of(scope),
            created,
        ))
    };
    let times = [u64::MAX, 0x8000_0000_0000_0000, 0x7FFF_FFFF_FFFF_FFFF, 0];
    for (draw, millis) in (1..).zip(times) {
        let transaction = Transaction::new().put(event(draw, millis), Expect::Absent);
        store.commit(transaction).expect("a pending event lands");
        let summary = store
            .pending_event_summary(&source)
            .expect("the summary answers");
        let count = usize::try_from(draw).expect("a small count");
        assert_eq!(
            (summary.count(), summary.oldest()),
            (count, Some(Timestamp::from_millis(millis)))
        );
    }
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

fn fixed(millis: u64) -> HostClock {
    Arc::new(move || tod_core::records::Timestamp::from_millis(millis))
}

fn mark(dir: &std::path::Path) -> i64 {
    connect(dir)
        .query_row("SELECT clock_mark FROM meta WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("read the clock mark")
}

/// A commit only raises the clock mark: a handle whose last reading is below the stored mark leaves it as it
/// stands.
#[test]
fn a_commit_with_an_older_reading_keeps_the_mark() {
    use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
    use tod_core::records::Timestamp;
    let dir = fresh("older-reading");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let behind = SqliteStore::open(&dir, fixed(5_000)).expect("a handle behind");
    let ahead = SqliteStore::open(&dir, fixed(10_000)).expect("a handle ahead");
    assert_eq!(behind.now(), Ok(Timestamp::from_millis(5_000)));
    assert_eq!(ahead.now(), Ok(Timestamp::from_millis(10_000)));
    let put = |draw| Transaction::new().put(subject(draw), Expect::Absent);
    ahead.commit(put(1)).expect("the handle ahead commits");
    assert_eq!(mark(&dir), 10_000);
    behind.commit(put(2)).expect("the handle behind commits");
    assert_eq!(mark(&dir), 10_000, "the older reading leaves the mark");
    let reader = SqliteStore::open(&dir, fixed(1)).expect("a reader");
    assert_eq!(reader.now(), Ok(Timestamp::from_millis(10_000)));
    drop((behind, ahead, reader));
    remove(dir.parent().expect("the test's directory"));
}

/// A handle open across a removal of the `meta` row, a change of its layout or a raise of its form level is
/// quarantined at its next commit with the phase `Meta`, and the commit applies nothing.
#[test]
fn a_moved_meta_row_quarantines_an_open_handle() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    let edits = [
        "DELETE FROM meta",
        "UPDATE meta SET layout = 2",
        "UPDATE meta SET form_level = 2",
    ];
    for (draw, edit) in (1..).zip(edits) {
        let dir = fresh("moved-meta");
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        let store = SqliteStore::open(&dir, clock()).expect("open");
        connect(&dir)
            .execute_batch(edit)
            .expect("edit the meta row");
        let transaction = Transaction::new().put(subject(draw), Expect::Absent);
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Unavailable),
            "{edit}"
        );
        let fault = store.fault().expect("the moved row quarantines the handle");
        assert_eq!(
            (fault.phase(), fault.class(), fault.code()),
            (Phase::Meta, ErrorClass::Other, 0),
            "{edit}"
        );
        assert_eq!(
            store.get(&subject(draw).key()),
            Ok(None),
            "{edit}: the commit applies nothing"
        );
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }
}

/// An engine error at `BEGIN IMMEDIATE` of a class other than busy quarantines the handle with the phase
/// `Begin`: a connection set to `query_only` refuses to start a write transaction.
#[test]
fn a_refused_begin_quarantines_the_handle() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    let dir = fresh("refused-begin");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store
        .lock()
        .connection
        .execute_batch("PRAGMA query_only = 1")
        .expect("set query_only");
    let transaction = Transaction::new().put(subject(1), Expect::Absent);
    assert_eq!(store.commit(transaction), Err(CommitError::Unavailable));
    let fault = store
        .fault()
        .expect("the refused begin quarantines the handle");
    assert_eq!(fault.phase(), Phase::Begin, "{fault}");
    assert!(store.lock().connection.is_autocommit());
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

/// A transaction left open on the handle's connection, as a panic between `BEGIN` and its end leaves it, is
/// rolled back at the handle's next call, which quarantines the handle and frees the write lock.
#[test]
fn a_transaction_left_open_is_rolled_back_at_the_next_call() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    let dir = fresh("left-open");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    {
        let inner = store.inner.lock().expect("lock");
        inner
            .connection
            .execute_batch("BEGIN IMMEDIATE")
            .expect("begin");
        inner
            .connection
            .execute_batch("UPDATE meta SET clock_mark = 99")
            .expect("write");
    }
    assert_eq!(store.get(&subject(1).key()), Ok(None), "the read answers");
    let fault = store
        .fault()
        .expect("the open transaction quarantines the handle");
    assert_eq!(
        (fault.phase(), fault.class(), fault.code()),
        (Phase::Rollback, ErrorClass::Other, 0)
    );
    assert_eq!(mark(&dir), 0, "the open transaction rolled back");
    let other = SqliteStore::open(&dir, clock()).expect("a second handle");
    let transaction = Transaction::new().put(subject(1), Expect::Absent);
    assert_eq!(
        other.commit(transaction.clone()),
        Ok(()),
        "the write lock is free"
    );
    assert_eq!(store.commit(transaction), Err(CommitError::Unavailable));
    drop((store, other));
    remove(dir.parent().expect("the test's directory"));
}
