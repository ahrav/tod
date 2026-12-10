use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags};

use super::{ErrorClass, FILE_NAME, HostClock, OpenError, SqliteStore, layout, system_clock};

const SECOND_STEP: &str = "ALTER TABLE record ADD COLUMN later BLOB;
CREATE INDEX record_later ON record (later) WHERE later IS NOT NULL;";

/// SQLite rejects `FAILING_STEP` when the `meta` table already exists.
const FAILING_STEP: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY) STRICT;";

fn fresh(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tod-store-sqlite-unit"
    ))
    .join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove an earlier run's directory");
    }
    fs::create_dir_all(&dir).expect("make the test's directory");
    dir.join("store")
}

fn remove(dir: &std::path::Path) {
    fs::remove_dir_all(dir).expect("remove the test's directory");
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
        layout::schema_rows(connection).expect("schema"),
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
               (1, x'01', 1, x'aa'), (2, x'0203', 4, x'bbcc'), (11, x'ff', 9, x'');",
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
    assert_eq!((user_version, meta), (2, (1, 2, 1, 0)));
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
    assert!(matches!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps),
        Err(OpenError::Failed {
            step: "run the pending layout steps",
            ..
        })
    ));
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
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
        .execute_batch("PRAGMA synchronous = OFF")
        .expect("lower synchronous");
    let store = SqliteStore::from_connection(connection, clock()).expect("from_connection");
    let inner = store.inner.lock().expect("lock");
    let level: i64 = inner
        .connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read synchronous");
    assert_eq!(level, 2);
    drop(inner);
    drop(store);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn open_sets_the_busy_timeout_and_from_connection_keeps_it() {
    let dir = fresh("busy");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let timeout = |store: &SqliteStore| -> i64 {
        let inner = store.inner.lock().expect("lock");
        inner
            .connection
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .expect("read busy_timeout")
    };
    let opened = SqliteStore::open(&dir, clock()).expect("open");
    assert_eq!(timeout(&opened), 5000);
    let connection = connect(&dir);
    connection
        .busy_timeout(std::time::Duration::from_millis(30))
        .expect("set a short timeout");
    let handed = SqliteStore::from_connection(connection, clock()).expect("from_connection");
    assert_eq!(timeout(&handed), 30);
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
}
