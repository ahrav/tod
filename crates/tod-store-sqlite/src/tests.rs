use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, TransactionState};

use super::{
    ErrorClass, FILE_NAME, HostClock, OpenError, PENDING_STEPS, SqliteStore, admit, check,
    check_length, hold, layout, migrate, open_file, system_clock, transaction,
};

const SECOND_STEP: &str = "ALTER TABLE record ADD COLUMN later BLOB;
CREATE INDEX record_later ON record (later) WHERE later IS NOT NULL;";

/// The insert requires `record.later` to reach the primary-key constraint.
const FAILING_STEP: &str = "INSERT INTO record (kind, key, version, body, later)
SELECT kind, key, version, body, NULL FROM record;";

const FREEZING_STEP: &str =
    "CREATE TRIGGER meta_frozen BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT, 'frozen'); END;";

const REPEATABLE_STEP: &str = "CREATE INDEX IF NOT EXISTS record_kind ON record (kind);
CREATE TABLE IF NOT EXISTS later (id INTEGER PRIMARY KEY) STRICT;";

const THIRD_STEP: &str = "CREATE INDEX later_id ON later (id);";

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
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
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
             UPDATE meta SET clock_mark = 777, form_level = 9;",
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
    assert_eq!((user_version, meta), (2, (1, 2, 9, MARK)));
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
            code: rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY,
        }
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(before.2, (1, 1, 9, MARK));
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

/// A refused `open` relies on the `open_file` default of `synchronous=FULL` for its close checkpoint on a WAL
/// store.
#[test]
fn open_file_reads_the_engine_default_synchronous_full_on_a_wal_store() {
    let dir = fresh("default-synchronous");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = open_file(&dir.join(FILE_NAME)).expect("reopen the store file");
    let synchronous = || -> i64 {
        connection
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .expect("read synchronous")
    };
    assert_eq!(synchronous(), 2, "the first read of the setting");
    let mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode");
    assert_eq!(mode, "wal");
    assert_eq!(
        synchronous(),
        2,
        "the setting after the journal mode reads wal"
    );
    drop(connection);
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
    for (code, text) in [
        (517, "a step failed: busy error, code 517"),
        (13, "a step failed: full error, code 13"),
        (3338, "a step failed: I/O error, code 3338"),
        (2067, "a step failed: other error, code 2067"),
    ] {
        assert_eq!(engine(code).to_string(), text);
    }
    assert_eq!(
        engine(267).to_string(),
        "the store file is damaged or is no database (extended code 267)"
    );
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
    let steps = [layout::STEPS[0], SECOND_STEP];
    for (name, change) in [
        ("refused-pending", "DROP INDEX record_delivery"),
        (
            "refused-pending-taken-name",
            "CREATE INDEX record_later ON record (kind)",
        ),
    ] {
        let (dir, held) = store_with_rows(name);
        connect(&dir)
            .execute_batch(change)
            .expect("change the schema");
        let before = state(&connect(&dir));
        let assert_unchanged = || {
            let connection = connect(&dir);
            assert_eq!(state(&connection), before, "{change}");
            assert_eq!(rows(&connection), held, "{change}");
        };
        assert_eq!(
            SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a changed schema"),
            OpenError::Schema,
            "{change}"
        );
        assert_unchanged();
        assert_eq!(
            migrate(&connect(&dir), &steps, &dir.join(FILE_NAME)),
            Err(OpenError::Schema),
            "{change}: the checks under the write lock refuse the store before a step runs"
        );
        assert_unchanged();
        remove(dir.parent().expect("the test's directory"));
    }
}

#[test]
fn migrate_judges_the_store_under_the_write_lock() {
    let (dir, _) = store_with_rows("recheck");
    let three = [layout::STEPS[0], REPEATABLE_STEP, THIRD_STEP];
    let two = [layout::STEPS[0], REPEATABLE_STEP];
    drop(SqliteStore::with_steps(connect(&dir), clock(), &three).expect("move to layout 3"));
    let stale = connect(&dir);
    let writer = connect(&dir);
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    stale
        .busy_timeout(std::time::Duration::from_millis(1))
        .expect("set a short timeout");
    assert_eq!(
        migrate(&stale, &two, &dir.join(FILE_NAME)),
        Err(OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Busy,
            code: 5,
        }),
        "migrate waits for the write lock before it judges the store"
    );
    writer.execute_batch("ROLLBACK").expect("free the lock");
    assert_eq!(
        migrate(&stale, &two, &dir.join(FILE_NAME)),
        Err(OpenError::NewerLayout { found: 3, known: 2 })
    );
    assert!(stale.is_autocommit());
    let moved = state(&connect(&dir));
    assert_eq!((moved.1, moved.2), (3, (1, 3, 9, MARK)));
    let data_version = || -> i64 {
        writer
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .expect("read the data version")
    };
    let unchanged = data_version();
    assert_eq!(migrate(&stale, &three, &dir.join(FILE_NAME)), Ok(()));
    assert_eq!(
        data_version(),
        unchanged,
        "a migration with nothing pending commits no write"
    );
    assert_eq!(state(&connect(&dir)), moved);
    stale
        .execute_batch("UPDATE meta SET clock_mark = clock_mark + 1")
        .expect("commit a write");
    assert_ne!(
        data_version(),
        unchanged,
        "the data version follows another connection's commit"
    );
    drop((stale, writer));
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
        |guard| check(guard, layout::STEPS, &dir.join(FILE_NAME)),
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

/// A store file's name of 252 bytes stays within the filesystem's bound of 255, and its log's name exceeds it.
#[test]
fn a_log_whose_metadata_cannot_be_read_fails_the_length_check() {
    let dir = fresh("long-log-name");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = dir.join("s".repeat(252));
    fs::hard_link(dir.join(FILE_NAME), &main).expect("link the store file under a long name");
    let code = fs::symlink_metadata(super::sidecar(&main, "-wal"))
        .expect_err("a log name past the bound")
        .raw_os_error()
        .expect("an operating system error");
    let connection = connect(&dir);
    assert_eq!(
        check_length(&connection, &main),
        Err(OpenError::Failed {
            step: "check the store file's length",
            class: ErrorClass::Io,
            code,
        })
    );
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn attachment_lookup_error_is_not_an_absent_database() {
    let err = String::from_utf8(vec![255]).unwrap_err().utf8_error();
    assert_eq!(
        super::check_attachment(Err(err.into())),
        Err(OpenError::setting("check for attached databases"))
    );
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
        // Each case starts with the close checkpoint on, as a caller's connection has it, and takes the hold
        // that `from_connection` sets before `admit`.
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)
            .expect("turn the close checkpoint on");
        assert!(!hold(&connection).expect("hold the log"), "{sql}");
        let mut full = false;
        let refusal = admit(&connection, &mut full).expect_err("an active statement");
        assert_eq!(refusal, OpenError::InTransaction, "{sql}");
        assert!(
            !full,
            "{sql}: no FULL readback after a rollback that left the statement active"
        );
        assert!(
            refusal.to_string().contains("active statement"),
            "{refusal}"
        );
        let kept = connection.db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE);
        assert!(
            kept.expect("read the close checkpoint setting"),
            "{sql}: the refusal runs no statement after the rollback and keeps the close checkpoint off"
        );
    }
    assert!(admit(&connection, &mut false).is_ok());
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
    let mut full = false;
    assert_eq!(admit(&connection, &mut full), Err(OpenError::InTransaction));
    assert!(full, "FULL reads back after a rollback that took effect");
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
        let connection = connect(&dir);
        assert_eq!(state(&connection), before);
        assert_eq!(rows(&connection), held);
    }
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
        migrate(&connection, &steps, &dir.join(FILE_NAME)),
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

#[test]
fn create_returns_a_handle_with_the_engine_settings() {
    let dir = fresh("created-settings");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let inner = store.inner.lock().expect("lock");
    let read = |pragma: &str| -> i64 {
        inner
            .connection
            .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .expect("read the setting")
    };
    assert_eq!((read("synchronous"), read("busy_timeout")), (2, 5000));
    let mode: String = inner
        .connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode");
    assert_eq!(mode, "wal");
    drop(inner);
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn two_connections_of_open_file_write_and_read_side_by_side() {
    let dir = fresh("private-cache");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    let writer = open_file(&path).expect("open a writer");
    let reader = open_file(&path).expect("open a reader");
    let mark = || -> rusqlite::Result<i64> {
        reader.query_row("SELECT clock_mark FROM meta", [], |row| row.get(0))
    };
    writer
        .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 5;")
        .expect("stage a write");
    assert_eq!(
        mark(),
        Ok(0),
        "a reader beside a writer reads the committed row"
    );
    writer.execute_batch("COMMIT").expect("commit");
    assert_eq!(mark(), Ok(5));
    drop((writer, reader));
    remove(dir.parent().expect("the test's directory"));
}

fn store_and_log(dir: &std::path::Path) -> (Vec<u8>, Vec<u8>) {
    let log = match fs::read(dir.join(format!("{FILE_NAME}-wal"))) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("read the log: {error}"),
    };
    (
        fs::read(dir.join(FILE_NAME)).expect("read the store file"),
        log,
    )
}

#[test]
fn a_refused_migration_beside_a_log_keeps_the_store_file_and_the_log() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let failed = |code| OpenError::Failed {
        step: PENDING_STEPS,
        class: ErrorClass::Other,
        code,
    };
    let cases = [
        (
            "failing-step-log",
            vec![layout::STEPS[0], SECOND_STEP, FAILING_STEP],
            false,
            failed(rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY),
        ),
        (
            "freezing-step-log",
            vec![layout::STEPS[0], SECOND_STEP, FREEZING_STEP],
            false,
            failed(1811),
        ),
        (
            "ignored-marker-log",
            vec![layout::STEPS[0], IGNORING_STEP],
            false,
            OpenError::Meta,
        ),
        (
            "refused-commit-log",
            vec![layout::STEPS[0], DEFERRED_VIOLATION],
            true,
            failed(787),
        ),
    ];
    for (name, steps, foreign_keys, expected) in cases {
        let (dir, _) = store_with_rows(name);
        let writer = connect(&dir);
        writer
            .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        writer
            .execute_batch("UPDATE record SET version = version + 1 WHERE kind = 1")
            .expect("commit a frame");
        drop(writer);
        let before = store_and_log(&dir);
        assert!(!before.1.is_empty(), "{name}: the log holds the commit");
        let connection = connect(&dir);
        if foreign_keys {
            connection
                .execute_batch("PRAGMA foreign_keys = ON")
                .expect("turn on foreign keys");
        }
        assert_eq!(
            SqliteStore::with_steps(connection, clock(), &steps).expect_err(name),
            expected,
            "{name}"
        );
        assert!(store_and_log(&dir) == before, "{name}: the files changed");
        remove(dir.parent().expect("the test's directory"));
    }
}
