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
    assert_eq!(
        found,
        Ok((3, 1)),
        "the store already at layout 3 needs no step"
    );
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
        let inner = store.raw();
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
    let inner = store.raw();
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
    assert!(store.raw().connection.is_autocommit());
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

mod round_one {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rusqlite::Connection;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event,
        EventId, EventKind, EventStatus, FencingToken, ScopeId, Serves, SourceId, Task, TaskId,
        Timestamp, Trigger, Wait, WaitState,
    };

    use super::{clock, connect, fresh, remove, subject};
    use crate::{ErrorClass, FILE_NAME, Phase, SqliteStore};

    const AT: u64 = 1_700_000_000_000;

    fn at() -> Timestamp {
        Timestamp::from_millis(AT)
    }

    fn scope() -> ScopeId {
        ScopeId::mint(at(), 1).expect("an id time inside the id range")
    }

    fn event(draw: u128, key: &str) -> Event {
        let id = EventId::mint(at(), draw).expect("an id time inside the id range");
        let source = SourceId::new("round-one").expect("a valid source");
        let delivery = DeliveryId::new(source, DeliveryKey::new(key).expect("a valid key"));
        let kind = EventKind::new("report").expect("a valid label");
        let (scope, hash) = (scope(), ContentHash::of(key.as_bytes()));
        Event::new(
            id,
            delivery,
            kind,
            hash,
            scope,
            CompartmentId::of(scope),
            at(),
        )
    }

    fn task(draw: u128) -> Task {
        let id = TaskId::mint(at(), draw).expect("an id time inside the id range");
        Task::new(id, Serves::Goal, scope(), CompartmentId::of(scope()), at())
    }

    fn put(record: Record) -> Transaction {
        Transaction::new().put(record, Expect::Absent)
    }

    fn store_with(name: &str, held: Record) -> (std::path::PathBuf, SqliteStore) {
        let dir = fresh(name);
        let store = SqliteStore::create(&dir, clock()).expect("create");
        store.commit(put(held)).expect("the held record lands");
        (dir, store)
    }

    fn sql(dir: &Path, text: &str) {
        connect(dir).execute_batch(text).expect(text);
    }

    /// Rewrites `table`'s stored text with `from` replaced by `to`, runs `edit` without the table's `STRICT` commentlint: allow(JUDGE)
    /// typing, and restores the text, so a cell keeps another storage class. commentlint: allow(JUDGE)
    fn unstrict(dir: &Path, table: &str, from: &str, to: &str, edit: &str) {
        let path = dir.join(FILE_NAME);
        let rewrite = |from: &str, to: &str| {
            let connection = Connection::open(&path).expect("open the store file");
            let text = format!(
                "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = replace(sql, '{from}', '{to}') \
                 WHERE name = '{table}';"
            );
            connection
                .execute_batch(&text)
                .expect("rewrite the table's text");
            connection
                .close()
                .map_err(|(_, error)| error)
                .expect("close");
        };
        rewrite(from, to);
        sql(dir, edit);
        rewrite(to, from);
    }

    type Plant<'a> = &'a dyn Fn(&Path);

    fn fault_of(store: &SqliteStore) -> Option<(Phase, ErrorClass, i32)> {
        store
            .fault()
            .map(|fault| (fault.phase(), fault.class(), fault.code()))
    }

    fn arm(store: &SqliteStore, answer: Authorization, target: fn(&TransactionOperation) -> bool) {
        let hook = move |context: AuthContext<'_>| match context.action {
            AuthAction::Transaction { operation } if target(&operation) => answer,
            _ => Authorization::Allow,
        };
        let mut inner = store.raw();
        inner
            .connection
            .authorizer(Some(hook))
            .expect("install the authorizer");
    }

    /// An ignored `BEGIN` or `COMMIT` returns no error and leaves the autocommit state as it was. The commit commentlint: allow(JUDGE)
    /// returns `Unavailable`, quarantines the handle with class `Other` and code 0 at that phase, and leaves no commentlint: allow(JUDGE)
    /// transaction open and no put visible to a peer. commentlint: allow(JUDGE)
    #[test]
    fn a_transaction_statement_that_changes_no_state_quarantines() {
        let begin: fn(&TransactionOperation) -> bool =
            |operation| matches!(operation, TransactionOperation::Begin);
        let commit: fn(&TransactionOperation) -> bool =
            |operation| matches!(operation, TransactionOperation::Unknown);
        for (target, phase, conflicting) in
            [(begin, Phase::Begin, true), (commit, Phase::Commit, false)]
        {
            let (dir, store) = store_with("ignored-boundary", subject(1));
            arm(&store, Authorization::Ignore, target);
            let mut transaction = put(subject(2));
            if conflicting {
                transaction = transaction.put(subject(1), Expect::Absent);
            }
            assert_eq!(
                store.commit(transaction),
                Err(CommitError::Unavailable),
                "{phase}"
            );
            assert!(
                store.raw().connection.is_autocommit(),
                "{phase}: no transaction stays open"
            );
            let peer = SqliteStore::open(&dir, clock()).expect("a peer");
            assert_eq!(
                peer.get(&subject(2).key()),
                Ok(None),
                "{phase}: the put is absent"
            );
            assert_eq!(
                peer.commit(put(subject(3))),
                Ok(()),
                "{phase}: the write lock is free"
            );
            assert_eq!(fault_of(&store), Some((phase, ErrorClass::Other, 0)));
            drop((store, peer));
            remove(dir.parent().expect("the test's directory"));
        }
    }

    /// A `ROLLBACK` that an authorizer ignores or denies leaves the transaction open after a refused put. The commentlint: allow(JUDGE)
    /// handle drops its connection, so a peer commits at once and sees no staged put; the handle returns commentlint: allow(JUDGE)
    /// `Unavailable` for the commit and for reads, and its fault names the rollback. commentlint: allow(JUDGE)
    #[test]
    fn a_rollback_that_leaves_the_transaction_open_retires_the_connection() {
        let rollback: fn(&TransactionOperation) -> bool =
            |operation| matches!(operation, TransactionOperation::Rollback);
        for (answer, code) in [(Authorization::Ignore, 0), (Authorization::Deny, 23)] {
            let (dir, store) = store_with("open-after-rollback", subject(1));
            arm(&store, answer, rollback);
            let transaction = put(subject(2)).put(subject(1), Expect::Absent);
            assert_eq!(
                store.commit(transaction),
                Err(CommitError::Unavailable),
                "{answer:?}"
            );
            let peer = SqliteStore::open(&dir, clock()).expect("a peer");
            let started = std::time::Instant::now();
            assert_eq!(
                peer.commit(put(subject(3))),
                Ok(()),
                "{answer:?}: the lock is free"
            );
            assert!(
                started.elapsed() < std::time::Duration::from_secs(1),
                "{answer:?}"
            );
            assert_eq!(
                peer.get(&subject(2).key()),
                Ok(None),
                "{answer:?}: no staged put"
            );
            let read = store
                .get(&subject(1).key())
                .expect_err("a retired handle reads nothing");
            assert_eq!(read.kind(), PortErrorKind::Unavailable);
            assert!(store.now().is_err(), "{answer:?}: the clock read fails too");
            assert_eq!(store.commit(put(subject(4))), Err(CommitError::Unavailable));
            assert_eq!(
                fault_of(&store),
                Some((Phase::Rollback, ErrorClass::Other, code))
            );
            drop((store, peer));
            remove(dir.parent().expect("the test's directory"));
        }
    }

    /// SQLite calls the authorizer while it prepares a statement, so a count of 0 shows that an invalid commit, commentlint: allow(JUDGE)
    /// a commit on a quarantined handle and `fault()` run no statement. A read that meets damage later keeps commentlint: allow(JUDGE)
    /// the first fault. commentlint: allow(JUDGE)
    #[test]
    fn a_refused_commit_runs_no_statement_and_the_first_fault_stays() {
        let (dir, store) = store_with("no-statement", subject(1));
        let seen = std::sync::Arc::new(AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&seen);
        {
            let mut inner = store.raw();
            let hook = move |_: AuthContext<'_>| {
                count.fetch_add(1, Ordering::SeqCst);
                Authorization::Allow
            };
            inner
                .connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            inner
                .connection
                .commit_hook(Some(|| true))
                .expect("install the commit hook");
        }
        let invalid = put(subject(2)).put(subject(2), Expect::Absent);
        assert_eq!(store.commit(invalid), Err(CommitError::Invalid));
        assert_eq!(
            seen.load(Ordering::SeqCst),
            0,
            "an invalid commit prepares nothing"
        );
        assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
        let first = Some((Phase::Commit, ErrorClass::Other, 531));
        assert_eq!(fault_of(&store), first);
        seen.store(0, Ordering::SeqCst);
        for draw in 3..6 {
            assert_eq!(
                store.commit(put(subject(draw))),
                Err(CommitError::Unavailable)
            );
            assert_eq!(fault_of(&store), first);
        }
        assert_eq!(
            seen.load(Ordering::SeqCst),
            0,
            "a quarantined handle prepares nothing"
        );
        sql(&dir, "UPDATE record SET body = x'00ff'");
        assert!(store.get(&subject(1).key()).is_err(), "the damaged body");
        assert_eq!(fault_of(&store), first, "the first fault stays");
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }

    /// A connection in exclusive locking mode is refused; a connection in normal mode lets a second handle commentlint: allow(JUDGE)
    /// commit while it stays open. commentlint: allow(JUDGE)
    #[test]
    fn an_exclusive_connection_is_refused() {
        let (dir, store) = store_with("exclusive", subject(1));
        drop(store);
        let exclusive = connect(&dir);
        exclusive
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE")
            .expect("set exclusive mode");
        let refused = SqliteStore::from_connection(exclusive, clock()).expect_err("exclusive");
        let step = "check the locking mode";
        assert_eq!(
            refused,
            crate::OpenError::Failed {
                step,
                class: ErrorClass::Other,
                code: 0
            }
        );
        let normal = SqliteStore::from_connection(connect(&dir), clock()).expect("normal mode");
        let peer = SqliteStore::open(&dir, clock()).expect("a peer");
        assert_eq!(peer.commit(put(subject(2))), Ok(()));
        assert_eq!(
            normal.get(&subject(2).key()).map(|row| row.is_some()),
            Ok(true)
        );
        drop((normal, peer));
        remove(dir.parent().expect("the test's directory"));
    }

    /// A connection adopted with `count_changes` on commits an insert, a versioned update and a clock-only commentlint: allow(JUDGE)
    /// commit, and a put that changes no row still conflicts without a fault. commentlint: allow(JUDGE)
    #[test]
    fn count_changes_on_an_adopted_connection_changes_no_result() {
        let (dir, store) = store_with("count-changes", subject(1));
        drop(store);
        let counting = connect(&dir);
        counting
            .execute_batch("PRAGMA count_changes = ON")
            .expect("turn on change counts");
        let store = SqliteStore::from_connection(counting, clock()).expect("adopt");
        assert_eq!(store.commit(put(subject(2))), Ok(()));
        let update = Transaction::new().put(subject(1), Expect::Version(1));
        assert_eq!(store.commit(update), Ok(()));
        assert_eq!(store.commit(Transaction::new()), Ok(()));
        let stale = Transaction::new().put(subject(1), Expect::Version(1));
        assert_eq!(
            store.commit(stale),
            Err(CommitError::Conflict(subject(1).key()))
        );
        assert_eq!(store.fault(), None);
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }

    /// A stored version of 0 or below, planted past the layout's check, is damage: a check on it quarantines commentlint: allow(JUDGE)
    /// the handle at the guard and applies no put, a read of it quarantines at the read, and a put under commentlint: allow(JUDGE)
    /// `Version(0)` conflicts and leaves the row as it stands. commentlint: allow(JUDGE)
    #[test]
    fn a_stored_version_below_one_is_damage() {
        for planted in [0, -1] {
            let (dir, store) = store_with("version-below-one", subject(1));
            drop(store);
            sql(
                &dir,
                &format!(
                    "PRAGMA ignore_check_constraints = ON; UPDATE record SET version = {planted}"
                ),
            );
            let guard = SqliteStore::open(&dir, clock()).expect("open");
            let checked = Transaction::new()
                .check(subject(1).key(), Expect::Version(1))
                .put(subject(2), Expect::Absent);
            assert_eq!(
                guard.commit(checked),
                Err(CommitError::Unavailable),
                "{planted}"
            );
            assert_eq!(
                fault_of(&guard),
                Some((Phase::Guard, ErrorClass::Corrupt, 0))
            );
            let reader = SqliteStore::open(&dir, clock()).expect("open");
            let read = reader
                .get(&subject(1).key())
                .expect_err("a damaged version");
            assert_eq!(read.kind(), PortErrorKind::Unavailable);
            assert_eq!(
                fault_of(&reader),
                Some((Phase::Read, ErrorClass::Corrupt, 0))
            );
            let writer = SqliteStore::open(&dir, clock()).expect("open");
            let zero = Transaction::new().put(subject(1), Expect::Version(0));
            assert_eq!(
                writer.commit(zero),
                Err(CommitError::Conflict(subject(1).key()))
            );
            assert_eq!(
                writer.get(&subject(2).key()),
                Ok(None),
                "{planted}: no put landed"
            );
            let version: i64 = connect(&dir)
                .query_row("SELECT version FROM record", [], |row| row.get(0))
                .expect("the planted row");
            assert_eq!(version, planted, "the planted row stands");
            drop((guard, reader, writer));
            remove(dir.parent().expect("the test's directory"));
        }
    }

    /// A schema change by another connection after the handle's checks, here a trigger that undoes every insert commentlint: allow(JUDGE)
    /// with the `meta` row unchanged, quarantines the handle at its next commit, which changes nothing. commentlint: allow(JUDGE)
    #[test]
    fn a_schema_change_after_open_quarantines_the_next_commit() {
        let (dir, store) = store_with("schema-change", subject(1));
        let mark = super::mark(&dir);
        sql(
            &dir,
            "CREATE TRIGGER undo AFTER INSERT ON record BEGIN \
             DELETE FROM record WHERE kind = new.kind AND key = new.key; END;",
        );
        assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
        assert_eq!(fault_of(&store), Some((Phase::Meta, ErrorClass::Other, 0)));
        let rows: i64 = connect(&dir)
            .query_row("SELECT count(*) FROM record", [], |row| row.get(0))
            .expect("count the rows");
        assert_eq!(
            (rows, super::mark(&dir)),
            (1, mark),
            "the commit changed nothing"
        );
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }

    /// A clock mark that is negative or text is damage: a commit quarantines at the `meta` row and applies commentlint: allow(JUDGE)
    /// nothing, and `now` quarantines at the read and leaves the last reading. commentlint: allow(JUDGE)
    #[test]
    fn a_damaged_clock_mark_quarantines() {
        let negative = |dir: &Path| {
            sql(
                dir,
                "PRAGMA ignore_check_constraints = ON; UPDATE meta SET clock_mark = -5",
            );
        };
        let text = |dir: &Path| {
            unstrict(
                dir,
                "meta",
                ")) STRICT",
                "))",
                "UPDATE meta SET clock_mark = 'late'",
            );
        };
        let plants: [(&str, Plant<'_>); 2] = [("negative", &negative), ("text", &text)];
        for (name, plant) in plants {
            let (dir, store) = store_with("damaged-mark", subject(1));
            drop(store);
            plant(&dir);
            let writer = SqliteStore::open(&dir, clock()).expect("open");
            assert_eq!(
                writer.commit(put(subject(2))),
                Err(CommitError::Unavailable),
                "{name}"
            );
            assert_eq!(
                fault_of(&writer),
                Some((Phase::Meta, ErrorClass::Corrupt, 0)),
                "{name}"
            );
            let reader = SqliteStore::open(&dir, clock()).expect("open");
            let read = reader.now().expect_err("a damaged mark");
            assert_eq!(read.kind(), PortErrorKind::Unavailable, "{name}");
            assert_eq!(
                fault_of(&reader),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{name}"
            );
            assert_eq!(
                reader.commit(put(subject(3))),
                Err(CommitError::Unavailable)
            );
            assert_eq!(reader.raw().last, 0, "{name}: the last reading stays");
            assert_eq!(
                reader.get(&subject(2).key()),
                Ok(None),
                "{name}: no put landed"
            );
            drop((writer, reader));
            remove(dir.parent().expect("the test's directory"));
        }
    }

    /// A record cell of another storage class, a version stored as text or a pending time stored as text, is commentlint: allow(JUDGE)
    /// damage: the read returns `Unavailable`, the fault names the read, and the next commit is refused. commentlint: allow(JUDGE)
    #[test]
    fn a_record_cell_of_another_storage_class_is_damage() {
        let pending = Record::Event(event(1, "pending"));
        let edits = [
            ("UPDATE record SET version = 'one' WHERE kind = 7", true),
            (
                "UPDATE record SET pending_since = 'late' WHERE kind = 2",
                false,
            ),
        ];
        for (edit, by_get) in edits {
            let (dir, store) = store_with("storage-class", subject(1));
            store
                .commit(put(pending.clone()))
                .expect("the pending event lands");
            drop(store);
            unstrict(
                &dir,
                "record",
                ") STRICT, WITHOUT ROWID",
                ") WITHOUT ROWID",
                edit,
            );
            let store = SqliteStore::open(&dir, clock()).expect("open");
            let read = if by_get {
                store.get(&subject(1).key()).map(|_| ())
            } else {
                let Record::Event(event) = &pending else {
                    unreachable!()
                };
                store
                    .pending_event_summary(event.delivery_id.source())
                    .map(|_| ())
            };
            assert_eq!(
                read.map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable)
            );
            assert_eq!(
                fault_of(&store),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{edit}"
            );
            assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
            drop(store);
            remove(dir.parent().expect("the test's directory"));
        }
    }

    /// An index column that disagrees with its row's body is damage: each indexed read that returns records commentlint: allow(JUDGE)
    /// checks that the decoded record holds the entry the read selected it by. commentlint: allow(JUDGE)
    #[test]
    fn an_index_column_that_disagrees_with_its_body_is_damage() {
        use tod_core::ports::record_store::PageLimit;
        let (first, second) = (event(1, "first"), event(2, "second"));
        let mut handled = event(3, "handled");
        handled.status = EventStatus::Handled;
        let owner = task(4);
        let correlation = CorrelationId::mint(at(), 5).expect("an id time inside the id range");
        let mut settled = Wait::new(
            correlation,
            owner.id,
            Trigger::CompletionEvent,
            at(),
            CancelRule::WithTask,
            scope(),
            CompartmentId::of(scope()),
            at(),
        );
        settled.state = WaitState::Completed;
        let page = PageLimit::new(8).expect("a page limit");
        let key = |record: Record| hex(&record.key().to_bytes());
        let delivery = format!(
            "UPDATE record SET delivery = x'{}' WHERE key = x'{}'",
            hex(&second.delivery_id.to_bytes()),
            key(Record::Event(first.clone()))
        );
        let pending = format!(
            "PRAGMA ignore_check_constraints = ON; UPDATE record SET pending_source = x'00', \
             pending_since = 0, pending_correlation = x'{}' WHERE key = x'{}'",
            hex(&correlation.to_bytes()),
            key(Record::Event(handled.clone()))
        );
        let open = format!(
            "UPDATE record SET open_wait_task = x'{}' WHERE kind = 4",
            hex(&owner.id.to_bytes())
        );
        type Read<'a> = &'a dyn Fn(&SqliteStore) -> Result<usize, PortErrorKind>;
        let by_delivery: Read<'_> = &|store| {
            let row = store.event_by_delivery(&second.delivery_id);
            row.map(|row| usize::from(row.is_some()))
                .map_err(|error| error.kind())
        };
        let by_correlation: Read<'_> = &|store| {
            let rows = store.pending_events_by_correlation(correlation, None, page);
            rows.map(|rows| rows.len()).map_err(|error| error.kind())
        };
        let by_task: Read<'_> = &|store| {
            let rows = store.open_waits_of_task(owner.id, None, page);
            rows.map(|rows| rows.len()).map_err(|error| error.kind())
        };
        let reads = [
            (delivery, by_delivery, 1),
            (pending, by_correlation, 0),
            (open, by_task, 0),
        ];
        for (edit, read, before) in reads {
            let dir = fresh("index-disagrees");
            let store = SqliteStore::create(&dir, clock()).expect("create");
            let records = [
                Record::Event(first.clone()),
                Record::Event(second.clone()),
                Record::Event(handled.clone()),
                Record::Task(owner.clone()),
                Record::Wait(settled.clone()),
            ];
            let all = records.into_iter().fold(Transaction::new(), |all, record| {
                all.put(record, Expect::Absent)
            });
            store.commit(all).expect("the records land");
            assert_eq!(read(&store), Ok(before), "{edit}: before");
            sql(&dir, &edit);
            assert_eq!(read(&store), Err(PortErrorKind::Unavailable), "{edit}");
            assert_eq!(
                fault_of(&store),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{edit}"
            );
            drop(store);
            remove(dir.parent().expect("the test's directory"));
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// An interrupted read returns `Unavailable` and leaves the handle usable, and a summary whose count and commentlint: allow(JUDGE)
    /// time disagree is damage. commentlint: allow(JUDGE)
    #[test]
    fn an_interrupted_read_leaves_the_handle_usable() {
        let pending = event(1, "pending");
        let source = pending.delivery_id.source().clone();
        let (dir, store) = store_with("interrupted", Record::Event(pending));
        store
            .raw()
            .connection
            .progress_handler(1, Some(|| true))
            .expect("install the progress handler");
        let read = store
            .get(&subject(1).key())
            .expect_err("an interrupted read");
        assert_eq!(read.kind(), PortErrorKind::Unavailable);
        assert_eq!(store.fault(), None, "an interrupt quarantines nothing");
        store
            .raw()
            .connection
            .progress_handler(1, None::<fn() -> bool>)
            .expect("remove the progress handler");
        assert_eq!(store.commit(put(subject(1))), Ok(()), "the handle commits");
        sql(
            &dir,
            "PRAGMA ignore_check_constraints = ON; UPDATE record SET pending_since = NULL WHERE kind = 2",
        );
        let summary = store
            .pending_event_summary(&source)
            .expect_err("a count with no time");
        assert_eq!(summary.kind(), PortErrorKind::Unavailable);
        assert_eq!(
            fault_of(&store),
            Some((Phase::Read, ErrorClass::Corrupt, 0))
        );
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }

    /// A task body whose tag is above the binary's level is `Refused` by a read, which quarantines nothing, and commentlint: allow(JUDGE)
    /// is damage to a fence, which quarantines the handle at the guard and applies nothing. commentlint: allow(JUDGE)
    #[test]
    fn a_newer_task_body_under_a_fence_is_damage() {
        let owner = task(1);
        let (dir, store) = store_with("newer-task", Record::Task(owner.clone()));
        drop(store);
        sql(
            &dir,
            "UPDATE record SET body = CAST(x'02' || substr(body, 2) AS BLOB) WHERE kind = 3",
        );
        let reader = SqliteStore::open(&dir, clock()).expect("open");
        let read = reader
            .get(&Record::Task(owner.clone()).key())
            .expect_err("a newer body");
        assert_eq!(read.kind(), PortErrorKind::Refused, "{read}");
        assert_eq!(reader.fault(), None);
        let writer = SqliteStore::open(&dir, clock()).expect("open");
        let fenced = put(subject(2)).fence(owner.id, FencingToken::INITIAL);
        assert_eq!(writer.commit(fenced), Err(CommitError::Unavailable));
        assert_eq!(
            fault_of(&writer),
            Some((Phase::Guard, ErrorClass::Corrupt, 0))
        );
        assert_eq!(
            reader.get(&subject(2).key()),
            Ok(None),
            "the commit applied nothing"
        );
        drop((reader, writer));
        remove(dir.parent().expect("the test's directory"));
    }

    /// A pending event with a correlation id stores its delivery bytes, its source's text, its `created_at` and commentlint: allow(JUDGE)
    /// the id's 16 bytes; put again as handled it keeps the delivery bytes and clears the pending columns. commentlint: allow(JUDGE)
    #[test]
    fn a_handled_event_leaves_the_pending_indexes() {
        let correlation = CorrelationId::mint(at(), 9).expect("an id time inside the id range");
        let mut pending = event(1, "correlated");
        pending.correlation_id = Some(correlation);
        let (dir, store) = store_with("pending-columns", Record::Event(pending.clone()));
        type Columns = (
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<i64>,
            Option<Vec<u8>>,
        );
        let columns = || -> Columns {
            let sql =
                "SELECT delivery, pending_source, pending_since, pending_correlation FROM record";
            connect(&dir)
                .query_row(sql, [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .expect("the event's row")
        };
        let delivery = Some(pending.delivery_id.to_bytes());
        let since = i64::try_from(pending.created_at.as_millis()).expect("a fixture time");
        let source = pending.delivery_id.source().as_str().as_bytes().to_vec();
        let set = (
            delivery.clone(),
            Some(source),
            Some(since),
            Some(correlation.to_bytes().to_vec()),
        );
        assert_eq!(columns(), set, "a pending event fills its index columns");
        let mut handled = pending;
        handled.status = EventStatus::Handled;
        let update = Transaction::new().put(Record::Event(handled), Expect::Version(1));
        store.commit(update).expect("the handled event lands");
        assert_eq!(
            columns(),
            (delivery, None, None, None),
            "a handled event keeps its delivery alone"
        );
        drop(store);
        remove(dir.parent().expect("the test's directory"));
    }

    fn listing(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("list the store directory")
            .map(|entry| {
                let entry = entry.expect("an entry");
                (
                    entry.file_name(),
                    std::fs::read(entry.path()).expect("read an entry"),
                )
            })
            .collect();
        entries.sort();
        entries
    }

    /// A form level below 1, or one of another storage class, is a malformed `meta` row, refused as `Meta` commentlint: allow(JUDGE)
    /// whatever the layout cell holds, with the store left as it was. commentlint: allow(JUDGE)
    #[test]
    fn a_form_level_below_one_or_of_another_class_is_refused() {
        let lower = |level: i64| {
            move |dir: &Path| {
                let edit = format!(
                    "PRAGMA ignore_check_constraints = ON; UPDATE meta SET form_level = {level}"
                );
                sql(dir, &edit);
            }
        };
        let text = |layout: i64| {
            move |dir: &Path| {
                let edit = format!("UPDATE meta SET form_level = 'one', layout = {layout}");
                unstrict(dir, "meta", ")) STRICT", "))", &edit);
            }
        };
        let (zero, below, text_one, text_two) = (lower(0), lower(-1), text(1), text(2));
        let plants: [Plant<'_>; 4] = [&zero, &below, &text_one, &text_two];
        for plant in plants {
            let dir = fresh("malformed-level");
            drop(SqliteStore::create(&dir, clock()).expect("create"));
            plant(&dir);
            let before = listing(&dir);
            let refused = SqliteStore::open(&dir, clock()).expect_err("a malformed level");
            assert_eq!(refused, crate::OpenError::Meta);
            let adopted = SqliteStore::from_connection(connect(&dir), clock());
            assert_eq!(
                adopted.expect_err("a malformed level"),
                crate::OpenError::Meta
            );
            assert_eq!(
                listing(&dir),
                before,
                "the refusal leaves the store as it was"
            );
            remove(dir.parent().expect("the test's directory"));
        }
    }
}
