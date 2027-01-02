use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, TransactionState};

use super::{
    ErrorClass, FILE_NAME, HostClock, OpenError, PENDING_STEPS, Phase, SqliteStore, admit, check,
    check_length, hold, layout, migrate, open_file, system_clock, transaction,
};

const SECOND_STEP: &str = "ALTER TABLE record ADD COLUMN later BLOB;
CREATE INDEX record_later ON record (later) WHERE later IS NOT NULL;";

/// The insert requires `record.later` to reach the primary-key constraint.
const FAILING_STEP: &str = "INSERT INTO record (kind, key, version, body, later)
SELECT kind, key, version, body, NULL FROM record;";

/// SQLite rejects `TAKEN_NAME_STEP` when the `meta` table already exists.
const TAKEN_NAME_STEP: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY) STRICT;";

const FREEZING_STEP: &str =
    "CREATE TRIGGER meta_frozen BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT, 'frozen'); END;";

const REPEATABLE_STEP: &str = "CREATE INDEX IF NOT EXISTS record_kind ON record (kind);
CREATE TABLE IF NOT EXISTS later (id INTEGER PRIMARY KEY) STRICT;";

const THIRD_STEP: &str = "CREATE INDEX later_id ON later (id);";

const IGNORING_STEP: &str =
    "CREATE TRIGGER meta_kept BEFORE UPDATE ON meta BEGIN SELECT RAISE(IGNORE); END;";

const LEVEL_KEEPING_STEP: &str =
    "CREATE TRIGGER meta_level_kept BEFORE UPDATE OF form_level ON meta
WHEN NEW.form_level > OLD.form_level BEGIN SELECT RAISE(IGNORE); END;";

const LEVEL_REFUSING_STEP: &str =
    "CREATE TRIGGER meta_level_refused BEFORE UPDATE OF form_level ON meta
WHEN NEW.form_level > OLD.form_level BEGIN SELECT RAISE(ABORT, 'the level stays'); END;";

const DEFERRED_VIOLATION: &str = "CREATE TABLE parent (id INTEGER PRIMARY KEY) STRICT;
CREATE TABLE child (parent INTEGER REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED) STRICT;
INSERT INTO child SELECT kind FROM record;";

const MARK: i64 = 777;

/// The binary's layout steps followed by `later`, each a test-only step.
fn after_steps(later: &[&'static str]) -> Vec<&'static str> {
    [layout::STEPS, later].concat()
}

mod cells;
type Form = SqliteStore;
/// `held` stands here with `Form` as `SqliteStore` and in `sole` as `Store<Sole>`; the cases inside `shared_form` run here.
macro_rules! shared_form {
    ($($case:item)*) => { $($case)* };
}
mod held;
mod held_log;
#[path = "../tests/scratch/mod.rs"]
mod scratch;
mod sole;
mod trees;

/// The cases that `fresh` started and `remove` has yet to end, each under the store directory `fresh` returned.
static CASES: std::sync::Mutex<Vec<(PathBuf, scratch::Scratch)>> =
    std::sync::Mutex::new(Vec::new());

/// The unit tests' directory, under which each case makes its own.
fn unit_parent() -> PathBuf {
    let parent = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tod-store-sqlite-unit"
    ));
    fs::create_dir_all(&parent).expect("make the unit tests' directory");
    parent
}

/// Each case's own directory holds one store directory, `store`, which `remove` takes.
fn fresh(name: &(impl AsRef<std::ffi::OsStr> + ?Sized)) -> PathBuf {
    let mut case = scratch::Scratch::new(&unit_parent(), name);
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let store = case.store("store");
    cases().push((store.clone(), case));
    store
}

fn cases() -> std::sync::MutexGuard<'static, Vec<(PathBuf, scratch::Scratch)>> {
    CASES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ends the case that `fresh` started for `store`: its teardown unlinks the store's files by name and removes
/// `store` and the case's directory, each empty.
fn remove(store: &std::path::Path) {
    let case = {
        let mut cases = cases();
        let at = cases
            .iter()
            .position(|(started, _)| started == store)
            .expect("a case that fresh started");
        cases.swap_remove(at).1
    };
    case.remove();
}

fn live(inner: &super::Inner) -> &Connection {
    inner.connection.as_ref().expect("a live connection")
}

fn at(main: &std::path::Path) -> super::At<'_> {
    super::At { main, mark: None }
}

fn clock() -> HostClock {
    Arc::new(system_clock)
}

type Made = (PathBuf, PathBuf, (u64, u64));

/// Each `MADE` entry stores `dir` as supplied, `FILE_NAME` under the canonicalized `dir`, and the device and
/// inode of that file.
static MADE: std::sync::Mutex<Vec<Made>> = std::sync::Mutex::new(Vec::new());

fn identity(path: &std::path::Path) -> (u64, u64) {
    let found = fs::symlink_metadata(path).expect("read the store file's metadata");
    (found.dev(), found.ino())
}

thread_local! {
    pub(super) static INDEX_REPAIR_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn record_file(dir: &std::path::Path, path: PathBuf, file: fs::Metadata) {
    MADE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((dir.to_owned(), path, (file.dev(), file.ino())));
}

fn connect(dir: &std::path::Path) -> Connection {
    let recorded = MADE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .rev()
        .find(|(named, ..)| named == dir)
        .map(|(_, path, found)| (path.clone(), *found));
    let (path, found) = recorded.expect("a recorded store file");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = Connection::open_with_flags(&path, flags).expect("open the store file");
    assert_eq!(
        identity(&path),
        found,
        "the store file's name holds the file the case made"
    );
    connection
}

/// `held_briefly` acquires the write lock before returning, so a writer on another connection meets a held lock
/// until the worker rolls back after sleeping for at least 100 ms.
fn held_briefly(dir: &std::path::Path) -> std::thread::JoinHandle<()> {
    let holder = connect(dir);
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("take the write lock");
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        holder
            .execute_batch("ROLLBACK")
            .expect("give the write lock back");
    })
}

fn set_wait(store: &SqliteStore, wait: std::time::Duration) {
    let mut inner = store.raw();
    inner.wait = Some(wait);
    let connection = inner.connection.as_mut().expect("a live connection");
    super::store::poll(connection, wait).expect("install the handler");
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
    live(&inner)
        .execute_batch(
            "INSERT INTO record (kind, key, version, body) VALUES
               (1, x'01', 1, x'aa'), (2, x'0203', 4, x'bbcc'), (11, x'ff', 9, x'');
             UPDATE meta SET clock_mark = 777;",
        )
        .expect("insert rows");
    let held = rows(live(&inner));
    drop(inner);
    drop(store);
    (dir, held)
}

#[test]
fn a_second_step_moves_a_store_that_holds_rows() {
    let (dir, held) = store_with_rows("second-step");
    let steps = after_steps(&[SECOND_STEP]);
    let store = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("move to layout 5");
    let inner = store.inner.lock().expect("lock");
    assert_eq!(rows(live(&inner)), held, "bodies and versions stay");
    let (schema, user_version, meta) = state(live(&inner));
    assert_eq!((user_version, meta), (5, (1, 5, 3, MARK)));
    assert_eq!(schema, layout::scratch_rows(&steps).expect("scratch"));
    drop(inner);
    drop(store);

    let again = SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("reopen at 4");
    drop(again);
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("the shorter step list"),
        OpenError::NewerLayout { found: 5, known: 4 }
    );
    remove(&dir);
}

/// A store of layout 1 that holds a record is refused for the least populated layout, 2, also where the step list
/// runs to layout 5, and the refusal leaves the store unchanged.
#[test]
fn a_populated_store_of_layout_1_is_refused_below_a_longer_step_list() {
    use std::os::unix::fs::DirBuilderExt;

    let dir = fresh("populated-three-steps");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("make the store directory");
    let file = dir.join(FILE_NAME);
    let connection = Connection::open(&file).expect("create the store file");
    record_file(
        &dir,
        fs::canonicalize(&file).expect("resolve the store file"),
        fs::symlink_metadata(&file).expect("stat the store file"),
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("set 0600");
    connection
        .execute_batch("PRAGMA journal_mode = WAL")
        .expect("switch to the log");
    let first = transaction(
        &connection,
        TransactionBehavior::Immediate,
        "layout 1",
        |guard| layout::apply(guard, &layout::STEPS[..1], 0).map_err(OpenError::engine("layout 1")),
    );
    first.expect("write layout 1");
    connection
        .execute_batch("INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, x'aa')")
        .expect("write a record at layout 1");
    drop(connection);
    let before = (state(&connect(&dir)), rows(&connect(&dir)));
    assert_eq!((before.0).1, 1, "the store stands at layout 1");
    let bytes = |name: &str| match fs::read(dir.join(name)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read {name}: {error}"),
    };
    let files = (bytes(FILE_NAME), bytes(&format!("{FILE_NAME}-wal")));
    let steps = after_steps(&[SECOND_STEP]);
    assert_eq!(steps.len(), 5);
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a populated store"),
        OpenError::PopulatedOlderLayout { found: 1, least: 2 }
    );
    assert_eq!(
        (bytes(FILE_NAME), bytes(&format!("{FILE_NAME}-wal"))),
        files,
        "the store file and its log keep their bytes"
    );
    assert_eq!((state(&connect(&dir)), rows(&connect(&dir))), before);
    remove(&dir);
}

#[test]
fn a_failing_last_step_leaves_the_store_as_it_was() {
    let (dir, held) = store_with_rows("failing-step");
    let before = state(&connect(&dir));
    let steps = after_steps(&[SECOND_STEP, TAKEN_NAME_STEP]);
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a failing step"),
        OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Other,
            code: 1,
        }
    );
    let steps = after_steps(&[SECOND_STEP, FAILING_STEP]);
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
    assert_eq!(before.2, (1, 4, 3, MARK));
    assert_eq!(rows(&connection), held);
    drop(connection);
    SqliteStore::open(&dir, clock()).expect("the store still opens at layout 4");
    remove(&dir);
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
        live(&inner)
            .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .expect("read the setting")
    };
    assert_eq!((read("synchronous"), read("read_uncommitted")), (2, 0));
    drop(inner);
    drop(store);
    remove(&dir);
}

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
    // The read of a store table loads the schema and opens the log, where the engine applies its default for a
    // write-ahead-log pager (`SQLITE_DEFAULT_WAL_SYNCHRONOUS`).
    let mark: i64 = connection
        .query_row("SELECT clock_mark FROM main.meta", [], |row| row.get(0))
        .expect("read the meta row");
    assert_eq!(mark, 0);
    assert!(
        dir.join(format!("{FILE_NAME}-wal"))
            .try_exists()
            .expect("check for the log"),
        "the read opened the log"
    );
    assert_eq!(
        synchronous(),
        2,
        "the setting after the schema loads on the write-ahead-log store"
    );
    drop(connection);
    remove(&dir);
}

/// The bundled engine compiles `FULL` (2) as two defaults: the ordinary default, which a rollback-journal
/// pager runs at, and the write-ahead-log default, which the engine applies when it opens a store's log.
#[test]
fn the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default() {
    let options: Vec<String> = Connection::open_in_memory()
        .and_then(|connection| {
            let mut statement = connection.prepare("PRAGMA compile_options")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()
        })
        .expect("read the compile options");
    for define in ["DEFAULT_SYNCHRONOUS=2", "DEFAULT_WAL_SYNCHRONOUS=2"] {
        assert!(
            options.iter().any(|option| option == define),
            "{define} in {options:?}"
        );
    }
    assert!(
        !options.iter().any(|option| option == "NO_SYNC"),
        "the linked engine compiles its syncs in: NO_SYNC absent from {options:?}"
    );
    let dir = fresh("ordinary-synchronous");
    fs::create_dir(&dir).expect("make the store directory");
    let path = dir.join(FILE_NAME);
    Connection::open(&path)
        .and_then(|maker| {
            maker.execute_batch("CREATE TABLE one (id INTEGER PRIMARY KEY)")?;
            maker.close().map_err(|(_, error)| error)
        })
        .expect("make a rollback-journal file");
    let connection = open_file(&path).expect("reopen the file");
    let read = |sql: &str| -> String {
        connection
            .query_row(sql, [], |row| row.get::<_, rusqlite::types::Value>(0))
            .map(|value| format!("{value:?}"))
            .expect("read a setting")
    };
    assert_eq!(read("SELECT count(*) FROM sqlite_schema"), "Integer(1)");
    assert_eq!(read("PRAGMA journal_mode"), "Text(\"delete\")");
    assert_eq!(
        read("PRAGMA synchronous"),
        "Integer(2)",
        "a rollback-journal pager with no statement that sets the level"
    );
    drop(connection);
    remove(&dir);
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
            live(&inner)
                .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
                .expect("read the setting")
        })
    };
    let opened = SqliteStore::open(&dir, clock()).expect("open");
    assert_eq!(
        opened.raw().wait,
        Some(std::time::Duration::from_millis(5_000)),
        "the returned handle's wait, where its busy timeout read 5000"
    );
    assert_eq!(
        settings(&opened)[0],
        0,
        "the returned handle's busy timeout reads 0 under the handler"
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
    assert_eq!(handed.raw().wait, None, "the adopted handle's wait");
    drop((opened, handed));
    remove(&dir);
}

#[test]
fn each_handles_log_has_no_size_limit_as_the_tail_read_of_read_pair_takes_it() {
    let dir = fresh("log-size-limit");
    let created = SqliteStore::create(&dir, clock()).expect("create");
    let opened = SqliteStore::open(&dir, clock()).expect("open");
    let adopted = SqliteStore::from_connection(connect(&dir), clock()).expect("from_connection");
    for (store, made) in [(&created, "create"), (&opened, "open"), (&adopted, "adopt")] {
        let limit: i64 = live(&store.inner.lock().expect("lock"))
            .query_row("PRAGMA journal_size_limit", [], |row| row.get(0))
            .expect("read the limit");
        assert_eq!(
            limit, -1,
            "{made}: under a limit the `tail` read of `read_pair` can refuse a sound store"
        );
    }
    drop((created, opened, adopted));
    remove(&dir);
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
    for (code, class) in [
        (28, ErrorClass::Full),
        #[cfg(target_os = "linux")]
        (122, ErrorClass::Full),
        (2, ErrorClass::Io),
    ] {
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
    let steps = after_steps(&[SECOND_STEP, FREEZING_STEP]);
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
    remove(&dir);
}

#[test]
fn a_refused_store_with_a_pending_step_stays_unmoved() {
    let steps = after_steps(&[SECOND_STEP]);
    // The same steps move the unchanged store, so each refusal below comes from its schema change.
    let (control, _) = store_with_rows("refused-pending-control");
    drop(SqliteStore::with_steps(connect(&control), clock(), &steps).expect("move to layout 5"));
    remove(&control);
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
        remove(&dir);
    }
}

#[test]
fn migrate_judges_the_store_under_the_write_lock() {
    let (dir, _) = store_with_rows("recheck");
    let three = after_steps(&[REPEATABLE_STEP, THIRD_STEP]);
    let two = after_steps(&[REPEATABLE_STEP]);
    drop(SqliteStore::with_steps(connect(&dir), clock(), &three).expect("move to layout 6"));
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
        Err(OpenError::NewerLayout { found: 6, known: 5 })
    );
    assert!(stale.is_autocommit());
    let moved = state(&connect(&dir));
    assert_eq!((moved.1, moved.2), (6, (1, 6, 3, MARK)));
    let data_version = || -> i64 {
        writer
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .expect("read the data version")
    };
    let unchanged = data_version();
    let found =
        migrate(&stale, &three, &dir.join(FILE_NAME)).map(|(meta, _)| (meta.layout, meta.level));
    assert_eq!(
        found,
        Ok((6, 3)),
        "the store already at layout 6 needs no step"
    );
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
    stale
        .execute_batch("UPDATE meta SET form_level = 1")
        .expect("lower the form level");
    let lowered = data_version();
    let raised =
        migrate(&stale, &three, &dir.join(FILE_NAME)).map(|(meta, _)| (meta.layout, meta.level));
    assert_eq!(
        raised,
        Ok((6, 3)),
        "a store lowered to level 1 with no pending step is raised"
    );
    assert_eq!(state(&connect(&dir)).2, (1, 6, 3, MARK + 1));
    assert_ne!(data_version(), lowered, "the raise commits");
    drop((stale, writer));
    remove(&dir);
}

#[test]
fn the_raise_runs_inside_the_migration_s_write_transaction() {
    let dir = fresh("raise-in-the-migration");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    connect(&dir)
        .execute_batch("UPDATE meta SET form_level = 1")
        .expect("lower the form level");
    let mut connection = connect(&dir);
    let statements = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let traced = Arc::clone(&statements);
    connection
        .trace_v2(
            rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
            Some(move |event: rusqlite::trace::TraceEvent<'_>| {
                if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                    traced
                        .lock()
                        .expect("the trace")
                        .push(sql.trim().to_owned());
                }
            }),
        )
        .expect("install the trace");
    let store = SqliteStore::from_connection(connection, clock()).expect("the raised handle");
    let seen = statements.lock().expect("the trace").clone();
    assert!(
        raise_in_one_transaction(&seen),
        "one raise, with the meta row read before and after it, stands in one write transaction: {seen:#?}"
    );
    let planted = [
        "BEGIN IMMEDIATE",
        "SELECT layout, form_level FROM main.meta WHERE id = 1",
        "ROLLBACK;",
        layout::RAISE,
        "/* again */ BEGIN;",
        "SELECT layout, form_level FROM main.meta WHERE id = 1",
        "COMMIT",
    ]
    .map(String::from);
    assert!(
        !raise_in_one_transaction(&planted),
        "a raise between a rollback and a second begin stands outside the checked transaction"
    );
    drop(store);
    assert_eq!(state(&connect(&dir)).2.2, 3, "the store stands raised");
    remove(&dir);
}

fn leading_keyword(sql: &str) -> String {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        if let Some(line) = rest.strip_prefix("--") {
            rest = line.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block.split_once("*/").map_or("", |(_, after)| after);
        } else {
            break;
        }
    }
    rest.chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_uppercase()
}

fn raise_in_one_transaction(seen: &[String]) -> bool {
    let raises: Vec<usize> = (0..seen.len())
        .filter(|&at| seen[at].starts_with("UPDATE main.meta SET form_level"))
        .collect();
    let [raise] = raises[..] else {
        return false;
    };
    let Some(begin) = seen[..raise]
        .iter()
        .rposition(|sql| sql == "BEGIN IMMEDIATE")
    else {
        return false;
    };
    let Some(after) = seen[raise..]
        .iter()
        .position(|sql| leading_keyword(sql) == "COMMIT")
    else {
        return false;
    };
    let commit = raise + after;
    let reads_meta = |sql: &String| sql.contains("FROM main.meta");
    let controls = |sql: &String| {
        ["BEGIN", "COMMIT", "END", "ROLLBACK", "SAVEPOINT", "RELEASE"]
            .contains(&leading_keyword(sql).as_str())
    };
    !seen[begin + 1..commit].iter().any(controls)
        && seen[begin..raise].iter().any(reads_meta)
        && seen[raise..commit].iter().any(reads_meta)
}

#[test]
fn a_raise_that_leaves_the_level_below_this_binary_s_is_refused() {
    let (dir, held) = store_with_rows("level-kept");
    let steps = after_steps(&[LEVEL_KEEPING_STEP]);
    drop(SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("move to layout 5"));
    connect(&dir)
        .execute_batch("UPDATE meta SET form_level = 1")
        .expect("lower the form level");
    let before = state(&connect(&dir));
    assert_eq!(before.2, (1, 5, 1, MARK));
    let ignored = connect(&dir)
        .execute(layout::RAISE, [layout::FORM_LEVEL])
        .expect("an ignored raise");
    assert_eq!(ignored, 0, "the step's trigger keeps the level");
    assert_eq!(state(&connect(&dir)), before);
    let connection = connect(&dir);
    assert_eq!(
        migrate(&connection, &steps, &dir.join(FILE_NAME)),
        Err(OpenError::setting(PENDING_STEPS)),
        "the last check refuses a store left below this binary's level"
    );
    assert!(connection.is_autocommit());
    drop(connection);
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a kept level"),
        OpenError::setting(PENDING_STEPS)
    );
    let peer = connect(&dir);
    assert_eq!(state(&peer), before);
    assert_eq!(rows(&peer), held);
    drop(peer);
    remove(&dir);
}

#[test]
fn a_raise_that_the_engine_refuses_fails_at_the_pending_steps() {
    let (dir, held) = store_with_rows("level-refused");
    let steps = after_steps(&[LEVEL_REFUSING_STEP]);
    drop(SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("move to layout 5"));
    connect(&dir)
        .execute_batch("UPDATE meta SET form_level = 1")
        .expect("lower the form level");
    let before = state(&connect(&dir));
    assert_eq!(before.2, (1, 5, 1, MARK));
    let refused = OpenError::Failed {
        step: PENDING_STEPS,
        class: ErrorClass::Other,
        code: rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER,
    };
    let connection = connect(&dir);
    assert_eq!(
        migrate(&connection, &steps, &dir.join(FILE_NAME)),
        Err(refused.clone()),
        "the raise's own engine error carries the step text"
    );
    assert!(connection.is_autocommit());
    drop(connection);
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("a refused raise"),
        refused
    );
    let peer = connect(&dir);
    assert_eq!(state(&peer), before);
    assert_eq!(rows(&peer), held);
    drop(peer);
    remove(&dir);
}

#[test]
fn an_adopted_store_with_a_chunk_size_is_raised_to_whole_pages() {
    for close_checkpoint in [false, true] {
        let dir = fresh(&format!("chunked-raise-{close_checkpoint}"));
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        connect(&dir)
            .execute_batch("UPDATE meta SET form_level = 1")
            .expect("lower the form level");
        let connection = connect(&dir);
        let page: i64 = connection
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .expect("read the page size");
        let mut chunk = i32::try_from(page).expect("a page size fits an i32") + 1;
        connection
            .file_control(
                Some(rusqlite::MAIN_DB),
                rusqlite::FileControl::ChunkSize(&mut chunk),
            )
            .expect("set a chunk size");
        connection
            .execute_batch("PRAGMA wal_autocheckpoint = 1")
            .expect("checkpoint at every frame");
        connection
            .set_db_config(
                DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
                !close_checkpoint,
            )
            .expect("set the close checkpoint");
        let store = SqliteStore::from_connection(connection, clock()).expect("the raised handle");
        assert_eq!(
            state(&connect(&dir)).2.2,
            3,
            "close checkpoint {close_checkpoint}: the adoption leaves the file at level 3"
        );
        drop(store);
        let len = fs::metadata(dir.join(FILE_NAME))
            .expect("read the main file's length")
            .len();
        assert_eq!(
            len % u64::try_from(page).expect("a positive page size"),
            0,
            "close checkpoint {close_checkpoint}: the main file holds whole pages"
        );
        drop(SqliteStore::open(&dir, clock()).expect("a plain open"));
        assert_eq!(state(&connect(&dir)).2.2, 3, "the store stands raised");
        remove(&dir);
    }
}

/// The schema check reads one row past the layout's count: a view sorts after every object of the layout, so it
/// is the first row past that count, and the store is refused as `Schema`.
#[test]
fn the_schema_check_sees_one_object_past_the_layout() {
    let dir = fresh("one-object-past");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let expected = layout::scratch_rows(layout::STEPS).expect("the layout's rows");
    let connection = connect(&dir);
    assert_eq!(layout::holds(&connection, &expected), Ok(true));
    connection
        .execute_batch("CREATE VIEW zz_last AS SELECT 1")
        .expect("add a view");
    assert_eq!(layout::holds(&connection, &expected), Ok(false));
    drop(connection);
    assert_eq!(
        SqliteStore::open(&dir, clock()).map(drop),
        Err(OpenError::Schema)
    );
    remove(&dir);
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
    remove(&dir);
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
    fs::remove_file(&main).expect("remove the long name");
    remove(&dir);
}

/// With no log, `check_length` reads `PRAGMA main.page_count`, which the engine refuses with code 11 on a store
/// file one page short. `check_length` propagates that error before comparing file lengths.
#[test]
fn a_store_file_one_page_short_beside_no_log_fails_the_length_check() {
    const PAGE: u64 = 4_096;
    let dir = fresh("one-page-short");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = dir.join(FILE_NAME);
    assert!(
        !super::sidecar(&main, "-wal").exists(),
        "a dropped store leaves no log"
    );
    let length = fs::symlink_metadata(&main)
        .expect("read the store file")
        .len();
    assert!(length >= 2 * PAGE, "the store file holds two pages or more");
    assert_eq!(length % PAGE, 0, "the store file holds whole pages");
    let header = fs::read(&main).expect("read the store file's header");
    assert_eq!(
        u64::from(u16::from_be_bytes([header[16], header[17]])),
        PAGE,
        "the store file's header gives pages of 4,096 bytes"
    );
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&main)
        .expect("open the store file");
    file.set_len(length - PAGE).expect("cut one page");
    drop(file);
    let connection = connect(&dir);
    assert_eq!(
        check_length(&connection, &main),
        Err(OpenError::Damaged { code: 11 }),
        "a store file one page short beside no log is damaged"
    );
    drop(connection);
    remove(&dir);
}

#[test]
fn a_journal_whose_metadata_cannot_be_read_fails_the_preflight() {
    let dir = fresh("long-journal-name");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = dir.join("s".repeat(252));
    fs::copy(dir.join(FILE_NAME), &main).expect("copy the store file under a long name");
    let code = fs::symlink_metadata(super::sidecar(&main, "-journal"))
        .expect_err("a journal name past the bound")
        .raw_os_error()
        .expect("an operating system error");
    assert_eq!(
        super::preflight(&main),
        Err(OpenError::Failed {
            step: "refuse a rollback journal beside the store file",
            class: ErrorClass::Io,
            code,
        })
    );
    fs::remove_file(&main).expect("remove the long name");
    remove(&dir);
}

#[test]
fn a_log_whose_metadata_cannot_be_read_fails_the_preflight() {
    let dir = fresh("unread-log");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let main = dir.join(FILE_NAME);
    let answer = super::preflight_by(&main, |log| {
        assert_eq!(log, super::sidecar(&main, "-wal"), "the log's name");
        Err(std::io::Error::from_raw_os_error(5))
    });
    assert_eq!(
        answer,
        Err(OpenError::Failed {
            step: "check the log's length",
            class: ErrorClass::Io,
            code: 5,
        })
    );
    remove(&dir);
}

#[test]
fn time_remains_below_the_wait_and_none_at_it_or_past_it() {
    use super::store::remains;
    let wait = std::time::Duration::from_secs(5);
    let step = std::time::Duration::from_nanos(1);
    assert!(remains(wait - step, wait), "one nanosecond is left");
    assert!(!remains(wait, wait), "the wait has passed");
    assert!(!remains(wait + step, wait), "the wait passed before");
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
        let refusal = admit(&connection, &mut full, &mut None).expect_err("an active statement");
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
    let mut full = false;
    assert!(admit(&connection, &mut full, &mut None).is_ok());
    assert!(full, "an admitted connection reads back FULL");
    drop(connection);
    remove(&dir);
}

#[test]
fn from_connection_refuses_a_connection_of_no_file_at_its_locking_mode() {
    for (kind, name) in [("in memory", ":memory:"), ("temporary", "")] {
        let connection = Connection::open(name).expect("a database of no file");
        assert_eq!(connection.path(), Some(""), "{kind}: the file's name");
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).map(drop),
            Err(OpenError::setting("check the main locking mode")),
            "{kind}"
        );
    }
}

#[test]
fn from_connection_refuses_a_connection_with_an_active_statement() {
    let dir = fresh("adopted-active-statement");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = connect(&dir);
    let mut statement = connection.prepare("SELECT id FROM meta").expect("prepare");
    let mut stepped = statement.query([]).expect("query");
    stepped.next().expect("step").expect("the meta row");
    // The stepped statement keeps a read transaction active even while `is_autocommit()` returns true.
    std::mem::forget(stepped);
    std::mem::forget(statement);
    assert!(connection.is_autocommit() && connection.is_busy());
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("an active statement"),
        OpenError::InTransaction
    );
    remove(&dir);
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
    assert_eq!(
        admit(&connection, &mut full, &mut None),
        Err(OpenError::InTransaction)
    );
    assert!(full, "FULL reads back after a rollback that took effect");
    assert!(connection.is_autocommit());
    let level: i64 = connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read synchronous");
    assert_eq!(level, 2);
    assert_eq!(
        state(&connect(&dir)).2,
        (1, 4, 3, 0),
        "the staged write is gone"
    );
    drop(connection);
    remove(&dir);
}

#[test]
fn from_connection_refuses_a_connection_with_a_temp_object() {
    let (dir, held) = store_with_rows("temp-object");
    let before = state(&connect(&dir));
    for steps in [layout::STEPS, &after_steps(&[SECOND_STEP])[..]] {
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
    remove(&dir);
}

#[test]
fn a_step_whose_marker_write_takes_no_effect_rolls_back() {
    let (dir, held) = store_with_rows("ignored-marker");
    let before = state(&connect(&dir));
    let steps = after_steps(&[IGNORING_STEP]);
    assert_eq!(
        SqliteStore::with_steps(connect(&dir), clock(), &steps).expect_err("an ignored update"),
        OpenError::Meta
    );
    let connection = connect(&dir);
    assert_eq!(state(&connection), before);
    assert_eq!(rows(&connection), held);
    drop(connection);
    remove(&dir);
}

#[test]
fn a_refused_commit_leaves_the_store_as_it_was() {
    let (dir, held) = store_with_rows("refused-commit");
    let before = state(&connect(&dir));
    let steps = after_steps(&[DEFERRED_VIOLATION]);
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
    remove(&dir);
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
    remove(&dir);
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
            live(&inner).is_autocommit() && !live(&inner).is_busy(),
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
    remove(&dir);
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
    let twice = Transaction::new()
        .put(subject(1), Expect::Absent)
        .put(subject(1), Expect::Absent);
    assert_eq!(
        store.commit(twice),
        Err(CommitError::Invalid),
        "an invalid transaction is Invalid ahead of the reading that fits no engine integer"
    );
    let inner = store.raw();
    assert!(live(&inner).is_autocommit());
    drop(inner);
    drop(store);
    remove(&dir);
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
    remove(&dir);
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
    remove(&dir);
}

/// A handle open across a removal of the `meta` row, or a change of its layout or its form level to a higher or a
/// lower number, is quarantined at its next commit with the phase `Meta`, and the commit applies nothing.
#[test]
fn a_moved_meta_row_quarantines_an_open_handle() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    let edits = [
        "DELETE FROM meta",
        "UPDATE meta SET layout = 5",
        "UPDATE meta SET form_level = 4",
        "PRAGMA ignore_check_constraints = ON; UPDATE meta SET layout = 0",
        "PRAGMA ignore_check_constraints = ON; UPDATE meta SET form_level = 0",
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
        remove(&dir);
    }
}

/// An engine error at `BEGIN IMMEDIATE` of a class other than busy quarantines the handle with the phase
/// `Begin`: a connection set to `query_only` refuses to start a write transaction.
#[test]
fn a_refused_begin_quarantines_the_handle() {
    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};
    let dir = fresh("refused-begin");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    live(&store.raw())
        .execute_batch("PRAGMA query_only = 1")
        .expect("set query_only");
    let transaction = Transaction::new().put(subject(1), Expect::Absent);
    assert_eq!(store.commit(transaction), Err(CommitError::Unavailable));
    let fault = store
        .fault()
        .expect("the refused begin quarantines the handle");
    assert_eq!(fault.phase(), Phase::Begin, "{fault}");
    assert!(live(&store.raw()).is_autocommit());
    drop(store);
    remove(&dir);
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
        live(&inner)
            .execute_batch("BEGIN IMMEDIATE")
            .expect("begin");
        live(&inner)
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
    remove(&dir);
}

mod adapter {
    use std::path::Path;

    use rusqlite::Connection;
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::record_store::{
        CommitError, Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event,
        EventId, EventKind, EventStatus, FencingToken, ScopeId, Serves, SourceId, Task, TaskId,
        Timestamp, Trigger, Wait, WaitState,
    };

    use super::{clock, connect, fresh, live, remove, subject};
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

    /// Rewrites `table`'s stored text with `from` replaced by `to`, runs `edit` without the table's `STRICT`
    /// typing, and restores the text, so a cell keeps another storage class.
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

    #[test]
    fn a_cell_of_another_storage_class_fails_the_third_step_and_the_store_stays_at_layout_2() {
        use tod_core::records::encode;

        use crate::{OpenError, PENDING_STEPS};

        let held = subject(1);
        let (kind, key) = (held.key().kind().code(), hex(&held.key().to_bytes()));
        let body = hex(&encode(&held).expect("the subject encodes"));
        let arrival = event(1, "since");
        let pending = Record::Event(arrival.clone());
        let event_key = hex(&pending.key().to_bytes());
        let event_body = hex(&encode(&pending).expect("the event encodes"));
        let delivery = hex(&arrival.delivery_id.to_bytes());
        let source = hex(arrival.delivery_id.source().as_str().as_bytes());
        let since = arrival.created_at.as_millis();
        let legs = [
            (
                "body",
                "01".to_owned(),
                ") STRICT, WITHOUT ROWID",
                ") WITHOUT ROWID",
                "INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, 'text')"
                    .to_owned(),
                "text",
            ),
            (
                "version",
                key.clone(),
                "version INTEGER NOT NULL",
                "version ANY NOT NULL",
                format!(
                    "INSERT INTO record (kind, key, version, body) VALUES ({kind}, x'{key}', '2', x'{body}')"
                ),
                "text",
            ),
            (
                "kind",
                key.clone(),
                "kind INTEGER NOT NULL",
                "kind ANY NOT NULL",
                format!(
                    "INSERT INTO record (kind, key, version, body) VALUES ({kind}.0, x'{key}', 1, x'{body}')"
                ),
                "real",
            ),
            (
                "pending_since",
                event_key.clone(),
                "pending_since INTEGER",
                "pending_since ANY",
                format!(
                    "INSERT INTO record (kind, key, version, body, delivery, pending_source, pending_since) \
                     VALUES (2, x'{event_key}', 1, x'{event_body}', x'{delivery}', x'{source}', '{since}')"
                ),
                "text",
            ),
            (
                "version",
                key.clone(),
                "version INTEGER NOT NULL",
                "version ANY NOT NULL",
                format!(
                    "INSERT INTO record (kind, key, version, body) VALUES ({kind}, x'{key}', 2.0, x'{body}')"
                ),
                "real",
            ),
            (
                "kind",
                key.clone(),
                "kind INTEGER NOT NULL",
                "kind ANY NOT NULL",
                format!(
                    "INSERT INTO record (kind, key, version, body) VALUES ('{kind}', x'{key}', 1, x'{body}')"
                ),
                "text",
            ),
            (
                "pending_since",
                event_key.clone(),
                "pending_since INTEGER",
                "pending_since ANY",
                format!(
                    "INSERT INTO record (kind, key, version, body, delivery, pending_source, pending_since) \
                     VALUES (2, x'{event_key}', 1, x'{event_body}', x'{delivery}', x'{source}', {since}.0)"
                ),
                "real",
            ),
        ];
        for (column, row, from, to, edit, class) in legs {
            let dir = layout_2_subjects("third-step-cell-class", 0);
            unstrict(&dir, "record", from, to, &edit);
            let class_of = || -> String {
                let sql = format!("SELECT typeof({column}) FROM record WHERE key = x'{row}'");
                let found = connect(&dir).query_row(&sql, [], |found| found.get(0));
                found.expect("read the cell's storage class")
            };
            assert_eq!(class_of(), class, "{column}: the planted cell's class");
            let before = super::state(&connect(&dir));
            assert_eq!(
                (before.1, (before.2).1),
                (2, 2),
                "{column}: the store stands at layout 2"
            );
            assert_eq!(
                SqliteStore::open(&dir, clock()).expect_err("the step meets the cell"),
                OpenError::Failed {
                    step: PENDING_STEPS,
                    class: ErrorClass::Other,
                    code: rusqlite::ffi::SQLITE_CONSTRAINT_DATATYPE,
                },
                "{column}"
            );
            assert_eq!(
                super::state(&connect(&dir)),
                before,
                "{column}: the store stays at layout 2"
            );
            assert_eq!(class_of(), class, "{column}: the cell keeps its class");
            remove(&dir);
        }
    }

    #[test]
    fn a_listed_cell_that_holds_no_id_is_damage() {
        use tod_core::port_error::PortError;
        use tod_core::ports::record_store::{PageLimit, PendingEvent};

        let arrival = event(1, "listed");
        let source = arrival.delivery_id.source().clone();
        let key = hex(&Record::Event(arrival.clone()).key().to_bytes());
        let damaged = Err(PortError::new(
            PortErrorKind::Unavailable,
            "a stored record is damaged",
        ));
        for column in [
            "key",
            "pending_event_task",
            "pending_correlation",
            "pending_compartment",
        ] {
            let (dir, store) = store_with("listed-damage", Record::Event(arrival.clone()));
            assert_eq!(
                store.pending_of(&source, None, PageLimit::MAX),
                Ok(vec![PendingEvent::of(&arrival)]),
                "{column}: the row is listed ahead of the edit"
            );
            drop(store);
            sql(
                &dir,
                &format!("UPDATE record SET {column} = x'01' WHERE key = x'{key}'"),
            );
            let store = SqliteStore::open(&dir, clock()).expect("open");
            assert_eq!(fault_of(&store), None, "{column}: a handle with no fault");
            let answer = store.pending_of(&source, None, PageLimit::MAX);
            assert_eq!(
                (answer, fault_of(&store)),
                (damaged.clone(), Some((Phase::Read, ErrorClass::Corrupt, 0))),
                "{column}"
            );
            drop(store);
            remove(&dir);
        }
    }

    fn layout_2_subjects(name: &str, count: u128) -> std::path::PathBuf {
        layout_subjects(name, 2, count, "")
    }

    fn layout_subjects(name: &str, layout: usize, count: u128, pragma: &str) -> std::path::PathBuf {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

        use rusqlite::TransactionBehavior;
        use tod_core::records::encode;

        use crate::{OpenError, layout as steps, transaction};

        let dir = fresh(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("make the store directory");
        let file = dir.join(FILE_NAME);
        let connection = Connection::open(&file).expect("create the store file");
        super::record_file(
            &dir,
            std::fs::canonicalize(&file).expect("resolve the store file"),
            std::fs::symlink_metadata(&file).expect("stat the store file"),
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("set 0600");
        connection
            .execute_batch(&format!("{pragma}PRAGMA journal_mode = WAL"))
            .expect("switch to the log");
        let second = transaction(
            &connection,
            TransactionBehavior::Immediate,
            "an earlier layout",
            |guard| {
                steps::apply(guard, &steps::STEPS[..layout], 0)
                    .map_err(OpenError::engine("an earlier layout"))?;
                for draw in 1..=count {
                    let held = subject(draw);
                    let row = (held.key().kind().code(), held.key().to_bytes());
                    let body = encode(&held).expect("the subject encodes");
                    guard
                        .execute(
                            "INSERT INTO record (kind, key, version, body) VALUES (?1, ?2, 1, ?3)",
                            rusqlite::params![row.0, row.1, body],
                        )
                        .map_err(OpenError::engine("a row of an earlier layout"))?;
                }
                Ok(())
            },
        );
        second.expect("write an earlier layout");
        connection
            .close()
            .map_err(|(_, error)| error)
            .expect("close");
        dir
    }

    fn step_budget(dir: &Path) -> u64 {
        let reader = connect(dir);
        let read = |pragma: &str| -> u64 {
            let found: i64 = reader
                .query_row(pragma, [], |row| row.get(0))
                .expect("read the store's pages");
            found.cast_unsigned()
        };
        let (pages, size) = (read("PRAGMA page_count"), read("PRAGMA page_size"));
        32 + (2 * pages + 1) * (size + 24)
    }

    fn log_bytes(dir: &Path) -> u64 {
        let log = dir.join(format!("{FILE_NAME}-wal"));
        std::fs::metadata(log).map_or(0, |found| found.len())
    }

    fn traced(connection: &mut Connection) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
        use rusqlite::trace::{TraceEvent, TraceEventCodes};

        let statements = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&statements);
        let record = move |event: TraceEvent<'_>| {
            if let TraceEvent::Stmt(_, sql) = event {
                sink.lock().expect("the trace").push(sql.trim().to_owned());
            }
        };
        connection
            .trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))
            .expect("install the trace");
        statements
    }

    #[test]
    fn a_put_above_an_as_found_handle_s_level_runs_no_statement_beside_a_held_write_lock() {
        let (dir, made) = store_with("put-above-the-level", subject(1));
        drop(made);
        sql(&dir, "UPDATE meta SET form_level = 1 WHERE id = 1");
        let store = SqliteStore::open_as_found(&dir, clock()).expect("the lowered store opens");
        assert_eq!((store.form_level(), store.fault()), (1, None));
        let seen = {
            let mut inner = store.raw();
            inner.bound = 0;
            traced(inner.connection.as_mut().expect("a live connection"))
        };
        let ran = || std::mem::take(&mut *seen.lock().expect("the trace"));
        let peer = connect(&dir);
        peer.execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        let above = || put(Record::Event(event(2, "above")));
        let answer = store.commit(above());
        assert_eq!((answer, store.fault()), (Err(CommitError::Invalid), None));
        assert_eq!(ran(), Vec::<String>::new(), "the refused put's statements");
        peer.execute_batch("ROLLBACK")
            .expect("release the write lock");
        let held = store.get(&subject(1).key()).expect("a get");
        assert!(held.is_some(), "the control read");
        assert_eq!(ran().len(), 1, "the control read's statement");

        let failed = std::io::Error::from_raw_os_error(5);
        store.raw().fault = Some(crate::Fault::directory_sync(&failed));
        let answer = store.commit(above());
        assert_eq!(answer, Err(CommitError::Unavailable), "a fault comes first");
        drop((peer, store));
        remove(&dir);
    }

    #[test]
    fn an_as_found_open_of_a_short_store_beside_a_log_reads_no_migration_budget() {
        use rusqlite::config::DbConfig;

        use crate::{Older, OpenError, PENDING_STEPS, layout as steps};

        for found in [2, 3] {
            let dir = layout_subjects("as-found-budget", found, 1, "");
            let kept = || {
                let connection = connect(&dir);
                let held = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
                connection
                    .set_db_config(held, true)
                    .expect("keep the log at close");
                connection
            };
            let marked = kept().execute("UPDATE meta SET clock_mark = 1", []);
            assert_eq!(marked.expect("a commit in the log"), 1);
            assert!(log_bytes(&dir) > 32, "{found}: a log with frames");
            let budgets = |seen: &std::sync::Mutex<Vec<String>>| {
                let seen = seen.lock().expect("the trace");
                let budget = |sql: &&String| sql.contains("pragma_page_count()");
                seen.iter().filter(budget).count()
            };
            let mut connection = kept();
            let seen = traced(&mut connection);
            let (main, sync) = (dir.join(FILE_NAME), std::fs::File::sync_all);
            let answer = crate::validate(
                &mut connection,
                steps::STEPS,
                Older::AsFound,
                crate::tests::at(&main),
                true,
                &sync,
                None,
            );
            let short = OpenError::setting(PENDING_STEPS);
            assert_eq!(answer.map(drop), Err(short), "{found}");
            assert_eq!(budgets(&seen), 0, "{found}: the as-found open's budgets");
            drop(connection);

            assert!(log_bytes(&dir) > 32, "{found}: the log behind the refusal");
            let mut connection = kept();
            let seen = traced(&mut connection);
            let raised = SqliteStore::from_connection(connection, clock());
            assert_eq!(raised.map(drop), Ok(()), "{found}: the control");
            assert!(budgets(&seen) > 0, "{found}: the control's budgets");
            remove(&dir);
        }
    }

    #[test]
    fn the_fourth_step_refuses_a_log_with_no_room_for_a_commit() {
        for call in ["open", "from_connection"] {
            let dir = layout_subjects("fourth-no-room", 3, 1, "");
            crate::FRAMES.with(|bound| bound.set(1));
            let answer = if call == "open" {
                SqliteStore::open(&dir, clock()).map(drop)
            } else {
                SqliteStore::from_connection(connect(&dir), clock()).map(drop)
            };
            assert!(
                matches!(
                    answer,
                    Err(crate::OpenError::LogBudget {
                        step: crate::FOURTH_BUDGET,
                        ..
                    })
                ),
                "{call}: {answer:?}"
            );
            let state = super::state(&connect(&dir));
            assert_eq!((state.1, (state.2).1), (3, 3), "{call}");
            remove(&dir);
        }
    }

    #[test]
    fn the_fourth_step_enforces_the_page_limit_and_restores_the_adopted_limit() {
        let dir = layout_subjects("fourth-page-limit", 3, 1, "PRAGMA page_size=4096;");
        let connection = connect(&dir);
        connection
            .execute_batch("VACUUM")
            .expect("remove free pages");
        let pages: u32 = connection
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("read the compact store's page count");
        drop(connection);
        let reserved = 1 + if cfg!(target_os = "nto") { 16 } else { 1 };
        let frames = ((u64::from(pages) + reserved) * 4120).div_ceil(536);
        crate::FRAMES.with(|bound| bound.set(frames));
        let answer = SqliteStore::open(&dir, clock()).map(drop);
        assert!(
            matches!(
                answer,
                Err(crate::OpenError::Failed {
                    class: ErrorClass::Full,
                    ..
                })
            ),
            "{answer:?}"
        );
        assert!(log_bytes(&dir) <= crate::admitted());
        let connection = connect(&dir);
        assert_eq!(super::state(&connection).1, 3);
        connection
            .execute_batch("PRAGMA max_page_count=54321")
            .expect("set the adopted limit");
        crate::FRAMES.with(|bound| bound.set(frames + 1024));
        let store = SqliteStore::from_connection(connection, clock()).expect("room for the index");
        let inner = store.inner.lock().expect("lock");
        let limit: u32 = super::live(&inner)
            .query_row("PRAGMA max_page_count", [], |row| row.get(0))
            .expect("read the restored limit");
        assert_eq!(limit, 54321);
        drop(inner);
        drop(store);
        remove(&dir);
    }

    #[test]
    fn the_fourth_step_sets_no_page_limit_where_the_connection_s_own_limit_equals_it() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        use crate::OpenError;

        let refused = OpenError::Failed {
            step: crate::FOURTH_BUDGET,
            class: ErrorClass::Other,
            code: rusqlite::ffi::SQLITE_AUTH,
        };
        for (above, answer) in [(1, Err(refused)), (0, Ok(())), (-1, Ok(()))] {
            let dir = layout_subjects("fourth-equal-limit", 3, 1, "");
            let mut connection = connect(&dir);
            let limit = crate::migration_page_limit(&connection, 0).expect("the step's limit");
            connection
                .execute_batch(&format!("PRAGMA max_page_count = {}", limit + above))
                .expect("set the connection's own limit");
            let hook = |context: AuthContext<'_>| match context.action {
                AuthAction::Pragma {
                    pragma_name: "max_page_count",
                    pragma_value: Some(_),
                } => Authorization::Deny,
                _ => Authorization::Allow,
            };
            connection
                .authorizer(Some(hook))
                .expect("refuse each later set of the limit");
            let adopted = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(adopted, answer, "an own limit of the step's plus {above}");
            remove(&dir);
        }
    }

    #[test]
    fn the_fourth_step_at_the_present_form_level_runs_no_raise() {
        use crate::{OpenError, PENDING_STEPS};

        let refused = OpenError::Failed {
            step: PENDING_STEPS,
            class: ErrorClass::Other,
            code: rusqlite::ffi::SQLITE_INTERRUPT,
        };
        for (level, answer) in [(2, Err(refused)), (3, Ok(()))] {
            let dir = layout_subjects("fourth-present-level", 3, 1, "");
            sql(
                &dir,
                &format!("UPDATE meta SET form_level = {level} WHERE id = 1"),
            );
            let mut connection = connect(&dir);
            let seen = traced(&mut connection);
            let mut interrupted = false;
            let once = move || {
                let seen = seen.lock().expect("the trace");
                let raises = seen
                    .last()
                    .is_some_and(|sql| sql.contains("SET form_level"));
                raises && !std::mem::replace(&mut interrupted, true)
            };
            connection
                .progress_handler(1, Some(once))
                .expect("interrupt a raise");
            let adopted = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(adopted, answer, "a store at form level {level}");
            remove(&dir);
        }
    }

    #[test]
    fn the_fourth_step_s_page_limit_counts_the_log_a_commit_frame_and_the_sector_s_frames() {
        use crate::OpenError;

        for (size, unix, nto) in [(512_u64, 8_u64, 123_u64), (4096, 1, 16)] {
            let pragma = format!("PRAGMA page_size={size};");
            let dir = layout_subjects("fourth-limit", 3, 1, &pragma);
            let connection = connect(&dir);
            let pages: i64 = connection
                .query_row("PRAGMA page_count", [], |row| row.get(0))
                .expect("read the store's page count");
            let frame = size + 24;
            let reserved = 1 + if cfg!(target_os = "nto") { nto } else { unix };
            let held = (pages.cast_unsigned() + reserved) * frame;
            let frames = held.div_ceil(536) + 1;
            let log = 536 * frames - held;
            crate::FRAMES.with(|bound| bound.set(frames));
            let admitted = crate::admitted();
            assert_eq!(
                crate::migration_page_limit(&connection, log),
                Ok(pages),
                "{size}: a budget at the bound"
            );
            assert_eq!(
                crate::migration_page_limit(&connection, log + 1),
                Err(OpenError::LogBudget {
                    step: crate::FOURTH_BUDGET,
                    budget: admitted + 1,
                    admitted,
                }),
                "{size}: a budget one byte past the bound"
            );
            crate::FRAMES.with(|bound| bound.set(frames + frame));
            assert_eq!(
                crate::migration_page_limit(&connection, log + 1),
                Ok(pages + 535),
                "{size}: one byte short of room for 536 more pages"
            );
            drop(connection);
            remove(&dir);
        }
    }

    #[test]
    fn the_fourth_step_s_budget_is_read_at_an_emptied_log_beside_a_log_that_holds_a_commit() {
        use crate::OpenError;

        let reserved = 1 + if cfg!(target_os = "nto") { 123 } else { 8 };
        for (call, fits) in [
            ("open", false),
            ("from_connection", false),
            ("open", true),
            ("from_connection", true),
        ] {
            let dir = layout_subjects("fourth-beside-a-commit", 3, 1, "PRAGMA page_size=512;");
            let pages: u32 = connect(&dir)
                .query_row("PRAGMA page_count", [], |row| row.get(0))
                .expect("read the store's page count");
            kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            assert!(log_bytes(&dir) > 32, "{call}: the log holds a commit");
            let budget = 32 + 536 * (u64::from(pages) + reserved);
            let frames = u64::from(pages) + reserved - u64::from(!fits);
            crate::FRAMES.with(|bound| bound.set(frames));
            let before = files(&dir);
            let answer = if call == "open" {
                SqliteStore::open(&dir, clock()).map(drop)
            } else {
                SqliteStore::from_connection(connect(&dir), clock()).map(drop)
            };
            if fits {
                assert_eq!(answer, Ok(()), "{call}: a budget at the bound");
                let state = super::state(&connect(&dir));
                assert_eq!((state.1, (state.2).1), (4, 4), "{call}: layout 4");
            } else {
                let refused = OpenError::LogBudget {
                    step: crate::FOURTH_BUDGET,
                    budget,
                    admitted: 32 + 536 * frames,
                };
                assert_eq!(
                    answer,
                    Err(refused),
                    "{call}: a budget one frame past the bound"
                );
                assert!(files(&dir) == before, "{call}: both files keep their bytes");
            }
            remove(&dir);
        }
    }

    #[test]
    fn a_fourth_step_that_the_page_limit_rolls_back_leaves_the_connection_its_earlier_limit() {
        let dir = layout_subjects("fourth-limit-rolled-back", 3, 1, "PRAGMA page_size=4096;");
        let connection = connect(&dir);
        connection
            .execute_batch("VACUUM")
            .expect("remove free pages");
        let pages: u32 = connection
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("read the compact store's page count");
        drop(connection);
        let reserved = 1 + if cfg!(target_os = "nto") { 16 } else { 1 };
        let frames = ((u64::from(pages) + reserved) * 4120).div_ceil(536);
        crate::FRAMES.with(|bound| bound.set(frames));
        let connection = connect(&dir);
        connection
            .execute_batch("PRAGMA max_page_count=54321")
            .expect("set the earlier limit");
        let main = dir.join(FILE_NAME);
        let answer = crate::migrate(&connection, crate::layout::STEPS, &main).map(drop);
        assert!(
            matches!(
                answer,
                Err(crate::OpenError::Failed {
                    class: ErrorClass::Full,
                    ..
                })
            ),
            "{answer:?}"
        );
        let limit: u32 = connection
            .query_row("PRAGMA max_page_count", [], |row| row.get(0))
            .expect("read the limit behind the rollback");
        assert_eq!(limit, 54321);
        assert_eq!(super::state(&connection).1, 3);
        drop(connection);
        remove(&dir);
    }

    #[test]
    fn a_store_of_layout_2_past_the_page_limit_ends_at_full_and_opens_at_the_whole_frame_bound() {
        let dir = layout_2_subjects("two-steps-full", 3_000);
        let pages = |dir: &Path| -> u32 {
            connect(dir)
                .query_row("PRAGMA page_count", [], |row| row.get(0))
                .expect("read the store's page count")
        };
        let before = pages(&dir);
        let frames = (step_budget(&dir) - 32).div_ceil(536);
        crate::FRAMES.with(|bound| bound.set(frames));
        let answer = SqliteStore::open(&dir, clock()).map(drop);
        assert!(
            matches!(
                answer,
                Err(crate::OpenError::Failed {
                    class: ErrorClass::Full,
                    ..
                })
            ),
            "{answer:?}"
        );
        assert!(log_bytes(&dir) <= crate::admitted());
        let layout = super::state(&connect(&dir));
        assert_eq!((layout.1, (layout.2).1, pages(&dir)), (2, 2, before));
        crate::FRAMES.with(|bound| bound.set(crate::MAX_FRAMES));
        let store =
            SqliteStore::open(&dir, clock()).expect("the whole frame bound admits both steps");
        let layout = super::state(&connect(&dir));
        assert_eq!((layout.1, (layout.2).1), (4, 4));
        let last = subject(3_000);
        assert_eq!(store.get(&last.key()), Ok(Some(Versioned::new(last, 1))));
        drop(store);
        remove(&dir);
    }

    #[test]
    fn the_third_step_runs_where_its_log_budget_fits_the_frame_guard_and_the_log_it_leaves_opens() {
        let dir = layout_2_subjects("budget-fits", 2_000);
        let budget = step_budget(&dir);
        let frames = (budget - 32).div_ceil(536);
        crate::FRAMES.with(|bound| bound.set(frames));
        let store = SqliteStore::open(&dir, clock()).expect("the step's budget fits");
        let log = log_bytes(&dir);
        eprintln!("the step's budget {budget} bytes; the log it left {log} bytes");
        assert!(
            log > 32 && log <= 32 + 536 * frames,
            "the step's log stands under the guard: {log}"
        );
        let again = SqliteStore::open(&dir, clock()).expect("the next open takes the log");
        assert_eq!(log_bytes(&dir), 0, "the next open emptied the log");
        let layout = super::state(&connect(&dir));
        assert_eq!(
            (layout.1, (layout.2).1),
            (4, 4),
            "the store stands at layout 4"
        );
        let last = subject(2_000);
        assert_eq!(again.get(&last.key()), Ok(Some(Versioned::new(last, 1))));
        drop((store, again));
        remove(&dir);
    }

    #[test]
    fn an_empty_layout_one_store_reopens_at_its_migration_budget() {
        for size in [512, 1024, 2048, 4096, 8192, 16384, 32768, 65536] {
            for encoding in ["UTF-8", "UTF-16le", "UTF-16be"] {
                let dir = layout_subjects(
                    "budget-empty",
                    1,
                    0,
                    &format!("PRAGMA page_size={size}; PRAGMA encoding='{encoding}';"),
                );
                let (peak, _) = crate::step_peak(&connect(&dir), 1).expect("read the budget");
                crate::FRAMES.with(|bound| bound.set(peak.div_ceil(536)));
                let held = SqliteStore::open(&dir, clock()).expect("the migration fits");
                let again = SqliteStore::open(&dir, clock()).map(drop);
                assert_eq!(
                    again,
                    Ok(()),
                    "{size} bytes, {encoding}: WAL {} bytes, budget {} bytes",
                    log_bytes(&dir),
                    peak + 32
                );
                drop(held);
                remove(&dir);
            }
        }
    }

    #[test]
    fn the_third_step_is_refused_where_its_log_budget_passes_the_frame_guard() {
        use crate::OpenError;

        let dir = layout_2_subjects("budget-passes", 2_000);
        let budget = step_budget(&dir);
        let frames = (budget - 32).div_ceil(536) - 1;
        crate::FRAMES.with(|bound| bound.set(frames));
        let file = dir.join(FILE_NAME);
        let bytes = std::fs::read(&file).expect("read the store file");
        let refused = OpenError::LogBudget {
            step: "budget the third step's log",
            budget,
            admitted: 32 + 536 * frames,
        };
        assert_eq!(
            refused.to_string(),
            format!(
                "budget the third step's log: the step's log could reach {budget} bytes, above the {} bytes \
                 the frame guard admits",
                32 + 536 * frames
            ),
            "the refusal's text"
        );
        for open in ["the first open", "a second open"] {
            let answer = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(answer, Err(refused.clone()), "{open}");
            let read = std::fs::read(&file).expect("read the store file");
            assert!(read == bytes, "{open}: the store file keeps its bytes");
            let layout = super::state(&connect(&dir));
            assert_eq!((layout.1, (layout.2).1), (2, 2), "{open}: layout 2");
        }
        let mut connection = Connection::open(&file).expect("open the store file");
        let statements = traced(&mut connection);
        let answer = SqliteStore::from_connection(connection, clock()).map(drop);
        assert_eq!(answer, Err(refused), "an adopted connection");
        let seen = statements.lock().expect("the trace").clone();
        assert!(
            seen.iter().any(|sql| sql == crate::PEAK),
            "an adopted connection: the call read the step's budget: {seen:#?}"
        );
        let wrote: Vec<&String> = seen
            .iter()
            .filter(|sql| {
                ["CREATE", "INSERT", "UPDATE", "DELETE", "DROP", "ALTER"]
                    .contains(&super::leading_keyword(sql).as_str())
            })
            .collect();
        assert_eq!(
            wrote,
            Vec::<&String>::new(),
            "an adopted connection: the refused call ran no statement that writes"
        );
        let read = std::fs::read(&file).expect("read the store file");
        assert!(
            read == bytes,
            "an adopted connection: the store file keeps its bytes"
        );
        let layout = super::state(&connect(&dir));
        assert_eq!(
            (layout.1, (layout.2).1),
            (2, 2),
            "an adopted connection: layout 2"
        );
        remove(&dir);
    }

    #[test]
    fn a_start_killed_inside_the_third_step_under_its_budget_leaves_a_log_the_next_open_takes() {
        const CASE: &str = "tests::adapter::\
            a_start_killed_inside_the_third_step_under_its_budget_leaves_a_log_the_next_open_takes";
        const KILLED: &str = "TOD_STORE_STEP_KILLED";
        const FRAMES: &str = "TOD_STORE_STEP_FRAMES";
        const EXIT: i32 = 71;
        if let Some(dir) = std::env::var_os(KILLED) {
            let frames = std::env::var(FRAMES).expect("the parent names the bound");
            let frames = frames.parse().expect("a count of frames");
            crate::FRAMES.with(|bound| bound.set(frames));
            let file = Path::new(&dir).join(FILE_NAME);
            let mut connection = Connection::open(file).expect("open the store file");
            connection
                .execute_batch("PRAGMA cache_size = 10")
                .expect("a small cache");
            connection
                .commit_hook(Some(|| std::process::exit(EXIT)))
                .expect("set the commit hook");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            panic!("the step's commit ran: {answer:?}");
        }
        let dir = layout_2_subjects("budget-killed", 2_000);
        let frames = (step_budget(&dir) - 32).div_ceil(536);
        let child =
            std::process::Command::new(std::env::current_exe().expect("the test binary's path"))
                .args(["--exact", CASE, "--test-threads", "1", "--nocapture"])
                .env(KILLED, &dir)
                .env(FRAMES, frames.to_string())
                .output()
                .expect("run the start that ends inside the step");
        assert_eq!(
            child.status.code(),
            Some(EXIT),
            "the start ended at the step's commit: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        let log = log_bytes(&dir);
        assert!(
            log > 32 + 10 * 4_120,
            "the ended step left frames in the log: {log}"
        );
        crate::FRAMES.with(|bound| bound.set(frames));
        let store = SqliteStore::open(&dir, clock()).expect("the next open takes the log");
        let layout = super::state(&connect(&dir));
        assert_eq!((layout.1, (layout.2).1), (4, 4), "the step ran again");
        let last = subject(2_000);
        assert_eq!(store.get(&last.key()), Ok(Some(Versioned::new(last, 1))));
        drop(store);
        remove(&dir);
    }

    #[test]
    fn the_fill_s_pages_read_the_index_in_its_order_with_no_sort() {
        let scratch = Connection::open_in_memory().expect("a scratch store");
        for step in crate::layout::STEPS {
            scratch.execute_batch(step).expect("a layout step");
        }
        let plan = |text: &str, values: &[&dyn rusqlite::ToSql]| -> Vec<String> {
            let text = format!("EXPLAIN QUERY PLAN {text}");
            let mut statement = scratch.prepare(&text).expect("prepare the plan");
            let rows = statement.query_map(values, |row| row.get(3));
            let rows = rows.expect("read the plan");
            rows.collect::<Result<_, _>>()
                .expect("read the plan's rows")
        };
        let (kind, limit) = (RecordKind::Event.code(), 64_i64);
        let (source, key) = (b"round-one".to_vec(), vec![0_u8; 16]);
        let [first, next] = crate::layout::FILL_PENDING;
        assert_eq!(
            plan(first, &[&kind, &limit]),
            ["SEARCH main.record USING INDEX record_pending_source (pending_source>?)"],
            "the first page"
        );
        assert_eq!(
            plan(next, &[&kind, &limit, &source, &key]),
            [
                "SEARCH main.record USING INDEX record_pending_source ((pending_source,kind,key)>(?,?,?))"
            ],
            "a page behind its cursor"
        );
    }

    #[test]
    fn the_fourth_fill_s_pages_read_the_claimable_index_in_its_order_with_no_sort() {
        let scratch = Connection::open_in_memory().expect("a scratch store");
        for step in crate::layout::STEPS {
            scratch.execute_batch(step).expect("a layout step");
        }
        let plan = |text: &str, values: &[&dyn rusqlite::ToSql]| -> Vec<String> {
            let text = format!("EXPLAIN QUERY PLAN {text}");
            let mut statement = scratch.prepare(&text).expect("prepare the plan");
            let rows = statement.query_map(values, |row| row.get(3));
            let rows = rows.expect("read the plan");
            rows.collect::<Result<_, _>>()
                .expect("read the plan's rows")
        };
        let (kind, limit) = (RecordKind::Task.code(), 64_i64);
        let (time, key) = (1_u64.to_be_bytes().to_vec(), vec![0_u8; 16]);
        let [first, next] = crate::layout::FILL_BOUND;
        assert_eq!(
            plan(first, &[&kind, &limit]),
            ["SEARCH main.record USING INDEX record_claimable_from (claimable_from>?)"],
            "the first page"
        );
        assert_eq!(
            plan(next, &[&kind, &limit, &time, &key]),
            [
                "SEARCH main.record USING INDEX record_claimable_from ((claimable_from,key,kind)>(?,?,?))"
            ],
            "a page behind its cursor"
        );
    }

    #[test]
    fn the_fill_writes_each_page_ahead_of_its_next_read_inside_the_step_s_one_transaction() {
        use rusqlite::params;
        use tod_core::records::encode;

        const EVENTS: u128 = 130;
        let dir = layout_2_subjects("fill-pages", 3);
        let writer = connect(&dir);
        let insert = "INSERT INTO record (kind, key, version, body, delivery, pending_source, \
            pending_since) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)";
        for draw in 1..=EVENTS {
            let arrival = event(draw, &format!("paged-{draw}"));
            let pending = Record::Event(arrival.clone());
            let values = params![
                RecordKind::Event.code(),
                pending.key().to_bytes(),
                encode(&pending).expect("the event encodes"),
                arrival.delivery_id.to_bytes(),
                arrival.delivery_id.source().as_str().as_bytes().to_vec(),
                arrival.created_at.as_millis().cast_signed()
            ];
            writer
                .execute(insert, values)
                .expect("a pending event of layout 2");
        }
        drop(writer);
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let statements = traced(&mut connection);
        let store = SqliteStore::from_connection(connection, clock()).expect("the step runs");
        let seen = statements.lock().expect("the trace").clone();
        let [first, next] = crate::layout::FILL_PENDING;
        let marks: String = seen
            .iter()
            .filter_map(|sql| match super::leading_keyword(sql).as_str() {
                _ if sql == "BEGIN IMMEDIATE" => Some('B'),
                "COMMIT" | "END" | "ROLLBACK" | "BEGIN" | "SAVEPOINT" | "RELEASE" => Some('T'),
                _ if sql.starts_with("CREATE TABLE record_rows") => Some('S'),
                _ if sql == first => Some('F'),
                _ if sql == next => Some('N'),
                _ if sql.starts_with("UPDATE main.record SET pending_compartment") => Some('w'),
                _ => None,
            })
            .collect();
        let step = format!("BSF{0}N{0}N{1}T", "w".repeat(64), "w".repeat(2));
        let begin = marks
            .find("BS")
            .expect("the step starts right behind the write lock");
        assert!(
            marks[begin..].starts_with(&step),
            "the step, each page and its writes, and the commit: {marks}"
        );
        let outside = [&marks[..begin], &marks[begin + step.len()..]].concat();
        assert!(
            !outside.contains(['S', 'F', 'N', 'w']),
            "no statement of the step or the fill outside that transaction: {marks}"
        );
        let reader = connect(&dir);
        let filled: i64 = reader
            .query_row(
                "SELECT count(*) FROM record WHERE length(pending_compartment) = 16",
                [],
                |row| row.get(0),
            )
            .expect("count the filled rows");
        assert_eq!(
            u128::try_from(filled),
            Ok(EVENTS),
            "every pending event is filled"
        );
        let layout = super::state(&reader);
        assert_eq!(
            (layout.1, (layout.2).1),
            (4, 4),
            "the store stands at layout 4"
        );
        drop((reader, store));
        remove(&dir);
    }

    #[test]
    fn the_frame_guard_and_the_step_s_budget_read_one_admitted_length() {
        use crate::OpenError;

        let dir = fresh("admitted");
        std::fs::create_dir(&dir).expect("make the directory");
        let path = dir.join(format!("{FILE_NAME}-wal"));
        let log = std::fs::File::create(&path).expect("make the log");
        crate::FRAMES.with(|bound| bound.set(10));
        let admitted = crate::admitted();
        assert_eq!(admitted, 32 + 536 * 10, "the header and ten frames");
        for (length, passes) in [
            (admitted, true),
            (admitted + 535, true),
            (admitted + 536, false),
        ] {
            log.set_len(length).expect("set the log's length");
            let found = std::fs::metadata(&path).expect("stat the log");
            assert_eq!(
                crate::bounded(&found).is_ok(),
                passes,
                "a log of {length} bytes"
            );
        }
        drop(log);
        let peak = admitted - 32;
        assert_eq!(
            crate::step_room((peak, false), 0),
            Ok(()),
            "a budget at the bound"
        );
        assert_eq!(
            crate::step_room((peak, false), 1),
            Err(OpenError::LogBudget {
                step: crate::BUDGET,
                budget: admitted + 1,
                admitted,
            }),
            "a budget one byte past the bound"
        );
        assert_eq!(
            crate::step_room((0, true), 0),
            Err(OpenError::setting(crate::BUDGET)),
            "a pager mode the budget leaves out"
        );
        remove(&dir);
    }

    #[test]
    fn the_third_step_is_refused_under_full_secure_delete_and_under_auto_vacuum() {
        use rusqlite::Connection;

        use crate::OpenError;

        let refused = Err(OpenError::setting(crate::BUDGET));
        let legs: [(&str, &str, &str, bool); 5] = [
            ("secure_delete ON", "", "PRAGMA secure_delete = ON", false),
            (
                "secure_delete FAST",
                "",
                "PRAGMA secure_delete = FAST",
                true,
            ),
            ("auto_vacuum FULL", "PRAGMA auto_vacuum = FULL;", "", false),
            (
                "auto_vacuum INCREMENTAL",
                "PRAGMA auto_vacuum = INCREMENTAL;",
                "",
                false,
            ),
            ("the engine's defaults", "", "", true),
        ];
        for (leg, made, adopted, moves) in legs {
            let dir = layout_subjects("budget-pager", 2, 200, made);
            let file = dir.join(FILE_NAME);
            let bytes = std::fs::read(&file).expect("read the store file");
            let connection = Connection::open(&file).expect("open the store file");
            connection
                .execute_batch(adopted)
                .expect("set the pager mode");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            let layout = super::state(&connect(&dir));
            if moves {
                assert_eq!(answer, Ok(()), "{leg}");
                assert_eq!((layout.1, (layout.2).1), (4, 4), "{leg}: layout 4");
            } else {
                assert_eq!(answer, refused, "{leg}");
                let read = std::fs::read(&file).expect("read the store file");
                assert!(read == bytes, "{leg}: the store file keeps its bytes");
                assert_eq!((layout.1, (layout.2).1), (2, 2), "{leg}: layout 2");
            }
            remove(&dir);
        }
        for (leg, made, adopted, _) in legs.into_iter().filter(|leg| !leg.3) {
            let dir = layout_subjects("budget-pager-log", 2, 200, made);
            kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            assert!(log_bytes(&dir) > 32, "{leg}: the log holds a commit");
            let both = || {
                let log = std::fs::read(dir.join(format!("{FILE_NAME}-wal"))).ok();
                let file = std::fs::read(dir.join(FILE_NAME)).expect("read the store file");
                (file, log)
            };
            let before = both();
            let connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
            connection
                .execute_batch(adopted)
                .expect("set the pager mode");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(answer, refused, "{leg} beside a log that holds a commit");
            assert!(
                both() == before,
                "{leg} beside a log that holds a commit: both files keep their bytes"
            );
            remove(&dir);
        }
    }

    /// `kept` preserves the committed WAL and returns the third step's base budget.
    fn kept(dir: &Path, edit: &str) -> u64 {
        use rusqlite::config::DbConfig;

        let writer = connect(dir);
        writer
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        writer.execute_batch(edit).expect(edit);
        let peak = "SELECT (2 * page_count + 1 + CASE user_version WHEN 1 THEN 64 ELSE 0 END) * (page_size + 24) FROM pragma_page_count(), pragma_page_size(), pragma_user_version()";
        let peak: i64 = writer
            .query_row(peak, [], |row| row.get(0))
            .expect("read the store's pages");
        drop(writer);
        32 + peak.cast_unsigned()
    }

    fn files(dir: &Path) -> [Vec<u8>; 2] {
        [FILE_NAME.to_owned(), format!("{FILE_NAME}-wal")]
            .map(|name| std::fs::read(dir.join(name)).expect("read a store file"))
    }

    #[test]
    fn the_third_step_s_budget_is_read_beside_a_log_that_holds_a_commit() {
        use crate::OpenError;

        for (leg, layout, count, counted) in
            [("layout 2", 2, 2_000, false), ("layout 1", 1, 0, true)]
        {
            for call in ["open", "from_connection"] {
                let dir = layout_subjects("budget-beside-a-commit", layout, count, "");
                let base = kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
                let log = log_bytes(&dir);
                let frames = (base - 32).div_ceil(536) - u64::from(!counted);
                crate::FRAMES.with(|bound| bound.set(frames));
                let (admitted, budget) = (32 + 536 * frames, base + if counted { log } else { 0 });
                let fits = if counted {
                    base <= admitted && admitted < budget
                } else {
                    admitted < base
                };
                assert!(
                    log > 32 && fits,
                    "{leg}: the log {log}, the base {base}, the bound {admitted}"
                );
                let before = files(&dir);
                let answer = if call == "open" {
                    SqliteStore::open(&dir, clock()).map(drop)
                } else {
                    let connection =
                        Connection::open(dir.join(FILE_NAME)).expect("open the store file");
                    SqliteStore::from_connection(connection, clock()).map(drop)
                };
                let refused = OpenError::LogBudget {
                    step: crate::BUDGET,
                    budget,
                    admitted,
                };
                assert_eq!(answer, Err(refused), "{leg} by {call}");
                assert!(
                    files(&dir) == before,
                    "{leg} by {call}: both files keep their bytes"
                );
                remove(&dir);
            }
        }
    }

    #[test]
    fn a_changed_log_header_refuses_the_raise_at_layout_1_ahead_of_the_check_for_records() {
        use std::os::unix::fs::FileExt;

        use crate::OpenError;

        let dir = layout_subjects("layout-1-changed-header", 1, 0, "");
        sql(&dir, "UPDATE meta SET form_level = 1");
        kept(
            &dir,
            "INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, x'aa')",
        );
        let sound = files(&dir);
        let log = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join(format!("{FILE_NAME}-wal")))
            .expect("open the log");
        let put = |byte: u8| log.write_all_at(&[byte], 27).expect("write byte 27");
        put(sound[1][27] ^ 0xff);
        let before = files(&dir);
        let refused = OpenError::Failed {
            step: "compare the log with the engine's index",
            class: ErrorClass::Other,
            code: 0,
        };
        let answer = SqliteStore::open(&dir, clock()).map(drop);
        assert_eq!(answer, Err(refused), "the changed header");
        assert!(files(&dir) == before, "both files keep their bytes");
        put(sound[1][27]);
        let refused = OpenError::PopulatedOlderLayout { found: 1, least: 2 };
        let answer = SqliteStore::open(&dir, clock()).map(drop);
        assert_eq!(answer, Err(refused), "the header as the engine wrote it");
        assert!(files(&dir) == sound, "both files keep their bytes");
        remove(&dir);
    }

    #[test]
    fn a_failing_frame_ahead_of_a_later_commit_refuses_the_steps_from_layout_1() {
        use std::os::unix::fs::FileExt;
        use std::time::{Duration, UNIX_EPOCH};

        use crate::{OpenError, layout as steps};

        for level in [1, 3] {
            let dir = layout_subjects("layout-1-failing-frame", 1, 0, "");
            sql(&dir, &format!("UPDATE meta SET form_level = {level}"));
            for mark in 1..=3 {
                let edit = format!("UPDATE meta SET clock_mark = {mark} WHERE id = 1");
                kept(&dir, &edit);
            }
            let sound = files(&dir);
            let marks = sound[1][32..].as_chunks::<4_120>().0.iter();
            let marks = marks.filter(|frame| frame[4..8] != [0; 4]).count();
            assert_eq!(
                (sound[1].len(), marks),
                (32 + 3 * 4_120, 3),
                "three commits"
            );
            let path = dir.join(format!("{FILE_NAME}-wal"));
            let log = std::fs::File::options().write(true).open(&path);
            let log = log.expect("open the log");
            let middle = 32 + 4_120 + 124;
            let changed = [sound[1][middle] ^ 1];
            log.write_all_at(&changed, middle as u64)
                .expect("change a page byte of the second commit");
            let time = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            log.set_modified(time).expect("set the log's time");
            let before = files(&dir);
            let syncs = std::cell::Cell::new(0);
            let sync = |_: &std::fs::File| {
                syncs.set(syncs.get() + 1);
                Ok(())
            };
            let open = |path: &Path| std::fs::File::open(path);
            let adopted = SqliteStore::adopt(connect(&dir), clock(), steps::STEPS, &open, &sync);
            let answers = [adopted, SqliteStore::open(&dir, clock())];
            let refused = OpenError::CommitsBehindFailingFrame;
            for answer in answers {
                assert_eq!(answer.map(drop), Err(refused.clone()), "level {level}");
            }
            let as_found = SqliteStore::open_as_found(&dir, clock()).map(drop);
            let pending = OpenError::setting(crate::PENDING_STEPS);
            assert_eq!(as_found, Err(pending), "level {level}: open_as_found");
            assert_eq!(syncs.get(), 0, "level {level}: no sync");
            assert!(files(&dir) == before, "level {level}: both files' bytes");
            let found = std::fs::metadata(&path).and_then(|found| found.modified());
            assert_eq!(found.ok(), Some(time), "level {level}: the log's time");
            assert_eq!(before[0][60..64], [0, 0, 0, 1], "level {level}: layout 1");
            log.write_all_at(&sound[1], 0).expect("the sound log");
            let store = SqliteStore::open(&dir, clock()).expect("the sound log opens");
            drop(store);
            let state = super::state(&connect(&dir));
            assert_eq!(state.1, 4, "level {level}: each step ran");
            remove(&dir);
        }
    }

    #[test]
    fn a_refused_header_at_the_present_level_comes_ahead_of_the_steps_from_layout_1() {
        use std::os::unix::fs::FileExt;
        use std::time::{Duration, UNIX_EPOCH};

        use crate::{OpenError, layout as steps};

        type Fault = fn(&mut [u8]);

        fn summed(head: &mut [u8]) {
            let sum = crate::checksum([0, 0], &head[..24], head[3] & 1 == 1);
            head[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
        }
        let (unlike, first) = (
            OpenError::setting(crate::COMPARE),
            OpenError::FirstBlockNotAsWritten,
        );
        let faults: [(&str, bool, &OpenError, Fault); 4] = [
            ("a changed byte of the sum", false, &unlike, |head| {
                head[27] ^= 0xff;
            }),
            ("32 zero bytes", false, &first, |head| head.fill(0)),
            ("a page size of 4,095", false, &first, |head| {
                head[8..12].copy_from_slice(&4_095_u32.to_be_bytes());
                summed(head);
            }),
            ("another salt behind the recovery", true, &unlike, |head| {
                head[16] ^= 1;
                summed(head);
            }),
        ];
        for (what, recovered, refusal, fault) in faults {
            let dir = layout_subjects("layout-1-refused-header", 1, 0, "");
            sql(&dir, "UPDATE meta SET form_level = 3");
            kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            let [main, sound] = files(&dir);
            let connection = connect(&dir);
            if recovered {
                let mark =
                    connection.query_row("SELECT clock_mark FROM meta", [], |row| row.get(0));
                assert_eq!(mark, Ok(1), "the index admits the commit");
            }
            let mut laid = sound.clone();
            fault(&mut laid[..32]);
            let path = dir.join(format!("{FILE_NAME}-wal"));
            let log = std::fs::File::options().write(true).open(&path);
            let log = log.expect("open the log");
            log.write_all_at(&laid[..32], 0).expect("lay the header");
            let time = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            log.set_modified(time).expect("set the log's time");
            let syncs = std::cell::Cell::new(0);
            let sync = |_: &std::fs::File| {
                syncs.set(syncs.get() + 1);
                Ok(())
            };
            let open = |path: &Path| std::fs::File::open(path);
            let refused = Err(refusal.clone());
            let adopted = SqliteStore::adopt(connection, clock(), steps::STEPS, &open, &sync);
            assert_eq!(adopted.map(drop), refused, "from_connection: {what}");
            assert_eq!(syncs.get(), 0, "no sync: {what}");
            if !recovered {
                let opened = SqliteStore::open(&dir, clock()).map(drop);
                assert_eq!(opened, refused, "open: {what}");
            }
            assert_eq!(main[60..64], [0, 0, 0, 1], "layout 1");
            assert!(files(&dir) == [main, laid], "both files' bytes: {what}");
            let found = std::fs::metadata(&path).and_then(|found| found.modified());
            assert_eq!(found.ok(), Some(time), "the log's time: {what}");
            log.write_all_at(&sound[..32], 0).expect("the sound header");
            drop(SqliteStore::open(&dir, clock()).expect("the sound log opens"));
            let state = super::state(&connect(&dir));
            assert_eq!(state.1, 4, "each step ran behind the sound header: {what}");
            remove(&dir);
        }
    }

    #[test]
    fn the_steps_from_layout_1_run_beside_a_commit_in_flight_longer_than_theirs() {
        use std::os::unix::fs::{FileExt, MetadataExt};

        use crate::layout as steps;

        const FRAME: usize = 4_120;
        for level in [1, 3] {
            let dir = layout_subjects("layout-1-commit-in-flight", 1, 0, "");
            sql(&dir, &format!("UPDATE meta SET form_level = {level}"));
            kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            let end = files(&dir)[1].len();
            kept(
                &dir,
                "BEGIN; CREATE TABLE filler (body BLOB);
                 INSERT INTO filler VALUES (zeroblob(100 * 4096)); COMMIT",
            );
            let [_, mut laid] = files(&dir);
            laid[end + 124] ^= 1;
            let marks = laid[end..].as_chunks::<FRAME>().0.iter();
            let marks: Vec<bool> = marks.map(|frame| frame[4..8] != [0; 4]).collect();
            let sole = marks.iter().filter(|mark| **mark).count() == 1;
            assert!(sole && marks.ends_with(&[true]), "one commit in flight");
            let path = dir.join(format!("{FILE_NAME}-wal"));
            let log = std::fs::File::options().write(true).open(&path);
            let log = log.expect("open the log");
            log.write_all_at(&laid, 0).expect("lay the log");
            let inode = log.metadata().expect("the log").ino();
            let synced = std::cell::RefCell::new(Vec::new());
            let sync = |file: &std::fs::File| {
                if file.metadata()?.ino() == inode {
                    synced.borrow_mut().push(std::fs::read(&path)?);
                }
                Ok(())
            };
            let open = |path: &Path| std::fs::File::open(path);
            let store = SqliteStore::adopt(connect(&dir), clock(), steps::STEPS, &open, &sync);
            drop(store.expect("the log with a commit in flight opens"));
            let synced = synced.into_inner();
            let behind = synced.iter().rfind(|log| !log.is_empty());
            let behind = behind.expect("a sync of the log ahead of the pass");
            assert_eq!(behind.len(), laid.len(), "level {level}: the log's length");
            let pairs = behind[end..].chunks(FRAME).zip(laid[end..].chunks(FRAME));
            let stood: Vec<bool> = pairs.map(|(now, then)| now == then).collect();
            assert!(!stood[0], "level {level}: the steps' commit stands");
            assert!(
                stood.ends_with(&[true; 2]),
                "level {level}: frames of the commit in flight stand behind it"
            );
            let (_, layout, meta) = super::state(&connect(&dir));
            assert_eq!((layout, meta.3), (4, 1), "level {level}: the state");
            drop(SqliteStore::open(&dir, clock()).expect("a second open"));
            remove(&dir);
        }
    }

    #[test]
    fn a_raise_from_layout_1_syncs_the_log_ahead_of_the_steps_and_the_present_level_behind_them() {
        use std::os::unix::fs::MetadataExt;

        use crate::layout as steps;

        for (level, ahead) in [(1, true), (2, true), (3, false)] {
            let dir = layout_subjects("layout-1-first-sync", 1, 0, "");
            sql(&dir, &format!("UPDATE meta SET form_level = {level}"));
            kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            let path = dir.join(format!("{FILE_NAME}-wal"));
            let laid = std::fs::metadata(&path).expect("the log");
            assert!(laid.len() > 32, "level {level}: the log holds a commit");
            let first = std::cell::Cell::new(None);
            let sync = |file: &std::fs::File| {
                let found = file.metadata().map(|found| (found.ino(), found.len()));
                first.set(first.get().or(found.ok()));
                Ok(())
            };
            let open = |path: &Path| std::fs::File::open(path);
            let store = SqliteStore::adopt(connect(&dir), clock(), steps::STEPS, &open, &sync);
            drop(store.expect("the sound log opens"));
            let (inode, length) = first.get().expect("a sync");
            assert_eq!(
                inode,
                laid.ino(),
                "level {level}: the first sync is the log's"
            );
            assert_eq!(
                length == laid.len(),
                ahead,
                "level {level}: {length} bytes of log at its first sync"
            );
            let state = super::state(&connect(&dir));
            assert_eq!(state.1, 4, "level {level}: each step ran");
            remove(&dir);
        }
    }

    #[test]
    fn a_pending_step_at_the_present_level_reads_the_log_under_a_write_lock_of_its_own() {
        use crate::{OpenError, layout as steps};

        let dir = layout_subjects("layout-1-held-lock", 1, 0, "");
        sql(&dir, "UPDATE meta SET form_level = 3");
        kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
        let peer = connect(&dir);
        peer.execute_batch("BEGIN IMMEDIATE")
            .expect("the peer's write lock");
        let before = files(&dir);
        let connection = connect(&dir);
        connection
            .busy_timeout(std::time::Duration::ZERO)
            .expect("set a zero busy timeout");
        let sync = |_: &std::fs::File| Ok(());
        let open = |path: &Path| std::fs::File::open(path);
        let answer = SqliteStore::adopt(connection, clock(), steps::STEPS, &open, &sync);
        let held = OpenError::Failed {
            step: "empty the store's log",
            class: ErrorClass::Busy,
            code: 5,
        };
        assert_eq!(answer.map(drop), Err(held), "beside a peer's write lock");
        assert!(files(&dir) == before, "both files keep their bytes");
        drop(peer);
        remove(&dir);
    }

    #[test]
    fn a_pending_step_at_the_present_level_opens_the_log_to_read_alone() {
        use std::os::unix::fs::PermissionsExt;

        use crate::{OpenError, layout as steps};

        let dir = layout_subjects("layout-1-read-only-log", 1, 0, "");
        sql(&dir, "UPDATE meta SET form_level = 3");
        kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
        let path = dir.join(format!("{FILE_NAME}-wal"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400))
            .expect("close the log to writes");
        let privileged = std::fs::File::options().write(true).open(&path).is_ok();
        let before = files(&dir);
        let sync = |_: &std::fs::File| Ok(());
        let open = |path: &Path| std::fs::File::open(path);
        let answer = SqliteStore::adopt(connect(&dir), clock(), steps::STEPS, &open, &sync);
        let engine = OpenError::Failed {
            step: "empty the store's log",
            class: ErrorClass::Other,
            code: 8,
        };
        let expected = if privileged { Ok(()) } else { Err(engine) };
        assert_eq!(answer.map(drop), expected, "privileged: {privileged}");
        assert!(
            privileged || files(&dir) == before,
            "both files keep their bytes"
        );
        remove(&dir);
    }

    #[test]
    fn a_store_file_that_does_not_write_is_refused_ahead_of_the_third_step_s_budget() {
        use std::os::unix::fs::FileExt;

        use crate::OpenError;

        for call in ["open", "from_connection"] {
            let dir = layout_2_subjects("budget-behind-writable", 2_000);
            let base = kept(&dir, "UPDATE meta SET clock_mark = 1 WHERE id = 1");
            let frames = (base - 32).div_ceil(536) - 1;
            crate::FRAMES.with(|bound| bound.set(frames));
            assert!(
                log_bytes(&dir) > 32 && 32 + 536 * frames < base,
                "{call}: the budget passes the bound beside a log that holds a commit"
            );
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join(FILE_NAME))
                .expect("open the store file");
            file.write_all_at(&[3], 18)
                .expect("raise the header's write version");
            drop(file);
            let before = files(&dir);
            let answer = if call == "open" {
                SqliteStore::open(&dir, clock()).map(drop)
            } else {
                let connection =
                    Connection::open(dir.join(FILE_NAME)).expect("open the store file");
                SqliteStore::from_connection(connection, clock()).map(drop)
            };
            let refused = OpenError::setting("check that the store file writes");
            assert_eq!(answer, Err(refused), "{call}");
            assert!(files(&dir) == before, "{call}: both files keep their bytes");
            remove(&dir);
        }
    }

    #[test]
    fn the_listing_settles_ahead_of_its_read() {
        use tod_core::ports::record_store::{PageLimit, PendingEvent};

        let arrival = event(1, "settled");
        let source = arrival.delivery_id.source().clone();
        let (dir, store) = store_with("listing-settles", Record::Event(arrival.clone()));
        super::live(&store.raw())
            .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;")
            .expect("leave a transaction open");
        let listed = store.pending_of(&source, None, PageLimit::MAX);
        assert_eq!(
            listed,
            Ok(vec![PendingEvent::of(&arrival)]),
            "the listing answers behind its settle"
        );
        assert_eq!(
            fault_of(&store),
            Some((Phase::Rollback, ErrorClass::Other, 0)),
            "the settle quarantines"
        );
        assert_eq!(super::mark(&dir), 0, "the open transaction's write is gone");
        drop(store);
        remove(&dir);
    }

    #[test]
    fn the_third_step_runs_beside_a_log_that_holds_committed_rows_of_layout_2() {
        use rusqlite::config::DbConfig;
        use rusqlite::params;
        use tod_core::records::encode;

        use crate::{OpenError, PENDING_STEPS};

        let arrival = event(1, "beside");
        let pending = Record::Event(arrival.clone());
        let key = pending.key().to_bytes();
        let body = encode(&pending).expect("the event encodes");
        let delivery = arrival.delivery_id.to_bytes();
        let source = arrival.delivery_id.source().as_str().as_bytes().to_vec();
        let since = arrival.created_at.as_millis().cast_signed();
        let compartment = arrival.compartment.scope().to_bytes().to_vec();
        let held = |connection: &Connection| -> Vec<(i64, Vec<u8>, i64, Vec<u8>)> {
            let text = "SELECT kind, key, version, body FROM record WHERE typeof(body) = 'blob' ORDER BY kind, key";
            let mut statement = connection.prepare(text).expect("prepare");
            let rows = statement.query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            });
            rows.expect("read")
                .collect::<Result<_, _>>()
                .expect("read the rows")
        };
        for leg in ["open", "from_connection", "a refused step"] {
            let dir = layout_2_subjects("step-beside-a-commit", 200);
            if leg == "a refused step" {
                let edit =
                    "INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, 'text')";
                unstrict(
                    &dir,
                    "record",
                    ") STRICT, WITHOUT ROWID",
                    ") WITHOUT ROWID",
                    edit,
                );
            }
            let writer = connect(&dir);
            writer
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("keep the log at close");
            let insert = "INSERT INTO record (kind, key, version, body, delivery, pending_source, \
                pending_since) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)";
            let kind = RecordKind::Event.code();
            let values = params![kind, key, body, delivery, source, since];
            writer
                .execute(insert, values)
                .expect("commit a pending event");
            let second = "UPDATE record SET version = 2 WHERE key = ?1";
            let changed = writer.execute(second, [subject(7).key().to_bytes()]);
            assert_eq!(changed.expect("commit a second version"), 1, "{leg}");
            let expected = held(&writer);
            drop(writer);
            assert!(log_bytes(&dir) > 32, "{leg}: the log holds the commits");
            let answer = match leg {
                "open" => SqliteStore::open(&dir, clock()),
                _ => {
                    let connection =
                        Connection::open(dir.join(FILE_NAME)).expect("open the store file");
                    SqliteStore::from_connection(connection, clock())
                }
            };
            assert_eq!(log_bytes(&dir), 0, "{leg}: the call emptied the log");
            let reader = connect(&dir);
            assert_eq!(held(&reader), expected, "{leg}: every row and version");
            let layout = super::state(&reader);
            if leg == "a refused step" {
                let refused = OpenError::Failed {
                    step: PENDING_STEPS,
                    class: ErrorClass::Other,
                    code: rusqlite::ffi::SQLITE_CONSTRAINT_DATATYPE,
                };
                assert_eq!(answer.map(drop), Err(refused), "{leg}");
                assert_eq!((layout.1, (layout.2).1), (2, 2), "{leg}: layout 2");
            } else {
                assert_eq!((layout.1, (layout.2).1), (4, 4), "{leg}: layout 4");
                let cell = "SELECT pending_compartment FROM record WHERE key = ?1";
                let found: Vec<u8> = reader
                    .query_row(cell, [&key], |row| row.get(0))
                    .expect("read");
                assert_eq!(found, compartment, "{leg}: the pending event's compartment");
                drop(answer.expect("the step runs"));
            }
            drop(reader);
            remove(&dir);
        }
    }

    #[test]
    fn an_open_waits_a_reader_out_at_the_pass_ahead_of_a_pending_step() {
        use rusqlite::config::DbConfig;
        use rusqlite::{MAIN_DB, TransactionState};

        const HELD: std::time::Duration = std::time::Duration::from_millis(100);
        let dir = layout_2_subjects("step-beside-a-reader", 200);
        let writer = connect(&dir);
        writer
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        let second = "UPDATE record SET version = 2 WHERE key = ?1";
        let changed = writer.execute(second, [subject(7).key().to_bytes()]);
        assert_eq!(changed.expect("commit a second version"), 1);
        drop(writer);
        assert!(log_bytes(&dir) > 32, "the log holds the commit");
        let reader = connect(&dir);
        reader.execute_batch("BEGIN").expect("begin the reader");
        reader
            .query_row("SELECT count(*) FROM record", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("the reader's first read");
        assert_eq!(
            reader.transaction_state(Some(MAIN_DB)),
            Ok(TransactionState::Read),
            "the reader holds a read of the log"
        );
        let taken = std::time::Instant::now();
        let reading = std::thread::spawn(move || {
            std::thread::sleep(HELD);
            reader.execute_batch("COMMIT").expect("end the reader");
        });
        let answer = SqliteStore::open(&dir, clock());
        let waited = taken.elapsed();
        reading.join().expect("the reader ends");
        let store = answer.expect("the pass ahead of the pending step waits the reader out");
        assert!(
            waited >= HELD,
            "the open answers behind the reader's end, {HELD:?} behind its read: {waited:?}"
        );
        assert_eq!(log_bytes(&dir), 0, "the open emptied the log");
        let layout = super::state(&connect(&dir));
        assert_eq!(
            (layout.1, (layout.2).1),
            (4, 4),
            "the open ran the pending steps"
        );
        assert_eq!(
            store.raw().wait,
            Some(std::time::Duration::from_millis(5_000)),
            "the handle's wait"
        );
        drop(store);
        remove(&dir);
    }

    #[test]
    fn the_third_step_s_log_stands_under_its_budget_where_the_fill_and_the_index_builds_write() {
        use rusqlite::params;
        use tod_core::records::{SubjectId, encode};

        let dir = layout_2_subjects("budget-heavy", 500);
        let writer = connect(&dir);
        let insert = "INSERT INTO record (kind, key, version, body, delivery, pending_source, \
            pending_since) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)";
        let mut events = Vec::new();
        for draw in 1..=200 {
            let mut arrival = event(draw, &format!("heavy-{draw}"));
            let subjects = (0..400).map(|n| SubjectId::mint(at(), draw * 1_000 + n));
            arrival.subjects = subjects
                .map(|id| id.expect("an id time inside the id range"))
                .collect();
            let pending = Record::Event(arrival.clone());
            let body = encode(&pending).expect("the event encodes");
            assert!(
                body.len() > 4_096,
                "the body stands on overflow pages: {}",
                body.len()
            );
            let source = arrival.delivery_id.source().as_str().as_bytes().to_vec();
            let since = arrival.created_at.as_millis().cast_signed();
            let values = params![
                RecordKind::Event.code(),
                pending.key().to_bytes(),
                body,
                arrival.delivery_id.to_bytes(),
                source,
                since
            ];
            writer
                .execute(insert, values)
                .expect("a pending event of layout 2");
            events.push(arrival);
        }
        drop(writer);
        assert_eq!(log_bytes(&dir), 0, "the fixture's log is empty");
        let budget = step_budget(&dir);
        let frames = (budget - 32).div_ceil(536);
        crate::FRAMES.with(|bound| bound.set(frames));
        let store = SqliteStore::open(&dir, clock()).expect("the step's budget fits");
        let log = log_bytes(&dir);
        eprintln!("the step's budget {budget} bytes; the log it left {log} bytes");
        assert_eq!(
            log,
            32 + 444 * 4_120,
            "the step's log, 444 frames over 464 pages"
        );
        assert!(
            log <= 32 + 536 * frames,
            "the step's log stands under the guard: {log}"
        );
        let reader = connect(&dir);
        let cell = "SELECT pending_compartment FROM record WHERE key = ?1";
        for arrival in &events {
            let key = Record::Event(arrival.clone()).key().to_bytes();
            let found: Vec<u8> = reader
                .query_row(cell, [&key], |row| row.get(0))
                .expect("read");
            assert_eq!(
                found,
                arrival.compartment.scope().to_bytes(),
                "the compartment of {key:?}"
            );
        }
        drop(reader);
        let again = SqliteStore::open(&dir, clock()).expect("the next open takes the log");
        assert_eq!(log_bytes(&dir), 0, "the next open emptied the log");
        drop((store, again));
        remove(&dir);
    }

    #[test]
    fn pending_of_lists_an_event_whose_body_stands_above_its_kind_s_level() {
        use tod_core::ports::record_store::{IndexEntry, PageLimit, PendingEvent};

        let arrival = event(1, "newer");
        let source = arrival.delivery_id.source().clone();
        let (dir, store) = store_with("newer-event", Record::Event(arrival.clone()));
        drop(store);
        let kind = RecordKind::Event.code();
        let raise = format!(
            "UPDATE record SET body = CAST(x'7f' || substr(body, 2) AS BLOB) WHERE kind = {kind}"
        );
        sql(&dir, &raise);
        let store = SqliteStore::open(&dir, clock()).expect("open");
        let entry = IndexEntry::PendingSource(source.clone());
        let read = store
            .records_with(&entry, None, PageLimit::MAX)
            .map(|rows| rows.len());
        let refused = read.map_err(|error| error.kind());
        assert_eq!(
            (refused, fault_of(&store)),
            (Err(PortErrorKind::Refused), None),
            "records_with"
        );
        let listed = store.pending_of(&source, None, PageLimit::MAX);
        let expected = Ok(vec![PendingEvent::of(&arrival)]);
        assert_eq!((listed, fault_of(&store)), (expected, None), "pending_of");
        drop(store);
        remove(&dir);
    }

    type Plant<'a> = &'a dyn Fn(&Path);
    fn fault_of(store: &SqliteStore) -> Option<(Phase, ErrorClass, i32)> {
        store
            .fault()
            .map(|fault| (fault.phase(), fault.class(), fault.code()))
    }

    /// A connection in exclusive locking mode is refused; a connection in normal mode lets a second handle
    /// commit while it stays open.
    #[test]
    fn an_exclusive_connection_is_refused() {
        let (dir, store) = store_with("exclusive", subject(1));
        drop(store);
        let exclusive = connect(&dir);
        exclusive
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE")
            .expect("set exclusive mode");
        let refused = SqliteStore::from_connection(exclusive, clock()).expect_err("exclusive");
        let step = "check the main locking mode";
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
        remove(&dir);
    }

    /// A connection adopted with `count_changes` on commits an insert, a versioned update and a clock-only
    /// commit, and a put that changes no row still conflicts without a fault.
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
        assert_eq!(
            store.commit(Transaction::new()),
            Ok(()),
            "a commit that raises no mark"
        );
        let reading = store.now().expect("a reading").as_millis();
        assert_eq!(
            store.commit(Transaction::new()),
            Ok(()),
            "a commit that raises the mark"
        );
        let mark = u64::try_from(super::mark(&dir)).expect("a mark");
        assert_eq!(mark, reading, "the clock-only commit raised the mark");
        let behind = SqliteStore::open(&dir, super::fixed(1)).expect("a peer behind");
        assert_eq!(behind.now().map(|now| now.as_millis()), Ok(reading));
        drop(behind);
        let stale = Transaction::new().put(subject(1), Expect::Version(1));
        assert_eq!(
            store.commit(stale),
            Err(CommitError::Conflict(subject(1).key()))
        );
        assert_eq!(store.fault(), None);
        drop(store);
        remove(&dir);
    }

    /// A stored version of 0 or below, planted past the layout's check, is damage: a check on it quarantines
    /// the handle at the guard and applies no put, a read of it quarantines at the read, and a put under
    /// `Version(0)` conflicts and leaves the row as it stands.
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
            remove(&dir);
        }
    }

    /// A schema change by another connection after the handle's checks, here a trigger that undoes every insert
    /// with the `meta` row unchanged, quarantines the handle at its next commit, which changes nothing.
    #[test]
    fn a_schema_change_after_open_quarantines_the_next_commit() {
        let edits = [
            "CREATE TRIGGER noted AFTER INSERT ON record BEGIN SELECT 1; END;",
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = sql || ' ' \
             WHERE name = 'record_delivery';",
        ];
        for edit in edits {
            let (dir, store) = store_with("schema-change", subject(1));
            let reading = store
                .now()
                .expect("a reading above the stored mark")
                .as_millis();
            let mark = super::mark(&dir);
            assert!(
                reading > u64::try_from(mark).expect("a mark"),
                "an applied commit would raise the mark"
            );
            sql(&dir, edit);
            let transaction = put(subject(2)).put(subject(1), Expect::Version(1));
            assert_eq!(
                store.commit(transaction),
                Err(CommitError::Unavailable),
                "{edit}"
            );
            assert_eq!(
                fault_of(&store),
                Some((Phase::Meta, ErrorClass::Other, 0)),
                "{edit}"
            );
            let held = super::rows(&connect(&dir));
            assert_eq!(held.len(), 1, "{edit}: the put is absent");
            assert_eq!(held[0].2, 1, "{edit}: the update is absent");
            assert_eq!(super::mark(&dir), mark, "{edit}: the mark stands");
            drop(store);
            remove(&dir);
        }
    }

    /// A peer `VACUUM` raises the schema version and leaves the schema's rows, so an open handle commits.
    #[test]
    fn a_vacuum_by_a_peer_leaves_the_handle_usable() {
        let (dir, store) = store_with("vacuum", subject(1));
        let cookie = |dir: &Path| -> i64 {
            connect(dir)
                .query_row("PRAGMA schema_version", [], |row| row.get(0))
                .expect("the schema version")
        };
        let before = cookie(&dir);
        sql(&dir, "VACUUM");
        assert_ne!(cookie(&dir), before, "the vacuum raised the schema version");
        assert_eq!(store.commit(put(subject(2))), Ok(()));
        assert_eq!(store.fault(), None);
        drop(store);
        remove(&dir);
    }

    fn header(store: &SqliteStore) -> [i64; 2] {
        let inner = store.raw();
        let read = |sql: &str| {
            live(&inner)
                .query_row(sql, [], |row| row.get(0))
                .expect(sql)
        };
        [
            read("PRAGMA main.data_version"),
            read("PRAGMA main.schema_version"),
        ]
    }

    #[test]
    fn a_handle_compares_the_catalog_at_least_once_in_1_024_commits() {
        let (dir, store) = store_with("window", subject(1));
        assert_eq!(store.commit(put(subject(2))), Ok(()));
        sql(
            &dir,
            "UPDATE meta SET clock_mark = clock_mark + 1 WHERE id = 1",
        );
        let conflict = || Err(CommitError::Conflict(subject(1).key()));
        let guarded = |draw| put(subject(draw)).check(subject(1).key(), Expect::Absent);
        assert_eq!(store.commit(guarded(3)), conflict(), "the third commit");
        let before = header(&store);
        let edit = "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = sql || ' ' \
                    WHERE name = 'record_delivery'; PRAGMA writable_schema = OFF;";
        live(&store.raw()).execute_batch(edit).expect(edit);
        assert_eq!(header(&store), before, "the edit moves neither value");
        for count in 1..1_024 {
            let (transaction, answer) = match count {
                256 => (guarded(2 + count), conflict()),
                512 => (put(subject(1)), conflict()),
                _ => (put(subject(2 + count)), Ok(())),
            };
            assert_eq!(
                store.commit(transaction),
                answer,
                "commit {count} behind the edit"
            );
        }
        let last = store.commit(put(subject(2_000)));
        assert_eq!(
            last,
            Err(CommitError::Unavailable),
            "commit 1,024 behind the edit"
        );
        assert_eq!(fault_of(&store), Some((Phase::Meta, ErrorClass::Other, 0)));
        drop(store);
        remove(&dir);
    }

    /// A trigger added through the handle's own connection moves the schema version alone, and the next commit
    /// compares the catalog and quarantines the handle.
    #[test]
    fn a_trigger_through_the_handle_s_own_connection_quarantines_the_next_commit() {
        let (dir, store) = store_with("own-trigger", subject(1));
        assert_eq!(store.commit(put(subject(2))), Ok(()));
        let [data, _] = header(&store);
        let trigger = "CREATE TRIGGER noted AFTER INSERT ON record BEGIN SELECT 1; END;";
        live(&store.raw()).execute_batch(trigger).expect(trigger);
        assert_eq!(header(&store)[0], data, "the data version stands");
        assert_eq!(store.commit(put(subject(3))), Err(CommitError::Unavailable));
        assert_eq!(fault_of(&store), Some((Phase::Meta, ErrorClass::Other, 0)));
        drop(store);
        remove(&dir);
    }

    #[test]
    fn a_meta_row_moved_through_the_handle_s_own_connection_quarantines_the_next_commit() {
        let (dir, store) = store_with("own-meta", subject(1));
        assert_eq!(store.commit(put(subject(2))), Ok(()));
        let before = header(&store);
        let edit = "UPDATE meta SET layout = layout + 1 WHERE id = 1";
        live(&store.raw()).execute_batch(edit).expect(edit);
        assert_eq!(header(&store), before, "the edit moves neither value");
        assert_eq!(store.commit(put(subject(3))), Err(CommitError::Unavailable));
        assert_eq!(fault_of(&store), Some((Phase::Meta, ErrorClass::Other, 0)));
        drop(store);
        remove(&dir);
    }

    #[test]
    fn a_summary_beside_a_peer_s_schema_change_leaves_the_next_commit_s_comparison_in() {
        let edits = [
            "CREATE TRIGGER noted AFTER INSERT ON record BEGIN SELECT 1; END;",
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = sql || ' ' \
             WHERE name = 'record_delivery';",
        ];
        let source = SourceId::new("beside").expect("a valid source");
        let rows = edits
            .into_iter()
            .flat_map(|edit| [(edit, false), (edit, true)]);
        for (edit, behind) in rows {
            let (dir, store) = store_with("summary-change", subject(1));
            assert_eq!(store.commit(put(subject(2))), Ok(()));
            let summary = || {
                let found = store.pending_event_summary(&source);
                found
                    .map(|found| found.count())
                    .map_err(|error| error.kind())
            };
            assert_eq!(summary(), Ok(0), "{edit}: the summary ahead of the edit");
            sql(&dir, edit);
            if behind {
                assert_eq!(summary(), Ok(0), "{edit}: the summary behind the edit");
            }
            assert_eq!(
                store.commit(put(subject(3))),
                Err(CommitError::Unavailable),
                "{edit}, a summary behind the edit: {behind}"
            );
            assert_eq!(
                fault_of(&store),
                Some((Phase::Meta, ErrorClass::Other, 0)),
                "{edit}, a summary behind the edit: {behind}"
            );
            drop(store);
            remove(&dir);
        }
    }

    /// Only a busy start that began nothing leaves the handle usable: a lost race on the log's index, code 15,
    /// quarantines as any other code does.
    #[test]
    fn only_a_busy_start_leaves_the_handle_usable() {
        let fault = |code: i32| {
            let error = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None);
            crate::Fault::engine(Phase::Begin, &error)
        };
        for (code, idle, usable) in [
            (5, true, true),
            (6, true, true),
            (261, true, true),
            (517, true, true),
            (5, false, false),
            (15, true, false),
            (8, true, false),
            (10, true, false),
        ] {
            assert_eq!(
                crate::store::busy_start(fault(code), idle),
                usable,
                "code {code}, idle {idle}"
            );
        }
    }

    /// A clock mark that is negative or text is damage: a commit quarantines at the `meta` row and applies
    /// nothing, and `now` quarantines at the read and leaves the last reading.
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
            // `open` refuses such a mark as `Meta`, so both handles open before the plant.
            let writer = SqliteStore::open(&dir, clock()).expect("open");
            let reader = SqliteStore::open(&dir, clock()).expect("open");
            plant(&dir);
            assert_eq!(
                SqliteStore::open(&dir, clock()).map(drop),
                Err(crate::OpenError::Meta),
                "{name}"
            );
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
            remove(&dir);
        }
    }

    /// A `meta` row that another connection removed is damage to `now` on a handle with no fault; once the row
    /// stands again, the handle still refuses a valid commit.
    #[test]
    fn a_missing_meta_row_quarantines_the_clock_read() {
        let (dir, store) = store_with("missing-meta", subject(1));
        assert_eq!(store.fault(), None);
        let row: (i64, i64, i64) = connect(&dir)
            .query_row(
                "SELECT layout, form_level, clock_mark FROM meta",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("the meta row");
        sql(&dir, "DELETE FROM meta");
        let read = store.now().expect_err("a missing mark");
        assert_eq!(read.kind(), PortErrorKind::Unavailable);
        assert_eq!(
            fault_of(&store),
            Some((Phase::Read, ErrorClass::Corrupt, 0))
        );
        let restore = format!(
            "INSERT INTO meta VALUES (1, {}, {}, {})",
            row.0, row.1, row.2
        );
        sql(&dir, &restore);
        assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
        assert_eq!(
            fault_of(&store),
            Some((Phase::Read, ErrorClass::Corrupt, 0))
        );
        drop(store);
        remove(&dir);
    }

    /// A task row whose version is damaged makes a fence quarantine at the guard, and a held row whose version
    /// is no integer makes a versioned put damage at the put; neither applies a companion put nor repairs the
    /// row. A matching check at `i64::MAX` passes, and a put there conflicts, as the port's top version does.
    #[test]
    fn stored_versions_at_the_edges() {
        let owner = task(1);
        let planted = [
            (
                "0",
                "PRAGMA ignore_check_constraints = ON; UPDATE record SET version = 0 WHERE kind = 3",
            ),
            (
                "-1",
                "PRAGMA ignore_check_constraints = ON; UPDATE record SET version = -1 WHERE kind = 3",
            ),
            ("text", "UPDATE record SET version = 'one' WHERE kind = 3"),
        ];
        for (name, edit) in planted {
            let (dir, store) = store_with("damaged-version", Record::Task(owner.clone()));
            drop(store);
            if name == "text" {
                unstrict(&dir, "record", "\n) STRICT", "\n)", edit);
            } else {
                sql(&dir, edit);
            }
            let fencer = SqliteStore::open(&dir, clock()).expect("open");
            let fenced = put(subject(2)).fence(owner.id, FencingToken::INITIAL);
            assert_eq!(
                fencer.commit(fenced),
                Err(CommitError::Unavailable),
                "{name}"
            );
            assert_eq!(
                fault_of(&fencer),
                Some((Phase::Guard, ErrorClass::Corrupt, 0)),
                "{name}"
            );
            let writer = SqliteStore::open(&dir, clock()).expect("open");
            let update = put(subject(3)).put(Record::Task(owner.clone()), Expect::Version(1));
            assert_eq!(
                writer.commit(update),
                Err(CommitError::Unavailable),
                "{name}"
            );
            assert_eq!(
                fault_of(&writer),
                Some((Phase::Put, ErrorClass::Corrupt, 0)),
                "{name}"
            );
            let held: (i64, String) = connect(&dir)
                .query_row(
                    "SELECT count(*), max(typeof(version)) FROM record",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .expect("count the rows");
            let kind = if name == "text" { "text" } else { "integer" };
            assert_eq!(
                held,
                (1, kind.to_owned()),
                "{name}: no companion put landed, no repair"
            );
            drop((fencer, writer));
            remove(&dir);
        }
        let (dir, store) = store_with("top-version", subject(1));
        sql(&dir, &format!("UPDATE record SET version = {}", i64::MAX));
        let top = u64::try_from(i64::MAX).expect("a positive version");
        let check = Transaction::new().check(subject(1).key(), Expect::Version(top));
        assert_eq!(
            store.commit(check),
            Ok(()),
            "a matching check at the top passes"
        );
        let at_top = put(subject(2)).put(subject(1), Expect::Version(top));
        assert_eq!(
            store.commit(at_top),
            Err(CommitError::Conflict(subject(1).key()))
        );
        assert_eq!(store.fault(), None);
        assert_eq!(
            store.get(&subject(2).key()),
            Ok(None),
            "the earlier put rolled back"
        );
        let held = store
            .get(&subject(1).key())
            .expect("a read")
            .expect("the row");
        assert_eq!((held.version(), held.record()), (top, &subject(1)));
        assert_eq!(
            store.commit(put(subject(3))),
            Ok(()),
            "the writer still commits"
        );
        drop(store);
        remove(&dir);
    }

    /// A settled wait leaves the open-wait index: its column holds the task's 16 bytes while it is open and SQL
    /// null once a versioned put settles it.
    #[test]
    fn a_settled_wait_leaves_the_open_wait_index() {
        let owner = task(1);
        let correlation = CorrelationId::mint(at(), 5).expect("an id time inside the id range");
        let open = Wait::new(
            correlation,
            owner.id,
            Trigger::CompletionEvent,
            at(),
            CancelRule::WithTask,
            scope(),
            CompartmentId::of(scope()),
            at(),
        );
        let (dir, store) = store_with("settled-wait", Record::Wait(open.clone()));
        let column = || -> (i64, Vec<u8>, Option<Vec<u8>>) {
            connect(&dir)
                .query_row(
                    "SELECT version, body, open_wait_task FROM record",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .expect("the wait's row")
        };
        let body = tod_core::records::encode(&Record::Wait(open.clone())).expect("a body");
        assert_eq!(column(), (1, body, Some(owner.id.to_bytes().to_vec())));
        let mut settled = open;
        settled.state = WaitState::Completed;
        let update = Transaction::new().put(Record::Wait(settled.clone()), Expect::Version(1));
        store.commit(update).expect("the settled wait lands");
        let body = tod_core::records::encode(&Record::Wait(settled)).expect("a body");
        assert_eq!(column(), (2, body, None));
        drop(store);
        remove(&dir);
    }

    /// A stored body one byte past `MAX_BODY_LEN`, or twice that bound, is damage to a read, and a scan stops at
    /// the first row it refuses. The engine loads either cell, within its own bound, and the adapter refuses it
    /// with the code 0 of a check of its own.
    #[test]
    fn an_oversized_stored_body_is_damage() {
        use tod_core::records::{FormError, decode};
        let bound = tod_core::records::MAX_BODY_LEN;
        for len in [bound + 1, 2 * bound] {
            let (dir, store) = store_with("oversized-body", subject(1));
            store
                .commit(put(subject(2)))
                .expect("a second subject lands");
            drop(store);
            let key = subject(1).key().to_bytes();
            connect(&dir)
                .execute(
                    "UPDATE record SET body = CAST(body || zeroblob(?1 - length(body)) AS BLOB) WHERE key = ?2",
                    rusqlite::params![i64::try_from(len).expect("a SQLite integer"), key],
                )
                .expect("pad the encoded subject past the body bound");
            let body: Vec<u8> = connect(&dir)
                .query_row("SELECT body FROM record WHERE key = ?1", [key], |row| {
                    row.get(0)
                })
                .expect("read the stored subject body");
            assert_eq!(body.len(), len);
            assert_eq!(decode(RecordKind::Subject, &body), Err(FormError::TooLarge));
            let reader = SqliteStore::open(&dir, clock()).expect("open");
            let read = reader
                .get(&subject(1).key())
                .expect_err("an oversized body");
            assert_eq!(read.kind(), PortErrorKind::Unavailable, "{len}");
            assert_eq!(
                fault_of(&reader),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{len}"
            );
            let scanner = SqliteStore::open(&dir, clock()).expect("open");
            let scan = scanner.scan(tod_core::ports::record_store::RecordKind::Subject);
            assert_eq!(
                scan.map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable),
                "{len}"
            );
            drop((reader, scanner));
            remove(&dir);
        }
    }

    /// A paged read whose selector column names another valid id than its active body does is damage, and the
    /// whole page fails although a genuine match sorts first.
    #[test]
    fn a_selector_that_names_another_id_is_damage() {
        use tod_core::ports::record_store::PageLimit;
        let page = PageLimit::new(8).expect("a page limit");
        let (first, second) = (
            CorrelationId::mint(at(), 6).expect("an id time inside the id range"),
            CorrelationId::mint(at(), 7).expect("an id time inside the id range"),
        );
        let mut genuine = event(1, "genuine");
        genuine.correlation_id = Some(second);
        let mut other = event(2, "other");
        other.correlation_id = Some(first);
        let (owner, stranger) = (task(3), task(4));
        let wait = |correlation, task: &Task| {
            Wait::new(
                correlation,
                task.id,
                Trigger::CompletionEvent,
                at(),
                CancelRule::WithTask,
                scope(),
                CompartmentId::of(scope()),
                at(),
            )
        };
        let (mine, theirs) = (wait(first, &owner), wait(second, &stranger));
        let key = |record: Record| hex(&record.key().to_bytes());
        let cases = [
            (
                format!(
                    "UPDATE record SET pending_correlation = x'{}' WHERE key = x'{}'",
                    hex(&second.to_bytes()),
                    key(Record::Event(other.clone()))
                ),
                true,
            ),
            (
                format!(
                    "UPDATE record SET open_wait_task = x'{}' WHERE key = x'{}'",
                    hex(&owner.id.to_bytes()),
                    key(Record::Wait(theirs.clone()))
                ),
                false,
            ),
        ];
        for (edit, by_correlation) in cases {
            let dir = fresh("selector-damage");
            let store = SqliteStore::create(&dir, clock()).expect("create");
            let records = [
                Record::Event(genuine.clone()),
                Record::Event(other.clone()),
                Record::Task(owner.clone()),
                Record::Task(stranger.clone()),
                Record::Wait(mine.clone()),
                Record::Wait(theirs.clone()),
            ];
            let all = records.into_iter().fold(Transaction::new(), |all, record| {
                all.put(record, Expect::Absent)
            });
            store.commit(all).expect("the records land");
            let read = |store: &SqliteStore| {
                let rows = if by_correlation {
                    store.pending_events_by_correlation(second, None, page)
                } else {
                    store.open_waits_of_task(owner.id, None, page)
                };
                rows.map(|rows| rows.len()).map_err(|error| error.kind())
            };
            assert_eq!(
                read(&store),
                Ok(1),
                "{edit}: the genuine match reads before the edit"
            );
            sql(&dir, &edit);
            assert_eq!(read(&store), Err(PortErrorKind::Unavailable), "{edit}");
            assert_eq!(
                fault_of(&store),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{edit}"
            );
            drop(store);
            remove(&dir);
        }
    }

    /// A handle whose open ran a layout step commits, since its checks keep the schema of the new layout.
    #[test]
    fn a_handle_opened_across_a_layout_step_commits() {
        let (dir, store) = store_with("stepped-commit", subject(1));
        drop(store);
        let steps = super::after_steps(&[super::SECOND_STEP]);
        let stepped =
            SqliteStore::with_steps(connect(&dir), clock(), &steps).expect("move to layout 5");
        assert_eq!(stepped.commit(put(subject(2))), Ok(()));
        assert_eq!(stepped.fault(), None);
        drop(stepped);
        remove(&dir);
    }

    /// `fault()` reads the handle's state alone and leaves a transaction a panic left open, and the next commit
    /// rolls it back and quarantines the handle.
    #[test]
    fn a_commit_settles_a_transaction_left_open() {
        let (dir, store) = store_with("commit-settles", subject(1));
        super::live(&store.raw())
            .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;")
            .expect("leave a transaction open");
        assert_eq!(
            store.fault(),
            None,
            "fault() reads the handle's state alone"
        );
        assert!(
            !super::live(&store.raw()).is_autocommit(),
            "the transaction still stands"
        );
        assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
        assert_eq!(
            fault_of(&store),
            Some((Phase::Rollback, ErrorClass::Other, 0))
        );
        assert!(
            super::live(&store.raw()).is_autocommit(),
            "the commit rolled it back"
        );
        assert_eq!(super::mark(&dir), 0, "the open transaction's write is gone");
        drop(store);
        remove(&dir);
    }

    #[test]
    fn an_ignored_begin_or_commit_returns_with_the_handle_in_autocommit() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};

        for (ignored, phase) in [
            (TransactionOperation::Begin, Phase::Begin),
            // The binding reports `COMMIT` to the authorizer as `TransactionOperation::Unknown`.
            (TransactionOperation::Unknown, Phase::Commit),
        ] {
            let (dir, store) = store_with("ignored-boundary", subject(1));
            let hook = move |context: AuthContext<'_>| match context.action {
                AuthAction::Transaction { operation } if operation == ignored => {
                    Authorization::Ignore
                }
                _ => Authorization::Allow,
            };
            store
                .raw()
                .connection
                .as_mut()
                .expect("a live connection")
                .authorizer(Some(hook))
                .expect("install the authorizer");
            assert_eq!(
                store.commit(put(subject(2))),
                Err(CommitError::Unavailable),
                "{phase}"
            );
            assert!(
                super::live(&store.raw()).is_autocommit(),
                "{phase}: no transaction stays open"
            );
            assert_eq!(fault_of(&store), Some((phase, ErrorClass::Other, 0)));
            drop(store);
            remove(&dir);
        }
    }

    #[test]
    fn a_read_of_the_mark_with_no_settle_ahead_of_it_refuses_an_open_transaction() {
        let (dir, store) = store_with("open-read", subject(1));
        let mut inner = store.raw();
        super::live(&inner)
            .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;")
            .expect("leave a transaction open");
        let read = inner.mark().map_err(|error| error.kind());
        assert_eq!(
            read,
            Err(PortErrorKind::Unavailable),
            "the read behind no settle"
        );
        assert!(
            !super::live(&inner).is_autocommit(),
            "the refused read leaves the transaction"
        );
        assert!(
            inner.fault.is_none(),
            "the refused read quarantines nothing"
        );
        drop(inner);
        assert!(store.now().is_ok(), "now settles ahead of its read");
        assert_eq!(
            fault_of(&store),
            Some((Phase::Rollback, ErrorClass::Other, 0)),
            "the settle quarantines"
        );
        assert_eq!(super::mark(&dir), 0, "the open transaction's write is gone");
        drop(store);
        remove(&dir);
    }

    /// A record cell of another storage class, a version stored as text or a pending time stored as text, is
    /// damage: the read returns `Unavailable`, the fault names the read, and the next commit is refused.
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
            unstrict(&dir, "record", "\n) STRICT", "\n)", edit);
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
            remove(&dir);
        }
    }

    /// An index column that disagrees with its row's body is damage: each indexed read that returns records
    /// checks that the decoded record holds the entry the read selected it by.
    #[test]
    fn an_index_column_that_disagrees_with_its_body_is_damage() {
        use tod_core::ports::record_store::{DueIndex, IndexEntry, PageLimit};
        use tod_core::records::{DestinationId, EffectKind, Operation, OperationId};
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
        let other = task(6).id;
        let deadline = CorrelationId::mint(at(), 7).expect("an id time inside the id range");
        let mut open_wait = settled.clone();
        (open_wait.correlation_id, open_wait.task) = (deadline, other);
        open_wait.state = WaitState::Open;
        let (effect, destination) = (
            EffectKind::new("report").expect("a valid label"),
            DestinationId::new("tracker").expect("a valid label"),
        );
        let compartment = CompartmentId::of(scope());
        let operation = Operation::new(
            OperationId::derive(compartment, owner.id, Serves::Goal, &effect, &destination),
            owner.id,
            ContentHash::of(b"operation"),
            destination,
            scope(),
            compartment,
            at(),
        );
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
        let retargeted = format!(
            "UPDATE record SET operation_task = x'{}' WHERE kind = 5",
            hex(&other.to_bytes())
        );
        let moved_deadline = format!(
            "UPDATE record SET open_wait_deadline = x'{}' WHERE key = x'{}'",
            hex(&(AT + 1).to_be_bytes()),
            key(Record::Wait(open_wait.clone()))
        );
        let short_time = format!(
            "UPDATE record SET claimable_from = x'00' WHERE key = x'{}'",
            key(Record::Task(owner.clone()))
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
        let by_operation_task: Read<'_> = &|store| {
            let rows = store.records_with(&IndexEntry::OperationTask(other), None, page);
            rows.map(|rows| rows.len()).map_err(|error| error.kind())
        };
        let due = |index| {
            move |store: &SqliteStore| {
                let rows = store.records_due(index, Timestamp::from_millis(u64::MAX), None, page);
                rows.map(|rows| rows.len()).map_err(|error| error.kind())
            }
        };
        let (by_deadline, by_claimable) = (
            due(DueIndex::OpenWaitDeadline),
            due(DueIndex::ClaimableFrom),
        );
        let reads: [(String, Read<'_>, usize); 6] = [
            (delivery, by_delivery, 1),
            (pending, by_correlation, 0),
            (open, by_task, 0),
            (retargeted, by_operation_task, 0),
            (moved_deadline, &by_deadline, 1),
            (short_time, &by_claimable, 1),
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
                Record::Wait(open_wait.clone()),
                Record::Operation(operation.clone()),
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
            remove(&dir);
        }
    }

    /// A due read past the largest time with a cursor of a later kind answers as the other reads do: an empty
    /// page on a live and on a quarantined handle, and `Unavailable` once the handle closed its connection.
    #[test]
    fn a_due_read_past_the_largest_time_takes_the_handles_checks() {
        use tod_core::ports::record_store::{DueIndex, PageLimit};
        use tod_core::records::Key;
        let dir = fresh("due-past-the-end");
        let store = SqliteStore::create(&dir, clock()).expect("create");
        let held = task(1);
        store
            .commit(put(Record::Task(held.clone())))
            .expect("a task lands");
        let last = Timestamp::from_millis(u64::MAX);
        let wait = CorrelationId::mint(at(), 2).expect("an id time inside the id range");
        let after = (last, Key::Wait(wait));
        let read = |store: &SqliteStore| {
            let rows =
                store.records_due(DueIndex::ClaimableFrom, last, Some(&after), PageLimit::MAX);
            rows.map_err(|error| error.kind())
        };
        assert_eq!(read(&store), Ok(Vec::new()), "a live handle");
        store.raw().fault = Some(crate::Fault::other(Phase::Commit));
        assert_eq!(read(&store), Ok(Vec::new()), "a quarantined handle");
        drop(store.raw().connection.take().map(Connection::close));
        assert_eq!(
            read(&store),
            Err(PortErrorKind::Unavailable),
            "a closed handle"
        );
        let get = store.get(&Key::Task(held.id)).map_err(|error| error.kind());
        assert_eq!(
            get,
            Err(PortErrorKind::Unavailable),
            "the other reads answer alike"
        );
        drop(store);
        remove(&dir);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// A summary whose count and time disagree is damage, also when a valid time of the same source stands
    /// beside the damaged one.
    #[test]
    fn a_summary_beside_a_damaged_time_is_damage() {
        let (older, newer) = (event(1, "older"), event(2, "newer"));
        let source = older.delivery_id.source().clone();
        let key = hex(&Record::Event(older.clone()).key().to_bytes());
        let edits = [
            format!(
                "PRAGMA ignore_check_constraints = ON; UPDATE record SET pending_since = NULL WHERE key = x'{key}'"
            ),
            format!("UPDATE record SET pending_since = 'late' WHERE key = x'{key}'"),
        ];
        for edit in edits {
            let (dir, store) = store_with("summary-damage", Record::Event(older.clone()));
            store
                .commit(put(Record::Event(newer.clone())))
                .expect("the newer event lands");
            drop(store);
            if edit.starts_with("PRAGMA") {
                sql(&dir, &edit);
            } else {
                unstrict(&dir, "record", "\n) STRICT", "\n)", &edit);
            }
            let store = SqliteStore::open(&dir, clock()).expect("open");
            let summary = store
                .pending_event_summary(&source)
                .expect_err("a damaged time");
            assert_eq!(summary.kind(), PortErrorKind::Unavailable, "{edit}");
            assert_eq!(
                fault_of(&store),
                Some((Phase::Read, ErrorClass::Corrupt, 0)),
                "{edit}"
            );
            assert_eq!(store.commit(put(subject(3))), Err(CommitError::Unavailable));
            drop(store);
            remove(&dir);
        }
    }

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
        remove(&dir);
    }

    /// A pending event with a correlation id stores its delivery bytes, its source's text, its `created_at` and
    /// the id's 16 bytes; put again as handled it keeps the delivery bytes and clears the pending columns.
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
        remove(&dir);
    }

    /// An `Expect::Version` above `i64::MAX` conflicts even when its low 63 bits equal the stored version. The
    /// companion put rolls back and the row keeps its version.
    #[test]
    fn an_expected_version_past_the_engine_integer_conflicts() {
        let (dir, store) = store_with("unfit-version", subject(1));
        for unfit in [(1 << 63) + 1, 1 << 63, u64::MAX] {
            let update = put(subject(2)).put(subject(1), Expect::Version(unfit));
            assert_eq!(
                store.commit(update),
                Err(CommitError::Conflict(subject(1).key())),
                "a put under Version({unfit})"
            );
            assert_eq!(store.fault(), None, "Version({unfit}) quarantines nothing");
        }
        let check = Transaction::new().check(subject(1).key(), Expect::Version((1 << 63) + 1));
        assert_eq!(
            store.commit(check.put(subject(2), Expect::Absent)),
            Err(CommitError::Conflict(subject(1).key())),
            "a check under a version past the engine's integer"
        );
        let held = store
            .get(&subject(1).key())
            .expect("a read")
            .expect("the row");
        assert_eq!((held.version(), held.record()), (1, &subject(1)));
        assert_eq!(
            store.get(&subject(2).key()),
            Ok(None),
            "the companion put rolled back"
        );
        drop(store);
        remove(&dir);
    }

    /// Each indexed read names its index in its statement. A handle that is open while a peer drops the index
    /// returns `Unavailable` from that read.
    #[test]
    fn a_read_whose_index_is_missing_fails_at_once() {
        use tod_core::ports::record_store::PageLimit;
        let page = PageLimit::new(8).expect("a page limit");
        let correlation = CorrelationId::mint(at(), 5).expect("an id time inside the id range");
        let mut pending = event(1, "pending");
        pending.correlation_id = Some(correlation);
        let owner = task(2);
        let open = Wait::new(
            CorrelationId::mint(at(), 6).expect("an id time inside the id range"),
            owner.id,
            Trigger::CompletionEvent,
            at(),
            CancelRule::WithTask,
            scope(),
            CompartmentId::of(scope()),
            at(),
        );
        type Read<'a> = &'a dyn Fn(&SqliteStore) -> Result<usize, PortErrorKind>;
        let by_delivery: Read<'_> = &|store| {
            let row = store.event_by_delivery(&pending.delivery_id);
            row.map(|row| usize::from(row.is_some()))
                .map_err(|error| error.kind())
        };
        let summary: Read<'_> = &|store| {
            let summary = store.pending_event_summary(pending.delivery_id.source());
            summary
                .map(|summary| summary.count())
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
            ("record_delivery", by_delivery),
            ("record_pending_source", summary),
            ("record_pending_correlation", by_correlation),
            ("record_open_wait_task", by_task),
        ];
        for (index, read) in reads {
            let dir = fresh("missing-index");
            let store = SqliteStore::create(&dir, clock()).expect("create");
            let records = [
                Record::Event(pending.clone()),
                Record::Task(owner.clone()),
                Record::Wait(open.clone()),
            ];
            let all = records.into_iter().fold(Transaction::new(), |all, record| {
                all.put(record, Expect::Absent)
            });
            store.commit(all).expect("the records land");
            assert_eq!(read(&store), Ok(1), "{index}: the read finds its one match");
            sql(&dir, &format!("DROP INDEX {index}"));
            assert_eq!(
                read(&store),
                Err(PortErrorKind::Unavailable),
                "{index}: the read fails once its index is gone"
            );
            drop(store);
            remove(&dir);
        }
    }

    /// `MAX_BODY_LEN` bounds the event body alone; all applicable event index columns occupy additional space.
    #[test]
    fn an_event_with_all_applicable_index_columns_set_lands_at_the_body_bound() {
        use tod_core::ports::record_store::{PageLimit, Versioned};
        use tod_core::records::{MAX_BODY_LEN, SubjectId, encode};
        let source = SourceId::new(&"s".repeat(256)).expect("a source of 256 bytes");
        let correlation = CorrelationId::mint(at(), 9).expect("an id time inside the id range");
        let subject_id = SubjectId::mint(at(), 1).expect("an id time inside the id range");
        let wide = |key_len: usize, subjects: usize| {
            let key = DeliveryKey::new(&"k".repeat(key_len)).expect("a key of at most 256 bytes");
            let mut event = event(1, "wide");
            event.delivery_id = DeliveryId::new(source.clone(), key);
            event.correlation_id = Some(correlation);
            event.subjects = vec![subject_id; subjects];
            event
        };
        let fits = |event: &Event| {
            let body = encode(&Record::Event(event.clone()));
            body.map(|body| body.len()).ok()
        };
        let length = |event: &Event| fits(event).expect("an event within the bound encodes");
        let each = length(&wide(236, 1)) - length(&wide(236, 0));
        let mut subjects = (MAX_BODY_LEN - length(&wide(236, 0)) - 8) / each;
        while fits(&wide(236, subjects + 1)).is_some() {
            subjects += 1;
        }
        let rest = MAX_BODY_LEN - length(&wide(236, subjects));
        let pending = wide(236 + rest, subjects);
        assert_eq!(
            length(&pending),
            MAX_BODY_LEN,
            "the event's body is at the bound"
        );
        let dir = fresh("widest-row");
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        let store = SqliteStore::open(&dir, clock()).expect("open");
        let key = Record::Event(pending.clone()).key();
        assert_eq!(
            store.commit(put(Record::Event(pending.clone()))),
            Ok(()),
            "the row lands"
        );
        let row = Some(Versioned::new(Record::Event(pending.clone()), 1));
        assert_eq!(store.get(&key), Ok(row.clone()), "the row reads back whole");
        assert_eq!(
            store.event_by_delivery(&pending.delivery_id),
            Ok(row.clone())
        );
        let page = PageLimit::new(8).expect("a page limit");
        assert_eq!(
            store.pending_events_by_correlation(correlation, None, page),
            Ok(row.into_iter().collect())
        );
        let mut handled = pending;
        handled.status = EventStatus::Handled;
        assert_eq!(
            length(&handled),
            MAX_BODY_LEN,
            "the handled body is at the bound"
        );
        let update = Transaction::new().put(Record::Event(handled.clone()), Expect::Version(1));
        assert_eq!(store.commit(update), Ok(()), "the row lands again");
        let row = Some(Versioned::new(Record::Event(handled), 2));
        assert_eq!(store.get(&key), Ok(row));
        assert_eq!(store.fault(), None);
        drop(store);
        remove(&dir);
    }

    /// A row's `RecordKind` and key bytes together identify it. A subject and a task with equal key bytes stand
    /// in two rows: an update of one under its version leaves the other at its version and body.
    #[test]
    fn a_put_changes_the_row_of_its_own_kind_alone() {
        use tod_core::ports::record_store::Versioned;
        use tod_core::records::Alias;
        let owner = Record::Task(task(7));
        let held = subject(7);
        assert_eq!(
            owner.key().to_bytes(),
            held.key().to_bytes(),
            "the two kinds' keys hold the same bytes"
        );
        let (dir, store) = store_with("same-key-bytes", owner.clone());
        assert_eq!(store.commit(put(held.clone())), Ok(()), "the subject lands");
        let Record::Subject(mut revised) = held else {
            unreachable!("a subject");
        };
        revised
            .aliases
            .push(Alias::new("revised").expect("a valid alias"));
        let revised = Record::Subject(revised);
        let update = Transaction::new().put(revised.clone(), Expect::Version(1));
        assert_eq!(store.commit(update), Ok(()), "the subject's update lands");
        let task_row = Versioned::new(owner.clone(), 1);
        let subject_row = Versioned::new(revised.clone(), 2);
        assert_eq!(
            store.get(&owner.key()),
            Ok(Some(task_row.clone())),
            "the task's row stays"
        );
        assert_eq!(store.get(&revised.key()), Ok(Some(subject_row.clone())));
        assert_eq!(store.scan(RecordKind::Task), Ok(vec![task_row]));
        assert_eq!(store.scan(RecordKind::Subject), Ok(vec![subject_row]));
        let stale = Transaction::new().put(owner.clone(), Expect::Version(2));
        assert_eq!(
            store.commit(stale),
            Err(CommitError::Conflict(owner.key())),
            "the task's version is its own, not the subject's"
        );
        assert_eq!(store.fault(), None);
        drop(store);
        remove(&dir);
    }

    fn listing(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("list the store directory")
            .map(|entry| {
                let entry = entry.expect("an entry");
                let kind = entry.file_type().expect("an entry's own type");
                assert!(kind.is_file(), "{:?} is a regular file", entry.file_name());
                (
                    entry.file_name(),
                    std::fs::read(entry.path()).expect("read an entry"),
                )
            })
            .collect();
        entries.sort();
        entries
    }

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
            remove(&dir);
        }
    }
}

#[test]
fn create_returns_a_handle_with_the_engine_settings() {
    let dir = fresh("created-settings");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let inner = store.inner.lock().expect("lock");
    let read = |pragma: &str| -> i64 {
        live(&inner)
            .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .expect("read the setting")
    };
    assert_eq!(
        inner.wait,
        Some(std::time::Duration::from_millis(5_000)),
        "create's handle's wait, where its busy timeout read 5000"
    );
    assert_eq!((read("synchronous"), read("busy_timeout")), (2, 0));
    let mode: String = live(&inner)
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode");
    assert_eq!(mode, "wal");
    drop(inner);
    drop(store);
    remove(&dir);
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
    remove(&dir);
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
            after_steps(&[SECOND_STEP, FAILING_STEP]),
            false,
            failed(rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY),
        ),
        (
            "freezing-step-log",
            after_steps(&[SECOND_STEP, FREEZING_STEP]),
            false,
            failed(1811),
        ),
        (
            "ignored-marker-log",
            after_steps(&[IGNORING_STEP]),
            false,
            OpenError::Meta,
        ),
        (
            "refused-commit-log",
            after_steps(&[DEFERRED_VIOLATION]),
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
        remove(&dir);
    }
}

/// The scratch helper's teardown checks each directory without following a link before it goes one level in,
/// and a name of more than one component fails the case with the path.
mod teardown {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use super::scratch::Scratch;
    use super::unit_parent as parent;

    const SENTINEL: &[u8] = b"a store file outside the case";

    fn message(run: impl FnOnce()) -> String {
        let panic = catch_unwind(AssertUnwindSafe(run)).expect_err("the call fails the case");
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .expect("a panic message")
    }

    /// A case directory outside the case under test, with a store directory whose store file is the sentinel.
    fn outside(name: &str) -> (Scratch, PathBuf) {
        let mut outside = Scratch::new(&parent(), name);
        let store = outside.store("store");
        fs::create_dir(&store).expect("make the outside store directory");
        fs::write(store.join("store.db"), SENTINEL).expect("write the sentinel");
        (outside, store)
    }

    fn sentinel_stands(store: &Path) {
        let found = fs::read(store.join("store.db")).expect("the sentinel stands");
        assert_eq!(found, SENTINEL);
    }

    #[test]
    fn a_link_at_a_recorded_directory_stops_teardown_before_any_unlink() {
        let (outside, target) = outside("teardown-outside");
        let mut case = Scratch::new(&parent(), "teardown-linked-store");
        let root = case.path().to_path_buf();
        let fixture = case.made_dir(Scratch::CASE, "fixture");
        let store = case.store_in(fixture, "store");
        fs::create_dir(case.dir_path(fixture)).expect("make the fixture directory");
        symlink(&target, &store).expect("plant a link at the store directory");
        let refused = message(move || case.remove());
        assert!(refused.contains(&store.display().to_string()), "{refused}");
        sentinel_stands(&target);
        fs::remove_file(&store).expect("remove the link");
        fs::remove_dir(store.parent().expect("the fixture")).expect("remove the fixture");
        fs::remove_dir(&root).expect("remove the case directory");

        let mut case = Scratch::new(&parent(), "teardown-linked-fixture");
        let root = case.path().to_path_buf();
        let fixture = case.made_dir(Scratch::CASE, "fixture");
        case.store_in(fixture, "store");
        let linked = case.dir_path(fixture);
        symlink(target.parent().expect("the outside case"), &linked)
            .expect("plant a link at the fixture directory");
        let refused = message(move || case.remove());
        assert!(refused.contains(&linked.display().to_string()), "{refused}");
        sentinel_stands(&target);
        fs::remove_file(&linked).expect("remove the link");
        fs::remove_dir(&root).expect("remove the case directory");
        outside.remove();
    }

    #[test]
    fn a_case_directory_replaced_by_a_link_stops_teardown() {
        let (outside, target) = outside("teardown-outside-root");
        let mut case = Scratch::new(&parent(), "teardown-linked-root");
        let root = case.path().to_path_buf();
        case.store("store");
        fs::remove_dir(&root).expect("remove the case directory");
        symlink(target.parent().expect("the outside case"), &root)
            .expect("plant a link at the case directory");
        let refused = message(move || case.remove());
        assert!(refused.contains(&root.display().to_string()), "{refused}");
        sentinel_stands(&target);
        fs::remove_file(&root).expect("remove the link");
        outside.remove();
    }

    fn born(path: &Path) -> SystemTime {
        fs::symlink_metadata(path)
            .and_then(|found| found.created())
            .expect("read a birth time")
    }

    /// A case whose directory is born after `than`, so a directory moved in from `than` is older than the case.
    fn newer_case(name: &str, than: &Path) -> Scratch {
        for _ in 0..100_000 {
            let case = Scratch::new(&parent(), name);
            if born(case.path()) > born(than) {
                return case;
            }
            case.remove();
        }
        panic!("no case directory is born after {}", than.display());
    }

    /// A directory that stood before the case, moved to a recorded name, stops teardown before it unlinks
    /// anything inside: at a store directory and at a directory that holds one.
    #[test]
    fn an_older_directory_at_a_recorded_name_stops_teardown_before_any_unlink() {
        let (outside, target) = outside("teardown-outside-older");
        let mut case = newer_case("teardown-moved-store", &target);
        let root = case.path().to_path_buf();
        let store = case.store("store");
        fs::rename(&target, &store).expect("move the outside store directory in");
        let refused = message(move || case.remove());
        assert!(refused.contains(&store.display().to_string()), "{refused}");
        sentinel_stands(&store);
        fs::rename(&store, &target).expect("move the outside store directory back");
        fs::remove_dir(&root).expect("remove the case directory");

        let mut case = newer_case("teardown-moved-fixture", &target);
        let root = case.path().to_path_buf();
        let fixture = case.made_dir(Scratch::CASE, "fixture");
        case.store_in(fixture, "store");
        let moved = case.dir_path(fixture);
        let outside_case = target.parent().expect("the outside case").to_path_buf();
        fs::rename(&outside_case, &moved).expect("move the outside case in");
        let refused = message(move || case.remove());
        assert!(refused.contains(&moved.display().to_string()), "{refused}");
        sentinel_stands(&moved.join("store"));
        fs::rename(&moved, &outside_case).expect("move the outside case back");
        fs::remove_dir(&root).expect("remove the case directory");
        outside.remove();
    }

    #[test]
    fn a_name_of_more_than_one_component_fails_the_case() {
        let mut case = Scratch::new(&parent(), "teardown-names");
        let root = case.path().to_path_buf();
        for name in ["a/b", "..", ".", "/absolute", "", "a/"] {
            let refused = message(|| {
                case.store(name);
            });
            assert!(
                refused.contains(&root.display().to_string()),
                "{name}: {refused}"
            );
            let refused = message(|| {
                case.made_dir(Scratch::CASE, name);
            });
            assert!(
                refused.contains("names no single entry"),
                "{name}: {refused}"
            );
        }
        let refused = message(|| {
            Scratch::new(&parent(), "../escape");
        });
        assert!(refused.contains("names no single entry"), "{refused}");
        case.remove();
    }

    #[test]
    fn a_planted_entry_that_left_its_name_or_changed_its_type_stops_teardown_before_any_unlink() {
        for (link_recorded, replaced) in [(true, true), (false, true), (true, false)] {
            let mut case = Scratch::new(&parent(), "teardown-changed-planted");
            let root = case.path().to_path_buf();
            let first = root.join("first");
            fs::File::create_new(&first).expect("make a regular file");
            case.planted("first");
            let (planted, other) = (root.join("planted"), root.join("other"));
            let (link, file) = if link_recorded {
                (&planted, &other)
            } else {
                (&other, &planted)
            };
            symlink(&first, link).expect("make a link");
            fs::File::create_new(file).expect("make a second regular file");
            case.planted("planted");
            let (from, stands) = if replaced {
                (&other, &planted)
            } else {
                (&planted, &other)
            };
            fs::rename(from, stands).expect("move one entry to the other's name");
            let refused = message(move || case.remove());
            assert!(
                refused.contains(&planted.display().to_string()),
                "{refused}"
            );
            let found = fs::symlink_metadata(stands).expect("the moved entry stands");
            assert_eq!(
                found.is_symlink(),
                link_recorded != replaced,
                "the moved entry keeps its type"
            );
            assert!(first.is_file(), "the entry planted first stands");
            fs::remove_file(stands).expect("remove the moved entry");
            fs::remove_file(&first).expect("remove the first entry");
            fs::remove_dir(&root).expect("remove the case directory");
        }
    }
}

/// The directory syncs of `create`, `open` and `from_connection`, reached through their private bodies with
/// recording or failing functions, or a socket in place of a handle.
mod directory_sync {
    use std::cell::RefCell;
    use std::fs::{self, File};
    use std::io::{Error, Result};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};

    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};

    use super::scratch::Scratch;
    use super::{clock, connect, fresh, layout, remove, subject};
    use crate::{ErrorClass, FILE_NAME, OpenError, Phase, SqliteStore};

    const DIR_SYNC: &str = "sync the store directory";
    const PARENT_SYNC: &str = "sync the store directory's parent";

    /// The case's new directory under the unit tests' directory.
    fn case(name: &str) -> Scratch {
        Scratch::new(&super::unit_parent(), name)
    }

    fn socket() -> File {
        let (kept, _peer) = UnixStream::pair().expect("a socket pair");
        File::from(OwnedFd::from(kept))
    }

    /// A path that `create` opened, whether the directory it makes and the first entry inside it stood then,
    /// and the descriptor the open returned.
    type Opened = (PathBuf, bool, bool, i32);

    type Synced = (i32, bool, bool, bool);

    /// The lock belongs to the open file description and persists until its last descriptor closes.
    fn open_locked(path: &Path) -> Result<File> {
        let handle = File::open(path)?;
        handle.try_lock()?;
        Ok(handle)
    }

    fn locked(path: &Path) -> bool {
        let second = File::open(path).expect("open a second descriptor");
        matches!(second.try_lock(), Err(fs::TryLockError::WouldBlock))
    }

    /// Each path that `create` opened, with whether the store directory and `store.db` stood then and the
    /// descriptor the open returned, and each descriptor that `create` synced, with whether `store.db` and its
    /// log stood then. The last sync flag is true when a recorded open has the synced descriptor number and a
    /// lock attempt on its path returns `WouldBlock`.
    fn recorded_create(dir: &Path) -> (Vec<Opened>, Vec<Synced>) {
        let (opened, synced) = (RefCell::new(Vec::<Opened>::new()), RefCell::new(Vec::new()));
        let open = |path: &Path| -> Result<File> {
            let handle = open_locked(path)?;
            let found = (dir.exists(), dir.join(FILE_NAME).exists());
            let entry = (path.to_path_buf(), found.0, found.1, handle.as_raw_fd());
            opened.borrow_mut().push(entry);
            Ok(handle)
        };
        let sync = |handle: &File| {
            let (file, fd) = (dir.join(FILE_NAME), handle.as_raw_fd());
            let open = opened.borrow().iter().any(|o| o.3 == fd && locked(&o.0));
            let entry = (fd, file.exists(), log(dir).exists(), open);
            synced.borrow_mut().push(entry);
            handle.sync_all()
        };
        drop(SqliteStore::make(dir, clock(), &open, &sync).expect("create"));
        (opened.into_inner(), synced.into_inner())
    }

    /// SYNC-1 and SYNC-3: `create` opens the parent's handle while the store directory is absent and the
    /// directory's handle while `store.db` is absent, and syncs the descriptors those opens returned, the
    /// directory's first.
    mod create_syncs_the_handles_it_opened_before_the_entries {
        use std::os::unix::fs::symlink;

        use super::{Scratch, fs, recorded_create};

        #[test]
        fn under_a_parent_directory() {
            let mut case = super::case("create-handles");
            let dir = case.store("store");
            let (opened, synced) = recorded_create(&dir);
            let parent = case.path().to_path_buf();
            let fds = opened.iter().map(|entry| entry.3).collect::<Vec<_>>();
            assert_eq!(
                opened
                    .iter()
                    .map(|(path, dir, file, _)| (path.clone(), *dir, *file))
                    .collect::<Vec<_>>(),
                [(parent, false, false), (dir.clone(), true, false)],
                "the parent opens before the directory is made, the directory before store.db is made"
            );
            assert_eq!(
                synced,
                [(fds[1], true, true, true), (fds[0], true, true, true)],
                "each sync takes its own open's descriptor, still open, with store.db and its log standing"
            );
            case.remove();
        }

        /// A control on the base: `create` passes under a parent that is a link to a directory, and opens the
        /// parent by the link's path.
        #[test]
        fn under_a_parent_that_links_to_a_directory() {
            let mut case = super::case("create-linked-parent");
            let real = case.made_dir(Scratch::CASE, "real");
            fs::create_dir(case.dir_path(real)).expect("make the linked directory");
            case.store_in(real, "store");
            let link = case.path().join("link");
            symlink(case.dir_path(real), &link).expect("link to the directory");
            case.planted("link");
            let (opened, _) = recorded_create(&link.join("store"));
            assert!(
                opened.iter().any(|entry| entry.0 == link),
                "the link's path is among the paths opened: {opened:?}"
            );
            case.remove();
        }
    }

    /// SYNC-1 and SYNC-3, a control on the base: a failed sync, a socket as the directory's handle and a
    /// handle that cannot be opened each answer `Failed` at that sync's step, and no further sync runs.
    #[test]
    fn a_failed_directory_sync_stops_create() {
        let failed = |step, code| OpenError::Failed {
            step,
            class: ErrorClass::Io,
            code,
        };
        for (failing, step) in [DIR_SYNC, PARENT_SYNC].into_iter().enumerate() {
            let dir = fresh("failed-create-sync");
            let calls = RefCell::new(0);
            let sync = |handle: &File| {
                *calls.borrow_mut() += 1;
                if *calls.borrow() > failing {
                    return Err(Error::from_raw_os_error(5));
                }
                handle.sync_all()
            };
            let answer = SqliteStore::make(&dir, clock(), &|path: &Path| File::open(path), &sync);
            assert_eq!(
                (answer.map(drop), calls.into_inner()),
                (Err(failed(step, 5)), failing + 1),
                "create stops at the sync that failed and runs no further sync"
            );
            assert!(
                log(&dir).exists(),
                "the failed create closed with its log kept"
            );
            let left = (names(&dir), log_length(&dir));
            let reopened = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(
                reopened,
                Err(OpenError::ApplicationId { found: 0 }),
                "the failed sync stopped create ahead of the layout"
            );
            assert_eq!(
                left,
                (engine_names(), Some(0)),
                "the failed create left the store file, the index and an empty log"
            );
            remove(&dir);
        }
        let dir = fresh("socket-create-sync");
        let open = |path: &Path| {
            if path == dir {
                Ok(socket())
            } else {
                File::open(path)
            }
        };
        let answer = SqliteStore::make(&dir, clock(), &open, &File::sync_all).map(drop);
        assert_eq!(
            answer,
            Err(failed(DIR_SYNC, 22)),
            "a socket answers the system's own error"
        );
        assert!(
            log(&dir).exists(),
            "the failed create closed with its log kept"
        );
        remove(&dir);
        for parent in [true, false] {
            let dir = fresh("failed-create-open");
            let failing = if parent {
                dir.parent().expect("a parent")
            } else {
                &dir
            };
            let step = if parent { PARENT_SYNC } else { DIR_SYNC };
            let open = |path: &Path| {
                if path == failing {
                    return Err(Error::from_raw_os_error(13));
                }
                File::open(path)
            };
            let syncs = RefCell::new(0);
            let sync = |handle: &File| {
                *syncs.borrow_mut() += 1;
                handle.sync_all()
            };
            let answer = SqliteStore::make(&dir, clock(), &open, &sync).map(drop);
            assert_eq!(
                (answer, dir.is_dir(), syncs.into_inner()),
                (Err(failed(step, 13)), true, usize::from(parent)),
                "the open's class and code are answered at its sync's step, with the directory standing, \
                 behind the directory's passed sync where the parent's open failed"
            );
            assert!(
                log(&dir).exists(),
                "the failed create closed with its log kept"
            );
            let left = (names(&dir), log_length(&dir));
            let reopened = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(
                reopened,
                Err(OpenError::ApplicationId { found: 0 }),
                "the failed open of a handle stopped create ahead of the layout"
            );
            assert_eq!(
                left,
                (engine_names(), Some(0)),
                "the failed create left the store file, the index and an empty log"
            );
            remove(&dir);
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names = fs::read_dir(dir)
            .expect("read the store directory")
            .map(|entry| entry.expect("read an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// `read_layout` uses a separate connection to observe the committed application ID and schema row count.
    fn read_layout(dir: &Path) -> (i64, i64) {
        let reader = connect(dir);
        let read = |sql| reader.query_one(sql, [], |row| row.get::<_, i64>(0));
        let id = read("PRAGMA main.application_id").expect("read the application id");
        let count = read("SELECT count(*) FROM main.sqlite_schema").expect("count the schema rows");
        (id, count)
    }

    fn engine_names() -> Vec<String> {
        let name = |suffix| format!("{FILE_NAME}{suffix}");
        vec![name(""), name("-shm"), name("-wal")]
    }

    fn log_length(dir: &Path) -> Option<u64> {
        fs::metadata(log(dir)).map(|log| log.len()).ok()
    }

    fn write_lock_is_free(dir: &Path) -> bool {
        let taken = connect(dir).execute_batch("BEGIN IMMEDIATE; ROLLBACK");
        taken.is_ok()
    }

    #[test]
    fn create_syncs_its_names_before_the_layout_commits() {
        let dir = fresh("create-names-first");
        let three = engine_names();
        let seen = RefCell::new(Vec::new());
        let sync = |handle: &File| {
            let (found, log) = (names(&dir), log_length(&dir));
            let at = (found, read_layout(&dir), log, write_lock_is_free(&dir));
            seen.borrow_mut().push(at);
            handle.sync_all()
        };
        let open = |path: &Path| File::open(path);
        let store = SqliteStore::make(&dir, clock(), &open, &sync).expect("create");
        let at = (three.clone(), (0, 0), Some(0), true);
        assert_eq!(
            seen.into_inner(),
            [at.clone(), at],
            "each directory sync sees the three names, a store file with no layout, an empty log and a free \
             write lock"
        );
        let after = names(&dir);
        let (id, count) = read_layout(&dir);
        assert_eq!(
            names(&dir),
            three,
            "behind the read, with the handle alive, the directory holds the same three names"
        );
        assert_eq!(
            (after, id),
            (three, layout::APPLICATION_ID),
            "the layout stands behind the call, and the directory holds the same three names"
        );
        assert!(count > 0, "the layout's schema rows stand behind the call");
        drop(store);
        remove(&dir);
        let dir = fresh("create-read-fails");
        let shm = dir.join(format!("{FILE_NAME}-shm"));
        let synced = RefCell::new(0);
        let sync = |_: &File| {
            *synced.borrow_mut() += 1;
            Ok(())
        };
        let open = |path: &Path| {
            if path == dir {
                std::os::unix::fs::symlink(dir.join("absent"), &shm).expect("plant the link");
            }
            File::open(path)
        };
        let failed = SqliteStore::make(&dir, clock(), &open, &sync).map(drop);
        assert_eq!(
            failed,
            Err(OpenError::Failed {
                step: "switch to the write-ahead log",
                class: ErrorClass::Other,
                code: 14,
            }),
            "the read that maps the index answers at the switch's step"
        );
        assert_eq!(
            synced.into_inner(),
            0,
            "the failed read stopped create ahead of both syncs"
        );
        let header = fs::read(dir.join(FILE_NAME)).expect("read the store file");
        assert_eq!(
            header[18..20],
            [2, 2],
            "the switch committed ahead of the read"
        );
        fs::remove_file(&shm).expect("remove the planted link");
        assert_eq!(
            SqliteStore::open(&dir, clock()).map(drop),
            Err(OpenError::ApplicationId { found: 0 }),
            "the failed read stopped create ahead of the layout"
        );
        remove(&dir);
    }

    /// A store at the current layout with one committed record, closed cleanly, so that no log stands.
    fn closed_store(name: &str) -> PathBuf {
        let dir = fresh(name);
        let store = SqliteStore::create(&dir, clock()).expect("create");
        let put = Transaction::new().put(subject(1), Expect::Absent);
        store.commit(put).expect("commit one record");
        drop(store);
        assert!(!log(&dir).exists(), "a clean close removes the log");
        dir
    }

    fn log(dir: &Path) -> PathBuf {
        dir.join(format!("{FILE_NAME}-wal"))
    }

    /// `open`'s body, or the constructor's body over a connection that has run no statement.
    fn opened(
        dir: &Path,
        adopted: bool,
        open: super::super::OpenDir<'_>,
        sync: super::super::SyncDir<'_>,
    ) -> SqliteStore {
        let store = if adopted {
            SqliteStore::adopt(connect(dir), clock(), layout::STEPS, open, sync)
        } else {
            SqliteStore::enter(dir, clock(), open, sync)
        };
        store.expect("the store opens")
    }

    /// SYNC-4: the log's name is absent when the store directory's handle opens and present, on the same
    /// descriptor, when it is synced.
    fn syncs_the_handle_it_opened_before_the_log(adopted: bool) {
        let dir = closed_store("open-handle");
        let (opens, syncs) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let open = |path: &Path| -> Result<File> {
            let handle = open_locked(path)?;
            let canonical = fs::canonicalize(path)?;
            opens
                .borrow_mut()
                .push((canonical, log(&dir).exists(), handle.as_raw_fd()));
            Ok(handle)
        };
        let sync = |handle: &File| {
            let found = handle.metadata()?;
            let on_log = fs::metadata(log(&dir))
                .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()));
            let at = (handle.as_raw_fd(), log(&dir).exists(), locked(&dir), on_log);
            syncs.borrow_mut().push(at);
            handle.sync_all()
        };
        let store = opened(&dir, adopted, &open, &sync);
        let opens = opens.into_inner();
        let canonical = fs::canonicalize(&dir).expect("the directory's canonical path");
        let fd = opens.first().map_or(-1, |entry| entry.2);
        assert_eq!(
            opens,
            [(canonical, false, fd)],
            "the handle opens before the log"
        );
        let synced = syncs.into_inner();
        let entry = synced.first().map_or(-1, |at| at.0);
        assert_eq!(
            synced,
            [(entry, true, true, true), (fd, true, true, false)],
            "the log's empty entry, then that handle, still open, is synced beside the log"
        );
        assert_eq!(store.fault(), None);
        assert!(store.get(&subject(1).key()).expect("get").is_some());
        drop(store);
        remove(&dir);
    }

    #[test]
    fn an_as_found_open_syncs_the_handle_it_opened_before_the_log() {
        let dir = closed_store("open-handle-as-found");
        let (opens, syncs) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let open = |path: &Path| -> Result<File> {
            let handle = open_locked(path)?;
            let canonical = fs::canonicalize(path)?;
            opens
                .borrow_mut()
                .push((canonical, log(&dir).exists(), handle.as_raw_fd()));
            Ok(handle)
        };
        let sync = |handle: &File| {
            let found = handle.metadata()?;
            let on_log = fs::metadata(log(&dir))
                .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()));
            let at = (handle.as_raw_fd(), log(&dir).exists(), locked(&dir), on_log);
            syncs.borrow_mut().push(at);
            handle.sync_all()
        };
        let as_found = crate::Older::AsFound;
        let store = SqliteStore::enter_by(&dir, clock(), as_found, &open, &sync);
        let store = store.expect("the store opens");
        let opens = opens.into_inner();
        let canonical = fs::canonicalize(&dir).expect("the directory's canonical path");
        let fd = opens.first().map_or(-1, |entry| entry.2);
        assert_eq!(
            opens,
            [(canonical, false, fd)],
            "the handle opens before the log"
        );
        let synced = syncs.into_inner();
        let entry = synced.first().map_or(-1, |at| at.0);
        assert_eq!(
            synced,
            [(entry, true, true, true), (fd, true, true, false)],
            "the log's empty entry, then that handle, still open, is synced beside the log"
        );
        let own = layout::FORM_LEVEL.cast_unsigned();
        assert_eq!((store.form_level(), store.fault()), (own, None));
        assert!(store.get(&subject(1).key()).expect("get").is_some());
        drop(store);
        remove(&dir);
    }

    mod open_syncs_the_handle_it_opened_before_the_log {
        #[test]
        fn open() {
            super::syncs_the_handle_it_opened_before_the_log(false);
        }

        #[test]
        fn from_connection() {
            super::syncs_the_handle_it_opened_before_the_log(true);
        }
    }

    /// SYNC-4: where the store directory's handle cannot be opened or its sync fails, the call returns a
    /// handle whose fault names `DirectorySync` with the system error's class and number. The handle serves
    /// reads, answers a commit `Unavailable` with no statement, and its drop as the last connection removes
    /// the log, after which a new `open` commits.
    /// `open_fails` names the failed call, the open or the sync, and `code` the system's error number it plants:
    /// 13 for an open, 28 (no space) or 5 (an I/O error) for a sync.
    fn quarantined(adopted: bool, open_fails: bool, code: i32) {
        let dir = closed_store("open-fault");
        let (opens, syncs) = (RefCell::new(0), RefCell::new(0));
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            if open_fails {
                return Err(Error::from_raw_os_error(code));
            }
            File::open(path)
        };
        let sync = |handle: &File| {
            *syncs.borrow_mut() += 1;
            handle.sync_all()?;
            if handle.metadata()?.is_dir() {
                return Err(Error::from_raw_os_error(code));
            }
            Ok(())
        };
        let store = opened(&dir, adopted, &open, &sync);
        let fault = store.fault();
        let (class, name) = if code == 28 {
            (ErrorClass::Full, "full")
        } else {
            (ErrorClass::Io, "I/O")
        };
        let expected = (Phase::DirectorySync, class, code);
        assert_eq!(
            fault.map(|fault| (fault.phase(), fault.class(), fault.code())),
            Some(expected),
            "the fault names the directory sync"
        );
        assert_eq!(
            fault.map(|fault| fault.to_string()),
            Some(format!("directory sync failed: {name} error, code {code}")),
            "the fault's text"
        );
        assert_eq!(
            (opens.into_inner(), syncs.into_inner()),
            (1, 1 + usize::from(!open_fails)),
            "one open, the log's empty entry, and one sync of the directory where the open passed: a failed open or sync is not tried again"
        );
        assert!(
            store.get(&subject(1).key()).expect("get").is_some(),
            "reads answer"
        );
        let statements = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let traced = std::sync::Arc::clone(&statements);
        store
            .raw()
            .connection
            .as_mut()
            .expect("a live connection")
            .trace_v2(
                rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
                Some(move |event: rusqlite::trace::TraceEvent<'_>| {
                    if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                        traced.lock().expect("the trace").push(sql.to_owned());
                    }
                }),
            )
            .expect("install the trace");
        let put = Transaction::new().put(subject(2), Expect::Absent);
        assert_eq!(store.commit(put), Err(CommitError::Unavailable));
        assert!(
            statements.lock().expect("the trace").is_empty(),
            "the refused commit runs no statement"
        );
        assert!(
            store.get(&subject(1).key()).expect("get").is_some(),
            "reads answer"
        );
        assert!(
            !statements.lock().expect("the trace").is_empty(),
            "the trace records the read's statement on the handle's connection"
        );
        drop(store);
        assert!(!log(&dir).exists(), "the handle's close removes the log");
        let again = SqliteStore::open(&dir, clock()).expect("open again");
        let put = Transaction::new().put(subject(2), Expect::Absent);
        assert_eq!(again.commit(put), Ok(()), "a new open commits");
        drop(again);
        remove(&dir);
    }

    mod a_failed_directory_sync_at_open_gives_a_handle_that_serves_reads_and_answers_every_commit_unavailable {
        #[test]
        fn open_with_a_sync_that_finds_no_space() {
            super::quarantined(false, false, 28);
        }

        #[test]
        fn open_with_a_sync_that_meets_an_io_error() {
            super::quarantined(false, false, 5);
        }

        #[test]
        fn open_with_a_handle_that_cannot_be_opened() {
            super::quarantined(false, true, 13);
        }

        #[test]
        fn from_connection_with_a_sync_that_finds_no_space() {
            super::quarantined(true, false, 28);
        }

        #[test]
        fn from_connection_with_a_handle_that_cannot_be_opened() {
            super::quarantined(true, true, 13);
        }
    }

    /// SYNC-4: a connection that came to `from_connection` with its close checkpoint held keeps the log at the
    /// quarantined handle's drop. A handle that `open` made then folds the log at its drop as the last
    /// connection, and the next `open` commits.
    #[test]
    fn a_quarantined_handle_over_a_connection_that_holds_its_close_checkpoint_keeps_the_log() {
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

        let dir = closed_store("held-checkpoint-fault");
        let held = || {
            let connection = connect(&dir);
            connection
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            connection
        };
        let open = |path: &Path| File::open(path);
        let sync = |handle: &File| {
            if handle.metadata()?.is_dir() {
                return Err(Error::from_raw_os_error(5));
            }
            handle.sync_all()
        };
        let store = SqliteStore::adopt(held(), clock(), layout::STEPS, &open, &sync)
            .expect("the store opens");
        let phase = store.fault().map(|fault| fault.phase());
        assert_eq!(phase, Some(Phase::DirectorySync));
        let seeded = SqliteStore::adopt(held(), clock(), layout::STEPS, &open, &File::sync_all)
            .expect("the store opens");
        let put = Transaction::new().put(subject(3), Expect::Absent);
        assert_eq!(seeded.commit(put), Ok(()), "a record commits into the log");
        drop(seeded);
        let framed = || fs::metadata(log(&dir)).map(|found| found.len() > 0);
        assert_eq!(
            framed().ok(),
            Some(true),
            "the log holds the record's frames"
        );
        drop(store);
        assert_eq!(
            framed().ok(),
            Some(true),
            "the held close checkpoint keeps the log with its frames"
        );
        drop(SqliteStore::open(&dir, clock()).expect("open"));
        assert!(
            !log(&dir).exists(),
            "a handle that open made folds the log at its drop"
        );
        let again = SqliteStore::open(&dir, clock()).expect("open again");
        assert!(
            again.get(&subject(3).key()).expect("get").is_some(),
            "the folded log's record reads"
        );
        let put = Transaction::new().put(subject(2), Expect::Absent);
        assert_eq!(again.commit(put), Ok(()), "a new open commits");
        drop(again);
        remove(&dir);
    }

    #[test]
    fn adoption_counts_the_store_after_a_transient_metadata_failure() {
        let dir = closed_store("adopt-share-metadata");
        let main = dir.join(FILE_NAME);
        let away = dir.join("away");
        let connection = connect(&dir);
        fs::rename(&main, &away).expect("move the store file aside");
        let open = |path: &Path| {
            fs::rename(&away, &main)?;
            File::open(path)
        };
        let store = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &File::sync_all)
            .expect("adopt the restored store");
        let key = super::identity(&main);
        assert_eq!(crate::shares().get(&key).map(|entry| entry.count), Some(1));
        drop(store);
        remove(&dir);
    }

    #[test]
    fn an_open_transaction_takes_precedence_over_missing_file_metadata() {
        let dir = closed_store("adopt-transaction-metadata");
        let main = dir.join(FILE_NAME);
        let away = dir.join("away");
        let connection = connect(&dir);
        connection.execute_batch("BEGIN").expect("begin");
        fs::rename(&main, &away).expect("move the store file aside");
        let answer = SqliteStore::from_connection(connection, clock());
        fs::rename(&away, &main).expect("restore the store file");
        assert_eq!(answer.map(drop), Err(OpenError::InTransaction));
        remove(&dir);
    }

    /// `from_connection` opens no handle on a parent of the connection's path that names no directory: a
    /// regular file at the store directory's name is refused by the admission checks, with no open.
    #[test]
    fn from_connection_opens_no_parent_that_names_no_directory() {
        let dir = closed_store("adopt-file-parent");
        let away = dir.with_file_name("away");
        let connection = connect(&dir);
        fs::rename(&dir, &away).expect("move the store directory away");
        File::create_new(&dir).expect("put a regular file at the directory's name");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answer = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &File::sync_all)
            .map(drop);
        assert_eq!(
            (answer, opens.into_inner()),
            (
                Err(OpenError::Failed {
                    step: "read the store file's metadata",
                    class: ErrorClass::Io,
                    code: 20,
                }),
                0
            ),
            "the admission checks refuse the connection and no handle opens"
        );
        let file = dir.with_file_name("file");
        fs::rename(&dir, &file).expect("move the regular file to its own name");
        fs::rename(&away, &dir).expect("move the store directory back");
        let mut cases = super::cases();
        let case = cases.iter_mut().find(|case| case.0 == dir);
        case.expect("the case that fresh started").1.planted("file");
        drop(cases);
        remove(&dir);
    }

    /// `create` opens no handle on a parent that names no directory, and answers the making's own error.
    #[test]
    fn create_opens_no_parent_that_names_no_directory() {
        let mut case = case("create-file-parent");
        let file = case.path().join("file");
        File::create_new(&file).expect("put a regular file at the parent's name");
        case.planted("file");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answer =
            SqliteStore::make(&file.join("store"), clock(), &open, &File::sync_all).map(drop);
        assert_eq!(
            (answer, opens.into_inner()),
            (
                Err(OpenError::Failed {
                    step: "make the store directory",
                    class: ErrorClass::Io,
                    code: 20,
                }),
                0
            ),
            "the making answers and no handle opens"
        );
        case.remove();
    }

    /// A failed directory sync keeps the fault that quarantined the handle first.
    #[test]
    fn a_failed_directory_sync_keeps_an_earlier_fault() {
        let dir = closed_store("earlier-fault");
        let store = SqliteStore::open(&dir, clock()).expect("open");
        let earlier = crate::Fault::other(Phase::Commit);
        store.raw().fault = Some(earlier);
        let calls = RefCell::new(0);
        let sync = |_: &File| {
            *calls.borrow_mut() += 1;
            Err(Error::from_raw_os_error(5))
        };
        let store = store.synced(File::open(&dir), &sync);
        assert_eq!(
            (store.fault(), calls.into_inner()),
            (Some(earlier), 1),
            "the sync ran and failed, and the earlier fault stays"
        );
        drop(store);
        remove(&dir);
    }

    /// `open` opens the store directory's handle behind its checks by name and mode: a regular file at the
    /// directory's path answers `NotRegularFile` and a directory with a group bit `ModeBits`, each with no open.
    #[test]
    fn open_takes_no_directory_handle_ahead_of_its_checks() {
        let mut case = case("open-checks-before-handle");
        let file = case.path().join("file");
        File::create_new(&file).expect("put a regular file at the directory's path");
        case.planted("file");
        let dir = closed_store("open-mode-before-handle");
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o750))
            .expect("give the directory a group bit");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answers = (
            SqliteStore::enter(&file, clock(), &open, &File::sync_all).map(drop),
            SqliteStore::enter(&dir, clock(), &open, &File::sync_all).map(drop),
        );
        assert_eq!(
            (answers, opens.into_inner()),
            (
                (Err(OpenError::NotRegularFile), Err(OpenError::ModeBits)),
                0
            ),
            "each check answers ahead of the directory's open"
        );
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("restore the directory's mode");
        case.remove();
        remove(&dir);
    }

    /// `SqliteStore::enter` returns `OpenError::NotRegularFile` for a multiply linked log, index or journal
    /// before reaching the directory-open step.
    #[test]
    fn open_refuses_a_linked_log_ahead_of_the_directory_handle() {
        let outside = fresh("open-linked-outside");
        fs::create_dir(&outside).expect("make the linked file's directory");
        fs::set_permissions(
            &outside,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .expect("set 0700");
        let linked = outside.join(FILE_NAME);
        fs::write(&linked, [0x5a_u8; 8192]).expect("write the linked file");
        fs::set_permissions(&linked, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("set 0600");
        for suffix in ["-wal", "-shm", "-journal"] {
            let dir = closed_store("open-linked-before-handle");
            fs::hard_link(&linked, dir.join(format!("{FILE_NAME}{suffix}")))
                .expect("link the engine file's name");
            let opens = RefCell::new(0);
            let open = |path: &Path| {
                *opens.borrow_mut() += 1;
                File::open(path)
            };
            let answer = SqliteStore::enter(&dir, clock(), &open, &File::sync_all).map(drop);
            assert_eq!(
                (answer, opens.into_inner()),
                (Err(OpenError::NotRegularFile), 0),
                "{suffix}: the count answers ahead of the directory's open"
            );
            remove(&dir);
        }
        remove(&outside);
    }

    #[test]
    fn open_answers_a_write_protected_store_file_ahead_of_the_directory_handle() {
        let dir = closed_store("open-protected-before-handle");
        let path = dir.join(FILE_NAME);
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o400))
            .expect("take the owner's write bit");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answer = SqliteStore::enter(&dir, clock(), &open, &File::sync_all).map(drop);
        let refused = OpenError::Failed {
            step: "open the store file",
            class: ErrorClass::Other,
            code: 0,
        };
        assert_eq!(
            (answer, opens.into_inner()),
            (Err(refused), 0),
            "the file's mode answers ahead of the directory's open"
        );
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("give the owner's write bit back");
        remove(&dir);
    }

    mod open_empties_the_log {
        use std::cell::RefCell;
        use std::fs::{self, DirBuilder, File, OpenOptions};
        use std::io::{self, Read, Write};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
        use std::path::{Path, PathBuf};
        use std::process::Command;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, UNIX_EPOCH};

        use rusqlite::Connection;
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        use rusqlite::trace::{TraceEvent, TraceEventCodes};
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        use rusqlite::ffi::{SQLITE_AUTH, SQLITE_BUSY, SQLITE_INTERRUPT};

        use super::super::{
            SECOND_STEP, after_steps, clock, connect, fresh, held_briefly, layout, live, remove,
            subject,
        };
        use super::{closed_store, log};
        use crate::{ErrorClass, FILE_NAME, OpenError, Phase, SqliteStore};

        const EMPTY: &str = "empty the store's log";
        const SYNC: &str = "sync the store's log";

        pub(super) fn put(draw: u128) -> Transaction {
            Transaction::new().put(subject(draw), Expect::Absent)
        }

        pub(super) fn holds(store: &SqliteStore, draw: u128) -> bool {
            store.get(&subject(draw).key()).expect("get").is_some()
        }

        pub(super) fn len(dir: &Path) -> Option<u64> {
            match fs::symlink_metadata(log(dir)) {
                Ok(found) => Some(found.len()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => panic!("read the log's entry: {error}"),
            }
        }

        const READ_CAP: u64 = 64 << 20;

        pub(super) fn read_live(path: &Path) -> Vec<u8> {
            let found = fs::symlink_metadata(path).expect("read the live file's entry");
            assert!(found.is_file(), "{} is a regular file", path.display());
            let child = Command::new("head")
                .arg("-c")
                .arg((READ_CAP + 1).to_string())
                .arg(path)
                .output()
                .expect("read the live file in another process");
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            let within = u64::try_from(child.stdout.len()).is_ok_and(|read| read <= READ_CAP);
            assert!(within, "{} holds at most the cap", path.display());
            child.stdout
        }

        pub(super) fn read_log(dir: &Path, cut: u64) -> Vec<u8> {
            let mut tail = Vec::new();
            match fs::symlink_metadata(log(dir)) {
                Ok(found) => assert!(found.is_file(), "the log's entry is a regular file"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return tail,
                Err(error) => panic!("read the log's entry: {error}"),
            }
            match File::open(log(dir)) {
                Ok(file) => file
                    .take(cut.min(READ_CAP + 1))
                    .read_to_end(&mut tail)
                    .map(drop)
                    .expect("read the log"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("open the log: {error}"),
            }
            let within = u64::try_from(tail.len()).is_ok_and(|read| read <= READ_CAP);
            assert!(within, "the log holds at most the cap");
            tail
        }

        pub(super) fn bytes(dir: &Path) -> (Vec<u8>, Vec<u8>) {
            (read_live(&dir.join(FILE_NAME)), read_log(dir, u64::MAX))
        }

        pub(super) fn first_read(connection: &Connection) {
            connection
                .query_row("SELECT count(*) FROM record", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("read the record table");
        }

        pub(super) fn commit_frame(connection: &Connection) {
            connection
                .execute("UPDATE meta SET clock_mark = clock_mark + 1", [])
                .expect("commit a frame");
        }

        pub(super) fn busy() -> OpenError {
            OpenError::Failed {
                step: EMPTY,
                class: ErrorClass::Busy,
                code: SQLITE_BUSY,
            }
        }

        /// `logged_store` leaves record 2's commit in the log: its writer closes with the close checkpoint held.
        pub(super) fn logged_store(name: &str) -> PathBuf {
            let dir = closed_store(name);
            let writer = connect(&dir);
            writer
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            let writer = SqliteStore::from_connection(writer, clock()).expect("the writer opens");
            writer.commit(put(2)).expect("commit record 2");
            drop(writer);
            assert!(len(&dir) > Some(0), "the log holds the commit");
            dir
        }

        pub(super) fn write_image(name: &str, files: &[(String, Vec<u8>)]) -> PathBuf {
            let copy = fresh(name);
            DirBuilder::new()
                .mode(0o700)
                .create(&copy)
                .expect("make the image's directory");
            for (file, bytes) in files {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(copy.join(file))
                    .and_then(|mut written| written.write_all(bytes))
                    .expect("write the image's file");
            }
            copy
        }

        pub(super) fn image(dir: &Path, cut: u64) -> (PathBuf, Result<SqliteStore, OpenError>) {
            let tail = read_log(dir, cut);
            let main = read_live(&dir.join(FILE_NAME));
            let files = [
                (FILE_NAME.to_owned(), main),
                (format!("{FILE_NAME}-wal"), tail),
            ];
            let copy = write_image("image", &files);
            let opened = SqliteStore::open(&copy, clock());
            (copy, opened)
        }

        struct Syncs {
            dir: PathBuf,
            calls: RefCell<Vec<(&'static str, Option<u64>)>>,
            /// `"log"` or `"directory"` fails each sync of that file; `"emptied log"` fails a sync of the log
            /// while it holds 0 bytes; `"second log"` fails the second sync of the log.
            fails: Option<&'static str>,
        }

        impl Syncs {
            fn new(dir: &Path, fails: Option<&'static str>) -> Self {
                let (dir, calls) = (dir.to_path_buf(), RefCell::new(Vec::new()));
                Self { dir, calls, fails }
            }

            fn sync(&self, handle: &File) -> io::Result<()> {
                let found = handle.metadata()?;
                let same = |path: &Path| {
                    fs::metadata(path)
                        .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()))
                };
                let file = if same(&log(&self.dir)) {
                    "log"
                } else if same(&self.dir) {
                    "directory"
                } else {
                    "other"
                };
                let length = len(&self.dir);
                self.calls.borrow_mut().push((file, length));
                let emptied = file == "log" && length == Some(0);
                let logs = self
                    .calls
                    .borrow()
                    .iter()
                    .filter(|(at, _)| *at == "log")
                    .count();
                let second = file == "log" && logs == 2 && self.fails == Some("second log");
                if self.fails == Some(file)
                    || (emptied && self.fails == Some("emptied log"))
                    || second
                {
                    return Err(io::Error::from_raw_os_error(5));
                }
                handle.sync_all()
            }

            fn calls(&self) -> Vec<(&'static str, Option<u64>)> {
                self.calls.borrow().clone()
            }
        }

        fn body(
            dir: &Path,
            adopted: Option<Connection>,
            syncs: &Syncs,
        ) -> Result<SqliteStore, OpenError> {
            body_with(dir, adopted, &|path: &Path| File::open(path), syncs)
        }

        fn body_with(
            dir: &Path,
            adopted: Option<Connection>,
            open: &dyn Fn(&Path) -> io::Result<File>,
            syncs: &Syncs,
        ) -> Result<SqliteStore, OpenError> {
            let sync = |handle: &File| syncs.sync(handle);
            match adopted {
                Some(connection) => {
                    SqliteStore::adopt(connection, clock(), layout::STEPS, open, &sync)
                }
                None => SqliteStore::enter(dir, clock(), open, &sync),
            }
        }

        struct Prepared {
            checkpoints: Arc<AtomicUsize>,
            order: Arc<Mutex<Vec<String>>>,
        }

        impl Prepared {
            fn checkpoints(&self) -> usize {
                self.checkpoints.load(Ordering::SeqCst)
            }

            fn order(&self) -> Vec<String> {
                self.order.lock().expect("the order").clone()
            }

            fn runs(&self) -> Vec<String> {
                let order = self.order().into_iter();
                order
                    .filter(|name| name == "wal_checkpoint" || name.starts_with("busy_timeout"))
                    .collect()
            }
        }

        /// For each non-NOOP `wal_checkpoint` compilation, `at` receives the incremented count. The order records a
        /// NOOP compilation as `wal_checkpoint = noop`.
        fn counting(
            connection: &mut Connection,
            answer: Authorization,
            at: impl Fn(usize) + Send + 'static,
        ) -> Prepared {
            counting_with(connection, answer, Authorization::Allow, at)
        }

        fn counting_with(
            connection: &mut Connection,
            answer: Authorization,
            timeout: Authorization,
            at: impl Fn(usize) + Send + 'static,
        ) -> Prepared {
            let count = Arc::new(AtomicUsize::new(0));
            let order = Arc::new(Mutex::new(Vec::new()));
            let (counted, ordered) = (Arc::clone(&count), Arc::clone(&order));
            let hook = move |context: AuthContext<'_>| {
                let AuthAction::Pragma {
                    pragma_name,
                    pragma_value,
                } = context.action
                else {
                    return Authorization::Allow;
                };
                let name = pragma_name.to_ascii_lowercase();
                let named = pragma_value.map_or(name.clone(), |set| {
                    format!("{name} = {}", set.to_ascii_lowercase())
                });
                match name.as_str() {
                    "wal_checkpoint" if named != "wal_checkpoint = noop" => {
                        ordered.lock().expect("the order").push(name);
                        at(counted.fetch_add(1, Ordering::SeqCst) + 1);
                        answer
                    }
                    _ => {
                        ordered.lock().expect("the order").push(named);
                        if name == "busy_timeout" && counted.load(Ordering::SeqCst) > 0 {
                            timeout
                        } else {
                            Authorization::Allow
                        }
                    }
                }
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            Prepared {
                checkpoints: count,
                order,
            }
        }

        fn acting(
            connection: &mut Connection,
            at: Option<&'static str>,
            act: impl FnOnce() + Send + 'static,
        ) -> Arc<AtomicUsize> {
            let count = Arc::new(AtomicUsize::new(0));
            let (counted, mut act) = (Arc::clone(&count), Some(act));
            let hook = move |context: AuthContext<'_>| {
                let due = match context.action {
                    AuthAction::Pragma {
                        pragma_name: "wal_checkpoint",
                        pragma_value,
                    } => {
                        let reading =
                            pragma_value.is_some_and(|mode| mode.eq_ignore_ascii_case("noop"));
                        counted.fetch_add(usize::from(!reading), Ordering::SeqCst);
                        false
                    }
                    AuthAction::Pragma { pragma_name, .. } => at == Some(pragma_name),
                    AuthAction::Transaction {
                        operation: TransactionOperation::Unknown,
                    } => at.is_none(),
                    _ => false,
                };
                if due && let Some(act) = act.take() {
                    act();
                }
                Authorization::Allow
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            count
        }

        fn live_peer(dir: &Path) -> (SqliteStore, u64) {
            let peer = SqliteStore::open(dir, clock()).expect("the peer opens");
            peer.commit(put(2)).expect("commit record A");
            let cut = len(dir).expect("the log stands");
            peer.commit(put(3)).expect("commit record B");
            assert!(len(dir) > Some(cut), "record B lies past the saved length");
            (peer, cut)
        }

        #[track_caller]
        fn image_holds(dir: &Path, cut: u64, draws: &[u128]) {
            let (copy, image) = image(dir, cut);
            let image = image.expect("the image opens");
            for &draw in draws {
                assert!(holds(&image, draw), "the image holds record {draw}");
            }
            drop(image);
            remove(&copy);
        }

        /// The commit exposes the checkpoint sequence in the new log header. The sequence counts log restarts by
        /// the connection that wrote the header. Each truncating checkpoint that answers 0, 0 and 0 restarts the
        /// log once.
        #[track_caller]
        fn restarts(dir: &Path, store: &SqliteStore, draw: u128) -> usize {
            assert_eq!(len(dir), Some(0), "the commit starts the log");
            store.commit(put(draw)).expect("commit through the handle");
            let header = read_log(dir, 16);
            let sequence = header.get(12..16).expect("the log's header");
            let sequence = u32::from_be_bytes(sequence.try_into().expect("four bytes"));
            usize::try_from(sequence).expect("a count")
        }

        fn counted(
            dir: &Path,
            adopted: Option<Connection>,
            syncs: &Syncs,
        ) -> (Result<SqliteStore, OpenError>, Option<usize>) {
            let Some(mut connection) = adopted else {
                return (body(dir, None, syncs), None);
            };
            let count = counting(&mut connection, Authorization::Allow, |_| {});
            let answer = body(dir, Some(connection), syncs);
            (answer, Some(count.checkpoints()))
        }

        /// An adopted connection counts its compilations of the checkpoint statement. For a connection opened by
        /// `enter`, `checkpoints` uses the log restart count as its checkpoint count.
        #[track_caller]
        fn checkpoints(dir: &Path, store: &SqliteStore, compiled: Option<usize>) -> usize {
            match compiled {
                Some(compiled) => compiled,
                None => restarts(dir, store, 2),
            }
        }

        fn log_entry(dir: &Path) -> ((u64, u64), u64) {
            let found = fs::symlink_metadata(log(dir)).expect("read the log's entry");
            ((found.dev(), found.ino()), found.len())
        }

        #[test]
        fn an_open_rests_on_rows_that_the_image_holds() {
            let dir = closed_store("rests-open");
            let (peer, cut) = live_peer(&dir);
            let store = SqliteStore::open(&dir, clock()).expect("open beside the peer's log");
            image_holds(&dir, cut, &[1, 2, 3]);
            assert_eq!(len(&dir), Some(0), "the open emptied the log");
            assert!(holds(&store, 3), "the new handle reads record B");
            peer.commit(put(4)).expect("the peer commits");
            let held = held_briefly(&dir);
            store.commit(put(5)).expect("the new handle commits");
            held.join().expect("the holder gives the lock back");
            for (name, handle) in [("the peer", &peer), ("the new handle", &store)] {
                for draw in 1..=5 {
                    assert!(holds(handle, draw), "{name} reads record {draw}");
                }
                assert_eq!(handle.fault(), None, "{name} holds no fault");
            }
            assert!(len(&dir) > Some(0), "the log has started again");
            drop((peer, store));
            remove(&dir);

            let made = fresh("rests-layout");
            let creator = SqliteStore::create(&made, clock()).expect("create");
            let main = read_live(&made.join(FILE_NAME));
            let page = usize::from(u16::from_be_bytes([main[16], main[17]]));
            assert_eq!(main.len(), page, "the created file holds one page");
            assert!(len(&made) > Some(0), "the log holds the layout's frames");
            let (copy, opened) = image(&made, u64::MAX);
            let opened = opened.expect("open of the created store's files");
            assert_eq!(len(&copy), Some(0), "the open emptied the copied log");
            let (bare, alone) = image(&copy, 0);
            assert!(alone.is_ok(), "the file beside an empty log opens");
            drop((alone, opened, creator));
            remove(&bare);
            remove(&copy);
            remove(&made);
        }

        #[test]
        fn an_adoption_rests_on_rows_that_the_image_holds_and_keeps_the_callers_settings() {
            let dir = closed_store("rests-adopt");
            let (peer, cut) = live_peer(&dir);
            let mut connection = connect(&dir);
            connection
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            connection
                .busy_timeout(Duration::from_millis(4321))
                .expect("set the busy timeout");
            connection
                .execute_batch("PRAGMA wal_autocheckpoint = 77; PRAGMA cache_size = -321;")
                .expect("set the automatic checkpoint and the cache size");
            let pages: i64 = connection
                .query_row("PRAGMA page_count", [], |row| row.get(0))
                .expect("read the page count");
            let limit: i64 = connection
                .query_row(
                    &format!("PRAGMA max_page_count = {}", pages + 100),
                    [],
                    |row| row.get(0),
                )
                .expect("set the page limit");
            let settings = |connection: &Connection| {
                let read = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, i64>(0));
                (
                    connection.db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE),
                    read("PRAGMA wal_autocheckpoint"),
                    read("PRAGMA busy_timeout"),
                    read("PRAGMA cache_size"),
                    read("PRAGMA max_page_count"),
                )
            };
            let set = (Ok(true), Ok(77), Ok(4321), Ok(-321), Ok(limit));
            assert_eq!(settings(&connection), set, "the case's settings");
            assert_eq!(
                limit,
                pages + 100,
                "the page limit stands above the page count"
            );
            let prepared = counting(&mut connection, Authorization::Allow, |_| {});
            let store =
                SqliteStore::from_connection(connection, clock()).expect("adopt beside the log");
            let (order, runs) = (prepared.order(), prepared.runs());
            image_holds(&dir, cut, &[1, 2, 3]);
            assert_eq!(len(&dir), Some(0), "the adoption emptied the log");
            assert_eq!(settings(live(&store.raw())), set, "the step set no setting");
            assert_eq!(
                runs,
                ["busy_timeout", "wal_checkpoint", "busy_timeout"],
                "one run between the read of the busy timeout and its read behind the restore"
            );
            let checkpoint = order.iter().position(|name| name == "wal_checkpoint");
            let sets: Vec<_> = order
                .iter()
                .enumerate()
                .filter(|(_, name)| name.starts_with("synchronous = "))
                .collect();
            assert!(
                !sets.is_empty()
                    && sets.iter().all(|&(at, name)| {
                        (name == "synchronous = 2" || name == "synchronous = full")
                            && Some(at) < checkpoint
                    }),
                "the sync level is set to FULL alone, ahead of the checkpoint: {order:?}"
            );
            let mut control = connect(&dir);
            let unfilled = counting(&mut control, Authorization::Allow, |_| {});
            let second = SqliteStore::from_connection(control, clock())
                .expect("adopt beside the emptied log");
            let mut expected = unfilled.order();
            expected.retain(|name| name != "page_count");
            let reading = ["page_size"];
            let pass = ["busy_timeout", "wal_checkpoint", "busy_timeout"];
            expected.extend(reading.into_iter().chain(pass).map(str::to_owned));
            assert_eq!(
                order, expected,
                "the pragmas of a call beside an empty log, less the length check's page count, then the second write's page size, then one checkpoint between the two reads of the busy timeout"
            );
            drop((second, store, peer));
            remove(&dir);
        }

        pub(super) fn zero(dir: &Path) -> Connection {
            let connection = connect(dir);
            connection
                .busy_timeout(Duration::ZERO)
                .expect("set a zero busy timeout");
            connection
        }

        #[test]
        fn a_busy_step_answers_busy_leaves_the_store_usable_and_runs_again() {
            for writes in [true, false] {
                let dir = logged_store("busy-step");
                let peer = connect(&dir);
                let begin = if writes { "BEGIN IMMEDIATE" } else { "BEGIN" };
                peer.execute_batch(begin)
                    .expect("begin the peer's transaction");
                first_read(&peer);
                let before = bytes(&dir);
                let fixed = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
                File::options()
                    .write(true)
                    .open(log(&dir))
                    .and_then(|file| file.set_modified(fixed))
                    .expect("set the log's modification time");
                let mut connection = zero(&dir);
                let prepared = counting(&mut connection, Authorization::Allow, |_| {});
                let answer = SqliteStore::from_connection(connection, clock()).map(drop);
                assert_eq!(
                    answer,
                    Err(busy()),
                    "the step answers busy; writes: {writes}"
                );
                let moved = fs::metadata(log(&dir))
                    .and_then(|found| found.modified())
                    .expect("read the log's modification time")
                    != fixed;
                assert_eq!(
                    moved, !writes,
                    "beside a writer the log is not written, beside a reader it is written again; writes: {writes}"
                );
                let runs: &[&str] = if writes {
                    &[]
                } else {
                    &["busy_timeout", "wal_checkpoint", "busy_timeout"]
                };
                assert_eq!(
                    prepared.runs(),
                    runs,
                    "beside a writer the write lock answers busy ahead of the pass, beside a reader one run between two reads of the busy timeout; writes: {writes}"
                );
                let after = bytes(&dir);
                assert_eq!(
                    after.1, before.1,
                    "the log keeps its bytes; writes: {writes}"
                );
                assert_eq!(
                    after.0 == before.0,
                    writes,
                    "beside a writer the file keeps its bytes, beside a reader the frame is in it; writes: {writes}"
                );
                peer.execute_batch("COMMIT")
                    .expect("end the peer's transaction");
                let store = SqliteStore::from_connection(zero(&dir), clock()).expect("adopt again");
                assert_eq!(
                    len(&dir),
                    Some(0),
                    "the next call emptied the log; writes: {writes}"
                );
                assert!(holds(&store, 2), "the record reads; writes: {writes}");
                drop((store, peer));
                remove(&dir);
            }
        }

        #[test]
        fn a_writer_that_takes_the_lock_behind_the_second_write_holds_the_pass_back() {
            let dir = logged_store("busy-step-late-writer");
            let fixed = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            File::options()
                .write(true)
                .open(log(&dir))
                .and_then(|file| file.set_modified(fixed))
                .expect("set the log's modification time");
            let before = bytes(&dir);
            let mut connection = zero(&dir);
            let (peer, path) = (Arc::new(Mutex::new(None)), dir.clone());
            let held = Arc::clone(&peer);
            let count = acting(&mut connection, Some("busy_timeout"), move || {
                let written = fs::metadata(log(&path)).and_then(|found| found.modified());
                let written = written.map(|at| at != fixed).map_err(|error| error.kind());
                let writer = connect(&path);
                let begun = writer.execute_batch("BEGIN IMMEDIATE");
                *held.lock().expect("the peer") = Some((writer, begun, written));
            });
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            let (writer, begun, written) =
                peer.lock().expect("the peer").take().expect("the peer ran");
            assert_eq!(
                written,
                Ok(true),
                "the log's time has moved ahead of the peer's lock, so the second write ran first"
            );
            assert_eq!(
                begun,
                Ok(()),
                "the peer takes the write lock behind the second write"
            );
            assert_eq!(answer, Err(busy()), "the pass meets the peer's write lock");
            assert_eq!(
                count.load(Ordering::SeqCst),
                1,
                "the checkpoint statement ran once"
            );
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            writer
                .execute_batch("ROLLBACK")
                .expect("end the peer's transaction");
            let store = SqliteStore::from_connection(zero(&dir), clock()).expect("adopt again");
            assert_eq!(len(&dir), Some(0), "the next call emptied the log");
            assert!(holds(&store, 2), "the record reads");
            drop((store, writer));
            remove(&dir);
        }

        #[test]
        fn a_failed_second_sync_of_the_log_outranks_a_held_pass() {
            let dir = logged_store("busy-step-second-sync");
            let peer = connect(&dir);
            peer.execute_batch("BEGIN")
                .expect("begin the peer's transaction");
            first_read(&peer);
            let held = len(&dir);
            let syncs = Syncs::new(&dir, Some("second log"));
            let before = bytes(&dir);
            let mut connection = zero(&dir);
            let prepared = counting(&mut connection, Authorization::Allow, |_| {});
            let copied = std::cell::Cell::new(None);
            let sync = |handle: &File| {
                if syncs.calls().len() == 1 {
                    copied.set(Some(bytes(&dir).0 != before.0));
                }
                syncs.sync(handle)
            };
            let open = |path: &Path| File::open(path);
            let answer =
                SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync).map(drop);
            assert_eq!(
                (prepared.checkpoints(), copied.get()),
                (1, Some(true)),
                "the pass ran once and copied the frame into the store file ahead of the second sync"
            );
            let failed = OpenError::Failed {
                step: SYNC,
                class: ErrorClass::Io,
                code: 5,
            };
            assert_eq!(
                answer,
                Err(failed),
                "the failed sync answers in place of busy"
            );
            assert_eq!(
                syncs.calls(),
                [("log", held), ("log", held)],
                "both syncs of the log at its length and none of the directory"
            );
            peer.execute_batch("COMMIT")
                .expect("end the peer's transaction");
            drop(peer);
            remove(&dir);
        }

        #[test]
        fn the_gate_syncs_an_empty_entry_whether_or_not_it_stood() {
            for adopted in [false, true] {
                let dir = closed_store("gate-absent");
                let syncs = Syncs::new(&dir, None);
                let (store, count) = counted(&dir, adopted.then(|| connect(&dir)), &syncs);
                let store = store.expect("the call");
                assert_eq!(
                    syncs.calls(),
                    [("log", Some(0)), ("directory", Some(0))],
                    "the entry that the first read made, then the directory; adopted: {adopted}"
                );
                assert_eq!(
                    checkpoints(&dir, &store, count),
                    0,
                    "no checkpoint beside the log that the first read made; adopted: {adopted}"
                );
                drop(store);
                remove(&dir);
                let dir = closed_store("gate-absent-fails");
                let syncs = Syncs::new(&dir, Some("log"));
                let answer = body(&dir, adopted.then(|| connect(&dir)), &syncs).map(drop);
                let failed = OpenError::Failed {
                    step: SYNC,
                    class: ErrorClass::Io,
                    code: 5,
                };
                let leg = format!("the entry's sync fails; adopted: {adopted}");
                assert_eq!(answer, Err(failed), "no handle; {leg}");
                assert_eq!(
                    syncs.calls(),
                    [("log", Some(0))],
                    "no directory sync; {leg}"
                );
                remove(&dir);
            }
            for truncates in [false, true] {
                for adopted in [false, true] {
                    let dir = closed_store("gate-empty");
                    let peer = connect(&dir);
                    if truncates {
                        commit_frame(&peer);
                        let answer = peer.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                        });
                        assert_eq!(answer.ok(), Some((0, 0, 0)), "the peer truncated the log");
                    } else {
                        first_read(&peer);
                    }
                    assert_eq!(len(&dir), Some(0), "an entry of 0 bytes stands");
                    let syncs = Syncs::new(&dir, None);
                    let (store, count) = counted(&dir, adopted.then(|| connect(&dir)), &syncs);
                    let store = store.expect("the call");
                    let leg = format!("truncates: {truncates}, adopted: {adopted}");
                    assert_eq!(
                        syncs.calls(),
                        [("log", Some(0)), ("directory", Some(0))],
                        "the entry once, then the directory; {leg}"
                    );
                    let count = checkpoints(&dir, &store, count);
                    assert_eq!(count, 0, "the step ran no checkpoint; {leg}");
                    drop((store, peer));
                    remove(&dir);
                }
            }
            for adopted in [false, true] {
                let dir = closed_store("gate-empty-writer");
                let peer = connect(&dir);
                peer.execute_batch("BEGIN IMMEDIATE")
                    .expect("begin the peer's write");
                first_read(&peer);
                assert_eq!(len(&dir), Some(0), "an entry of 0 bytes stands");
                let (store, count) = if adopted {
                    let mut connection = zero(&dir);
                    let count = counting(&mut connection, Authorization::Allow, |_| {});
                    let store = SqliteStore::from_connection(connection, clock());
                    (store, Some(count.checkpoints()))
                } else {
                    (SqliteStore::open(&dir, clock()), None)
                };
                let store = store.expect("the call beside a held writer");
                peer.execute_batch("COMMIT").expect("end the peer's write");
                let count = checkpoints(&dir, &store, count);
                assert_eq!(count, 0, "the step ran no checkpoint; adopted: {adopted}");
                drop((store, peer));
                remove(&dir);
            }
        }

        #[test]
        fn the_gate_syncs_an_empty_log_whose_mode_the_open_set() {
            let masked = |name| {
                let dir = closed_store(name);
                File::create_new(log(&dir)).expect("make an empty log");
                fs::set_permissions(log(&dir), fs::Permissions::from_mode(0o000))
                    .expect("mask the log");
                dir
            };
            let dir = masked("gate-masked");
            let syncs = Syncs::new(&dir, None);
            let (store, count) = counted(&dir, None, &syncs);
            let store = store.expect("the open");
            assert_eq!(
                syncs.calls(),
                [("log", Some(0)), ("directory", Some(0))],
                "the entry once at 0 bytes, then the directory"
            );
            assert_eq!(
                checkpoints(&dir, &store, count),
                0,
                "the step ran no checkpoint"
            );
            assert!(holds(&store, 1), "record 1 reads");
            drop(store);
            remove(&dir);
            let dir = masked("gate-masked-fails");
            let syncs = Syncs::new(&dir, Some("log"));
            let answer = body(&dir, None, &syncs).map(drop);
            let failed = OpenError::Failed {
                step: SYNC,
                class: ErrorClass::Io,
                code: 5,
            };
            assert_eq!(
                answer,
                Err(failed),
                "no handle where the entry's sync fails"
            );
            assert_eq!(syncs.calls(), [("log", Some(0))], "no directory sync");
            remove(&dir);
        }

        #[test]
        fn a_denied_checkpoint_refuses_the_call_and_copies_no_frame() {
            let dir = logged_store("denied-step");
            let mut connection = connect(&dir);
            let count = counting(&mut connection, Authorization::Deny, |_| {});
            let before = bytes(&dir);
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            let refused = OpenError::Failed {
                step: EMPTY,
                class: ErrorClass::Other,
                code: SQLITE_AUTH,
            };
            assert_eq!((answer, count.checkpoints()), (Err(refused), 1));
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            remove(&dir);
        }

        #[test]
        fn a_checkpoint_statement_run_again_behind_a_reset_is_compiled_again() {
            let dir = logged_store("compiled-at-each-run");
            let mut connection = connect(&dir);
            let count = counting(&mut connection, Authorization::Allow, |_| {});
            let statements = [
                "PRAGMA main.wal_checkpoint(NOOP)",
                "PRAGMA main.wal_checkpoint(FULL)",
                "PRAGMA main.wal_checkpoint(TRUNCATE)",
                "PRAGMA busy_timeout",
            ];
            for sql in statements {
                let before = count.order().len();
                let mut statement = connection.prepare(sql).expect("prepare the statement");
                let mut compiled = vec![count.order().len() - before];
                for _ in 0..3 {
                    let rows = statement.query_map([], |_| Ok(()));
                    let rows = rows.expect("run the statement").count();
                    assert_eq!(rows, 1, "one row a run; {sql}");
                    compiled.push(count.order().len() - before);
                }
                assert_eq!(
                    compiled,
                    [1, 1, 2, 3],
                    "one compilation at the preparation, one more at each run behind a reset; {sql}"
                );
            }
            drop(connection);
            remove(&dir);
        }

        fn peer_checkpoint(dir: &Path) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
            let (waits, waiting) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let path = dir.to_path_buf();
            let peer = std::thread::spawn(move || {
                let reader = connect(&path);
                reader.execute_batch("BEGIN").expect("begin the reader");
                first_read(&reader);
                let mut writer = connect(&path);
                commit_frame(&writer);
                let handler = move |_: i32| {
                    let _ = waits.send(());
                    let _ = released.recv();
                    false
                };
                writer
                    .busy_handler(Some(handler))
                    .expect("install the busy handler");
                let _ = writer.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
                    row.get::<_, i64>(0)
                });
                reader.execute_batch("COMMIT").expect("end the reader");
            });
            waiting.recv().expect("the peer's checkpoint waits");
            (release, peer)
        }

        fn peer_checkpoint_lock(dir: &Path) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
            let holder = connect(dir);
            holder
                .execute_batch("BEGIN IMMEDIATE")
                .expect("take the write lock");
            let (waits, waiting) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let path = dir.to_path_buf();
            let peer = std::thread::spawn(move || {
                let mut checkpointer = connect(&path);
                first_read(&checkpointer);
                let handler = move |_: i32| {
                    let _ = waits.send(());
                    let _ = released.recv();
                    false
                };
                checkpointer
                    .busy_handler(Some(handler))
                    .expect("install the busy handler");
                let _ = checkpointer.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
                    row.get::<_, i64>(0)
                });
            });
            waiting
                .recv()
                .expect("the peer's checkpoint waits at the write lock");
            holder
                .execute_batch("ROLLBACK")
                .expect("end the holder's write");
            (release, peer)
        }

        #[test]
        fn beside_a_peer_s_checkpoint_the_step_is_busy_on_a_zero_timeout_and_waits_under_another() {
            let dir = logged_store("peer-write-lock-zero");
            let (release, peer) = peer_checkpoint(&dir);
            let mut connection = zero(&dir);
            let count = counting(&mut connection, Authorization::Allow, |_| {});
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            let _ = release.send(());
            peer.join().expect("the peer ends");
            assert_eq!(
                (answer, count.checkpoints()),
                (Err(busy()), 0),
                "the peer's write lock answers busy ahead of the pass"
            );
            assert!(count.runs().is_empty(), "no timeout read and no run");
            remove(&dir);

            let dir = logged_store("peer-write-lock-wait");
            let (release, peer) = peer_checkpoint(&dir);
            let peer = Arc::new(Mutex::new(Some(peer)));
            let mut connection = connect(&dir);
            let count = counting(&mut connection, Authorization::Allow, |_| {});
            let waits = Arc::new(Mutex::new(Vec::new()));
            let (seen, compiled) = (Arc::clone(&waits), Arc::clone(&count.checkpoints));
            let (ended, first) = (Arc::clone(&peer), release.clone());
            let handler = move |_: i32| {
                let at = compiled.load(Ordering::SeqCst);
                seen.lock().expect("the waits").push(at);
                let _ = first.send(());
                if let Some(peer) = ended.lock().expect("the peer").take() {
                    peer.join().expect("the peer ends");
                }
                true
            };
            connection
                .busy_handler(Some(handler))
                .expect("install the caller's busy handler");
            let answer = SqliteStore::from_connection(connection, clock());
            let _ = release.send(());
            if let Some(peer) = peer.lock().expect("the peer").take() {
                peer.join().expect("the peer ends");
            }
            assert!(
                answer.is_ok(),
                "the step waited at the write lock: {:?}",
                answer.map(drop)
            );
            assert_eq!(
                *waits.lock().expect("the waits"),
                [0],
                "the caller's handler ran once, at the write lock, ahead of the checkpoint statement"
            );
            assert_eq!(count.checkpoints(), 1, "one run behind the write lock");
            assert_eq!(len(&dir), Some(0), "the step emptied the log");
            drop(answer);
            remove(&dir);

            let dir = logged_store("peer-checkpoint-zero");
            let (release, peer) = peer_checkpoint_lock(&dir);
            let mut connection = zero(&dir);
            let first = release.clone();
            let count = counting(&mut connection, Authorization::Allow, move |count| {
                if count == 2 {
                    let _ = first.send(());
                }
            });
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            let _ = release.send(());
            peer.join().expect("the peer ends");
            assert_eq!((answer, count.checkpoints()), (Err(busy()), 1));
            assert_eq!(
                count.runs(),
                ["busy_timeout", "wal_checkpoint", "busy_timeout"],
                "the timeout is read ahead of the one run and behind its restore"
            );
            remove(&dir);

            let dir = logged_store("peer-checkpoint-denied-timeout");
            let (release, peer) = peer_checkpoint_lock(&dir);
            let mut connection = zero(&dir);
            let first = release.clone();
            let deny = Authorization::Deny;
            let count = counting_with(&mut connection, Authorization::Allow, deny, move |count| {
                if count == 2 {
                    let _ = first.send(());
                }
            });
            let answers = Arc::clone(&count.order);
            let answered = move |event: TraceEvent<'_>| {
                if let TraceEvent::Row(statement) = event
                    && statement.sql().contains("wal_checkpoint")
                {
                    let row = "a row of wal_checkpoint".to_owned();
                    answers.lock().expect("the order").push(row);
                }
            };
            connection
                .trace_v2(TraceEventCodes::SQLITE_TRACE_ROW, Some(answered))
                .expect("install the trace");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            assert!(
                !peer.is_finished(),
                "the peer's checkpoint waits until the step has answered"
            );
            let _ = release.send(());
            peer.join().expect("the peer ends");
            let denied = OpenError::Failed {
                step: EMPTY,
                class: ErrorClass::Other,
                code: SQLITE_AUTH,
            };
            assert_eq!(
                answer,
                Err(denied),
                "a denied read of the timeout refuses the call"
            );
            assert_eq!(
                count.runs(),
                ["busy_timeout", "wal_checkpoint", "busy_timeout"],
                "the denied read follows the answer of a peer's checkpoint"
            );
            let mut observed = count.order();
            observed
                .retain(|name| name.contains("wal_checkpoint") || name.starts_with("busy_timeout"));
            assert_eq!(
                observed,
                [
                    "busy_timeout",
                    "wal_checkpoint",
                    "a row of wal_checkpoint",
                    "busy_timeout"
                ],
                "the statement answers a row beside the waiting peer, ahead of the denied read"
            );
            remove(&dir);

            let dir = logged_store("peer-checkpoint-wait");
            let (release, peer) = peer_checkpoint_lock(&dir);
            let mut connection = connect(&dir);
            connection
                .busy_timeout(Duration::from_secs(5))
                .expect("set a ceiling that a passing run never reaches");
            let third = release.clone();
            let count = counting(&mut connection, Authorization::Allow, move |count| {
                if count == 3 {
                    let _ = third.send(());
                }
            });
            let answer = SqliteStore::from_connection(connection, clock());
            let _ = release.send(());
            peer.join().expect("the peer ends");
            let (runs, count) = (count.runs(), count.checkpoints());
            assert!(
                answer.is_ok(),
                "the step waited the peer out: {:?}",
                answer.map(drop)
            );
            assert!(count >= 3, "three runs or more: {count}");
            let mut expected = vec!["busy_timeout"; 1];
            expected.extend(vec!["wal_checkpoint"; count]);
            expected.push("busy_timeout");
            assert_eq!(
                runs, expected,
                "every run between the read of the timeout and its read behind the restore"
            );
            assert_eq!(len(&dir), Some(0), "the step emptied the log");
            drop(answer);
            remove(&dir);
        }

        #[test]
        fn from_connection_refuses_a_log_s_entry_that_has_a_second_link_or_is_a_link() {
            let dir = logged_store("linked-log");
            fs::hard_link(log(&dir), dir.with_file_name("second")).expect("link the log");
            plant(&dir, "second");
            let before = bytes(&dir);
            let mut connection = connect(&dir);
            let prepared = counting(&mut connection, Authorization::Allow, |_| {});
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(answer, Err(OpenError::NotRegularFile), "a second link");
            assert!(
                !prepared
                    .order()
                    .iter()
                    .any(|p| p.starts_with("read_uncommitted")),
                "the gate refuses the linked log before validation"
            );
            let opened = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(
                opened,
                Err(OpenError::NotRegularFile),
                "open's checks by name"
            );
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            remove(&dir);

            let dir = logged_store("symlinked-log");
            let before = bytes(&dir);
            let connection = connect(&dir);
            first_read(&connection);
            let away = dir.with_file_name("away");
            fs::rename(log(&dir), &away).expect("move the log away");
            std::os::unix::fs::symlink(dir.join(FILE_NAME), log(&dir)).expect("plant the link");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(
                answer,
                Err(OpenError::NotRegularFile),
                "a link at the log's name"
            );
            let opened = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(
                opened,
                Err(OpenError::NotRegularFile),
                "open's checks by name"
            );
            fs::remove_file(log(&dir)).expect("remove the link");
            fs::rename(&away, log(&dir)).expect("put the log back");
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            remove(&dir);
        }

        fn plant(dir: &Path, name: &'static str) {
            let mut cases = super::super::cases();
            let case = cases.iter_mut().find(|case| case.0 == dir);
            case.expect("the case that fresh started").1.planted(name);
        }

        /// `locks` returns `(descriptor count, lock-line count)` pairs for the store file, the index and the log, in
        /// that order, or `None` when `TOD_NO_PROC_LOCKS` is set and reading `/proc/self/fd` or a matching
        /// descriptor's `fdinfo` fails.
        pub(super) fn locks(dir: &Path) -> Option<[(usize, usize); 3]> {
            let canonical = fs::canonicalize(dir).expect("the store directory's canonical path");
            let targets =
                ["", "-shm", "-wal"].map(|suffix| canonical.join(format!("{FILE_NAME}{suffix}")));
            let unreadable = |what: &str, error: io::Error| {
                assert!(
                    std::env::var_os("TOD_NO_PROC_LOCKS").is_some(),
                    "read {what}: {error}; set TOD_NO_PROC_LOCKS where the system lists no descriptor's locks"
                );
            };
            let listed = match fs::read_dir("/proc/self/fd") {
                Ok(listed) => listed,
                Err(error) => {
                    unreadable("the descriptor table /proc/self/fd", error);
                    return None;
                }
            };
            let mut counts = [(0, 0); 3];
            for entry in listed {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        unreadable("the descriptor table /proc/self/fd", error);
                        return None;
                    }
                };
                let target = match fs::read_link(entry.path()) {
                    Ok(target) => target,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        unreadable(&entry.path().display().to_string(), error);
                        return None;
                    }
                };
                let Some(at) = targets.iter().position(|named| *named == target) else {
                    continue;
                };
                let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
                let info = match fs::read_to_string(&info) {
                    Ok(info) => info,
                    Err(error) => {
                        unreadable(&info.display().to_string(), error);
                        return None;
                    }
                };
                counts[at].0 += 1;
                counts[at].1 += info
                    .lines()
                    .filter(|line| line.starts_with("lock:"))
                    .count();
            }
            Some(counts)
        }

        #[test]
        fn the_engine_holds_no_lock_on_the_log() {
            let dir = logged_store("log-locks");
            let raw = connect(&dir);
            raw.execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = clock_mark + 1;")
                .expect("write inside a transaction");
            let inside = locks(&dir);
            raw.execute_batch("ROLLBACK").expect("end the write");
            let sampled = RefCell::new(None);
            let sync = |handle: &File| {
                let (found, at) = (handle.metadata()?, fs::metadata(log(&dir))?);
                if (found.dev(), found.ino()) == (at.dev(), at.ino()) {
                    *sampled.borrow_mut() = Some(locks(&dir));
                }
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let store = SqliteStore::adopt(connect(&dir), clock(), layout::STEPS, &open, &sync)
                .expect("adopt");
            first_read(&raw);
            let behind = locks(&dir);
            assert_eq!(len(&dir), Some(0), "the step emptied the log");
            let synced = sampled.take().expect("the step synced the log");
            for (read, counts) in [
                ("inside the write", inside),
                ("at the step's sync of the log", synced),
                ("behind the step", behind),
            ] {
                let Some([main, index, wal]) = counts else {
                    continue;
                };
                assert!(
                    main.0 > 0 && main.1 > 0,
                    "{read}: the store file's descriptors lock"
                );
                assert!(
                    index.0 > 0 && index.1 > 0,
                    "{read}: the index's descriptors lock"
                );
                assert!(
                    wal.0 > 0,
                    "{read}: the process holds a descriptor on the log"
                );
                assert_eq!(wal.1, 0, "{read}: the log's descriptors show no lock");
            }
            drop((store, raw));
            remove(&dir);
        }

        #[test]
        fn the_step_syncs_the_log_ahead_of_its_pass_and_the_emptied_log_ahead_of_the_directory() {
            for adopted in [false, true] {
                let dir = logged_store("sync-emptied");
                let (syncs, full) = (Syncs::new(&dir, None), len(&dir));
                let store = body(&dir, adopted.then(|| connect(&dir)), &syncs).expect("the call");
                assert_eq!(
                    syncs.calls(),
                    [("log", full), ("log", Some(0)), ("directory", Some(0))],
                    "the log at its full length, the emptied log, then the directory; adopted: {adopted}"
                );
                image_holds(&dir, 0, &[1, 2]);
                drop(store);
                remove(&dir);
                let dir = logged_store("sync-emptied-fails");
                let failed = OpenError::Failed {
                    step: SYNC,
                    class: ErrorClass::Io,
                    code: 5,
                };
                let (syncs, full) = (Syncs::new(&dir, Some("log")), len(&dir));
                let before = bytes(&dir);
                let answer = body(&dir, adopted.then(|| connect(&dir)), &syncs).map(drop);
                let leg = format!("the first sync fails; adopted: {adopted}");
                assert_eq!(answer, Err(failed.clone()), "the call's refusal; {leg}");
                assert_eq!(
                    syncs.calls(),
                    [("log", full)],
                    "no pass, no other sync; {leg}"
                );
                assert_eq!(len(&dir), full, "the log keeps its length; {leg}");
                assert_eq!(
                    bytes(&dir),
                    before,
                    "no frame copied, and the log's bytes as they were; {leg}"
                );
                for (call, step) in [(1, "the step's sync"), (2, "the gate's sync")] {
                    let syncs = Syncs::new(&dir, Some("emptied log"));
                    let answer = body(&dir, adopted.then(|| connect(&dir)), &syncs).map(drop);
                    let leg = format!("call {call}, {step}; adopted: {adopted}");
                    assert_eq!(
                        answer,
                        Err(failed.clone()),
                        "a failed sync of the log refuses the call; {leg}"
                    );
                    let mut expected = vec![("log", Some(0))];
                    if call == 1 {
                        expected.insert(0, ("log", full));
                    }
                    assert_eq!(syncs.calls(), expected, "no directory sync follows; {leg}");
                    assert_eq!(
                        len(&dir),
                        Some(0),
                        "the refusal kept the emptied log; {leg}"
                    );
                }
                let syncs = Syncs::new(&dir, None);
                let store = body(&dir, adopted.then(|| connect(&dir)), &syncs).expect("the retry");
                assert_eq!(
                    syncs.calls(),
                    [("log", Some(0)), ("directory", Some(0))],
                    "the retry syncs the kept log, then the directory; adopted: {adopted}"
                );
                assert!(
                    holds(&store, 2),
                    "the retry reads record 2; adopted: {adopted}"
                );
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn a_quarantined_call_beside_a_filled_log_has_emptied_it() {
            for (adopted, opens) in [(false, true), (false, false), (true, true), (true, false)] {
                let dir = logged_store("quarantined-emptied");
                let (syncs, full) = (Syncs::new(&dir, Some("directory")), len(&dir));
                let open = |path: &Path| {
                    if opens {
                        File::open(path)
                    } else {
                        Err(io::Error::from_raw_os_error(13))
                    }
                };
                let store = body_with(&dir, adopted.then(|| connect(&dir)), &open, &syncs)
                    .expect("the call");
                let leg = format!("adopted: {adopted}, opens: {opens}");
                let phase = store.fault().map(|fault| fault.phase());
                assert_eq!(
                    phase,
                    Some(Phase::DirectorySync),
                    "a quarantined handle; {leg}"
                );
                let mut expected = vec![("log", full), ("log", Some(0))];
                if opens {
                    expected.push(("directory", Some(0)));
                }
                assert_eq!(
                    syncs.calls(),
                    expected,
                    "the log at its full length, the emptied log, then the directory; {leg}"
                );
                assert_eq!(
                    len(&dir),
                    Some(0),
                    "the quarantined call emptied the log; {leg}"
                );
                assert!(
                    holds(&store, 2),
                    "the quarantined handle reads record 2; {leg}"
                );
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn an_interrupt_behind_the_truncation_refuses_the_call_behind_the_log_s_sync() {
            for fails in [false, true] {
                let dir = logged_store("late-interrupt");
                let mut connection = connect(&dir);
                let wal = log(&dir);
                let emptied = move || fs::metadata(&wal).is_ok_and(|found| found.len() == 0);
                connection
                    .progress_handler(1, Some(emptied))
                    .expect("install the progress handler");
                let syncs = Syncs::new(&dir, fails.then_some("emptied log"));
                let full = len(&dir);
                let answer = body(&dir, Some(connection), &syncs).map(drop);
                let (step, class, code) = if fails {
                    (SYNC, ErrorClass::Io, 5)
                } else {
                    (EMPTY, ErrorClass::Other, SQLITE_INTERRUPT)
                };
                let leg = format!("the log's sync fails: {fails}");
                let refused = OpenError::Failed { step, class, code };
                assert_eq!(
                    answer,
                    Err(refused),
                    "the interrupt refuses the call; {leg}"
                );
                let mut calls = vec![("log", full), ("log", Some(0))];
                if !fails {
                    calls.push(("log", Some(0)));
                }
                assert_eq!(
                    syncs.calls(),
                    calls,
                    "the log at its full length ahead of the pass, then the emptied log before the refusal, and before the cleanup removes it; {leg}"
                );
                let kept = fails.then_some(0);
                assert_eq!(len(&dir), kept, "what the refusal's cleanup leaves; {leg}");
                let syncs = Syncs::new(&dir, None);
                let store = body(&dir, Some(connect(&dir)), &syncs).expect("a later call");
                let expected = [("log", Some(0)), ("directory", Some(0))];
                assert_eq!(syncs.calls(), expected, "the later call's syncs; {leg}");
                assert!(holds(&store, 2), "the later call reads record 2; {leg}");
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn a_refused_adoption_removes_a_kept_entry_only_behind_its_sync() {
            for fails in [false, true] {
                let dir = logged_store("kept-entry-cleanup");
                let syncs = Syncs::new(&dir, Some("emptied log"));
                let answer = body(&dir, Some(connect(&dir)), &syncs).map(drop);
                let kept = OpenError::Failed {
                    step: SYNC,
                    class: ErrorClass::Io,
                    code: 5,
                };
                assert_eq!(answer, Err(kept), "the first call keeps the emptied entry");
                assert_eq!(len(&dir), Some(0), "the emptied entry stands");
                let connection = connect(&dir);
                connection
                    .execute_batch("PRAGMA query_only = 1")
                    .expect("make the connection read only");
                let syncs = Syncs::new(&dir, fails.then_some("log"));
                let answer = body(&dir, Some(connection), &syncs).map(drop);
                let leg = format!("the cleanup's sync fails: {fails}");
                let refused = OpenError::Failed {
                    step: "check that the connection writes",
                    class: ErrorClass::Other,
                    code: 0,
                };
                assert_eq!(answer, Err(refused), "the call's refusal; {leg}");
                assert_eq!(
                    syncs.calls(),
                    [("log", Some(0))],
                    "the cleanup syncs the kept entry ahead of its removal; {leg}"
                );
                let left = fails.then_some(0);
                assert_eq!(len(&dir), left, "what the cleanup leaves; {leg}");
                remove(&dir);
            }
        }

        #[test]
        fn a_failed_sync_of_the_emptied_log_outranks_an_interrupt_behind_the_truncation() {
            let dir = logged_store("late-interrupt-sync");
            let mut connection = connect(&dir);
            let wal = log(&dir);
            let fired = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&fired);
            let emptied = move || {
                let interrupt = fs::metadata(&wal).is_ok_and(|found| found.len() == 0);
                counted.fetch_add(usize::from(interrupt), Ordering::SeqCst);
                interrupt
            };
            connection
                .progress_handler(1, Some(emptied))
                .expect("install the progress handler");
            let (syncs, full) = (Syncs::new(&dir, Some("emptied log")), len(&dir));
            let answer = body(&dir, Some(connection), &syncs).map(drop);
            assert!(
                fired.load(Ordering::SeqCst) > 0,
                "the handler interrupted the call behind the truncation"
            );
            let failed = OpenError::Failed {
                step: SYNC,
                class: ErrorClass::Io,
                code: 5,
            };
            assert_eq!(answer, Err(failed), "the failed sync answers the call");
            assert_eq!(
                syncs.calls(),
                [("log", full), ("log", Some(0))],
                "the log at its full length ahead of the pass, the failed sync of the emptied log, and no directory sync"
            );
            assert_eq!(len(&dir), Some(0), "the refusal kept the emptied log");
            let syncs = Syncs::new(&dir, None);
            let store = body(&dir, Some(connect(&dir)), &syncs).expect("the retry");
            assert_eq!(
                syncs.calls(),
                [("log", Some(0)), ("directory", Some(0))],
                "the retry syncs the kept log, then the directory"
            );
            assert!(holds(&store, 2), "the retry reads record 2");
            drop(store);
            remove(&dir);
        }

        #[test]
        fn an_interrupt_of_the_checkpoint_statement_alone_answers_busy() {
            let dir = logged_store("one-interrupt");
            let mut connection = connect(&dir);
            let wal = log(&dir);
            let mut fired = false;
            let once = move || {
                let interrupt = !fired && fs::metadata(&wal).is_ok_and(|found| found.len() == 0);
                fired |= interrupt;
                interrupt
            };
            connection
                .progress_handler(1, Some(once))
                .expect("install the progress handler");
            let (syncs, full) = (Syncs::new(&dir, None), len(&dir));
            let answer = body(&dir, Some(connection), &syncs).map(drop);
            assert_eq!(
                answer,
                Err(busy()),
                "the interrupted statement answers busy"
            );
            assert_eq!(
                syncs.calls(),
                [("log", full), ("log", Some(0)), ("log", Some(0))],
                "the log at its full length ahead of the pass, then the emptied log before the refusal, and before the cleanup removes it"
            );
            let store =
                SqliteStore::from_connection(connect(&dir), clock()).expect("the call again");
            assert!(holds(&store, 2), "the call again reads record 2");
            drop(store);
            remove(&dir);
        }

        /// The thread ends `behind`'s read when the zero-timeout `BEGIN IMMEDIATE` probe returns an error or when
        /// the thread observes `done`.
        fn release_on_busy(
            dir: &Path,
            behind: Connection,
            armed: Arc<AtomicBool>,
            done: Arc<AtomicBool>,
        ) -> std::thread::JoinHandle<bool> {
            let probe = zero(dir);
            std::thread::spawn(move || {
                let mut seen = false;
                while !seen && !done.load(Ordering::SeqCst) {
                    if !armed.load(Ordering::SeqCst) {
                        std::thread::yield_now();
                        continue;
                    }
                    match probe.execute_batch("BEGIN IMMEDIATE") {
                        Ok(()) => probe.execute_batch("ROLLBACK").expect("end the probe"),
                        Err(_) => seen = true,
                    }
                }
                behind.execute_batch("COMMIT").expect("end the reader");
                seen
            })
        }

        pub(super) fn behind_the_end(dir: &Path) -> Connection {
            let behind = connect(dir);
            behind.execute_batch("BEGIN").expect("begin the reader");
            first_read(&behind);
            behind
        }

        #[test]
        fn a_patient_pass_waits_out_a_reader_behind_the_log_s_end() {
            let dir = closed_store("patient-step");
            let peer = SqliteStore::open(&dir, clock()).expect("the peer opens");
            peer.commit(put(2)).expect("the peer's first commit");
            let behind = behind_the_end(&dir);
            peer.commit(put(3)).expect("the peer's second commit");
            let done = Arc::new(AtomicBool::new(false));
            let armed = Arc::new(AtomicBool::new(false));
            let released = release_on_busy(&dir, behind, Arc::clone(&armed), Arc::clone(&done));
            let mut connection = connect(&dir);
            connection
                .busy_timeout(Duration::from_secs(5))
                .expect("set a ceiling that a passing run never reaches");
            let count = counting(&mut connection, Authorization::Allow, move |_| {
                armed.store(true, Ordering::SeqCst);
            });
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            done.store(true, Ordering::SeqCst);
            let seen = released.join().expect("the probe ends");
            assert_eq!(answer, Ok(()), "the step waited the reader out");
            assert!(seen, "the probe found the step's write lock held");
            assert_eq!(count.checkpoints(), 1, "the handler waited inside one run");
            assert_eq!(len(&dir), Some(0), "the step emptied the log");
            drop(peer);
            remove(&dir);

            let bound = 64 << 10;
            let dir = closed_store("patient-bound");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            store.raw().bound = bound;
            store.commit(put(2)).expect("the first commit into the log");
            let behind = behind_the_end(&dir);
            let mut draw = 3;
            while len(&dir) < Some(bound) {
                assert!(draw < 1_000, "the log reaches the bound");
                store.commit(put(draw)).expect("a commit below the bound");
                draw += 1;
            }
            let done = Arc::new(AtomicBool::new(false));
            let armed = Arc::new(AtomicBool::new(true));
            let released = release_on_busy(&dir, behind, armed, Arc::clone(&done));
            let answer = store.commit(put(draw));
            done.store(true, Ordering::SeqCst);
            let seen = released.join().expect("the probe ends");
            assert_eq!(
                answer,
                Ok(()),
                "the commit at the bound waited the reader out"
            );
            assert!(seen, "the probe found the pass's write lock held");
            assert!(len(&dir) < Some(bound), "the log is shorter than the bound");
            assert!(
                holds(&store, draw),
                "the handle reads the commit at the bound"
            );
            drop(store);
            remove(&dir);
        }

        /// `refusing` denies the first compilation matching `name`: either a `busy_timeout` read or a
        /// `wal_checkpoint`. A `wal_checkpoint` with an ASCII case-insensitive `noop` value passes through and leaves
        /// the denial pending. `refusing` records every `busy_timeout` and `wal_checkpoint` compilation in order, a
        /// `noop` one as `wal_checkpoint = noop`.
        pub(super) fn refusing(
            connection: &mut Connection,
            name: &'static str,
        ) -> Arc<Mutex<Vec<String>>> {
            let order = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&order);
            let mut denied = false;
            let hook = move |context: AuthContext<'_>| match context.action {
                AuthAction::Pragma {
                    pragma_name: found @ ("busy_timeout" | "wal_checkpoint"),
                    pragma_value,
                } => {
                    let reading =
                        pragma_value.is_some_and(|mode| mode.eq_ignore_ascii_case("noop"));
                    let named = if reading {
                        "wal_checkpoint = noop"
                    } else {
                        found
                    };
                    seen.lock().expect("the order").push(named.to_owned());
                    let read = (found == "wal_checkpoint" && !reading) || pragma_value.is_none();
                    let refuse = found == name && read && !denied;
                    denied |= refuse;
                    if refuse {
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                }
                _ => Authorization::Allow,
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            order
        }

        #[test]
        fn a_refused_read_of_the_timeout_or_statement_refuses_the_step_and_keeps_the_bytes() {
            let legs: [(&str, &[&str]); 2] = [
                ("busy_timeout", &["busy_timeout"]),
                (
                    "wal_checkpoint",
                    &["busy_timeout", "wal_checkpoint", "busy_timeout"],
                ),
            ];
            for (name, runs) in legs {
                let dir = logged_store("refused-step");
                let mut connection = connect(&dir);
                let order = refusing(&mut connection, name);
                let before = bytes(&dir);
                let answer = SqliteStore::from_connection(connection, clock()).map(drop);
                let refused = OpenError::Failed {
                    step: EMPTY,
                    class: ErrorClass::Other,
                    code: SQLITE_AUTH,
                };
                assert_eq!(answer, Err(refused), "the refusal; denied: {name}");
                let order = order.lock().expect("the order").clone();
                assert_eq!(order, runs, "the reads and the runs; denied: {name}");
                assert_eq!(bytes(&dir), before, "the file and the log; denied: {name}");
                remove(&dir);
            }
        }

        #[test]
        fn the_step_refuses_a_second_link_planted_behind_the_gate() {
            let dir = logged_store("linked-behind-gate");
            let mut connection = connect(&dir);
            let mut link = Some((log(&dir), dir.with_file_name("behind")));
            let hook = move |context: AuthContext<'_>| {
                if let AuthAction::Pragma {
                    pragma_name: "read_uncommitted",
                    ..
                } = context.action
                    && let Some((wal, second)) = link.take()
                {
                    fs::hard_link(wal, second).expect("link the log behind the gate");
                }
                Authorization::Allow
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let before = bytes(&dir);
            let syncs = Syncs::new(&dir, None);
            let answer = body(&dir, Some(connection), &syncs).map(drop);
            plant(&dir, "behind");
            assert_eq!(answer, Err(OpenError::NotRegularFile), "a second link");
            assert_eq!(syncs.calls(), [], "no sync");
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            remove(&dir);

            let dir = logged_store("symlinked-behind-gate");
            let mut connection = connect(&dir);
            let away = dir.with_file_name("away-behind");
            let mut swap = Some((log(&dir), away.clone(), dir.join(FILE_NAME)));
            let hook = move |context: AuthContext<'_>| {
                if let AuthAction::Pragma {
                    pragma_name: "read_uncommitted",
                    ..
                } = context.action
                    && let Some((wal, away, main)) = swap.take()
                {
                    fs::rename(&wal, away).expect("move the log away");
                    std::os::unix::fs::symlink(main, &wal).expect("plant the link");
                }
                Authorization::Allow
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let before = bytes(&dir);
            let syncs = Syncs::new(&dir, None);
            let answer = body(&dir, Some(connection), &syncs).map(drop);
            assert_eq!(
                answer,
                Err(OpenError::NotRegularFile),
                "a link at the log's name"
            );
            assert_eq!(syncs.calls(), [], "no sync beside the link");
            fs::remove_file(log(&dir)).expect("remove the link");
            fs::rename(&away, log(&dir)).expect("put the log back");
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            remove(&dir);
        }

        #[test]
        fn the_gate_and_the_step_refuse_a_log_on_the_store_file_or_the_index() {
            let calls = RefCell::new(0);
            let sync = |_: &File| {
                *calls.borrow_mut() += 1;
                Ok(())
            };
            let mut connection = Connection::open_in_memory().expect("an engine connection");
            for on in ["the store file", "the index"] {
                let dir = fresh("aliased-log");
                DirBuilder::new()
                    .mode(0o700)
                    .create(&dir)
                    .expect("make the store directory");
                let (main, wal) = (dir.join(FILE_NAME), log(&dir));
                fs::write(&wal, [7_u8; 64]).expect("write a log");
                if on == "the store file" {
                    std::os::unix::fs::symlink(&wal, &main)
                        .expect("name the log as the store file");
                } else {
                    fs::write(&main, [1_u8; 64]).expect("write a store file");
                    let index = dir.join(format!("{FILE_NAME}-shm"));
                    std::os::unix::fs::symlink(&wal, index).expect("name the log as the index");
                }
                let found = fs::symlink_metadata(&wal).expect("read the log");
                assert!(found.is_file() && found.nlink() == 1, "one name; {on}");
                let gate = crate::gate(&main, &sync).map(drop);
                assert_eq!(gate, Err(OpenError::NotRegularFile), "the gate; {on}");
                let step = crate::empty_log(&mut connection, crate::tests::at(&main), &sync, None);
                assert_eq!(step, Err(OpenError::NotRegularFile), "the step; {on}");
                assert_eq!(*calls.borrow(), 0, "no sync; {on}");
                assert_eq!(
                    fs::read(&wal).ok(),
                    Some(vec![7_u8; 64]),
                    "the log's bytes; {on}"
                );
                remove(&dir);
            }
        }

        #[test]
        fn a_refused_adoption_keeps_an_empty_log_that_has_a_second_link() {
            let dir = closed_store("linked-empty-log");
            let connection = connect(&dir);
            first_read(&connection);
            assert_eq!(len(&dir), Some(0), "an entry of 0 bytes stands");
            let second = dir.with_file_name("second-empty");
            fs::hard_link(log(&dir), &second).expect("link the empty log");
            plant(&dir, "second-empty");
            let answer = SqliteStore::from_connection(connection, clock()).map(drop);
            assert_eq!(answer, Err(OpenError::NotRegularFile), "a second link");
            let entry = |path: &Path| {
                fs::symlink_metadata(path)
                    .map(|found| (found.ino(), found.nlink()))
                    .ok()
            };
            let kept = entry(&log(&dir));
            assert!(
                kept.is_some_and(|(_, links)| links == 2) && kept == entry(&second),
                "both names stand on one file: {kept:?}"
            );
            let index = dir.join(format!("{FILE_NAME}-shm"));
            assert!(index.exists(), "the index stands");
            remove(&dir);
        }

        #[test]
        fn a_log_s_entry_on_the_store_file_or_the_index_is_shared() {
            let dir = logged_store("shared-log");
            let peer = connect(&dir);
            first_read(&peer);
            let main = dir.join(FILE_NAME);
            let entry = |suffix: &str| {
                fs::symlink_metadata(dir.join(format!("{FILE_NAME}{suffix}"))).expect("an entry")
            };
            for (suffix, shared) in [("-wal", false), ("", true), ("-shm", true)] {
                let found = crate::shared(&main, &entry(suffix));
                assert_eq!(
                    found, shared,
                    "an entry with the file of {FILE_NAME}{suffix}"
                );
            }
            drop(peer);
            remove(&dir);

            let dir = fresh("looped-index");
            DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("make the store directory");
            let (main, wal) = (dir.join(FILE_NAME), log(&dir));
            let index = dir.join(format!("{FILE_NAME}-shm"));
            fs::write(&main, [1_u8; 64]).expect("write a store file");
            fs::write(&wal, [7_u8; 64]).expect("write a log");
            std::os::unix::fs::symlink(&index, &index).expect("a link to itself");
            let found = fs::symlink_metadata(&wal).expect("read the log");
            assert!(
                crate::shared(&main, &found),
                "an index whose metadata reads with an error"
            );
            remove(&dir);
        }

        #[test]
        fn the_gate_judges_what_a_peer_left_ahead_of_its_reading() {
            for (commits, adopted) in [(true, false), (false, false), (true, true), (false, true)] {
                let dir = closed_store("gate-between");
                let peer = Arc::new(std::sync::Mutex::new(None));
                let mut act = {
                    let (dir, peer) = (dir.clone(), Arc::clone(&peer));
                    Some(move || {
                        let connection = connect(&dir);
                        if commits {
                            commit_frame(&connection);
                        } else {
                            first_read(&connection);
                        }
                        let left = log_entry(&dir);
                        *peer.lock().expect("the peer's slot") = Some((connection, left));
                    })
                };
                let syncs = Syncs::new(&dir, None);
                let sync = |handle: &File| syncs.sync(handle);
                let (store, count) = if adopted {
                    let mut connection = connect(&dir);
                    let act = act.take().expect("the peer's act");
                    let count = acting(&mut connection, Some("synchronous"), act);
                    let open = |path: &Path| File::open(path);
                    let store =
                        SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
                    (store, Some(count.load(Ordering::SeqCst)))
                } else {
                    let act = RefCell::new(act);
                    let open = |path: &Path| {
                        if let Some(act) = act.borrow_mut().take() {
                            act();
                        }
                        File::open(path)
                    };
                    (SqliteStore::enter(&dir, clock(), &open, &sync), None)
                };
                let store = store.expect("the call");
                let left = peer
                    .lock()
                    .expect("the peer's slot")
                    .as_ref()
                    .map(|at| at.1);
                let (file, held) = left.expect("the peer arrived ahead of the gate's reading");
                let mut expected = vec![("log", Some(0)), ("directory", Some(0))];
                if commits {
                    expected.insert(0, ("log", Some(held)));
                }
                let leg = format!("commits: {commits}, adopted: {adopted}");
                assert_eq!(syncs.calls(), expected, "{leg}");
                assert_eq!(
                    len(&dir),
                    Some(0),
                    "the log holds 0 bytes behind the call; {leg}"
                );
                let kept = if commits { 0 } else { held };
                assert_eq!(
                    log_entry(&dir),
                    (file, kept),
                    "the peer's entry stands by its device and inode, at the length its read left or at 0 bytes behind its commit; {leg}"
                );
                assert_eq!(
                    checkpoints(&dir, &store, count),
                    usize::from(commits),
                    "one checkpoint behind the peer's commit and none behind its read; {leg}"
                );
                drop((store, peer));
                remove(&dir);
            }
        }

        #[test]
        fn the_step_syncs_a_log_that_a_peer_emptied_behind_the_gate_and_ends_beside_none() {
            for gone in [false, true] {
                let dir = logged_store("emptied-behind-gate");
                let mut connection = connect(&dir);
                let acted = Arc::new(Mutex::new(None));
                let (path, slot) = (dir.clone(), Arc::clone(&acted));
                let at = (!gone).then_some("read_uncommitted");
                let count = acting(&mut connection, at, move || {
                    let done = if gone {
                        fs::remove_file(log(&path)).is_ok()
                    } else {
                        let peer = connect(&path);
                        let answer = peer.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                        });
                        answer.ok() == Some((0, 0, 0))
                    };
                    *slot.lock().expect("the slot") = Some(done);
                });
                let syncs = Syncs::new(&dir, None);
                let store = body(&dir, Some(connection), &syncs).expect("the call");
                let leg = format!("gone: {gone}");
                assert_eq!(
                    *acted.lock().expect("the slot"),
                    Some(true),
                    "the log is emptied or gone ahead of the step; {leg}"
                );
                let expected = if gone {
                    vec![("directory", None)]
                } else {
                    vec![("log", Some(0)), ("directory", Some(0))]
                };
                assert_eq!(syncs.calls(), expected, "the call's syncs; {leg}");
                let count = count.load(Ordering::SeqCst);
                assert_eq!(count, 0, "the step ran no checkpoint; {leg}");
                assert!(holds(&store, 2), "the handle reads record 2; {leg}");
                drop(store);
                remove(&dir);
            }
        }

        struct Mode(PathBuf, u32);

        impl Drop for Mode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
            }
        }

        #[test]
        fn a_log_that_the_step_cannot_read_or_open_refuses_the_call_and_copies_no_frame() {
            let legs = [
                ("the log", None, 0o200, 0o600, SYNC),
                ("the directory", None, 0o600, 0o700, EMPTY),
                (
                    "the directory, at the gate",
                    Some("query_only"),
                    0o600,
                    0o700,
                    "read a store file's metadata",
                ),
            ];
            for (closed, at, mode, back, step) in legs {
                let dir = logged_store("closed-log");
                let (before, full) = (bytes(&dir), len(&dir));
                let entry = if closed == "the log" {
                    log(&dir)
                } else {
                    dir.clone()
                };
                let restore = Mode(entry.clone(), back);
                let set = |mode| fs::set_permissions(&entry, fs::Permissions::from_mode(mode));
                set(mode).expect("close the entry for the probe");
                let privileged = File::open(log(&dir)).is_ok();
                set(back).expect("open the entry behind the probe");
                let mut connection = connect(&dir);
                let shut = entry.clone();
                let (changed, change) = mpsc::channel();
                let count = acting(&mut connection, at, move || {
                    changed
                        .send(fs::set_permissions(shut, fs::Permissions::from_mode(mode)))
                        .expect("record the mode change");
                });
                let syncs = Syncs::new(&dir, None);
                let answer = body(&dir, Some(connection), &syncs);
                change
                    .try_recv()
                    .expect("the setup hook ran")
                    .expect("restrict access for the test");
                drop(restore);
                set(back).expect("set the mode back");
                let (answer, store) = match answer {
                    Ok(store) => (Ok(()), Some(store)),
                    Err(error) => (Err(error), None),
                };
                let refused = OpenError::Failed {
                    step,
                    class: ErrorClass::Io,
                    code: 13,
                };
                let expected = if privileged { Ok(()) } else { Err(refused) };
                assert_eq!(answer, expected, "the call's answer; closed: {closed}");
                let ran = (syncs.calls().len(), count.load(Ordering::SeqCst));
                assert_eq!(
                    (ran == (0, 0), bytes(&dir) == before),
                    (!privileged, !privileged),
                    "a refused call syncs nothing, runs no checkpoint and keeps the bytes; closed: {closed}"
                );
                if let Some(store) = store {
                    let emptied = vec![("log", full), ("log", Some(0)), ("directory", Some(0))];
                    assert_eq!(
                        (syncs.calls(), ran.1, len(&dir), holds(&store, 2)),
                        (emptied, 1, Some(0), true),
                        "past mode bits: the log's sync at its full length, the emptied log's, the directory's, one checkpoint, a log of 0 bytes, record 2; closed: {closed}"
                    );
                }
                remove(&dir);
            }
        }

        #[test]
        fn a_store_directory_closed_to_lookups_at_the_call_s_start_still_syncs_the_empty_log() {
            let dir = closed_store("unread-entry");
            let connection = connect(&dir);
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o600))
                .expect("close the directory to lookups");
            let _restore = Mode(dir.clone(), 0o700);
            let syncs = Syncs::new(&dir, None);
            let open = |path: &Path| {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
                File::open(path)
            };
            let store = body_with(&dir, Some(connection), &open, &syncs).expect("the call");
            assert_eq!(
                syncs.calls(),
                [("log", Some(0)), ("directory", Some(0))],
                "the entry that the first read made, then the directory, with or without privilege"
            );
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_call_that_runs_a_pending_step_beside_a_filled_log_empties_the_log() {
            let dir = logged_store("pending-step");
            let steps = after_steps(&[SECOND_STEP]);
            let syncs = Syncs::new(&dir, None);
            let sync = |handle: &File| syncs.sync(handle);
            let open = |path: &Path| File::open(path);
            let store =
                SqliteStore::adopt(connect(&dir), clock(), &steps, &open, &sync).expect("the call");
            let user_version: i64 = live(&store.raw())
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .expect("read the layout");
            assert_eq!(user_version, 5, "the call ran the pending step");
            let calls = syncs.calls();
            let grown = Some(32 + 5 * (24 + 4_096));
            assert_eq!(
                calls,
                [("log", grown), ("log", Some(0)), ("directory", Some(0))],
                "the log at its header, record 2's two frames and the pending step's three, the emptied log, then the directory"
            );
            assert!(holds(&store, 2), "the handle reads record 2");
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_checkpoint_that_reads_damage_answers_damaged() {
            damaged_step(None);
        }

        #[test]
        fn a_failed_second_sync_of_the_log_outranks_a_damaged_pass() {
            damaged_step(Some("second log"));
        }

        fn damaged_step(fails: Option<&'static str>) {
            let dir = closed_store("damaged-step");
            let grown = connect(&dir);
            grown
                .execute(
                    "INSERT INTO record (kind, key, version, body) VALUES (1, x'01', 1, zeroblob(300000))",
                    [],
                )
                .expect("grow the store file");
            drop(grown);
            assert_eq!(
                len(&dir),
                None,
                "the clean close folded the row into the file"
            );
            let writer = connect(&dir);
            writer
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            commit_frame(&writer);
            drop(writer);
            let held = len(&dir);
            assert!(held > Some(0), "the log holds the commit");
            let mut connection = connect(&dir);
            let main = dir.join(FILE_NAME);
            let cut = Arc::new(AtomicUsize::new(0));
            let done = Arc::clone(&cut);
            let count = counting(&mut connection, Authorization::Allow, move |_| {
                let mut truncate = Command::new("truncate");
                let ended = truncate.arg("-s").arg("4096").arg(&main).status();
                let ended = usize::from(ended.is_ok_and(|status| status.success()));
                done.fetch_add(ended, Ordering::SeqCst);
            });
            let syncs = Syncs::new(&dir, fails);
            let answer = body(&dir, Some(connection), &syncs).map(drop);
            let cut = cut.load(Ordering::SeqCst);
            assert_eq!(
                cut, 1,
                "another process cut the store file to one page; {fails:?}"
            );
            let expected = if fails.is_some() {
                OpenError::Failed {
                    step: SYNC,
                    class: ErrorClass::Io,
                    code: 5,
                }
            } else {
                OpenError::Damaged { code: 11 }
            };
            assert_eq!(
                (answer, count.checkpoints()),
                (Err(expected), 1),
                "the checkpoint beside a store file cut to one page; {fails:?}"
            );
            assert_eq!(
                syncs.calls(),
                [("log", held), ("log", held)],
                "the log alone is synced, ahead of the checkpoint and behind it; {fails:?}"
            );
            assert_eq!(len(&dir), held, "the log keeps its length; {fails:?}");
            remove(&dir);
        }

        #[test]
        fn a_log_shorter_than_its_header_owes_the_step() {
            for adopted in [false, true] {
                let dir = closed_store("short-log");
                let fixed = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(log(&dir))
                    .and_then(|mut file| {
                        file.write_all(&[7])?;
                        file.set_modified(fixed)
                    })
                    .expect("write a log of one byte and set its modification time");
                let syncs = Syncs::new(&dir, None);
                let moved = std::cell::Cell::new(None);
                let sync = |handle: &File| {
                    if moved.get().is_none() {
                        moved.set(Some(handle.metadata()?.modified()? != fixed));
                    }
                    syncs.sync(handle)
                };
                let open = |path: &Path| File::open(path);
                let store = if adopted {
                    SqliteStore::adopt(connect(&dir), clock(), layout::STEPS, &open, &sync)
                } else {
                    SqliteStore::enter(&dir, clock(), &open, &sync)
                };
                let store = store.expect("the call");
                assert_eq!(
                    syncs.calls(),
                    [("log", Some(0)), ("directory", Some(0))],
                    "the emptied log, then the directory; adopted: {adopted}"
                );
                assert_eq!(
                    moved.get(),
                    Some(true),
                    "the log's time has moved at its first sync, by the pass's truncation; adopted: {adopted}"
                );
                assert!(holds(&store, 1), "the record reads; adopted: {adopted}");
                drop(store);
                remove(&dir);
            }
        }

        mod repair;
    }

    mod a_handle_runs_every_checkpoint_itself {
        use std::fs::{self, File};
        use std::os::unix::fs::{FileExt, MetadataExt};
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, Instant, UNIX_EPOCH};

        use rusqlite::Connection;
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        use rusqlite::ffi::{
            SQLITE_AUTH, SQLITE_BUSY, SQLITE_CORRUPT, SQLITE_INTERRUPT, SQLITE_IOERR_WRITE,
        };
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        use tod_core::ports::record_store::{
            CommitError, Expect, Record, RecordStore, Transaction, Versioned,
        };
        use tod_core::records::{
            CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, Note,
            NoteId, ScopeId, SourceId, SubjectId, Timestamp,
        };

        use super::super::{
            clock, connect, fresh, held_briefly, layout, live, remove, set_wait, subject,
        };
        use super::open_empties_the_log::{
            behind_the_end, busy, bytes, holds, image, len, logged_store, put, read_live, read_log,
            refusing, write_image, zero,
        };
        use super::{closed_store, log};
        use crate::{ErrorClass, FILE_NAME, OpenError, Phase, SqliteStore};

        fn large(draw: u128) -> Record {
            let at = Timestamp::from_millis(1_700_000_000_000);
            let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
            let id = NoteId::mint(at, draw).expect("an id time inside the id range");
            let subject = SubjectId::mint(at, draw).expect("an id time inside the id range");
            let body = ContentHash::of(b"large");
            let mut note = Note::new(id, body, scope, CompartmentId::of(scope), at);
            note.subjects = vec![subject; 48_000];
            Record::Note(note)
        }

        fn setting(store: &SqliteStore, name: &str) -> i64 {
            let sql = format!("PRAGMA {name}");
            let read = live(&store.raw()).query_row(&sql, [], |row| row.get(0));
            read.expect("read the setting")
        }

        fn reading(connection: &Connection) -> (i64, i64, i64) {
            let sql = "PRAGMA main.wal_checkpoint(NOOP)";
            let read =
                connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
            read.expect("the NOOP reading")
        }

        /// `power_loss` creates a standalone store image by replaying `log` onto `main` from frame index `mark`
        /// through the last commit frame, inclusive.
        fn power_loss(main: &[u8], log: &[u8], mark: usize, count: usize) -> PathBuf {
            let word = |bytes: &[u8]| {
                usize::try_from(u32::from_be_bytes(bytes.try_into().expect("4 bytes")))
            };
            let page = word(&log[8..12]).expect("the log's page size");
            let frames: Vec<&[u8]> = log[32..].chunks_exact(24 + page).collect();
            let last = frames.iter().rposition(|frame| frame[4..8] != [0; 4]);
            let last = last.expect("the log holds a commit");
            assert_eq!(last + 1, count, "the saved log ends at its last commit");
            let salted = frames[..=last]
                .iter()
                .all(|frame| frame[8..16] == log[16..24]);
            assert!(salted, "every frame carries the salts of the log's header");
            let mut file = main.to_vec();
            for frame in &frames[mark..=last] {
                let at = (word(&frame[..4]).expect("a page number") - 1) * page;
                if file.len() < at + page {
                    file.resize(at + page, 0);
                }
                file[at..at + page].copy_from_slice(&frame[24..]);
            }
            file.resize(word(&frames[last][4..8]).expect("a page count") * page, 0);
            write_image("power-loss", &[(FILE_NAME.to_owned(), file)])
        }

        fn one(draw: u128) -> Transaction {
            Transaction::new().put(large(draw), Expect::Absent)
        }

        /// `deny` refuses each compilation of `PRAGMA wal_checkpoint(<mode>)` on the handle's connection and
        /// returns a shared counter that the authorizer increments on each refusal.
        fn deny(store: &SqliteStore, mode: &'static str) -> Arc<AtomicUsize> {
            let denied = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&denied);
            let hook = move |context: AuthContext<'_>| match context.action {
                AuthAction::Pragma {
                    pragma_name: "wal_checkpoint",
                    pragma_value: Some(value),
                } if value == mode => {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Authorization::Deny
                }
                _ => Authorization::Allow,
            };
            let mut inner = store.raw();
            let connection = inner.connection.as_mut().expect("a live connection");
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            denied
        }

        #[test]
        fn a_pass_that_a_reader_holds_back_marks_no_frame() {
            let dir = fresh("held-pass");
            let created = SqliteStore::create(&dir, clock()).expect("create");
            assert_eq!(
                setting(&created, "wal_autocheckpoint"),
                0,
                "create's handle"
            );
            drop(created);
            assert_eq!(len(&dir), None, "a clean close removes the log");
            let clean = read_live(&dir.join(FILE_NAME));
            let store = SqliteStore::open(&dir, clock()).expect("open");
            assert_eq!(setting(&store, "wal_autocheckpoint"), 0, "open's handle");
            store.commit(one(1)).expect("commit record 1");
            assert!(
                len(&dir) >= Some(536_000),
                "one commit carries the log past the length"
            );
            store.commit(one(2)).expect("commit record 2");
            store.commit(one(3)).expect("commit record 3");
            let third = connect(&dir);
            let (_, early, copied) = reading(&third);
            assert!(
                early < 1_000,
                "three commits leave the log below 1,000 frames"
            );
            assert_eq!(copied, 0, "below the threshold no pass ran");
            assert_eq!(
                read_live(&dir.join(FILE_NAME)),
                clean,
                "below the threshold the file keeps its bytes"
            );
            let peer = behind_the_end(&dir);
            let mut draws: Vec<u128> = vec![1, 2, 3];
            while reading(&third).1 < 1_000 {
                let draw = draws.len() as u128 + 1;
                assert!(draw < 10, "the log reaches 1,000 frames");
                store.commit(one(draw)).expect("commit a large record");
                draws.push(draw);
            }
            assert!(
                !live(&store.raw()).is_interrupted(),
                "no interrupt stands behind the held-back pass"
            );
            assert_eq!(reading(&third).2, 0, "the held-back pass marked no frame");
            assert_eq!(
                read_live(&dir.join(FILE_NAME)),
                clean,
                "the store file keeps its bytes"
            );
            assert_eq!(
                store.raw().wait,
                Some(Duration::from_millis(5_000)),
                "the handle's wait stands, where the busy timeout read 5000"
            );
            assert_eq!(
                setting(&store, "busy_timeout"),
                0,
                "the busy timeout reads 0 behind the held-back pass"
            );
            let draw = draws.len() as u128 + 1;
            let held = held_briefly(&dir);
            assert_eq!(store.commit(one(draw)), Ok(()), "the next commit");
            held.join().expect("the holder gives the lock back");
            draws.push(draw);
            let saved = read_log(&dir, u64::MAX);
            let (_, count, mark) = reading(&third);
            peer.execute_batch("COMMIT").expect("end the reader");
            store.commit(put(99)).expect("commit once more");
            let (held, frames, copied) = reading(&third);
            assert_eq!(
                (held, copied),
                (0, frames),
                "the pass ran again and was whole"
            );
            let mark = usize::try_from(mark).expect("a mark");
            let count = usize::try_from(count).expect("a count");
            let copy = power_loss(&clean, &saved, mark, count);
            let image = SqliteStore::open(&copy, clock()).expect("the image opens");
            for draw in &draws {
                let read = image.get(&large(*draw).key()).map_err(|error| error.kind());
                let stored = Some(Versioned::new(large(*draw), 1));
                assert_eq!(read, Ok(stored), "the image reads record {draw}");
            }
            let early = usize::try_from(early).expect("the reader's mark");
            let control = power_loss(&clean, &saved, early, count);
            let stored = Some(Versioned::new(large(1), 1));
            match SqliteStore::open(&control, clock()) {
                Err(OpenError::Damaged { .. }) => {}
                Ok(opened) => {
                    assert_eq!(opened.fault(), None, "the control opens with no fault");
                    match opened.get(&large(1).key()) {
                        Ok(read) => assert_ne!(read, stored, "the control loses record 1"),
                        Err(error) => {
                            let class = opened.fault().map(|fault| fault.class());
                            let damage = Some(ErrorClass::Corrupt);
                            assert_eq!(class, damage, "the control's read meets damage: {error}");
                        }
                    }
                }
                Err(error) => panic!("the control refuses with no damage: {error}"),
            }
            drop((image, store, peer, third));
            remove(&control);
            remove(&copy);
            remove(&dir);
        }

        #[test]
        fn a_handle_of_create_or_open_waits_for_a_held_lock_and_answers_busy_at_its_wait() {
            const WAIT: Duration = Duration::from_millis(50);
            let made = fresh("waits-create");
            let created = SqliteStore::create(&made, clock()).expect("create");
            let held = held_briefly(&made);
            assert_eq!(
                created.commit(put(1)),
                Ok(()),
                "the created handle's first commit meets the lock"
            );
            held.join().expect("the holder gives the lock back");
            drop(created);
            remove(&made);
            let dir = closed_store("waits");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            let held = held_briefly(&dir);
            assert_eq!(
                store.commit(put(2)),
                Ok(()),
                "the first commit meets the lock"
            );
            held.join().expect("the holder gives the lock back");
            set_wait(&store, WAIT);
            assert_eq!(store.commit(put(4)), Ok(()), "a second commit into the log");
            let two = len(&dir);
            store.raw().bound = 1;
            assert_eq!(
                store.commit(put(5)),
                Ok(()),
                "the commit behind a whole pass at the bound"
            );
            store.raw().bound = crate::store::BOUND;
            assert!(
                len(&dir) < two,
                "the whole pass emptied the log of two commits ahead of the third's frames"
            );
            let holder = connect(&dir);
            holder
                .execute_batch("BEGIN IMMEDIATE")
                .expect("take the write lock");
            let (release, released) = mpsc::channel::<()>();
            let holding = std::thread::spawn(move || {
                let _ = released.recv_timeout(Duration::from_secs(5));
                holder
                    .execute_batch("ROLLBACK")
                    .expect("give the write lock back");
            });
            for (call, bound) in [
                ("the commit", None),
                ("the same commit again", None),
                ("the commit at the bound", Some(1)),
                (
                    "the commit behind the pass at the bound",
                    Some(crate::store::BOUND),
                ),
            ] {
                if let Some(bound) = bound {
                    store.raw().bound = bound;
                }
                assert!(len(&dir) >= Some(1), "the log holds bytes ahead of {call}");
                let began = Instant::now();
                let answer = store.commit(put(3));
                let waited = began.elapsed();
                assert_eq!(answer, Err(CommitError::Unavailable), "{call}");
                assert_eq!(store.fault(), None, "{call} quarantines nothing");
                assert!(waited >= WAIT, "{call} waits {WAIT:?}: {waited:?}");
            }
            release
                .send(())
                .expect("tell the holder to give the lock back");
            holding.join().expect("the holder gives the lock back");
            assert_eq!(store.commit(put(3)), Ok(()), "the same commit passes");
            assert!(holds(&store, 3), "the handle reads the record");
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_failed_pass_is_the_commit_s_answer() {
            for denied in ["FULL", "NOOP"] {
                let dir = closed_store("failed-pass");
                let store = SqliteStore::open(&dir, clock()).expect("open");
                store.raw().threshold = 4;
                store.commit(one(1)).expect("one large commit");
                assert!(len(&dir) >= Some(536_000), "the log reaches the length");
                let refusals = deny(&store, denied);
                let (main, logged) = bytes(&dir);
                let answer = store.commit(put(2));
                let leg = format!("denied: {denied}");
                assert_eq!(answer, Err(CommitError::Unavailable), "the commit; {leg}");
                let fault = store
                    .fault()
                    .map(|fault| (fault.phase(), fault.class(), fault.code()));
                let named = (Phase::Checkpoint, ErrorClass::Other, SQLITE_AUTH);
                assert_eq!(fault, Some(named), "the quarantine names the pass; {leg}");
                let shown = store.fault().map(|fault| fault.to_string());
                let text = "checkpoint failed: other error, code 23";
                assert_eq!(shown.as_deref(), Some(text), "the fault's text; {leg}");
                let (now_main, now_logged) = bytes(&dir);
                assert_eq!(now_main, main, "the failed pass left the file; {leg}");
                assert!(
                    now_logged.len() > logged.len() && now_logged.starts_with(&logged),
                    "the log keeps its frames and gains the commit's; {leg}"
                );
                assert_eq!(
                    store.raw().wait,
                    Some(Duration::from_millis(5_000)),
                    "the handle's wait stands behind the failed pass, where the busy timeout read 5000; {leg}"
                );
                assert_eq!(
                    setting(&store, "busy_timeout"),
                    0,
                    "the busy timeout reads 0 behind the failed pass; {leg}"
                );
                let held = held_briefly(&dir);
                let waited = live(&store.raw()).execute_batch("BEGIN IMMEDIATE; ROLLBACK");
                held.join().expect("the holder gives the lock back");
                assert_eq!(
                    waited,
                    Ok(()),
                    "behind the failed pass the handle's wait of 5,000 ms outlasts the peer's hold, so the statement that takes the write lock waits and succeeds; it runs on the handle's connection because the quarantined handle refuses its next commit; {leg}"
                );
                let answer = store.commit(put(3));
                assert_eq!(
                    answer,
                    Err(CommitError::Unavailable),
                    "the next commit; {leg}"
                );
                let faulted = (now_main, now_logged);
                assert_eq!(
                    bytes(&dir),
                    faulted,
                    "the refused commit wrote nothing; {leg}"
                );
                assert_eq!(refusals.load(Ordering::SeqCst), 1, "one denied run; {leg}");
                let kept = |handle: &SqliteStore, read: &str| {
                    let first = handle.get(&large(1).key()).map_err(|error| error.kind());
                    let stored = Some(Versioned::new(large(1), 1));
                    assert_eq!(first, Ok(stored), "{read} holds the large record; {leg}");
                    assert!(
                        holds(handle, 2),
                        "{read} holds the failed call's record; {leg}"
                    );
                    assert!(!holds(handle, 3), "{read} holds no refused record; {leg}");
                };
                let (copy, opened) = image(&dir, u64::MAX);
                kept(&opened.expect("the image opens"), "the image");
                remove(&copy);
                drop(store);
                let after = bytes(&dir);
                assert_eq!(after, faulted, "the drop keeps the file and the log; {leg}");
                assert_eq!(
                    refusals.load(Ordering::SeqCst),
                    1,
                    "no run behind the drop; {leg}"
                );
                let reopened = SqliteStore::open(&dir, clock()).expect("open again");
                assert_eq!(len(&dir), Some(0), "the open emptied the log; {leg}");
                kept(&reopened, "the second open");
                drop(reopened);
                remove(&dir);
            }
        }

        #[test]
        fn a_step_beside_a_reader_behind_the_log_s_end_copies_nothing() {
            let dir = closed_store("held-step");
            let peer = SqliteStore::open(&dir, clock()).expect("the peer opens");
            peer.commit(put(2)).expect("the peer's first commit");
            let behind = behind_the_end(&dir);
            peer.commit(put(3)).expect("the peer's second commit");
            let peer_reading = || reading(live(&peer.raw()));
            let (held, frames, copied) = peer_reading();
            assert_eq!(
                (held, copied),
                (0, 0),
                "the log holds frames that no pass copied"
            );
            assert!(frames >= 2, "the peer's two commits stand in the log");
            let before = bytes(&dir);
            let answer = SqliteStore::from_connection(zero(&dir), clock()).map(drop);
            assert_eq!(answer, Err(busy()), "the step answers busy");
            assert_eq!(peer_reading(), (0, frames, 0), "the step moved no mark");
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            behind.execute_batch("COMMIT").expect("end the reader");
            let store = SqliteStore::from_connection(zero(&dir), clock()).expect("the call again");
            assert_eq!(len(&dir), Some(0), "the step emptied the log");
            drop((store, peer, behind));
            remove(&dir);
        }

        #[test]
        fn at_the_bound_a_held_back_pass_refuses_the_commit_and_a_whole_one_lets_it_through() {
            let bound = 64 << 10;
            let dir = closed_store("bound");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            store.raw().bound = bound;
            set_wait(&store, Duration::ZERO);
            store.commit(put(2)).expect("the first commit into the log");
            let behind = behind_the_end(&dir);
            let peer = connect(&dir);
            let mut acknowledged = vec![1, 2];
            let mut draw = 3;
            while len(&dir) < Some(bound) {
                assert!(draw < 1_000, "a commit meets the bound");
                assert_eq!(store.commit(put(draw)), Ok(()), "a commit below the bound");
                acknowledged.push(draw);
                draw += 1;
            }
            let before = bytes(&dir);
            let answer = store.commit(put(draw));
            assert_eq!(answer, Err(CommitError::Unavailable), "the bound refuses");
            assert!(
                !live(&store.raw()).is_interrupted(),
                "no interrupt stands behind the held-back pass"
            );
            assert!(len(&dir) >= Some(bound), "the log has reached the bound");
            assert_eq!(store.fault(), None, "the refusal quarantines nothing");
            assert_eq!(
                bytes(&dir),
                before,
                "the refused call left the file and the log"
            );
            assert_eq!(reading(&peer).2, 0, "the held-back pass moved no mark");
            let counted = peer.query_row("SELECT count(*) FROM record", [], |row| row.get(0));
            let counted: i64 = counted.expect("count the records");
            assert_eq!(
                usize::try_from(counted),
                Ok(acknowledged.len()),
                "each acknowledged commit and the fixture's"
            );
            behind.execute_batch("COMMIT").expect("end the reader");
            assert_eq!(store.commit(put(draw)), Ok(()), "the same commit passes");
            acknowledged.push(draw);
            assert!(len(&dir) < Some(bound), "the log is shorter than the bound");
            let second = SqliteStore::open(&dir, clock()).expect("a second handle");
            for draw in acknowledged {
                assert!(
                    holds(&second, draw),
                    "the second handle reads record {draw}"
                );
            }
            drop((second, store, behind, peer));
            remove(&dir);

            let dir = closed_store("bound-denied");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            store.raw().bound = bound;
            let refusals = deny(&store, "TRUNCATE");
            let mut draw = 2;
            while len(&dir) < Some(bound) {
                assert!(draw < 1_000, "the log reaches the bound");
                store.commit(put(draw)).expect("a commit below the bound");
                draw += 1;
            }
            let before = bytes(&dir);
            let answer = store.commit(put(draw));
            assert_eq!(
                answer,
                Err(CommitError::Unavailable),
                "the failed pass at the bound"
            );
            let fault = store.fault().map(|fault| (fault.phase(), fault.code()));
            assert_eq!(
                fault,
                Some((Phase::Checkpoint, SQLITE_AUTH)),
                "the quarantine"
            );
            assert_eq!(
                bytes(&dir),
                before,
                "the failed pass left the file and the log"
            );
            assert!(!holds(&store, draw), "the refused commit wrote nothing");
            assert_eq!(
                store.raw().wait,
                Some(Duration::from_millis(5_000)),
                "the handle's wait stands behind the failed pass, where the busy timeout read 5000"
            );
            assert_eq!(
                setting(&store, "busy_timeout"),
                0,
                "the busy timeout reads 0 behind the failed pass"
            );
            let held = held_briefly(&dir);
            let waited = live(&store.raw()).execute_batch("BEGIN IMMEDIATE; ROLLBACK");
            held.join().expect("the holder gives the lock back");
            assert_eq!(
                waited,
                Ok(()),
                "behind the failed pass the handle's wait of 5,000 ms outlasts the peer's hold, so the statement that takes the write lock waits and succeeds; it runs on the handle's connection because the quarantined handle refuses its next commit"
            );
            assert_eq!(
                store.commit(put(draw)),
                Err(CommitError::Unavailable),
                "the next commit"
            );
            assert_eq!(bytes(&dir), before, "the next commit wrote nothing");
            drop(store);
            assert_eq!(bytes(&dir), before, "the drop keeps the file and the log");
            assert_eq!(
                refusals.load(Ordering::SeqCst),
                1,
                "one denied run at the bound"
            );
            remove(&dir);
        }

        fn sized(draw: u128, subjects: usize) -> Record {
            let Record::Note(mut note) = large(draw) else {
                unreachable!("large makes a note")
            };
            note.subjects.truncate(subjects);
            Record::Note(note)
        }

        const LIMITED: &str = "TOD_STORE_SQLITE_LIMITED_PASS";
        const STARTER: &str = "TOD_STORE_SQLITE_LIMITED_PASS_STARTER";
        const LIMIT: u64 = 1_400 * 512;

        fn under_the_limit(dir: &Path) {
            let store = SqliteStore::open(dir, clock()).expect("open under the limit");
            store.raw().threshold = 4;
            let medium = Transaction::new().put(sized(2, 34_000), Expect::Absent);
            store
                .commit(medium)
                .expect("a commit whose frames stay under the limit");
            let logged = len(dir).expect("a log");
            assert!(
                (536_000..LIMIT).contains(&logged),
                "the log passes the length and stays under the limit: {logged}"
            );
            let answer = store.commit(put(3));
            assert_eq!(
                answer,
                Err(CommitError::Unavailable),
                "the commit whose pass fails"
            );
            let fault = store
                .fault()
                .map(|fault| (fault.phase(), fault.class(), fault.code()));
            let named = (Phase::Checkpoint, ErrorClass::Io, SQLITE_IOERR_WRITE);
            assert_eq!(fault, Some(named), "the quarantine names the pass's write");
            assert!(
                holds(&store, 3),
                "the handle reads the failed call's record"
            );
            let (_, frames, copied) = reading(live(&store.raw()));
            assert!(frames > 0, "the log keeps its frames");
            assert_eq!(copied, 0, "the failed pass moved no mark");
            assert_eq!(
                store.commit(put(4)),
                Err(CommitError::Unavailable),
                "the next commit"
            );
        }

        #[test]
        fn a_pass_whose_write_the_kernel_refuses_is_the_commit_s_answer() {
            const CASE: &str = "tests::directory_sync::a_handle_runs_every_checkpoint_itself::\
                a_pass_whose_write_the_kernel_refuses_is_the_commit_s_answer";
            if let Some(dir) = std::env::var_os(LIMITED) {
                let starter = std::env::var(STARTER).ok();
                let parent = std::os::unix::process::parent_id().to_string();
                assert_eq!(
                    starter,
                    Some(parent),
                    "{LIMITED} is set and this case's parent did not start the run: {STARTER} names the process that starts the child"
                );
                return under_the_limit(Path::new(&dir));
            }
            let dir = closed_store("limited-pass");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            store.commit(one(1)).expect("one large commit");
            drop(store);
            assert_eq!(len(&dir), None, "a clean close removes the log");
            let file = std::fs::metadata(dir.join(FILE_NAME)).expect("the store file");
            assert!(file.len() > LIMIT, "the store file ends above the limit");
            let script = format!(
                "trap '' XFSZ; ulimit -f {} || exit 1; exec \"$@\"",
                LIMIT / 512
            );
            let child = std::process::Command::new("sh")
                .args(["-c", &script, "sh"])
                .arg(std::env::current_exe().expect("the test binary's path"))
                .args(["--exact", CASE, "--test-threads", "1", "--nocapture"])
                .env(LIMITED, &dir)
                .env(STARTER, std::process::id().to_string())
                .output()
                .expect("run the case under a file-size limit");
            assert!(
                child.status.success(),
                "the case under the limit: {}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            let ran = String::from_utf8_lossy(&child.stdout).contains("1 passed");
            assert!(ran, "the child ran the case");
            assert!(len(&dir) >= Some(536_000), "the close kept the log");
            let kept = |handle: &SqliteStore, read: &str| {
                for (draw, subjects) in [(1, 48_000), (2, 34_000)] {
                    let record = sized(draw, subjects);
                    let read_back = handle.get(&record.key()).map_err(|error| error.kind());
                    let stored = Some(Versioned::new(record, 1));
                    assert_eq!(read_back, Ok(stored), "{read} holds record {draw}");
                }
                assert!(holds(handle, 3), "{read} holds the failed call's record");
                assert!(!holds(handle, 4), "{read} holds no refused record");
            };
            let (copy, opened) = image(&dir, u64::MAX);
            kept(&opened.expect("the image opens"), "the image");
            remove(&copy);
            let reopened = SqliteStore::open(&dir, clock()).expect("open again");
            assert_eq!(len(&dir), Some(0), "the open emptied the log");
            kept(&reopened, "the second open");
            drop(reopened);
            remove(&dir);
        }

        fn passes(store: &SqliteStore, dir: &Path, draw: u128, leg: &str) {
            let figures = {
                let inner = store.raw();
                (inner.threshold, inner.bound)
            };
            assert_eq!(figures, (1_000, 256 << 20), "the handle's figures; {leg}");
            store.raw().threshold = 4;
            store.commit(one(draw)).expect("one large commit");
            store
                .commit(put(draw + 1))
                .expect("a commit behind the length");
            let (held, frames, copied) = reading(live(&store.raw()));
            let whole = (held, copied) == (0, frames) && frames > 0;
            assert!(whole, "the pass behind the commit was whole; {leg}");
            let bound = len(dir).expect("the log stands");
            store.raw().bound = bound;
            assert!(bound >= 64 << 10, "the log holds the large commit; {leg}");
            store.commit(put(draw + 2)).expect("a commit at the bound");
            let shorter = len(dir) < Some(bound);
            assert!(
                shorter,
                "the pass beside a log of exactly the bound emptied the log; {leg}"
            );
            let behind = len(dir);
            assert!(
                behind < Some(64 << 10),
                "the log behind the commit at the bound is shorter than 64 KiB: {behind:?}; {leg}"
            );
            for draw in [draw + 1, draw + 2] {
                assert!(holds(store, draw), "the handle reads record {draw}; {leg}");
            }
        }

        #[test]
        fn a_store_under_a_path_that_is_no_utf_8_runs_its_own_passes() {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let dir = fresh(OsStr::from_bytes(b"no-utf-8-\xff"));
            assert_eq!(dir.to_str(), None, "the store's path is no UTF-8");
            let store = SqliteStore::create(&dir, clock()).expect("create under the path");
            assert_eq!(
                live(&store.raw()).path(),
                None,
                "the engine's name reads as no text"
            );
            passes(&store, &dir, 1, "create");
            drop(store);
            let store = SqliteStore::open(&dir, clock()).expect("open under the path");
            assert_eq!(live(&store.raw()).path(), None, "open's engine name");
            passes(&store, &dir, 4, "open");
            drop(store);
            remove(&dir);

            let dir = closed_store("adopted-passes");
            let connection = connect(&dir);
            let off = connection.pragma_update(None, "wal_autocheckpoint", 0);
            off.expect("turn the caller's automatic checkpoint off");
            let store = SqliteStore::from_connection(connection, clock()).expect("adopt");
            passes(&store, &dir, 10, "adopted");
            drop(store);
            remove(&dir);
        }

        #[test]
        fn the_pass_behind_a_commit_runs_at_the_threshold_on_frames_that_no_pass_copied() {
            let dir = closed_store("gate");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            store.commit(one(1)).expect("one large commit");
            assert!(len(&dir) >= Some(536_000), "the log reaches the length");
            let (_, frames, copied) = reading(live(&store.raw()));
            assert_eq!(copied, 0, "below the threshold no pass ran");
            let reader = behind_the_end(&dir);
            let empty = || store.commit(Transaction::new());
            store.raw().threshold = frames + 1;
            assert_eq!(empty(), Ok(()), "an empty commit below the threshold");
            let below = reading(live(&store.raw()));
            assert_eq!(below, (0, frames, 0), "below the threshold no pass ran");
            store.raw().threshold = frames;
            let refused = store.commit(put(1));
            let conflict = Err(CommitError::Conflict(subject(1).key()));
            assert_eq!(refused, conflict, "a commit that a guard refuses");
            let behind = reading(live(&store.raw()));
            assert_eq!(behind, (0, frames, 0), "a refused commit runs no pass");
            assert_eq!(empty(), Ok(()), "an empty commit at the threshold");
            let at = reading(live(&store.raw()));
            assert_eq!(
                at,
                (0, frames, frames),
                "at the threshold the pass is whole"
            );
            let refusals = deny(&store, "FULL");
            assert_eq!(empty(), Ok(()), "an empty commit beside a copied log");
            let ran = refusals.load(Ordering::SeqCst);
            assert_eq!(ran, 0, "no pass runs on a log that a pass copied");
            assert_eq!(store.fault(), None, "the gate quarantines nothing");
            let answer = store.commit(put(2));
            let (_, longer, copied) = reading(live(&store.raw()));
            assert!(longer > frames, "beside the reader the log grows");
            assert_eq!(copied, frames, "the mark stands below the log's end");
            let ran = refusals.load(Ordering::SeqCst);
            assert_eq!(
                ran, 1,
                "a commit that leaves frames above the mark runs the pass"
            );
            assert_eq!(answer, Err(CommitError::Unavailable), "the denied pass");
            drop((store, reader));
            remove(&dir);
        }

        fn interrupting(store: &SqliteStore, mode: &'static str) -> [Arc<AtomicUsize>; 2] {
            let armed = Arc::new(AtomicBool::new(false));
            let arm = Arc::clone(&armed);
            let prepared = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&prepared);
            let hook = move |context: AuthContext<'_>| {
                if let AuthAction::Pragma {
                    pragma_name: "wal_checkpoint",
                    pragma_value: Some(value),
                } = context.action
                    && value == mode
                {
                    counted.fetch_add(1, Ordering::SeqCst);
                    arm.store(true, Ordering::SeqCst);
                }
                Authorization::Allow
            };
            let mut inner = store.raw();
            let connection = inner.connection.as_mut().expect("a live connection");
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let fired = Arc::new(AtomicUsize::new(0));
            let raised = Arc::clone(&fired);
            let fire = move || {
                let interrupt = armed.swap(false, Ordering::SeqCst);
                raised.fetch_add(usize::from(interrupt), Ordering::SeqCst);
                interrupt
            };
            connection
                .progress_handler(1, Some(fire))
                .expect("install the progress handler");
            [prepared, fired]
        }

        #[test]
        fn a_busy_reading_behind_a_commit_leaves_the_handle_usable() {
            let dir = closed_store("busy-reading");
            let store = SqliteStore::open(&dir, clock()).expect("open");
            set_wait(&store, Duration::ZERO);
            store.commit(one(1)).expect("one large commit");
            assert!(len(&dir) >= Some(536_000), "the log reaches the length");
            let side = dir.join("side");
            let edit = |sql: &str| {
                let edited = Connection::open(&side).and_then(|peer| peer.execute_batch(sql));
                edited.expect("edit the second file");
            };
            edit("CREATE TABLE held (draw INTEGER)");
            let armed = Arc::new(AtomicBool::new(false));
            let (arm, path, mut peer) = (Arc::clone(&armed), side.clone(), None);
            let hook = move |context: AuthContext<'_>| {
                let reads = matches!(
                    context.action,
                    AuthAction::Pragma {
                        pragma_name: "wal_checkpoint",
                        ..
                    }
                );
                if reads && arm.load(Ordering::SeqCst) && peer.is_none() {
                    let locking = Connection::open(&path).expect("open the second file");
                    let begun = locking.execute_batch("BEGIN EXCLUSIVE");
                    begun.expect("lock it behind the commit, ahead of the reading's schema load");
                    peer = Some(locking);
                }
                Authorization::Allow
            };
            let mut inner = store.raw();
            let connection = inner.connection.as_mut().expect("a live connection");
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            drop(inner);
            // Installing the authorizer expires the connection's prepared statements. This commit recompiles the expired
            // statements it uses.
            store.commit(put(2)).expect("a commit of one subject");
            let code = |sql: &str| {
                let run = live(&store.raw()).query_row(sql, [], |_| Ok(()));
                run.map_err(|error| crate::error::extended_code(&error))
            };
            let name = side.to_str().expect("a path of text");
            let attached = live(&store.raw()).execute("ATTACH DATABASE ?1 AS side", [name]);
            attached.expect("attach the second file");
            edit(
                "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = 'none'; PRAGMA schema_version = 9",
            );
            // `ATTACH` loaded the schema of `side`. This statement's compilation drops that schema and fails to load the
            // edited schema. The read after `COMMIT` retries the schema load and encounters the peer's lock.
            let other = "SELECT 1 FROM side.other";
            assert_eq!(
                code(other),
                Err(SQLITE_CORRUPT),
                "the edited schema fails to load"
            );
            let cleared = live(&store.raw()).busy_timeout(Duration::ZERO);
            cleared.expect("answer a held lock at once, with no call of `poll`");
            // `BEGIN IMMEDIATE` holds a write lock on `side` until `COMMIT`, so the peer locks `side` after `COMMIT`.
            armed.store(true, Ordering::SeqCst);
            let answer = store.commit(put(3));
            assert_eq!(code(other), Err(SQLITE_BUSY), "a lock from the reading on");
            let noop = "PRAGMA main.wal_checkpoint(NOOP)";
            assert_eq!(code(noop), Err(SQLITE_BUSY), "the reading beside the lock");
            assert_eq!((answer, store.fault()), (Ok(()), None), "a usable handle");
            drop(store);
            fs::remove_file(&side).expect("remove the second file");
            remove(&dir);
        }

        #[test]
        fn a_failed_read_behind_a_commit_quarantines_and_an_interrupted_pass_is_held() {
            let quarantined = |code| Some((Phase::Checkpoint, ErrorClass::Other, code));
            let legs = [
                ("busy_timeout", quarantined(SQLITE_AUTH)),
                ("NOOP", quarantined(SQLITE_INTERRUPT)),
                ("FULL", None),
            ];
            for (leg, fault) in legs {
                let dir = closed_store("failed-read");
                let store = SqliteStore::open(&dir, clock()).expect("open");
                store.raw().threshold = 4;
                store.commit(one(1)).expect("one large commit");
                assert!(
                    len(&dir) >= Some(536_000),
                    "the log reaches the length; {leg}"
                );
                let (_, logged, mark) = reading(live(&store.raw()));
                assert_eq!(mark, 0, "no pass ran behind the first commit; {leg}");
                let counts = if leg == "busy_timeout" {
                    let mut inner = store.raw();
                    let connection = inner.connection.as_mut().expect("a live connection");
                    refusing(connection, "busy_timeout");
                    None
                } else {
                    Some(interrupting(&store, leg))
                };
                let answer = store.commit(put(2));
                let expected = fault.map_or(Ok(()), |_| Err(CommitError::Unavailable));
                assert_eq!(answer, expected, "the commit; {leg}");
                let found = store
                    .fault()
                    .map(|fault| (fault.phase(), fault.class(), fault.code()));
                assert_eq!(found, fault, "the fault; {leg}");
                assert!(holds(&store, 2), "the commit's record reads; {leg}");
                if let Some([prepared, fired]) = counts {
                    let counts = (
                        prepared.load(Ordering::SeqCst),
                        fired.load(Ordering::SeqCst),
                    );
                    assert_eq!(
                        counts,
                        (1, 1),
                        "the statement was prepared once and its interrupt fired once; {leg}"
                    );
                }
                if leg == "FULL" {
                    let (held, frames, copied) = reading(live(&store.raw()));
                    assert_eq!(
                        (held, copied),
                        (0, 0),
                        "the interrupted pass was held and moved no mark; {leg}"
                    );
                    assert!(
                        frames > logged,
                        "the log keeps its frames and gains the commit's: {frames}; {leg}"
                    );
                }
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn the_step_writes_the_log_again_and_syncs_it_ahead_of_its_pass() {
            let dir = logged_store("second-write");
            let log = dir.join(format!("{FILE_NAME}-wal"));
            let (full, fixed) = (len(&dir), UNIX_EPOCH + Duration::from_secs(1_000_000_000));
            File::options()
                .write(true)
                .open(&log)
                .and_then(|file| file.set_modified(fixed))
                .expect("set the log's modification time");
            let record = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&record);
            let hook = move |context: AuthContext<'_>| {
                let entry = match context.action {
                    AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                    AuthAction::Pragma {
                        pragma_name: "wal_checkpoint",
                        pragma_value,
                    } => Some(format!("wal_checkpoint({})", pragma_value.unwrap_or(""))),
                    _ => None,
                };
                seen.lock().expect("the record").extend(entry);
                Authorization::Allow
            };
            let mut connection = connect(&dir);
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let locks = std::cell::RefCell::new(Vec::new());
            let sync = |handle: &File| {
                let found = handle.metadata()?;
                let named = fs::metadata(&log)
                    .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()));
                if named {
                    let peer = zero(&dir);
                    let begun = peer.execute_batch("BEGIN IMMEDIATE");
                    let code = begun.as_ref().err().map(crate::error::extended_code);
                    locks.borrow_mut().push((found.len(), code));
                    if begun.is_ok() {
                        peer.execute_batch("ROLLBACK")
                            .expect("end the peer's transaction");
                    }
                }
                let entry = match (named, found.is_dir()) {
                    (true, _) => {
                        let moved = found.modified()? != fixed;
                        format!("the log at {}, moved: {moved}", found.len())
                    }
                    (false, true) => "the directory".to_owned(),
                    (false, false) => "another file".to_owned(),
                };
                record.lock().expect("the record").push(entry);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let store = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync)
                .expect("the call");
            let found = record.lock().expect("the record").clone();
            let full = full.expect("the log stands");
            assert_eq!(
                locks.into_inner(),
                [(full, Some(rusqlite::ffi::SQLITE_BUSY)), (0, None)],
                "a peer's BEGIN IMMEDIATE with no busy wait answers busy at the sync of the log written again, and takes the write lock at the sync of the emptied log"
            );
            let expected = [
                "Unknown".to_owned(),
                "Begin".to_owned(),
                format!("the log at {full}, moved: true"),
                "Rollback".to_owned(),
                "wal_checkpoint(TRUNCATE)".to_owned(),
                "the log at 0, moved: true".to_owned(),
                "the directory".to_owned(),
            ];
            let tail = found
                .len()
                .checked_sub(expected.len())
                .map(|at| &found[at..]);
            assert_eq!(
                full, 8_272,
                "the fixture's log holds its header and two frames"
            );
            assert_eq!(
                tail,
                Some(&expected[..]),
                "the checks' last transaction statement, the write lock, the written log's sync, the rollback, the pass and its sync, then the directory: {found:?}"
            );
            drop(store);
            remove(&dir);

            let dir = logged_store("second-write-ignored-begin");
            let log = dir.join(format!("{FILE_NAME}-wal"));
            let mut connection = connect(&dir);
            let mut begins = 0;
            let hook = move |context: AuthContext<'_>| match context.action {
                AuthAction::Transaction {
                    operation: TransactionOperation::Begin,
                } => {
                    begins += 1;
                    if begins == 2 {
                        Authorization::Ignore
                    } else {
                        Authorization::Allow
                    }
                }
                _ => Authorization::Allow,
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let (before, synced) = (bytes(&dir), std::cell::Cell::new(0));
            File::options()
                .write(true)
                .open(&log)
                .and_then(|file| file.set_modified(fixed))
                .expect("set the log's modification time");
            let sync = |handle: &File| {
                synced.set(synced.get() + 1);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let answer = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
            let left = OpenError::Failed {
                step: "empty the store's log",
                class: ErrorClass::Other,
                code: 0,
            };
            assert_eq!(
                answer.map(drop),
                Err(left),
                "an ignored BEGIN refuses the step"
            );
            assert_eq!(
                synced.get(),
                0,
                "no sync of the log and none of the directory"
            );
            assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
            let written = fs::metadata(&log).and_then(|found| found.modified());
            let written = written.expect("read the log's modification time") != fixed;
            assert!(!written, "no byte of the log is written");
            remove(&dir);
        }

        #[test]
        fn a_denied_statement_of_the_second_write_refuses_the_step_ahead_of_the_pass() {
            for statement in ["page size", "begin", "rollback"] {
                let dir = logged_store("second-write-denied");
                let mut connection = connect(&dir);
                let (mut read, mut denied) = (false, false);
                let hook = move |context: AuthContext<'_>| {
                    let at = match context.action {
                        AuthAction::Pragma {
                            pragma_name: "journal_mode",
                            ..
                        } => {
                            read = true;
                            ""
                        }
                        AuthAction::Pragma {
                            pragma_name: "page_size",
                            ..
                        } if read => "page size",
                        AuthAction::Transaction {
                            operation: TransactionOperation::Begin,
                        } if read => "begin",
                        AuthAction::Transaction {
                            operation: TransactionOperation::Rollback,
                        } if read => "rollback",
                        _ => "",
                    };
                    let deny = at == statement && !denied;
                    denied |= deny;
                    if deny {
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                };
                connection
                    .authorizer(Some(hook))
                    .expect("install the authorizer");
                let (before, full) = (bytes(&dir), len(&dir).expect("the log stands"));
                let lengths = std::cell::RefCell::new(Vec::new());
                let sync = |handle: &File| {
                    lengths.borrow_mut().push(handle.metadata()?.len());
                    handle.sync_all()
                };
                let open = |path: &Path| File::open(path);
                let answer = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
                let refused = OpenError::Failed {
                    step: "empty the store's log",
                    class: ErrorClass::Other,
                    code: SQLITE_AUTH,
                };
                let leg = format!("denied: {statement}");
                assert_eq!(answer.map(drop), Err(refused), "the refusal; {leg}");
                let synced = if statement == "rollback" {
                    vec![full]
                } else {
                    Vec::new()
                };
                let lengths = lengths.into_inner();
                assert_eq!(lengths, synced, "no pass and no second sync; {leg}");
                assert_eq!(bytes(&dir), before, "the file and the log; {leg}");
                remove(&dir);
            }
        }

        fn no_proc_io() -> bool {
            std::env::var_os("TOD_NO_PROC_IO").is_some()
        }

        fn written_by_this_thread() -> Option<u64> {
            thread_io("wchar")
        }

        fn thread_io(field: &str) -> Option<u64> {
            let read = fs::read_to_string("/proc/thread-self/io");
            let found = read.as_deref().ok().and_then(|text| {
                let mut lines = text.lines();
                lines.find_map(|line| line.strip_prefix(field)?.strip_prefix(": "))
            });
            let count = found.and_then(|count| count.parse().ok());
            assert!(
                count.is_some() || no_proc_io(),
                "read {field} of /proc/thread-self/io: {read:?}; set TOD_NO_PROC_IO where the system has no such file"
            );
            count
        }

        #[test]
        fn the_second_write_puts_back_a_log_of_several_pieces_byte_for_byte() {
            for (adopted, size) in [(false, 4096), (true, 4096), (true, 8192)] {
                let dir = closed_store("second-write-pieces");
                if size != 4096 {
                    let resize = format!(
                        "PRAGMA journal_mode = DELETE; PRAGMA page_size = {size}; VACUUM; PRAGMA journal_mode = WAL"
                    );
                    connect(&dir)
                        .execute_batch(&resize)
                        .expect("give the store file another page size");
                    assert_eq!(len(&dir), None, "the resize leaves no log");
                }
                let writer = connect(&dir);
                writer
                    .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                    .expect("hold the close checkpoint");
                let writer = SqliteStore::from_connection(writer, clock()).expect("the writer");
                for draw in 2..=6 {
                    writer.commit(one(draw)).expect("commit a large record");
                }
                let sql = "PRAGMA main.wal_checkpoint(FULL)";
                let full = live(&writer.raw())
                    .query_row(sql, [], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })
                    .expect("a full pass");
                assert!(
                    full.0 == 0 && full.1 == full.2,
                    "the pass copied every frame: {full:?}"
                );
                for draw in 7..=10 {
                    writer
                        .commit(one(draw))
                        .expect("commit a large record behind the restart");
                }
                let (_, frames, _) = reading(live(&writer.raw()));
                let page = setting(&writer, "main.page_size");
                assert_eq!(page, size, "the store file's page size");
                drop(writer);
                let logged = read_log(&dir, u64::MAX);
                let length = u64::try_from(logged.len()).expect("the log's length");
                let covered = u64::try_from(32 + frames * (24 + page)).expect("a frame count");
                let tail = length.checked_sub(covered);
                let frame = u64::try_from(24 + page).expect("a frame's length");
                assert!(
                    tail.is_some_and(|tail| tail >= frame),
                    "the restarted log keeps a frame or more behind its frames: {length} against {covered}"
                );
                let pieces = covered.div_ceil(u64::try_from(crate::PIECE).expect("a piece"));
                assert!(
                    pieces >= 3,
                    "the frames the write covers span three pieces or more: {pieces}"
                );
                let (start, wrote) = (Arc::new(Mutex::new(None)), std::cell::Cell::new(None));
                let first = std::cell::RefCell::new(None);
                let sync = |handle: &File| {
                    if first.borrow().is_none() {
                        if adopted {
                            wrote.set(Some(written_by_this_thread()));
                        }
                        *first.borrow_mut() = Some(read_log(&dir, u64::MAX) == logged);
                    }
                    handle.sync_all()
                };
                let open = |path: &Path| File::open(path);
                let store = if adopted {
                    let mut connection = connect(&dir);
                    let (began, mut read) = (Arc::clone(&start), false);
                    let hook = move |context: AuthContext<'_>| {
                        match context.action {
                            AuthAction::Pragma {
                                pragma_name: "journal_mode",
                                ..
                            } => read = true,
                            AuthAction::Transaction {
                                operation: TransactionOperation::Begin,
                            } if read => {
                                read = false;
                                *began.lock().expect("the start") = Some(written_by_this_thread());
                            }
                            _ => {}
                        }
                        Authorization::Allow
                    };
                    connection
                        .authorizer(Some(hook))
                        .expect("install the authorizer");
                    SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync)
                } else {
                    SqliteStore::enter(&dir, clock(), &open, &sync)
                };
                let store = store.expect("the call");
                let leg = format!("adopted: {adopted}, page size: {size}");
                let unchanged = first.borrow().to_owned();
                assert_eq!(
                    unchanged,
                    Some(true),
                    "the log's bytes at its first sync; {leg}"
                );
                if adopted {
                    let start = start.lock().expect("the start").take();
                    let start = start.expect("the hook saw the step's BEGIN behind its reading");
                    let wrote = wrote.get().expect("the log's first sync ran");
                    match (start, wrote) {
                        (Some(start), Some(wrote)) => assert_eq!(
                            wrote.checked_sub(start),
                            Some(covered),
                            "the bytes written between the step's BEGIN and the log's first sync: the frames and no byte behind them"
                        ),
                        _ => assert!(no_proc_io(), "a reading of the bytes written failed"),
                    }
                }
                assert_eq!(len(&dir), Some(0), "the pass emptied the log; {leg}");
                for draw in 2..=10 {
                    let read = store.get(&large(draw).key()).map_err(|error| error.kind());
                    let stored = Some(Versioned::new(large(draw), 1));
                    assert_eq!(read, Ok(stored), "record {draw} reads whole; {leg}");
                }
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn a_refusal_by_the_salts_writes_nothing_into_a_file_of_holes() {
            let dir = closed_store("second-write-offsets");
            let writer = connect(&dir);
            writer
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            let writer = SqliteStore::from_connection(writer, clock()).expect("the writer");
            for draw in 2..=6 {
                writer.commit(one(draw)).expect("commit a large record");
            }
            let (_, frames, _) = reading(live(&writer.raw()));
            let page = setting(&writer, "main.page_size");
            drop(writer);
            let covered = u64::try_from(32 + frames * (24 + page)).expect("a frame count");
            let piece = u64::try_from(crate::PIECE).expect("a piece");
            assert!(
                covered >= 3 * piece,
                "the frames span three pieces or more: {covered}"
            );
            let holes = |name: &str| {
                let made = File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(dir.join(name));
                let file = made.expect("make a file beside the store");
                file.set_len(covered)
                    .expect("give the file the length of the log's frames");
                file
            };
            let written = holes("written");
            let blocks = |file: &File| file.metadata().expect("read the file's entry").blocks();
            let before = blocks(&written);
            let main = dir.join(FILE_NAME);
            let found = fs::symlink_metadata(&main).expect("read the store file's entry");
            let share = crate::Share::take(&found);
            let connection = connect(&dir);
            let sync = |handle: &File| handle.sync_all();
            let answer = crate::rewrite(&connection, crate::tests::at(&main), &written, &sync);
            assert_eq!(
                answer,
                Err(OpenError::setting(
                    "compare the log with the engine's index"
                )),
                "a file of holes holds salts unlike the index's"
            );
            assert_eq!(
                blocks(&written),
                before,
                "the refusal leaves the file's count of blocks unchanged"
            );
            drop(connection);
            drop(share);
            fs::remove_file(dir.join("written")).expect("remove the file beside the store");
            remove(&dir);
        }

        #[test]
        fn the_second_write_puts_back_no_piece_longer_than_1_mib() {
            use std::cell::Cell;

            const MIB: usize = 1 << 20;
            #[derive(Default)]
            struct ShortFile {
                read: Cell<u64>,
                written: Cell<u64>,
            }
            impl FileExt for ShortFile {
                fn read_at(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
                    assert_eq!(at, self.read.get(), "next read offset");
                    assert!(bytes.len() <= MIB);
                    self.read.set(at + bytes.len() as u64);
                    Ok(bytes.len())
                }

                fn write_at(&self, bytes: &[u8], at: u64) -> std::io::Result<usize> {
                    assert_eq!(at, self.written.get(), "next write offset");
                    assert!(bytes.len() <= MIB);
                    assert!(at + bytes.len() as u64 <= self.read.get());
                    let accepted = bytes.len().min(MIB / 2);
                    self.written.set(at + accepted as u64);
                    Ok(accepted)
                }
            }
            let file = ShortFile::default();
            let frame = 4_096 + 24;
            let end = 32 + 600 * frame;
            let sum = crate::rewrite_prefix(&file, end, frame, &[0; 8], &mut Default::default());
            let sum = sum.expect("rewrite with short writes");
            assert_eq!(
                sum,
                Some([0, 0]),
                "the sum over a header and 600 frames of zeros"
            );
            assert_eq!((file.read.get(), file.written.get()), (end, end));
        }

        #[test]
        fn the_walk_reads_a_log_once_for_its_header_and_once_for_each_piece() {
            const FRAME: usize = 4_096 + 24;
            let dir = fresh("walk-pieces");
            fs::create_dir(&dir).expect("make the directory");
            let piece = (crate::PIECE / FRAME).max(1) * FRAME;
            let mut made = vec![0; 32 + 3 * piece + FRAME];
            made[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
            made[8..12].copy_from_slice(&4_096_u32.to_be_bytes());
            fs::write(log(&dir), &made).expect("write the log");
            let file = File::open(log(&dir)).expect("open the log");
            let counts = [(); 2].map(|()| thread_io("syscr"));
            let walked = crate::walk(&file, 4_096, 1 << 20);
            let ended = thread_io("syscr");
            assert!(walked.is_some(), "the walk knows the log");
            let pieces = (made.len() - 32).div_ceil(piece);
            match (counts, ended) {
                ([Some(first), Some(began)], Some(ended)) => {
                    let of_a_count = began - first;
                    assert_eq!(
                        usize::try_from(ended - began - of_a_count),
                        Ok(1 + pieces),
                        "the thread's reads between its two counts, less the reads of one count"
                    );
                }
                _ => assert!(no_proc_io(), "a reading of the count of reads failed"),
            }
            remove(&dir);
        }

        #[test]
        fn a_failed_read_or_write_of_the_log_ends_the_rewrite_with_the_system_s_error() {
            use std::cell::Cell;

            struct Failing {
                fails: (&'static str, u64),
                written: Cell<u64>,
            }
            impl FileExt for Failing {
                fn read_at(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
                    if self.fails == ("read", at) {
                        return Err(std::io::Error::from_raw_os_error(5));
                    }
                    bytes.fill(0);
                    Ok(bytes.len())
                }

                fn write_at(&self, bytes: &[u8], at: u64) -> std::io::Result<usize> {
                    if self.fails == ("write", at) {
                        return Err(std::io::Error::from_raw_os_error(5));
                    }
                    self.written.set(self.written.get() + bytes.len() as u64);
                    Ok(bytes.len())
                }
            }
            let frame = 4_096 + 24;
            let end = 32 + 600 * frame;
            let second = 32 + (1 << 20) / frame * frame;
            for (fails, written) in [
                (("read", 0), 0),
                (("write", 0), 0),
                (("read", second), second),
                (("write", second), second),
            ] {
                let file = Failing {
                    fails,
                    written: Cell::new(0),
                };
                let answer =
                    crate::rewrite_prefix(&file, end, frame, &[0; 8], &mut Default::default());
                let answer = answer.map_err(|error| error.raw_os_error());
                assert_eq!(answer, Err(Some(5)), "the answer; {fails:?}");
                assert_eq!(
                    file.written.get(),
                    written,
                    "the bytes written ahead of the failure; {fails:?}"
                );
            }
            let file = Failing {
                fails: ("none", 0),
                written: Cell::new(0),
            };
            let answer = crate::rewrite_prefix(&file, end, frame, &[0; 8], &mut Default::default());
            let answer = answer.map_err(|error| error.raw_os_error());
            assert_eq!(answer, Ok(Some([0, 0])), "the control with no failure");
            assert_eq!(file.written.get(), end, "the control writes the range");
        }

        #[test]
        fn a_busy_begin_with_an_extended_code_is_the_steps_busy_answer() {
            let dir = logged_store("second-write-stale-snapshot");
            let side = dir.join("side");
            let peer = Connection::open(&side).expect("make a second main file");
            peer.execute_batch(
                "PRAGMA journal_mode = WAL; CREATE TABLE held (draw INTEGER); INSERT INTO held VALUES (1)",
            )
            .expect("give the second file a log and a row");
            let connection = connect(&dir);
            connection
                .execute(
                    "ATTACH DATABASE ?1 AS side",
                    [side.to_str().expect("a path of text")],
                )
                .expect("attach the second file");
            let mut read = connection
                .prepare("SELECT draw FROM side.held")
                .expect("prepare a read of the second file");
            let file = File::options()
                .read(true)
                .write(true)
                .open(dir.join(format!("{FILE_NAME}-wal")));
            let file = file.expect("open the log");
            let synced = std::cell::Cell::new(0);
            let sync = |handle: &File| {
                synced.set(synced.get() + 1);
                handle.sync_all()
            };
            for step in [false, true] {
                let mut rows = read.query([]).expect("start the read");
                let held = rows.next().expect("read a row").is_some();
                assert!(held, "the read holds a snapshot of the second file");
                peer.execute("INSERT INTO held VALUES (2)", [])
                    .expect("commit behind the snapshot");
                if step {
                    let before = bytes(&dir);
                    let answer = crate::rewrite(
                        &connection,
                        crate::tests::at(&dir.join(FILE_NAME)),
                        &file,
                        &sync,
                    );
                    assert_eq!(
                        answer,
                        Err(busy()),
                        "the step's busy answer carries the primary busy code"
                    );
                    assert_eq!(synced.get(), 0, "no sync of the log");
                    assert!(connection.is_autocommit(), "no transaction stays open");
                    assert_eq!(bytes(&dir), before, "the file and the log keep their bytes");
                } else {
                    let begun = connection.execute_batch("BEGIN IMMEDIATE");
                    let code = begun.as_ref().err().map(crate::error::extended_code);
                    assert_eq!(
                        code,
                        Some(rusqlite::ffi::SQLITE_BUSY_SNAPSHOT),
                        "the engine answers a write transaction over the stale snapshot with an extended busy code: {begun:?}"
                    );
                }
            }
            drop(read);
            connection
                .execute_batch("DETACH DATABASE side")
                .expect("detach the second file");
            drop(connection);
            drop(peer);
            fs::remove_file(&side).expect("remove the second file");
            remove(&dir);
        }

        #[test]
        fn a_refusal_of_the_second_write_ends_its_transaction_unless_its_rollback_is_ignored() {
            const BEGIN_CALL: usize = 3;
            struct Leg {
                name: &'static str,
                opened: &'static str,
                sync_fails: bool,
                rollback: &'static str,
                interrupt: Option<(&'static str, usize)>,
                refused: (&'static str, ErrorClass, i32),
                syncs: usize,
                rollbacks: usize,
                open: bool,
            }
            let (sync_log, empty_log) = ("sync the store's log", "empty the store's log");
            let leg = |name, opened, sync_fails, rollback, interrupt, refused, syncs, rollbacks| {
                let open = matches!(rollback, "ignore" | "deny" | "deny second");
                Leg {
                    name,
                    opened,
                    sync_fails,
                    rollback,
                    interrupt,
                    refused,
                    syncs,
                    rollbacks,
                    open,
                }
            };
            let (io, other, stop) = (ErrorClass::Io, ErrorClass::Other, SQLITE_INTERRUPT);
            let legs = [
                leg("sync", "both", true, "allow", None, (sync_log, io, 5), 1, 1),
                leg(
                    "read",
                    "write",
                    false,
                    "allow",
                    None,
                    (sync_log, io, 9),
                    0,
                    1,
                ),
                leg(
                    "write",
                    "read",
                    false,
                    "allow",
                    None,
                    (sync_log, io, 9),
                    0,
                    1,
                ),
                leg(
                    "interrupt",
                    "both",
                    false,
                    "allow",
                    Some(("rollback", 1)),
                    (empty_log, other, stop),
                    1,
                    2,
                ),
                leg(
                    "ignore",
                    "both",
                    false,
                    "ignore",
                    None,
                    (empty_log, other, 0),
                    1,
                    1,
                ),
                leg(
                    "read-only",
                    "both",
                    false,
                    "allow",
                    None,
                    (empty_log, other, 0),
                    0,
                    1,
                ),
                leg(
                    "sync and interrupt",
                    "both",
                    true,
                    "allow",
                    Some(("rollback", 1)),
                    (sync_log, io, 5),
                    1,
                    2,
                ),
                leg(
                    "interrupt and deny",
                    "both",
                    false,
                    "deny second",
                    Some(("rollback", 1)),
                    (empty_log, other, stop),
                    1,
                    2,
                ),
                leg(
                    "sync and deny",
                    "both",
                    true,
                    "deny",
                    None,
                    (sync_log, io, 5),
                    1,
                    2,
                ),
                leg(
                    "begin",
                    "both",
                    false,
                    "allow",
                    Some(("begin", BEGIN_CALL)),
                    (empty_log, other, stop),
                    0,
                    1,
                ),
            ];
            for leg in legs {
                let name = leg.name;
                let dir = logged_store("second-write-ends");
                let log = dir.join(format!("{FILE_NAME}-wal"));
                let main = dir.join(FILE_NAME);
                let found = fs::symlink_metadata(&main).expect("read the store file's entry");
                let share = crate::Share::take(&found);
                let mut connection = if name == "read-only" {
                    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
                    Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open to read")
                } else {
                    connect(&dir)
                };
                let first: i64 = connection
                    .query_row("SELECT count(*) FROM main.record", [], |row| row.get(0))
                    .expect("the connection's first read");
                assert_eq!(first, 2, "the log's commit reads; {name}");
                if name == "read-only" {
                    let sql = "SELECT count(*) FROM temp.sqlite_master";
                    let temp: i64 = connection
                        .query_row(sql, [], |row| row.get(0))
                        .expect("temp");
                    connection
                        .execute_batch("BEGIN IMMEDIATE")
                        .expect("a control transaction");
                    let states = (
                        connection.transaction_state(None::<&str>),
                        connection.transaction_state(Some("main")),
                    );
                    connection
                        .execute_batch("ROLLBACK")
                        .expect("end the control transaction");
                    let (write, read) = (
                        rusqlite::TransactionState::Write,
                        rusqlite::TransactionState::Read,
                    );
                    assert_eq!(
                        (temp, states),
                        (0, (Ok(write), Ok(read))),
                        "temp writes while main reads"
                    );
                }
                let (left, compiled) =
                    (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
                let (arm, counted, rollback, interrupt) = (
                    Arc::clone(&left),
                    Arc::clone(&compiled),
                    leg.rollback,
                    leg.interrupt,
                );
                let hook = move |context: AuthContext<'_>| {
                    let at = match context.action {
                        AuthAction::Transaction {
                            operation: TransactionOperation::Rollback,
                        } => "rollback",
                        AuthAction::Transaction {
                            operation: TransactionOperation::Begin,
                        } => "begin",
                        _ => return Authorization::Allow,
                    };
                    let nth = if at == "rollback" {
                        counted.fetch_add(1, Ordering::SeqCst) + 1
                    } else {
                        1
                    };
                    if let Some((on, calls)) = interrupt
                        && on == at
                        && nth == 1
                    {
                        arm.store(calls, Ordering::SeqCst);
                    }
                    match (at, rollback) {
                        ("rollback", "ignore") => Authorization::Ignore,
                        ("rollback", "deny") => Authorization::Deny,
                        ("rollback", "deny second") if nth == 2 => Authorization::Deny,
                        _ => Authorization::Allow,
                    }
                };
                connection
                    .authorizer(Some(hook))
                    .expect("install the authorizer");
                let fire = Arc::clone(&left);
                let handler = move || {
                    let calls = fire.load(Ordering::SeqCst);
                    fire.store(calls.saturating_sub(1), Ordering::SeqCst);
                    calls == 1
                };
                connection
                    .progress_handler(1, Some(handler))
                    .expect("install the progress handler");
                let (rolled, count) =
                    (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
                let hooked = Arc::clone(&rolled);
                connection
                    .rollback_hook(Some(move || {
                        hooked.fetch_add(1, Ordering::SeqCst);
                    }))
                    .expect("install the rollback hook");
                let file = match leg.opened {
                    "read" => File::open(&log),
                    "write" => File::options().write(true).open(&log),
                    _ => File::options().read(true).write(true).open(&log),
                };
                let file = file.expect("open the log");
                let sync = |handle: &File| {
                    count.fetch_add(1, Ordering::SeqCst);
                    if leg.sync_fails {
                        Err(std::io::Error::from_raw_os_error(5))
                    } else {
                        handle.sync_all()
                    }
                };
                let before = bytes(&dir);
                let answer = crate::rewrite(&connection, crate::tests::at(&main), &file, &sync);
                let open = !connection.is_autocommit();
                let found = (
                    count.load(Ordering::SeqCst),
                    compiled.load(Ordering::SeqCst),
                    rolled.load(Ordering::SeqCst),
                );
                connection
                    .rollback_hook(None::<fn()>)
                    .expect("remove the rollback hook");
                connection
                    .progress_handler(0, None::<fn() -> bool>)
                    .expect("remove the progress handler");
                connection
                    .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
                    .expect("remove the authorizer");
                let peer = zero(&dir);
                let locked = peer.execute_batch("BEGIN IMMEDIATE; ROLLBACK").is_err();
                let after = bytes(&dir);
                if open {
                    connection
                        .execute_batch("ROLLBACK")
                        .expect("end the transaction");
                }
                drop((peer, connection));
                drop(share);
                let (step, class, code) = leg.refused;
                let refused = OpenError::Failed { step, class, code };
                assert_eq!(answer, Err(refused), "the refusal; {name}");
                let hooked = usize::from(!leg.open);
                assert_eq!(
                    found,
                    (leg.syncs, leg.rollbacks, hooked),
                    "the log's syncs, the ROLLBACK statements and the rollback hook's calls in the call; {name}"
                );
                assert_eq!(
                    (open, locked),
                    (leg.open, leg.open),
                    "a transaction and the write lock stay held; {name}"
                );
                assert_eq!(
                    after, before,
                    "the file and the log keep their bytes; {name}"
                );
                remove(&dir);
            }
        }

        #[test]
        fn an_adopted_connection_s_rollback_hook_runs_once_for_the_second_write() {
            for filled in [true, false] {
                let dir = if filled {
                    logged_store("second-write-hooks")
                } else {
                    closed_store("second-write-hooks-closed")
                };
                let mut connection = connect(&dir);
                let (rolled, committed) =
                    (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
                let (rolls, commits) = (Arc::clone(&rolled), Arc::clone(&committed));
                connection
                    .rollback_hook(Some(move || {
                        rolls.fetch_add(1, Ordering::SeqCst);
                    }))
                    .expect("install the rollback hook");
                connection
                    .commit_hook(Some(move || {
                        commits.fetch_add(1, Ordering::SeqCst);
                        false
                    }))
                    .expect("install the commit hook");
                let store = SqliteStore::from_connection(connection, clock()).expect("the call");
                let calls = (
                    rolled.load(Ordering::SeqCst),
                    committed.load(Ordering::SeqCst),
                );
                assert_eq!(
                    calls,
                    (usize::from(filled), 0),
                    "the rollback and commit hooks' calls; the log holds bytes: {filled}"
                );
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn a_peer_that_empties_the_log_between_the_reading_and_the_lock_leaves_no_byte_to_write() {
            let dir = logged_store("second-write-emptied");
            let mut connection = connect(&dir);
            let (answered, path, mut read) = (Arc::new(Mutex::new(None)), dir.clone(), false);
            let seen = Arc::clone(&answered);
            let hook = move |context: AuthContext<'_>| {
                match context.action {
                    AuthAction::Pragma {
                        pragma_name: "journal_mode",
                        ..
                    } => read = true,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin,
                    } if read => {
                        read = false;
                        let peer = connect(&path);
                        let sql = "PRAGMA main.wal_checkpoint(TRUNCATE)";
                        let row = peer.query_row(sql, [], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, i64>(1)?,
                                row.get::<_, i64>(2)?,
                            ))
                        });
                        *seen.lock().expect("the peer's row") = Some(row);
                    }
                    _ => {}
                }
                Authorization::Allow
            };
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let calls = std::cell::RefCell::new(Vec::new());
            let log = dir.join(format!("{FILE_NAME}-wal"));
            let sync = |handle: &File| {
                let found = handle.metadata()?;
                let same = |path: &Path| {
                    fs::metadata(path)
                        .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()))
                };
                let entry = if same(&log) {
                    format!("the log at {}", found.len())
                } else if same(&dir) {
                    "the directory".to_owned()
                } else {
                    "another file".to_owned()
                };
                calls.borrow_mut().push(entry);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let store = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
            let row = answered.lock().expect("the peer's row").take();
            assert_eq!(
                row,
                Some(Ok((0, 0, 0))),
                "the peer emptied the log ahead of the lock"
            );
            let store = store.expect("the call");
            assert_eq!(
                calls.into_inner(),
                ["the log at 0", "the directory"],
                "the pass's sync of the emptied log, then the directory"
            );
            assert_eq!(len(&dir), Some(0), "the log stands empty");
            assert!(holds(&store, 2), "record 2 reads");
            drop(store);
            remove(&dir);
        }

        const COMPARE: &str = "compare the log with the engine's index";

        fn fixed() -> std::time::SystemTime {
            UNIX_EPOCH + Duration::from_secs(1_000_000_000)
        }

        fn shm(dir: &Path) -> PathBuf {
            dir.join(format!("{FILE_NAME}-shm"))
        }

        fn writer(dir: &Path) -> SqliteStore {
            let writer = connect(dir);
            writer
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            SqliteStore::from_connection(writer, clock()).expect("the writer")
        }

        fn two_commits(name: &str) -> (PathBuf, Vec<u8>) {
            let dir = closed_store(name);
            let writer = writer(&dir);
            writer.commit(put(2)).expect("commit record 2");
            let first = read_log(&dir, u64::MAX);
            writer.commit(put(3)).expect("commit record 3");
            drop(writer);
            (dir, first)
        }

        fn device_copy(earlier: &[u8], live: &[u8]) -> Vec<u8> {
            let mut copy = earlier.to_vec();
            copy.resize(live.len(), 0);
            copy
        }

        fn write_over(dir: &Path, bytes: &[u8]) {
            let file = File::options().write(true).open(log(dir));
            let file = file.expect("open the log");
            file.write_all_at(bytes, 0)
                .expect("write the device's copy over the log");
            file.set_modified(fixed()).expect("set the log's time");
        }

        struct Stopped {
            answer: Result<SqliteStore, OpenError>,
            syncs: Vec<String>,
            checkpoints: usize,
            left: Option<Vec<u8>>,
        }

        fn stopped(dir: &Path, act: impl FnOnce() + Send + 'static) -> Stopped {
            File::options()
                .write(true)
                .open(log(dir))
                .and_then(|file| file.set_modified(fixed()))
                .expect("set the log's time");
            let (left, behind) = (Arc::new(Mutex::new(None)), Arc::new(AtomicUsize::new(0)));
            let (kept, counted, path) = (Arc::clone(&left), Arc::clone(&behind), dir.to_owned());
            let (mut marked, mut act, mut stop) = (false, Some(act), false);
            let hook = move |context: AuthContext<'_>| {
                match context.action {
                    AuthAction::Pragma {
                        pragma_name: "journal_mode",
                        ..
                    } => marked = true,
                    AuthAction::Pragma {
                        pragma_name: "wal_checkpoint",
                        ..
                    } if stop => {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin,
                    } if marked && !stop => {
                        stop = true;
                        if let Some(act) = act.take() {
                            act();
                        }
                        *kept.lock().expect("the log") = Some(read_log(&path, u64::MAX));
                    }
                    _ => {}
                }
                Authorization::Allow
            };
            let mut connection = connect(dir);
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let (log, syncs) = (log(dir), std::cell::RefCell::new(Vec::new()));
            let sync = |handle: &File| {
                let found = handle.metadata()?;
                let same = |path: &Path| {
                    fs::metadata(path)
                        .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()))
                };
                let entry = if same(&log) {
                    let moved = found.modified()? != fixed();
                    format!("the log at {}, moved: {moved}", found.len())
                } else if same(dir) {
                    "the directory".to_owned()
                } else {
                    "another file".to_owned()
                };
                syncs.borrow_mut().push(entry);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let answer = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
            let left = left.lock().expect("the log").take();
            let checkpoints = behind.load(Ordering::SeqCst);
            let syncs = syncs.into_inner();
            Stopped {
                answer,
                syncs,
                checkpoints,
                left,
            }
        }

        #[track_caller]
        fn refused(dir: &Path, call: Stopped, main: &[u8]) {
            let answer = call.answer.map(drop);
            let (step, class, code) = (COMPARE, ErrorClass::Other, 0);
            let expected = Err(OpenError::Failed { step, class, code });
            assert_eq!(answer, expected, "the call's answer");
            assert_eq!(call.syncs, Vec::<String>::new(), "no sync");
            assert_eq!(
                call.checkpoints, 0,
                "no checkpoint statement behind the stop"
            );
            let file = read_live(&dir.join(FILE_NAME));
            assert_eq!(file, main, "the store file keeps its bytes");
            let log = Some(read_log(dir, u64::MAX));
            assert_eq!(
                log, call.left,
                "the log holds what the case left at the stop"
            );
        }

        #[track_caller]
        fn whole(store: &SqliteStore, record: Record) {
            let read = store.get(&record.key()).map_err(|error| error.kind());
            assert_eq!(
                read,
                Ok(Some(Versioned::new(record, 1))),
                "a record reads whole"
            );
        }

        #[track_caller]
        fn absent(store: &SqliteStore, record: &Record) {
            let read = store.get(&record.key()).map_err(|error| error.kind());
            assert_eq!(read, Ok(None), "a record reads absent");
        }

        #[track_caller]
        fn sound(store: &SqliteStore) {
            let sql = "PRAGMA main.integrity_check";
            let read = live(&store.raw()).query_row(sql, [], |row| row.get::<_, String>(0));
            assert_eq!(
                read.ok().as_deref(),
                Some("ok"),
                "the engine's integrity check"
            );
        }

        #[test]
        fn a_drop_ahead_of_the_step_s_read_is_refused_and_the_same_stop_with_no_drop_passes() {
            for dropped in [false, true] {
                let (dir, first) = two_commits("dropped-ahead");
                let live = read_log(&dir, u64::MAX);
                let lengths = (first.len(), live.len());
                assert_eq!(
                    lengths,
                    (8_272, 16_512),
                    "four admitted frames; dropped: {dropped}"
                );
                let main = read_live(&dir.join(FILE_NAME));
                let (at, copy) = (dir.clone(), device_copy(&first, &live));
                let call = stopped(&dir, move || {
                    if dropped {
                        write_over(&at, &copy);
                    }
                });
                if dropped {
                    refused(&dir, call, &main);
                    let store = SqliteStore::open(&dir, clock()).expect("the later open");
                    sound(&store);
                    whole(&store, subject(1));
                    whole(&store, subject(2));
                    absent(&store, &subject(3));
                    drop(store);
                } else {
                    let syncs = [
                        "the log at 16512, moved: true",
                        "the log at 0, moved: true",
                        "the directory",
                    ];
                    assert_eq!(call.syncs, syncs, "the control's syncs");
                    assert_eq!(
                        call.checkpoints, 1,
                        "the control's one checkpoint statement"
                    );
                    let store = call.answer.expect("the control's call");
                    for draw in 1..=3 {
                        whole(&store, subject(draw));
                    }
                    drop(store);
                }
                remove(&dir);
            }
        }

        #[test]
        fn a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read() {
            let dir = closed_store("dropped-behind");
            let writer = writer(&dir);
            for draw in 2..=5 {
                writer.commit(one(draw)).expect("commit a large record");
            }
            let earlier = read_log(&dir, u64::MAX);
            writer.commit(one(6)).expect("commit the last large record");
            drop(writer);
            let live = read_log(&dir, u64::MAX);
            assert_eq!(live.len(), 3_934_632, "the log holds 955 frames");
            let piece = 32 + crate::PIECE / 4_120 * 4_120;
            assert!(
                earlier.len() > piece && live.starts_with(&earlier),
                "the copy reaches behind the first piece"
            );
            let main = read_live(&dir.join(FILE_NAME));
            let (at, copy) = (dir.clone(), device_copy(&earlier, &live));
            let stop = Arc::new(Mutex::new(None));
            let count = Arc::clone(&stop);
            let call = stopped(&dir, move || {
                write_over(&at, &copy);
                *count.lock().expect("the count") = Some(written_by_this_thread());
            });
            let ended = written_by_this_thread();
            let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
            refused(&dir, call, &main);
            let moved = time.ok().map(|time| time != fixed());
            assert_eq!(moved, Some(true), "the log's time moved");
            let started = stop.lock().expect("the count").take();
            match started.expect("the stop ran").zip(ended) {
                Some((started, ended)) => assert_eq!(
                    ended.checked_sub(started),
                    Some(3_934_632),
                    "the step wrote back the admitted range"
                ),
                None => assert!(no_proc_io(), "a reading of the bytes written failed"),
            }
            let store = SqliteStore::open(&dir, clock()).expect("the later open");
            sound(&store);
            whole(&store, subject(1));
            for draw in 2..=5 {
                whole(&store, large(draw));
            }
            absent(&store, &large(6));
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_drop_beside_a_peer_that_keeps_the_index_is_refused_until_the_peer_ends() {
            for dropped in [false, true] {
                let (dir, first) = two_commits("dropped-beside-a-peer");
                let logged = read_log(&dir, u64::MAX);
                let found = fs::symlink_metadata(dir.join(FILE_NAME)).expect("read the store file");
                let kept = crate::Share::take(&found);
                let peer = connect(&dir);
                peer.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                    .expect("hold the peer's close checkpoint");
                let sql = "SELECT count(*) FROM main.record";
                let count: i64 = peer.query_row(sql, [], |row| row.get(0)).expect("a read");
                assert_eq!(count, 3, "the peer reads both commits; dropped: {dropped}");
                let main = read_live(&dir.join(FILE_NAME));
                let (at, copy) = (dir.clone(), device_copy(&first, &logged));
                let call = stopped(&dir, move || {
                    if dropped {
                        write_over(&at, &copy);
                    }
                });
                if dropped {
                    let left = call.left.clone();
                    refused(&dir, call, &main);
                    #[cfg(target_os = "linux")]
                    assert_eq!(
                        shared_byte(&dir),
                        1,
                        "the peer keeps its lock behind the refusal"
                    );
                    let again = SqliteStore::open(&dir, clock()).map(drop);
                    let refusal = Err(OpenError::Failed {
                        step: COMPARE,
                        class: ErrorClass::Other,
                        code: 0,
                    });
                    assert_eq!(again, refusal, "a further open while the peer stands");
                    let (file, log) = bytes(&dir);
                    let after = (file, Some(log));
                    assert_eq!(after, (main, left), "the further open copies nothing");
                    #[cfg(target_os = "linux")]
                    assert_eq!(
                        shared_byte(&dir),
                        1,
                        "the peer keeps its lock behind the open"
                    );
                    drop((peer, kept));
                    let store = SqliteStore::open(&dir, clock()).expect("the open behind the peer");
                    sound(&store);
                    whole(&store, subject(1));
                    whole(&store, subject(2));
                    absent(&store, &subject(3));
                    drop(store);
                } else {
                    let store = call.answer.expect("the control's call");
                    let syncs = [
                        "the log at 16512, moved: true",
                        "the log at 0, moved: true",
                        "the directory",
                    ];
                    assert_eq!(call.syncs, syncs, "the control's syncs beside the peer");
                    assert_eq!(
                        call.checkpoints, 1,
                        "the control's one checkpoint statement"
                    );
                    for draw in 1..=3 {
                        whole(&store, subject(draw));
                    }
                    drop((store, peer, kept));
                }
                remove(&dir);
            }
        }

        #[test]
        fn a_refused_commit_s_frames_in_the_place_of_a_later_commit_s_are_refused() {
            let dir = closed_store("refused-commit-frames");
            let writer = writer(&dir);
            writer.commit(put(2)).expect("commit record 2");
            let batch = Transaction::new()
                .put(large(4), Expect::Absent)
                .put(large(5), Expect::Absent)
                .put(large(6), Expect::Absent)
                .put(large(7), Expect::Version(1));
            let conflict = Err(CommitError::Conflict(large(7).key()));
            assert_eq!(
                writer.commit(batch),
                conflict,
                "the batch's last put conflicts"
            );
            let spilled = read_log(&dir, u64::MAX);
            writer.commit(put(3)).expect("commit record 3");
            drop(writer);
            let logged = read_log(&dir, u64::MAX);
            let place = |at: usize| 32 + at * 4_120..32 + (at + 1) * 4_120;
            let guard = spilled.len() >= place(3).end
                && [2, 3].into_iter().all(|at| {
                    spilled[place(at)] != logged[place(at)]
                        && spilled[place(at)].iter().any(|&byte| byte != 0)
                });
            assert!(
                guard,
                "a spilled frame stands at each of record 3's two places"
            );
            let frame = |at: usize| &spilled[place(at)];
            let big = spilled[3] & 1 == 1;
            let mut sum = crate::checksum([0, 0], &spilled[..24], big);
            let mut chained = true;
            for at in 0..4 {
                sum = crate::checksum(
                    crate::checksum(sum, &frame(at)[..8], big),
                    &frame(at)[24..],
                    big,
                );
                let stored = [sum[0].to_be_bytes(), sum[1].to_be_bytes()].concat();
                let own = frame(at)[8..16] == spilled[16..24] && frame(at)[16..24] == stored[..];
                chained &= at < 2 || own;
            }
            assert!(
                chained,
                "each spilled frame holds the log's salts and its own chain"
            );
            let main = read_live(&dir.join(FILE_NAME));
            let (at, copy) = (dir.clone(), device_copy(&spilled, &logged));
            let call = stopped(&dir, move || write_over(&at, &copy));
            refused(&dir, call, &main);
            let store = SqliteStore::open(&dir, clock()).expect("the later open");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            absent(&store, &subject(3));
            let sql = "SELECT count(*) FROM main.record";
            let count = live(&store.raw()).query_row(sql, [], |row| row.get::<_, i64>(0));
            assert_eq!(count, Ok(2), "the count of records");
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_log_header_of_other_salts_whose_checksum_holds_is_refused_with_no_byte_written() {
            const LESS: u32 = u32::MAX;
            for (leg, moves, kept) in [
                ("both salts", [0, 1, LESS, LESS], (false, false)),
                ("the first salt alone", [LESS, 1, 1, 0], (false, true)),
                ("the second salt alone", [1, LESS - 1, 0, 1], (true, false)),
            ] {
                let dir = logged_store("other-salts");
                let main = read_live(&dir.join(FILE_NAME));
                let old = read_log(&dir, 32);
                let big = old[3] & 1 == 1;
                let word = |at: usize| {
                    let word = old.as_chunks::<4>().0[at / 4];
                    if big {
                        u32::from_be_bytes(word)
                    } else {
                        u32::from_le_bytes(word)
                    }
                };
                let bytes = |value: u32| {
                    if big {
                        value.to_be_bytes()
                    } else {
                        value.to_le_bytes()
                    }
                };
                let mut header = old.clone();
                for (at, by) in [8, 12, 16, 20].into_iter().zip(moves) {
                    header[at..at + 4].copy_from_slice(&bytes(word(at).wrapping_add(by)));
                }
                let sum = |bytes: &[u8]| crate::checksum([0, 0], &bytes[..24], big);
                assert_eq!(
                    sum(&header),
                    sum(&old),
                    "the sum over the first 24 bytes stands; {leg}"
                );
                let same = (header[16..20] == old[16..20], header[20..24] == old[20..24]);
                assert_eq!(same, kept, "the salts that differ; {leg}");
                let at = dir.clone();
                let call = stopped(&dir, move || write_over(&at, &header));
                let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
                refused(&dir, call, &main);
                assert_eq!(
                    time.ok(),
                    Some(fixed()),
                    "the log's time has not moved; {leg}"
                );
                remove(&dir);
            }
        }

        #[test]
        fn beside_a_log_that_a_peer_emptied_behind_the_gate_the_step_takes_no_write_lock() {
            let dir = logged_store("emptied-ahead-of-the-step");
            let (seen, begun) = (Arc::new(Mutex::new(None)), Arc::new(AtomicUsize::new(0)));
            let (slot, counted, path) = (Arc::clone(&seen), Arc::clone(&begun), dir.clone());
            let (mut emptied, mut marked) = (false, false);
            let hook = move |context: AuthContext<'_>| {
                match context.action {
                    AuthAction::Pragma {
                        pragma_name: "read_uncommitted",
                        ..
                    } if !emptied => {
                        emptied = true;
                        let peer = connect(&path);
                        let sql = "PRAGMA wal_checkpoint(TRUNCATE)";
                        let row = peer.query_row(sql, [], |row| row.get::<_, i64>(0));
                        *slot.lock().expect("the slot") = Some((row.ok(), len(&path)));
                    }
                    AuthAction::Pragma {
                        pragma_name: "journal_mode",
                        ..
                    } => marked = true,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin,
                    } if marked => {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                    _ => {}
                }
                Authorization::Allow
            };
            let mut connection = connect(&dir);
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let store = SqliteStore::from_connection(connection, clock()).expect("the call");
            let emptied = seen.lock().expect("the slot").take();
            assert_eq!(
                emptied,
                Some((Some(0), Some(0))),
                "the peer emptied the log behind the gate"
            );
            let begun = begun.load(Ordering::SeqCst);
            assert_eq!(begun, 0, "no BEGIN stands behind the call's checks");
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            remove(&dir);
        }

        #[test]
        fn an_index_whose_name_is_gone_at_the_step_is_refused() {
            let dir = logged_store("index-gone");
            let main = read_live(&dir.join(FILE_NAME));
            let at = dir.clone();
            let call = stopped(&dir, move || {
                fs::remove_file(shm(&at)).expect("remove the index's name");
            });
            let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
            refused(&dir, call, &main);
            assert_eq!(time.ok(), Some(fixed()), "the log's time has not moved");
            let store = SqliteStore::open(&dir, clock()).expect("the later open");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_commit_that_lands_at_the_stop_is_synced_and_read_under_the_lock() {
            const MARK: i64 = 9_000_000_000_000;
            let (dir, _) = two_commits("commit-at-the-stop");
            let at = dir.clone();
            let call = stopped(&dir, move || {
                let peer = connect(&at);
                peer.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                    .expect("hold the peer's close checkpoint");
                let sql = "UPDATE main.meta SET clock_mark = ?1 WHERE id = 1";
                peer.execute(sql, [MARK]).expect("the peer commits");
            });
            let syncs = [
                "the log at 20632, moved: true",
                "the log at 0, moved: true",
                "the directory",
            ];
            assert_eq!(
                call.syncs, syncs,
                "the log at its length behind the peer's commit"
            );
            let store = call.answer.expect("the call");
            let mark = Timestamp::from_millis(u64::try_from(MARK).expect("a mark"));
            assert_eq!(store.now(), Ok(mark), "the handle reads the peer's commit");
            for draw in 1..=3 {
                whole(&store, subject(draw));
            }
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_copied_count_above_the_admitted_count_is_refused() {
            let dir = logged_store("copied-count");
            let main = read_live(&dir.join(FILE_NAME));
            let (kept, at) = (Arc::new(Mutex::new(None)), dir.clone());
            let held = Arc::clone(&kept);
            let call = stopped(&dir, move || {
                let index = File::options().read(true).write(true).open(shm(&at));
                let index = index.expect("open the index");
                let mut word = [0; 4];
                index
                    .read_exact_at(&mut word, 16)
                    .expect("read the admitted count");
                let copied = u32::from_ne_bytes(word) + 1;
                index
                    .write_all_at(&copied.to_ne_bytes(), 96)
                    .expect("write the copied count");
                *held.lock().expect("the index") = Some(index);
            });
            let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
            refused(&dir, call, &main);
            assert_eq!(time.ok(), Some(fixed()), "the log's time has not moved");
            drop(kept.lock().expect("the index").take());
            let store = SqliteStore::open(&dir, clock()).expect("the later open");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_log_cut_inside_its_last_admitted_frame_is_refused_with_no_byte_written() {
            for cut in [8_172, 0] {
                let dir = logged_store("cut-log");
                assert_eq!(len(&dir), Some(8_272), "the log holds two frames");
                let main = read_live(&dir.join(FILE_NAME));
                let at = dir.clone();
                let call = stopped(&dir, move || {
                    let file = File::options().write(true).open(log(&at));
                    let file = file.expect("open the log");
                    file.set_len(cut).expect("cut the admitted log");
                    file.set_modified(fixed()).expect("set the log's time");
                });
                let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
                refused(&dir, call, &main);
                assert_eq!(time.ok(), Some(fixed()), "the log's time has not moved");
                assert_eq!(len(&dir), Some(cut), "the log holds what the cut left");
                remove(&dir);
            }
        }

        #[test]
        fn an_index_that_admits_no_frame_under_other_salts_beside_its_holder_passes() {
            let dir = logged_store("count-of-zero");
            let old = read_log(&dir, u64::MAX);
            let index = File::open(shm(&dir)).expect("open the index");
            let found = fs::symlink_metadata(dir.join(FILE_NAME)).expect("read the store file");
            let kept = crate::Share::take(&found);
            let holder = connect(&dir);
            let sql = "PRAGMA main.wal_checkpoint(TRUNCATE)";
            let row = holder.query_row(sql, [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            });
            assert_eq!(row, Ok((0, 0)), "the holder's checkpoint empties the log");
            let file = File::options().write(true).open(log(&dir));
            let file = file.expect("open the log");
            file.write_all_at(&old, 0)
                .expect("write the log's old bytes back");
            let mut header = [0; 48];
            index
                .read_exact_at(&mut header, 0)
                .expect("read the index header");
            let count = u32::from_ne_bytes(header.as_chunks::<4>().0[4]);
            let state = (count, header[32..40] == old[16..24], old.len() > 32);
            assert_eq!(
                state,
                (0, false, true),
                "no admitted frame, other salts, a long log"
            );
            let call = stopped(&dir, || {});
            let syncs = ["the log at 0, moved: true", "the directory"];
            assert_eq!(
                call.syncs, syncs,
                "the emptied log alone, then the directory"
            );
            let store = call.answer.expect("the call");
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop((store, holder, file, index, kept));
            remove(&dir);
        }

        #[test]
        fn a_log_header_that_fails_its_own_checksum_is_refused_with_no_byte_written_and_opens_whole_behind_it()
         {
            for (leg, byte, ahead) in [
                ("byte 24 at the stop", 24, false),
                ("byte 31 at the stop", 31, false),
                ("byte 24 ahead of the call", 24, true),
            ] {
                let dir = logged_store("header-sum");
                let main = read_live(&dir.join(FILE_NAME));
                let old = read_log(&dir, 32);
                let mut changed = old.clone();
                changed[byte] ^= 1;
                let call = if ahead {
                    write_over(&dir, &changed);
                    stopped(&dir, || {})
                } else {
                    let at = dir.clone();
                    stopped(&dir, move || write_over(&at, &changed))
                };
                let time = fs::metadata(log(&dir)).and_then(|found| found.modified());
                refused(&dir, call, &main);
                assert_eq!(
                    time.ok(),
                    Some(fixed()),
                    "the log's time has not moved; {leg}"
                );
                write_over(&dir, &old);
                let store = SqliteStore::open(&dir, clock()).expect("the later open");
                sound(&store);
                whole(&store, subject(1));
                whole(&store, subject(2));
                drop(store);
                remove(&dir);
            }
        }

        /// The main file holds record 1 and `level`, and the log holds the commit of record 2 alone.
        fn logged_at(level: i64) -> PathBuf {
            let dir = closed_store("raise-beside-a-log");
            let set = connect(&dir).execute("UPDATE meta SET form_level = ?1", [level]);
            assert_eq!(set, Ok(1), "the meta row takes level {level}");
            let writer = SqliteStore::open_as_found(&dir, clock()).expect("the writer");
            live(&writer.raw())
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            writer.commit(put(2)).expect("commit record 2");
            drop(writer);
            assert_eq!(len(&dir), Some(8_272), "the log holds two frames");
            dir
        }

        /// The reader's close keeps the log.
        fn stored_level(dir: &Path) -> i64 {
            let reader = connect(dir);
            reader
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            let read = reader.query_row("SELECT form_level FROM meta", [], |row| row.get(0));
            read.expect("read the form level")
        }

        #[track_caller]
        fn a_changed_log_header_keeps_the_store_at(level: i64) {
            let dir = logged_at(level);
            let main = read_live(&dir.join(FILE_NAME));
            let old = read_log(&dir, 32);
            let mut changed = old.clone();
            changed[27] ^= 0xff;
            write_over(&dir, &changed);
            let before = bytes(&dir);
            refused(&dir, stopped(&dir, || {}), &main);
            assert_eq!(bytes(&dir), before, "the adoption keeps both files");
            let refusal = Err(OpenError::Failed {
                step: COMPARE,
                class: ErrorClass::Other,
                code: 0,
            });
            type Open = fn(&Path, crate::HostClock) -> Result<SqliteStore, OpenError>;
            let calls: [(&str, Open); 2] = [
                ("open", SqliteStore::open),
                ("open_as_found", SqliteStore::open_as_found),
            ];
            for (call, open) in calls {
                assert_eq!(open(&dir, clock()).map(drop), refusal, "{call}");
                assert_eq!(bytes(&dir), before, "{call} keeps both files");
            }
            assert_eq!(stored_level(&dir), level, "the meta row's level");
            write_over(&dir, &old);
            let store = SqliteStore::open(&dir, clock()).expect("the open behind the old header");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            assert_eq!(stored_level(&dir), 3, "the later open raises the store");
            remove(&dir);
        }

        #[test]
        fn a_changed_log_header_refuses_the_raise_from_level_2_as_it_does_an_open_at_level_3() {
            a_changed_log_header_keeps_the_store_at(3);
            a_changed_log_header_keeps_the_store_at(2);
        }

        #[test]
        fn a_changed_log_header_refuses_the_raise_from_level_1() {
            a_changed_log_header_keeps_the_store_at(1);
        }

        #[test]
        fn a_sound_log_is_compared_and_emptied_ahead_of_the_raise_from_level_2_and_each_record_reads()
         {
            let dir = logged_at(2);
            let call = stopped(&dir, || {});
            let syncs = [
                "the log at 8272, moved: true",
                "the log at 0, moved: true",
                "the log at 4152, moved: true",
                "the log at 0, moved: true",
                "the directory",
            ];
            assert_eq!(
                call.syncs, syncs,
                "record 2's two frames, then the raise's one frame, each compared and emptied"
            );
            assert_eq!(call.checkpoints, 2, "one checkpoint statement a run");
            let store = call.answer.expect("the raising call");
            assert_eq!(store.form_level(), 3, "the handle's level");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            assert_eq!(stored_level(&dir), 3, "the meta row's level");
            remove(&dir);
        }

        fn synced(dir: &Path, handle: &File) -> std::io::Result<String> {
            let found = handle.metadata()?;
            let same = |path: &Path| {
                fs::metadata(path)
                    .is_ok_and(|at| (at.dev(), at.ino()) == (found.dev(), found.ino()))
            };
            Ok(if same(&log(dir)) {
                format!("the log at {}", found.len())
            } else if same(dir) {
                "the directory".to_owned()
            } else {
                "another file".to_owned()
            })
        }

        #[test]
        fn a_raise_beside_a_log_that_holds_no_byte_takes_one_write_lock_and_syncs_the_log_once() {
            let dir = closed_store("raise-beside-no-byte");
            let set = connect(&dir).execute("UPDATE meta SET form_level = 2", []);
            assert_eq!(set, Ok(1), "the meta row takes level 2");
            assert_eq!(len(&dir), None, "no log stands behind the lowering");
            let begun = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&begun);
            let mut marked = false;
            let hook = move |context: AuthContext<'_>| {
                match context.action {
                    AuthAction::Pragma {
                        pragma_name: "journal_mode",
                        ..
                    } => marked = true,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin,
                    } if marked => {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                    _ => {}
                }
                Authorization::Allow
            };
            let mut connection = connect(&dir);
            connection
                .authorizer(Some(hook))
                .expect("install the authorizer");
            let syncs = std::cell::RefCell::new(Vec::new());
            let sync = |handle: &File| {
                syncs.borrow_mut().push(synced(&dir, handle)?);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let store = SqliteStore::adopt(connection, clock(), layout::STEPS, &open, &sync);
            let store = store.expect("the raising call");
            assert_eq!(
                syncs.into_inner(),
                ["the log at 0", "the directory"],
                "the gate's sync of the empty log, then the directory"
            );
            let begun = begun.load(Ordering::SeqCst);
            assert_eq!(begun, 1, "the raise's BEGIN alone behind the checks");
            assert_eq!(store.form_level(), 3, "the handle's level");
            whole(&store, subject(1));
            drop(store);
            assert_eq!(stored_level(&dir), 3, "the meta row's level");
            remove(&dir);
        }

        #[test]
        fn an_open_as_found_beside_a_log_at_level_2_compares_and_empties_the_log_once() {
            let dir = logged_at(2);
            let syncs = std::cell::RefCell::new(Vec::new());
            let sync = |handle: &File| {
                syncs.borrow_mut().push(synced(&dir, handle)?);
                handle.sync_all()
            };
            let open = |path: &Path| File::open(path);
            let as_found = crate::Older::AsFound;
            let store = SqliteStore::enter_by(&dir, clock(), as_found, &open, &sync);
            let store = store.expect("the open as found");
            assert_eq!(
                syncs.into_inner(),
                ["the log at 8272", "the log at 0", "the directory"],
                "one comparison and one emptying"
            );
            assert_eq!(store.form_level(), 2, "the handle's level");
            whole(&store, subject(1));
            whole(&store, subject(2));
            drop(store);
            assert_eq!(stored_level(&dir), 2, "the meta row's level");
            remove(&dir);
        }

        fn entry(dir: &Path) -> Option<(usize, bool)> {
            let found = fs::symlink_metadata(dir.join(FILE_NAME)).expect("read the store file");
            let key = (found.dev(), found.ino());
            let list = crate::shares();
            let entry = list.get(&key);
            entry.map(|entry| (entry.count, entry.index.is_some()))
        }

        #[cfg(target_os = "linux")]
        fn links(dir: &Path) -> usize {
            use std::os::unix::ffi::OsStrExt;
            let canonical = fs::canonicalize(dir).expect("the store directory's canonical path");
            let index = shm(&canonical);
            let prefix = index.as_os_str().as_bytes();
            let listed = fs::read_dir("/proc/self/fd").expect("read the descriptor table");
            let named = |target: &Path| {
                let target = target.as_os_str().as_bytes().strip_prefix(prefix);
                matches!(target, Some(b"" | b" (deleted)"))
            };
            let targets = listed.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
            targets.filter(|target| named(target)).count()
        }

        #[cfg(target_os = "linux")]
        fn shared_byte(dir: &Path) -> usize {
            let index = fs::metadata(shm(dir)).expect("read the index");
            let mut count = 0;
            for entry in fs::read_dir("/proc/self/fd").expect("list the live descriptors") {
                let entry = entry.expect("read the descriptor entry");
                let found = match fs::metadata(entry.path()) {
                    Ok(found) => found,
                    // Another thread can close an unrelated descriptor during enumeration.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => panic!("read descriptor metadata: {error}"),
                };
                if (found.dev(), found.ino()) == (index.dev(), index.ino()) {
                    let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
                    let table =
                        fs::read_to_string(info).expect("read the index descriptor's locks");
                    count += shared_byte_count(&table, index.dev(), index.ino());
                }
            }
            count
        }

        #[cfg(target_os = "linux")]
        fn shared_byte_count(table: &str, device: u64, inode: u64) -> usize {
            // Linux st_dev packs the low 12 major bits above the low 8 minor bits.
            let major = ((device >> 32) & 0xffff_f000) | ((device >> 8) & 0xfff);
            let minor = ((device >> 12) & 0xffff_ff00) | (device & 0xff);
            let index = format!("{major:02x}:{minor:02x}:{inode}");
            let owner = std::process::id().to_string();
            let held = |line: &&str| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                matches!(
                    fields.as_slice(),
                    ["lock:", _, "POSIX", _, "READ", pid, file, "128", "128"]
                        if *pid == owner && *file == index
                )
            };
            table.lines().filter(held).count()
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn shared_byte_distinguishes_devices_with_the_same_inode() {
            let owner = std::process::id();
            for (device, expected) in [("abc:10042", 1), ("abd:10042", 0), ("abc:42", 0)] {
                let row = format!("lock:\t1: POSIX ADVISORY READ {owner} {device}:37 128 128");
                assert_eq!(shared_byte_count(&row, 0x100a_bc42, 37), expected, "{row}");
            }
        }

        #[test]
        fn the_shared_descriptor_closes_with_the_last_handle_and_behind_a_refusal() {
            let dir = logged_store("shared-descriptor");
            let store = SqliteStore::open(&dir, clock()).expect("the open runs the step");
            assert_eq!(entry(&dir), Some((1, true)), "one share and one descriptor");
            #[cfg(target_os = "linux")]
            assert_eq!(links(&dir), 2, "the engine's descriptor and the crate's");
            drop(store);
            assert_eq!(entry(&dir), None, "no entry behind the handle's drop");
            #[cfg(target_os = "linux")]
            assert_eq!(links(&dir), 0, "no descriptor names the index");
            remove(&dir);

            let (dir, first) = two_commits("shared-descriptor-refused");
            let logged = read_log(&dir, u64::MAX);
            let main = read_live(&dir.join(FILE_NAME));
            let (seen, at) = (Arc::new(Mutex::new(None)), dir.clone());
            let (kept, copy) = (Arc::clone(&seen), device_copy(&first, &logged));
            let call = stopped(&dir, move || {
                *kept.lock().expect("the entry") = Some(entry(&at));
                write_over(&at, &copy);
            });
            refused(&dir, call, &main);
            let found = seen.lock().expect("the entry").take();
            assert_eq!(
                found,
                Some(Some((1, false))),
                "one share and no descriptor at the stop"
            );
            assert_eq!(entry(&dir), None, "no entry behind the refusal");
            #[cfg(target_os = "linux")]
            assert_eq!(
                links(&dir),
                0,
                "no descriptor names the index behind the refusal"
            );
            let outside = fresh("shared-descriptor-second-name");
            fs::create_dir(&outside).expect("make the second name's directory");
            let second = outside.join(FILE_NAME);
            fs::hard_link(dir.join(FILE_NAME), &second).expect("a second name");
            let answer = SqliteStore::from_connection(connect(&dir), clock()).map(drop);
            fs::remove_file(&second).expect("remove the second name");
            assert_eq!(
                answer,
                Err(OpenError::NotRegularFile),
                "a store file of two names"
            );
            assert_eq!(entry(&dir), None, "no entry behind the check's refusal");
            #[cfg(target_os = "linux")]
            assert_eq!(
                links(&dir),
                0,
                "no descriptor names the index behind the check"
            );
            remove(&outside);
            remove(&dir);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_handle_that_ran_no_step_keeps_its_locks_behind_a_second_handle_s_drop() {
            for created in [false, true] {
                let dir = if created {
                    fresh("locks-created")
                } else {
                    closed_store("locks-opened")
                };
                let first = if created {
                    SqliteStore::create(&dir, clock())
                } else {
                    SqliteStore::open(&dir, clock())
                };
                let first = first.expect("the first handle");
                first.commit(put(2)).expect("the first handle commits");
                assert_eq!(
                    shared_byte(&dir),
                    1,
                    "ahead of the second open; created: {created}"
                );
                let second = SqliteStore::open(&dir, clock()).expect("the second open");
                assert_eq!(
                    entry(&dir),
                    Some((2, true)),
                    "two shares; created: {created}"
                );
                drop(second);
                assert_eq!(
                    shared_byte(&dir),
                    1,
                    "behind the second drop; created: {created}"
                );
                first
                    .commit(put(3))
                    .expect("the first handle commits again");
                whole(&first, subject(3));
                drop(first);
                assert_eq!(entry(&dir), None, "no entry; created: {created}");
                assert_eq!(
                    links(&dir),
                    0,
                    "no descriptor names the index; created: {created}"
                );
                remove(&dir);
            }
        }

        const VERSION: u32 = 3_007_000;

        fn index_bytes(init: u8, version: u32, copied: u32) -> Vec<u8> {
            let mut copy = [0; 48];
            copy[..4].copy_from_slice(&version.to_ne_bytes());
            copy[12] = init;
            let sum = crate::checksum([0, 0], &copy[..40], cfg!(target_endian = "big"));
            copy[40..44].copy_from_slice(&sum[0].to_ne_bytes());
            copy[44..48].copy_from_slice(&sum[1].to_ne_bytes());
            [&copy[..], &copy[..], &copied.to_ne_bytes()].concat()
        }

        #[test]
        fn the_comparison_takes_an_index_header_only_where_the_engine_would() {
            let words = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4];
            let big = crate::checksum([0, 0], &words, true);
            assert_eq!(big, [7, 14], "the sum of big-endian words");
            let little = crate::checksum([0, 0], &words, false);
            assert_eq!(
                little,
                [7 << 24, 14 << 24],
                "the sum of little-endian words"
            );
            let dir = fresh("index-header");
            fs::create_dir(&dir).expect("make the store directory");
            let main = dir.join(FILE_NAME);
            File::create(&main).expect("make the store file");
            let mut made = [1; 64];
            made[24..28].fill(0x0c);
            made[28..32].fill(0x14);
            fs::write(log(&dir), made).expect("make the log");
            let file = File::open(log(&dir)).expect("open the log");
            let syncs = std::cell::Cell::new(0);
            let sync = |_: &File| {
                syncs.set(syncs.get() + 1);
                Ok(())
            };
            let (step, class, code) = (COMPARE, ErrorClass::Other, 0);
            let refusal = Err(OpenError::Failed { step, class, code });
            let compare = || crate::compare(crate::tests::at(&main), &file, 4_120, &sync);
            let call = |index: &[u8]| {
                fs::write(shm(&dir), index).expect("write the index");
                compare()
            };
            assert_eq!(call(&index_bytes(1, VERSION, 0)), refusal, "no entry");
            assert_eq!(entry(&dir), None, "the call makes no entry");
            let found = fs::symlink_metadata(&main).expect("read the store file");
            let share = crate::Share::take(&found);
            let answer = call(&index_bytes(1, VERSION, 5));
            assert_eq!(answer, Ok(()), "a count of 0 beside a copied count of 5");
            assert_eq!(syncs.get(), 0, "no sync at a count of 0");
            assert_eq!(entry(&dir), Some((1, true)), "one share and one descriptor");
            assert_eq!(call(&[0; 100]), refusal, "a header of zeros");
            assert_ne!(
                index_bytes(0, VERSION, 0),
                [0; 100],
                "the uninitialized header holds a version"
            );
            assert_eq!(
                call(&index_bytes(0, VERSION, 0)),
                refusal,
                "an uninitialized header"
            );
            let mut sealed = index_bytes(1, VERSION, 0);
            sealed[40] ^= 1;
            sealed[88] ^= 1;
            assert_eq!(
                call(&sealed),
                refusal,
                "two equal copies of another checksum"
            );
            let mut unequal = index_bytes(1, VERSION, 0);
            unequal[68] ^= 1;
            assert_eq!(call(&unequal), refusal, "two copies that differ");
            let version = index_bytes(1, VERSION + 1, 0);
            assert_eq!(call(&version), refusal, "another version, sealed");
            assert_eq!(
                call(&index_bytes(1, VERSION, 0)),
                Ok(()),
                "the held descriptor"
            );
            let other = dir.join(format!("{FILE_NAME}-journal"));
            fs::write(&other, index_bytes(1, VERSION, 0)).expect("write another file");
            fs::rename(&other, shm(&dir)).expect("another file at the index's name");
            assert_eq!(compare(), refusal, "another file at the index's name");
            assert_eq!(
                entry(&dir),
                Some((1, true)),
                "the entry keeps its descriptor"
            );
            fs::remove_file(shm(&dir)).expect("remove the index's name");
            assert_eq!(compare(), refusal, "the index's name gone");
            assert_eq!(
                entry(&dir),
                Some((1, true)),
                "the entry keeps its descriptor behind the name's removal"
            );
            drop(share);
            assert_eq!(entry(&dir), None, "no entry behind the share's drop");
            fs::write(&other, index_bytes(1, VERSION, 0)).expect("write another file");
            std::os::unix::fs::symlink(&other, shm(&dir)).expect("a link at the index's name");
            let share = crate::Share::take(&found);
            assert_eq!(compare(), refusal, "a link at the index's name");
            assert_eq!(
                entry(&dir),
                Some((1, false)),
                "no descriptor behind the link"
            );
            assert_eq!(syncs.get(), 0, "no sync");
            drop(share);
            fs::remove_file(shm(&dir)).expect("remove the link");
            fs::remove_file(&other).expect("remove the other file");
            drop(file);
            remove(&dir);
        }

        #[test]
        fn the_rewrite_reads_the_checksum_order_from_byte_3_of_the_log() {
            let dir = fresh("checksum-order");
            fs::create_dir(&dir).expect("make the directory");
            let path = log(&dir);
            for (leg, first) in [
                ("big-endian", [0, 0, 0, 1]),
                ("little-endian", [1, 0, 0, 0]),
            ] {
                let mut bytes = [0; 64];
                bytes[..4].copy_from_slice(&first);
                bytes[24..32].copy_from_slice(&[0, 0, 0, 5, 0, 0, 0, 8]);
                bytes[32..36].copy_from_slice(&first.map(|byte| byte * 2));
                bytes[40..56].fill(0xff);
                bytes[56..60].copy_from_slice(&first.map(|byte| byte * 3));
                fs::write(&path, bytes).expect("write the log");
                let file = File::options().read(true).write(true).open(&path);
                let file = file.expect("open the log");
                let sum = crate::rewrite_prefix(&file, 64, 32, &[0; 8], &mut Default::default());
                assert_eq!(sum.ok(), Some(Some([41, 64])), "the sum; {leg}");
                let back = fs::read(&path).ok();
                assert_eq!(back, Some(bytes.to_vec()), "the bytes written back; {leg}");
            }
            remove(&dir);
        }

        #[test]
        fn the_rewrite_refuses_other_salts_and_a_header_that_fails_its_checksum_ahead_of_its_write()
        {
            let dir = fresh("rewrite-refusals");
            fs::create_dir(&dir).expect("make the directory");
            let path = log(&dir);
            for (leg, last, salts, answer) in [
                ("a whole header under other salts", 0x14, [2; 8], Ok(None)),
                ("a broken checksum under its salts", 0x15, [1; 8], Ok(None)),
                ("a write of a sound header", 0x14, [1; 8], Err(Some(9))),
            ] {
                let mut bytes = [1; 64];
                bytes[24..28].fill(0x0c);
                bytes[28..31].fill(0x14);
                bytes[31] = last;
                fs::write(&path, bytes).expect("write the log");
                let file = File::open(&path).expect("open the log for reads alone");
                let read = crate::rewrite_prefix(&file, 64, 32, &salts, &mut Default::default());
                assert_eq!(read.map_err(|error| error.raw_os_error()), answer, "{leg}");
            }
            remove(&dir);
        }

        #[test]
        fn at_a_count_of_0_a_changed_log_header_is_refused_a_failed_read_fails_and_a_log_of_31_bytes_passes()
         {
            let dir = fresh("unread-header");
            fs::create_dir(&dir).expect("make the store directory");
            let main = dir.join(FILE_NAME);
            File::create(&main).expect("make the store file");
            let mut made = [1; 64];
            made[24..28].fill(0x0c);
            made[28..32].fill(0x14);
            fs::write(log(&dir), made).expect("make the log");
            fs::write(shm(&dir), index_bytes(1, VERSION, 0)).expect("write the index");
            let found = fs::symlink_metadata(&main).expect("read the store file");
            let share = crate::Share::take(&found);
            let file = File::options().write(true).open(log(&dir));
            let file = file.expect("open the log for writes alone");
            let syncs = std::cell::Cell::new(0);
            let sync = |_: &File| {
                syncs.set(syncs.get() + 1);
                Ok(())
            };
            let (step, class, code) = ("sync the store's log", ErrorClass::Io, 9);
            assert_eq!(
                (
                    crate::compare(crate::tests::at(&main), &file, 4_120, &sync),
                    syncs.get()
                ),
                (Err(OpenError::Failed { step, class, code }), 0),
                "a descriptor opened for writes alone: the system's error, and no sync"
            );
            assert_eq!(
                fs::read(log(&dir)).ok(),
                Some(made.to_vec()),
                "the log keeps its bytes"
            );
            let reads = File::open(log(&dir)).expect("open the log for reads");
            assert_eq!(
                (
                    crate::compare(crate::tests::at(&main), &reads, 4_120, &sync),
                    syncs.get()
                ),
                (Ok(()), 0),
                "a readable descriptor over the whole header: a pass, and no sync"
            );
            let mut zeroed = made;
            zeroed[24..32].fill(0);
            assert_eq!(&zeroed[32..], &made[32..], "the frame bytes stay unchanged");
            let mut changed = made;
            changed[24] ^= 1;
            let refusal = Err(OpenError::Failed {
                step: COMPARE,
                class: ErrorClass::Other,
                code: 0,
            });
            for (leg, header) in [
                ("a stored checksum of zeros", zeroed),
                ("byte 24 changed", changed),
            ] {
                fs::write(log(&dir), header).expect("change the log header");
                assert_eq!(
                    (
                        crate::compare(crate::tests::at(&main), &reads, 4_120, &sync),
                        syncs.get(),
                        fs::read(log(&dir)).ok()
                    ),
                    (refusal.clone(), 0, Some(header.to_vec())),
                    "a readable descriptor over a changed header, {leg}: the refusal, no sync, and the log's bytes \
                     kept"
                );
            }
            let failed = Err(OpenError::Failed { step, class, code });
            for (length, answer) in [(32, failed), (31, Ok(()))] {
                file.set_len(length).expect("cut the log");
                assert_eq!(
                    (
                        crate::compare(crate::tests::at(&main), &file, 4_120, &sync),
                        syncs.get(),
                        fs::read(log(&dir)).ok()
                    ),
                    (answer, 0, Some(changed[..length as usize].to_vec())),
                    "a log of {length} bytes through a descriptor opened for writes alone: the system's error where \
                     the step reads the header, else a pass; no sync, and the log's bytes kept"
                );
            }
            drop((file, reads, share));
            remove(&dir);
        }

        #[test]
        fn a_handle_that_closes_its_connection_behind_an_ignored_rollback_drops_its_share() {
            let dir = logged_store("retired-share");
            let store = SqliteStore::open(&dir, clock()).expect("the open runs the step");
            assert_eq!(entry(&dir), Some((1, true)), "one share and one descriptor");
            let hook = |context: AuthContext<'_>| match context.action {
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => Authorization::Ignore,
                _ => Authorization::Allow,
            };
            {
                let mut inner = store.raw();
                let connection = inner.connection.as_mut().expect("a live connection");
                let begun = connection.execute_batch("BEGIN IMMEDIATE");
                begun.expect("leave a transaction open");
                connection
                    .authorizer(Some(hook))
                    .expect("install the authorizer");
            }
            let answer = store.commit(put(2));
            assert_eq!(answer, Err(CommitError::Unavailable), "the commit");
            assert_eq!(entry(&dir), None, "no entry behind the close");
            #[cfg(target_os = "linux")]
            assert_eq!(links(&dir), 0, "no descriptor names the index");
            let writer = writer(&dir);
            writer.commit(put(3)).expect("commit record 3");
            drop(writer);
            let later = SqliteStore::open(&dir, clock()).expect("a later open beside the log");
            whole(&later, subject(3));
            drop((later, store));
            remove(&dir);
        }

        #[test]
        fn the_last_share_stands_through_its_connection_s_close() {
            use rusqlite::trace::{TraceEvent, TraceEventCodes};

            let (dir, _) = two_commits("share-through-close");
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (kept, at) = (Arc::clone(&seen), dir.clone());
            let trace = move |event: TraceEvent<'_>| {
                if matches!(event, TraceEvent::Close(_)) {
                    kept.lock().expect("the entries").push(entry(&at));
                }
            };
            let mut connection = connect(&dir);
            connection
                .trace_v2(TraceEventCodes::SQLITE_TRACE_CLOSE, Some(trace))
                .expect("install the close trace");
            let store = SqliteStore::from_connection(connection, clock());
            let store = store.expect("the adoption runs the step");
            assert_eq!(entry(&dir), Some((1, true)), "one share and one descriptor");
            drop(store);
            let closing = seen.lock().expect("the entries").clone();
            assert_eq!(
                closing,
                [Some((1, true))],
                "the share and its descriptor through the connection's close"
            );
            assert_eq!(entry(&dir), None, "no entry behind the drop");
            #[cfg(target_os = "linux")]
            assert_eq!(links(&dir), 0, "no descriptor names the index");
            remove(&dir);
        }

        #[test]
        fn the_engine_keeps_its_copied_count_at_byte_96_of_the_index_and_the_step_passes_it() {
            let dir = closed_store("copied-count-of-the-engine");
            let writer = writer(&dir);
            writer.commit(put(2)).expect("commit record 2");
            let found = fs::symlink_metadata(dir.join(FILE_NAME)).expect("read the store file");
            let kept = crate::Share::take(&found);
            let reader = behind_the_end(&dir);
            reader
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the reader's close checkpoint");
            let sql = "PRAGMA main.wal_checkpoint(PASSIVE)";
            let pass = live(&writer.raw()).query_row(sql, [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            });
            assert_eq!(pass, Ok((0, 2)), "a whole pass behind the first commit");
            writer.commit(put(3)).expect("commit record 3");
            let counts = reading(live(&writer.raw()));
            assert_eq!(counts, (0, 4, 2), "two frames copied of four admitted");
            let index = read_live(&shm(&dir));
            let word = |at: usize| i64::from(u32::from_ne_bytes(index.as_chunks::<4>().0[at / 4]));
            assert_eq!(
                (0, word(16), word(96)),
                counts,
                "bytes 16 and 96 of the index hold the reading's two counts"
            );
            reader.execute_batch("COMMIT").expect("end the reader");
            let call = stopped(&dir, || {});
            let syncs = [
                "the log at 16512, moved: true",
                "the log at 0, moved: true",
                "the directory",
            ];
            assert_eq!(call.syncs, syncs, "the syncs beside a copied count of 2");
            assert_eq!(call.checkpoints, 1, "the one checkpoint statement");
            let store = call.answer.expect("the call");
            for draw in 1..=3 {
                whole(&store, subject(draw));
            }
            drop((store, reader, kept, writer));
            remove(&dir);
        }

        #[test]
        fn a_drop_beside_a_log_whose_every_frame_a_pass_copied_is_refused_and_no_drop_passes() {
            for dropped in [false, true] {
                let dir = closed_store("copied-whole");
                let writer = writer(&dir);
                writer.commit(put(2)).expect("commit record 2");
                let sql = "PRAGMA main.wal_checkpoint(PASSIVE)";
                let pass = live(&writer.raw()).query_row(sql, [], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                });
                assert_eq!(pass, Ok((0, 2)), "a whole pass; dropped: {dropped}");
                let counts = reading(live(&writer.raw()));
                assert_eq!(
                    counts,
                    (0, 2, 2),
                    "two frames copied of two admitted; dropped: {dropped}"
                );
                let logged = read_log(&dir, u64::MAX);
                let main = read_live(&dir.join(FILE_NAME));
                let (at, copy) = (dir.clone(), device_copy(&logged[..32], &logged));
                let call = stopped(&dir, move || {
                    if dropped {
                        write_over(&at, &copy);
                    }
                });
                if dropped {
                    refused(&dir, call, &main);
                    drop(writer);
                    let store = SqliteStore::open(&dir, clock()).expect("the later open");
                    sound(&store);
                    whole(&store, subject(1));
                    whole(&store, subject(2));
                    drop(store);
                } else {
                    let syncs = [
                        "the log at 8272, moved: true",
                        "the log at 0, moved: true",
                        "the directory",
                    ];
                    assert_eq!(call.syncs, syncs, "the control's syncs");
                    assert_eq!(
                        call.checkpoints, 1,
                        "the control's one checkpoint statement"
                    );
                    let store = call.answer.expect("the control's call");
                    whole(&store, subject(1));
                    whole(&store, subject(2));
                    drop((store, writer));
                }
                remove(&dir);
            }
        }

        fn report(draw: u128) -> Record {
            let at = Timestamp::from_millis(1_700_000_000_000);
            let id = EventId::mint(at, draw).expect("an id time inside the id range");
            let source = SourceId::new("round-one").expect("a valid source");
            let key = DeliveryKey::new(&format!("report-{draw}")).expect("a valid key");
            let delivery = DeliveryId::new(source, key);
            let kind = EventKind::new("report").expect("a valid label");
            let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
            let (hash, compartment) = (ContentHash::of(b"report"), CompartmentId::of(scope));
            Record::Event(Event::new(id, delivery, kind, hash, scope, compartment, at))
        }

        #[test]
        fn a_committed_batch_that_outgrew_the_cache_passes_beside_its_writer_and_behind_recovery() {
            for recovered in [false, true] {
                let dir = closed_store("spilled-commit");
                let writer = writer(&dir);
                let before = Arc::new(Mutex::new(None));
                let (kept, at) = (Arc::clone(&before), dir.clone());
                let hook = move || {
                    kept.lock()
                        .expect("the log")
                        .get_or_insert_with(|| read_log(&at, u64::MAX));
                    false
                };
                {
                    let mut inner = writer.raw();
                    let connection = inner.connection.as_mut().expect("a live connection");
                    connection
                        .pragma_update(None, "cache_size", 16)
                        .expect("a small cache");
                    connection
                        .commit_hook(Some(hook))
                        .expect("install the commit hook");
                }
                let batch = (4..=7).fold(Transaction::new(), |batch, draw| {
                    let batch = batch.put(large(draw), Expect::Absent);
                    batch.put(report(draw), Expect::Absent)
                });
                writer.commit(batch).expect("the batch commits");
                let spilled = before.lock().expect("the log").take();
                let spilled = spilled.expect("the commit hook ran");
                let logged = read_log(&dir, u64::MAX);
                let count = spilled.len().saturating_sub(32) / 4_120;
                let rewritten = (0..count)
                    .filter(|at| {
                        let place = 32 + at * 4_120..32 + (at + 1) * 4_120;
                        let (old, new) = (&spilled[place.clone()], &logged[place]);
                        old[..4] == new[..4] && old[24..] != new[24..]
                    })
                    .count();
                assert!(
                    rewritten > 0 && spilled.len() < logged.len(),
                    "the commit rewrote a spilled frame at its own offset; recovered: {recovered}"
                );
                let writer = (!recovered).then_some(writer);
                let kept = read_log(&dir, u64::MAX);
                assert_eq!(kept, logged, "the log stands; recovered: {recovered}");
                let call = stopped(&dir, || {});
                let syncs = [
                    format!("the log at {}, moved: true", logged.len()),
                    "the log at 0, moved: true".to_owned(),
                    "the directory".to_owned(),
                ];
                assert_eq!(call.syncs, syncs, "the syncs; recovered: {recovered}");
                assert_eq!(
                    call.checkpoints, 1,
                    "the one checkpoint statement; recovered: {recovered}"
                );
                let store = call.answer.expect("the call");
                whole(&store, subject(1));
                for draw in 4..=7 {
                    whole(&store, large(draw));
                    whole(&store, report(draw));
                }
                drop((store, writer));
                remove(&dir);
            }
        }

        const FAILED_CLOSE: &str = "TOD_STORE_SQLITE_FAILED_CLOSE";
        const FAILED_CLOSE_STARTER: &str = "TOD_STORE_SQLITE_FAILED_CLOSE_STARTER";

        fn failed_close(dir: &Path) {
            let store = SqliteStore::open(dir, clock()).expect("the open runs the step");
            assert_eq!(entry(dir), Some((1, true)), "one share and one descriptor");
            let hook = |context: AuthContext<'_>| match context.action {
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => Authorization::Ignore,
                _ => Authorization::Allow,
            };
            {
                let mut inner = store.raw();
                let connection = inner.connection.as_mut().expect("a live connection");
                let statement = connection.prepare("SELECT 1").expect("prepare a statement");
                std::mem::forget(statement);
                let begun = connection.execute_batch("BEGIN IMMEDIATE");
                begun.expect("leave a transaction open");
                connection
                    .authorizer(Some(hook))
                    .expect("install the authorizer");
            }
            let answer = store.commit(put(3));
            assert_eq!(answer, Err(CommitError::Unavailable), "the commit");
            let closed = store.raw().connection.is_none();
            assert!(closed, "the handle gave its connection to the close");
            assert_eq!(
                entry(dir),
                Some((1, true)),
                "the share and its descriptor behind the failed close"
            );
            #[cfg(target_os = "linux")]
            assert_eq!(
                (links(dir), shared_byte(dir)),
                (2, 1),
                "the engine's descriptor and its lock on the index stand: the close failed"
            );
            drop(store);
            assert_eq!(entry(dir), None, "no entry behind the handle's drop");
        }

        #[test]
        fn a_handle_whose_close_fails_behind_an_ignored_rollback_keeps_its_share() {
            const CASE: &str = "tests::directory_sync::a_handle_runs_every_checkpoint_itself::\
                a_handle_whose_close_fails_behind_an_ignored_rollback_keeps_its_share";
            if let Some(dir) = std::env::var_os(FAILED_CLOSE) {
                let starter = std::env::var(FAILED_CLOSE_STARTER).ok();
                let parent = std::os::unix::process::parent_id().to_string();
                assert_eq!(
                    starter,
                    Some(parent),
                    "{FAILED_CLOSE} is set and this case's parent did not start the run: {FAILED_CLOSE_STARTER} names the process that starts the child"
                );
                return failed_close(Path::new(&dir));
            }
            let dir = logged_store("failed-close");
            let child =
                std::process::Command::new(std::env::current_exe().expect("the test binary"))
                    .args(["--exact", CASE, "--test-threads", "1", "--nocapture"])
                    .env(FAILED_CLOSE, &dir)
                    .env(FAILED_CLOSE_STARTER, std::process::id().to_string())
                    .output()
                    .expect("run the case in a process of its own");
            assert!(
                child.status.success(),
                "the case in its own process: {}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            let ran = String::from_utf8_lossy(&child.stdout).contains("1 passed");
            assert!(ran, "the child ran the case");
            let store = SqliteStore::open(&dir, clock()).expect("an open behind the child");
            sound(&store);
            whole(&store, subject(1));
            whole(&store, subject(2));
            absent(&store, &subject(3));
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_share_across_a_close_that_unlinks_the_index_refuses_each_later_step_until_it_drops() {
            let dir = logged_store("share-across-unlink");
            let store = SqliteStore::open(&dir, clock()).expect("the open runs the step");
            let found = fs::symlink_metadata(dir.join(FILE_NAME)).expect("read the store file");
            let kept = crate::Share::take(&found);
            let first = fs::metadata(shm(&dir)).expect("read the index").ino();
            drop(store);
            let gone = fs::symlink_metadata(shm(&dir)).map(drop);
            let gone = gone.map_err(|error| error.kind());
            assert_eq!(
                gone,
                Err(std::io::ErrorKind::NotFound),
                "the close unlinked the index"
            );
            assert_eq!(
                entry(&dir),
                Some((1, true)),
                "the share keeps the descriptor"
            );
            #[cfg(target_os = "linux")]
            assert_eq!(links(&dir), 1, "the descriptor of the unlinked index");
            let second = writer(&dir);
            second.commit(put(3)).expect("the second handle commits");
            let second_index = fs::metadata(shm(&dir)).expect("read the index").ino();
            assert_ne!(second_index, first, "the index is another file");
            let before = bytes(&dir);
            let refusal = Err(OpenError::Failed {
                step: COMPARE,
                class: ErrorClass::Other,
                code: 0,
            });
            for call in ["the next open", "an open behind it"] {
                let answer = SqliteStore::open(&dir, clock()).map(drop);
                assert_eq!(answer, refusal, "{call}");
                assert_eq!(bytes(&dir), before, "{call} copies nothing");
            }
            whole(&second, subject(3));
            drop((second, kept));
            assert_eq!(entry(&dir), None, "no entry behind the last drop");
            let store = SqliteStore::open(&dir, clock()).expect("an open behind the last drop");
            sound(&store);
            for draw in 1..=3 {
                whole(&store, subject(draw));
            }
            drop(store);
            remove(&dir);
        }

        mod commits_behind_a_failing_frame {
            use std::cell::RefCell;
            use std::os::unix::fs::OpenOptionsExt;

            use super::*;

            const FRAME: usize = 4_120;
            const PAGE_BYTE: usize = 124;
            const STORED_SUM: usize = 16;

            fn at(frame: usize) -> usize {
                32 + frame * FRAME
            }

            fn note(draw: usize, subjects: usize) -> Record {
                let Record::Note(mut note) = large(draw as u128) else {
                    unreachable!("a large record is a note")
                };
                note.subjects.truncate(subjects);
                Record::Note(note)
            }

            fn marked(frame: &[u8]) -> bool {
                frame[4..8] != [0; 4]
            }

            struct Kill {
                dir: PathBuf,
                main: Vec<u8>,
                index: Vec<u8>,
                ahead: Vec<u8>,
                log: Vec<u8>,
                ends: Vec<usize>,
                commits: Vec<usize>,
            }

            impl Kill {
                fn of(anew: bool, commits: &[usize]) -> Self {
                    let draws = if anew { 1_001..1_004 } else { 0..0 };
                    Self::over(draws.map(one).collect(), commits)
                }

                fn over(earlier: Vec<Transaction>, commits: &[usize]) -> Self {
                    let anew = !earlier.is_empty();
                    let dir = closed_store("failing-frame");
                    let store = SqliteStore::open(&dir, Arc::new(|| Timestamp::from_millis(1)));
                    let store = store.expect("the handle");
                    let frames = || {
                        let (_, frames, _) = reading(live(&store.raw()));
                        usize::try_from(frames).expect("a frame count")
                    };
                    let last = earlier.len();
                    for (before, put) in earlier.into_iter().enumerate() {
                        store.raw().threshold = if before + 1 == last { 1 } else { i64::MAX };
                        store.commit(put).expect("an earlier filling");
                    }
                    store.raw().threshold = i64::MAX;
                    let (mut ahead, mut ends, mut version) = (Vec::new(), Vec::new(), 1);
                    for (before, &subjects) in commits.iter().enumerate() {
                        if before + 1 == commits.len() {
                            ahead = read_log(&dir, u64::MAX);
                        }
                        let (record, expected) = match subjects {
                            0 => (subject(1), Expect::Version(version)),
                            _ => (note(before + 1, subjects), Expect::Absent),
                        };
                        version += u64::from(subjects == 0);
                        let put = Transaction::new().put(record, expected);
                        store.commit(put).expect("a commit of the case");
                        ends.push(frames());
                    }
                    let (main, log) = bytes(&dir);
                    let index = read_live(&shm(&dir));
                    drop(store);
                    let end = at(*ends.last().expect("a commit"));
                    assert_eq!(
                        log.len() > end,
                        anew,
                        "an earlier filling behind the live end"
                    );
                    assert!(ends[0] < 10, "the first commit opens the filling");
                    Self {
                        dir,
                        main,
                        index,
                        ahead,
                        log,
                        ends,
                        commits: commits.to_vec(),
                    }
                }

                fn changed(&self, byte: usize) -> Vec<u8> {
                    let mut log = self.log.clone();
                    log[byte] ^= 1;
                    log
                }

                fn lay(&self, bytes: &[u8]) {
                    let files = [
                        (self.dir.join(FILE_NAME), self.main.as_slice()),
                        (log(&self.dir), bytes),
                        (shm(&self.dir), &self.index),
                    ];
                    for (path, bytes) in files {
                        let mut file = File::options();
                        let file = file.write(true).create(true).truncate(true).mode(0o600);
                        let file = file.open(path).expect("open a file of the image");
                        file.write_all_at(bytes, 0).expect("write the image");
                    }
                }

                #[track_caller]
                fn refuses(&self, bytes: &[u8], what: &str) {
                    let text = "whole commits stand in the store's log behind a frame that fails; copy the data \
                                directory aside with the service stopped and run no word on this root";
                    let refusal = OpenError::CommitsBehindFailingFrame;
                    assert_eq!(refusal.to_string(), text, "the whole text");
                    self.answers(refusal, bytes, what);
                }

                #[track_caller]
                fn answers(&self, refusal: OpenError, bytes: &[u8], what: &str) {
                    self.lay(bytes);
                    refused_by_each_open(&self.dir, refusal, [&self.main, bytes], what);
                }

                #[track_caller]
                fn opens(&self, bytes: &[u8], kept: usize, what: &str) {
                    self.lay(bytes);
                    let store = SqliteStore::open(&self.dir, clock());
                    let store = store.unwrap_or_else(|error| panic!("{what}: {error}"));
                    let read =
                        |record: &Record| store.get(&record.key()).map_err(|error| error.kind());
                    let updates = self.commits[..kept]
                        .iter()
                        .filter(|subjects| **subjects == 0);
                    let updated = Versioned::new(subject(1), 1 + updates.count() as u64);
                    assert_eq!(read(&subject(1)), Ok(Some(updated)), "the updates: {what}");
                    for (before, &subjects) in self.commits.iter().enumerate() {
                        if subjects > 0 {
                            let record = note(before + 1, subjects);
                            let stored = (before < kept).then(|| Versioned::new(record.clone(), 1));
                            assert_eq!(read(&record), Ok(stored), "commit {before}: {what}");
                        }
                    }
                }
            }

            #[track_caller]
            fn refused_by_each_open(dir: &Path, refusal: OpenError, laid: [&[u8]; 2], what: &str) {
                let refusal = Err(refusal);
                let call = stopped(dir, || {});
                assert_eq!(call.answer.map(drop), refusal, "from_connection: {what}");
                let acts = (call.syncs, call.checkpoints);
                assert_eq!(acts, (Vec::new(), 0), "no sync and no pass: {what}");
                for open in [SqliteStore::open, SqliteStore::open_as_found] {
                    assert_eq!(open(dir, clock()).map(drop), refusal, "{what}");
                }
                let main = fs::read(dir.join(FILE_NAME)).expect("read the main file");
                assert!(main == laid[0], "the main file keeps its bytes: {what}");
                assert!(
                    read_log(dir, u64::MAX) == laid[1],
                    "the log's bytes: {what}"
                );
                let time = fs::metadata(log(dir)).and_then(|found| found.modified());
                assert_eq!(time.ok(), Some(fixed()), "the log's time: {what}");
            }

            #[test]
            fn a_page_byte_at_the_middle_frame_is_refused() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0; 120]);
                    let changed = kill.changed(at(kill.ends[119] / 2) + PAGE_BYTE);
                    kill.refuses(&changed, &format!("anew: {anew}"));
                    kill.opens(&kill.log, 120, "the log as the kill left it");
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_stored_sum_byte_ahead_of_the_live_end_is_refused() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0; 120]);
                    assert_eq!(
                        kill.ends[119] - kill.ends[118],
                        1,
                        "a last commit of one frame"
                    );
                    for frame in [kill.ends[119] / 2, kill.ends[118] - 1] {
                        let what = format!("frame {frame}; anew: {anew}");
                        kill.refuses(&kill.changed(at(frame) + STORED_SUM), &what);
                    }
                    remove(&kill.dir);
                }
            }

            #[test]
            fn one_later_commit_behind_the_failing_frame_is_refused() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 1_000, 0]);
                    let (first, last) = (kill.ends[0], kill.ends[1] - 1);
                    assert!(last > first + 2, "a commit of several frames");
                    for frame in [first, last] {
                        let what = format!("a page byte in frame {frame}; anew: {anew}");
                        kill.refuses(&kill.changed(at(frame) + PAGE_BYTE), &what);
                    }
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_commit_in_flight_opens_with_each_commit_ahead_of_it() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 0, 500]);
                    let (first, count) = (kill.ends[1], kill.ends[2] - kill.ends[1]);
                    assert!((4..=6).contains(&count), "{count} frames in flight");
                    for written in 0..1_u32 << count {
                        let mut log = kill.ahead.clone();
                        for frame in (0..count).filter(|frame| written >> frame & 1 == 1) {
                            let place = at(first + frame)..at(first + frame + 1);
                            log.resize(log.len().max(place.end), 0);
                            log[place.clone()].copy_from_slice(&kill.log[place]);
                        }
                        let kept = 2 + usize::from(written + 1 == 1 << count);
                        kill.opens(&log, kept, &format!("frames {written:b}; anew: {anew}"));
                    }
                    let cut = &kill.log[..at(kill.ends[2] - 1) + 2_000];
                    kill.opens(cut, 2, "a log cut inside its last frame");
                    let torn = kill.changed(at(first) + PAGE_BYTE);
                    kill.opens(&torn, 2, "a page byte in the last commit's first frame");
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_commit_in_flight_over_marked_frames_opens_with_each_commit_ahead_of_it() {
                let first = Transaction::new().put(subject(2), Expect::Absent);
                let updates = (1..=190)
                    .map(|version| Transaction::new().put(subject(2), Expect::Version(version)));
                let mut commits = [0; 11];
                commits[10] = 500;
                let kill = Kill::over(std::iter::once(first).chain(updates).collect(), &commits);
                let (start, end) = (kill.ends[9], kill.ends[10]);
                let count = end - start;
                assert!((4..=6).contains(&count), "{count} frames in flight");
                let earlier = kill.ahead[at(start)..at(end)].as_chunks::<FRAME>().0;
                assert!(
                    earlier
                        .iter()
                        .all(|frame| marked(frame) && frame[8..16] != kill.log[16..24]),
                    "each place holds a mark under other salts"
                );
                for written in 0..1_u32 << count {
                    let mut log = kill.ahead.clone();
                    for frame in (0..count).filter(|frame| written >> frame & 1 == 1) {
                        let place = at(start + frame)..at(start + frame + 1);
                        log[place.clone()].copy_from_slice(&kill.log[place]);
                    }
                    let kept = 10 + usize::from(written + 1 == 1 << count);
                    kill.opens(
                        &log,
                        kept,
                        &format!("frames {written:b} over marked frames"),
                    );
                }
                for block in at(start) / 4_096..at(end).div_ceil(4_096) {
                    let place = block * 4_096..(block + 1) * 4_096;
                    let mut log = kill.log.clone();
                    log[place.clone()].copy_from_slice(&kill.ahead[place]);
                    assert!(log != kill.log, "block {block} changes the commit");
                    kill.opens(&log, 10, &format!("block {block} off the device"));
                }
                remove(&kill.dir);
            }

            #[test]
            fn a_block_that_splits_a_frame_header_keeps_an_earlier_mark_and_is_refused() {
                const SPLIT: usize = 169;
                let first = Transaction::new().put(subject(2), Expect::Absent);
                let updates = (1..=190)
                    .map(|version| Transaction::new().put(subject(2), Expect::Version(version)));
                let mut commits = [0; 168];
                commits[167] = 500;
                let kill = Kill::over(std::iter::once(first).chain(updates).collect(), &commits);
                let (start, last) = (kill.ends[166], kill.ends[167] - 1);
                assert!((start..last).contains(&SPLIT), "{start} to {last}");
                let edge = at(SPLIT) + 8;
                assert_eq!(
                    edge % 4_096,
                    0,
                    "a block ends at byte 8 of the frame's header"
                );
                let marks = [&kill.ahead, &kill.log].map(|log| marked(&log[at(SPLIT)..]));
                assert_eq!(marks, [true, false], "the earlier frame alone holds a mark");
                let mut log = kill.log.clone();
                let block = edge - 4_096..edge;
                log[block.clone()].copy_from_slice(&kill.ahead[block]);
                kill.refuses(&log, "a stated limit: no later commit stands behind");
                let place = at(last)..at(last + 1);
                log[place.clone()].copy_from_slice(&kill.ahead[place]);
                kill.opens(&log, 167, "the same log without the commit's last frame");
                remove(&kill.dir);
            }

            #[test]
            fn an_earlier_filling_behind_the_live_end_opens_with_every_commit() {
                let kill = Kill::of(true, &[0, 0, 0]);
                let end = kill.ends[2];
                let behind = || kill.log[at(end)..].as_chunks::<FRAME>().0.iter();
                let marks = behind().filter(|frame| marked(*frame)).count();
                assert!(marks > 2, "{marks} marks of the earlier filling");
                let salted = behind().any(|frame| frame[8..16] == kill.log[16..24]);
                assert!(!salted, "the earlier filling holds other salts");
                kill.opens(&kill.log, 3, "the log as the kill left it");
                for frame in [end, end + 1, end + 40] {
                    let changed = kill.changed(at(frame) + PAGE_BYTE);
                    kill.opens(&changed, 3, &format!("a page byte in frame {frame}"));
                }
                remove(&kill.dir);
            }

            #[test]
            fn two_neighbouring_frames_without_their_stored_sums_ahead_of_a_later_commit_are_refused()
             {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 1_000, 0]);
                    let (last, later) = (kill.ends[1] - 1, kill.ends[2] - 1);
                    assert_eq!(later, last + 1, "a later commit of one frame");
                    let marks = [last - 1, last].map(|frame| marked(&kill.log[at(frame)..]));
                    assert_eq!(marks, [false, true], "the last two frames of a commit");
                    let mut log = kill.changed(at(last - 1) + STORED_SUM);
                    log[at(last) + STORED_SUM] ^= 1;
                    let what = format!("frames {} and {last}; anew: {anew}", last - 1);
                    kill.refuses(&log, &what);
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_lost_block_across_two_frames_is_refused() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0; 120]);
                    let frame = kill.ends[119] / 2;
                    let block = (at(frame) / 4_096 + 1) * 4_096;
                    let within = at(frame)..at(frame + 1);
                    assert!(block + 4_096 > within.end + 24, "two frames fail");
                    let lost = [block..within.end, within.end..block + 4_096];
                    let held = lost.map(|place| kill.log[place].iter().any(|byte| *byte != 0));
                    assert_eq!(held, [true; 2], "both frames change");
                    let mut log = kill.log.clone();
                    log[block..block + 4_096].fill(0);
                    kill.refuses(&log, &format!("a lost block at {block}; anew: {anew}"));
                    remove(&kill.dir);
                }
            }

            #[test]
            fn stale_frames_of_two_failed_syncs_open_with_every_commit() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 0, 0]);
                    let (ahead, end) = (at(kill.ends[1]), at(kill.ends[2]));
                    let filled = |pages: usize| {
                        kill.lay(&kill.ahead);
                        let peer = connect(&kill.dir);
                        peer.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                            .expect("hold the peer's close checkpoint");
                        peer.execute_batch(&format!(
                            "BEGIN; CREATE TABLE filler (body BLOB);
                             INSERT INTO filler VALUES (zeroblob({pages} * 4096)); COMMIT"
                        ))
                        .expect("a commit of the peer");
                        let (_, frames, _) = reading(&peer);
                        let end = at(usize::try_from(frames).expect("a frame count"));
                        (read_log(&kill.dir, u64::MAX), end)
                    };
                    let ((mut stale, last), (shorter, middle)) = (filled(12), filled(5));
                    let mut flight = stale.clone();
                    let place = middle - FRAME..middle;
                    let marks = [&shorter, &flight].map(|log| marked(&log[place.start..]));
                    assert_eq!(marks, [true, false], "the stale frame alone holds a mark");
                    flight[place.clone()].copy_from_slice(&shorter[place]);
                    kill.opens(&flight, 2, &format!("a stale mark in flight; anew: {anew}"));
                    let runs = [middle - end, last - middle].map(|bytes| bytes / FRAME);
                    assert!(runs.iter().all(|frames| *frames > 2), "two runs: {runs:?}");
                    stale[end..middle].copy_from_slice(&shorter[end..middle]);
                    stale[ahead..end].copy_from_slice(&kill.log[ahead..end]);
                    assert!(
                        stale.starts_with(&kill.log[..end]),
                        "each commit stands whole"
                    );
                    let frames = stale[end..last].as_chunks::<FRAME>().0;
                    let salted = frames.iter().all(|frame| frame[8..16] == stale[16..24]);
                    let marks: Vec<usize> = (0..frames.len())
                        .filter(|at| marked(&frames[*at]))
                        .collect();
                    let ends = [runs[0] - 1, frames.len() - 1];
                    assert_eq!(
                        (salted, marks),
                        (true, ends.to_vec()),
                        "each run ends in a mark"
                    );
                    kill.opens(&stale, 3, &format!("two stale runs; anew: {anew}"));
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_failing_frame_in_the_first_commit_is_refused_at_a_count_of_0() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[1_000, 0]);
                    assert!(kill.ends[0] > 1, "a first commit of several frames");
                    for frame in [0, kill.ends[0] - 1] {
                        let what = format!("a page byte in frame {frame}; anew: {anew}");
                        kill.refuses(&kill.changed(at(frame) + PAGE_BYTE), &what);
                        let index = read_live(&shm(&kill.dir));
                        assert_eq!(index[16..20], [0; 4], "the index admits no frame: {what}");
                    }
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_header_of_zeros_ahead_of_whole_commits_is_refused_by_the_comparison() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 0, 0]);
                    for lost in [32, 4_096] {
                        let mut log = kill.log.clone();
                        log[..lost].fill(0);
                        let what = format!("{lost} zero bytes; anew: {anew}");
                        kill.answers(OpenError::FirstBlockNotAsWritten, &log, &what);
                    }
                    kill.opens(&kill.log, 3, "the log as the kill left it");
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_page_size_that_the_engine_refuses_ahead_of_whole_commits_is_refused() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 0, 0]);
                    for size in [0, 4_095, 131_072] {
                        let log = resized(&kill.log, size);
                        let what = format!("a page size of {size}; anew: {anew}");
                        kill.answers(OpenError::FirstBlockNotAsWritten, &log, &what);
                        let index = read_live(&shm(&kill.dir));
                        let found = (&index[16..20], &index[32..40]);
                        assert_eq!(found, (&[0; 4][..], &[0; 8][..]), "count and salts: {what}");
                    }
                    kill.opens(&kill.log, 3, "the log as the kill left it");
                    remove(&kill.dir);
                }
            }

            #[test]
            fn a_failing_frame_refuses_the_raise_from_levels_2_and_1() {
                for level in [2, 1] {
                    let dir = logged_at(level);
                    let writer = SqliteStore::open_as_found(&dir, clock()).expect("the writer");
                    live(&writer.raw())
                        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("hold the close checkpoint");
                    for draw in [3, 4] {
                        writer.commit(put(draw)).expect("a commit of the case");
                    }
                    drop(writer);
                    let sound = read_log(&dir, u64::MAX);
                    let frames = sound[32..].as_chunks::<FRAME>().0;
                    let marks: Vec<usize> = (0..frames.len())
                        .filter(|at| marked(&frames[*at]))
                        .collect();
                    assert_eq!(marks.len(), 2, "two commits in the log");
                    let mut changed = sound.clone();
                    changed[at(marks[0]) + PAGE_BYTE] ^= 1;
                    write_over(&dir, &changed);
                    let (main, log) = bytes(&dir);
                    let refusal = OpenError::CommitsBehindFailingFrame;
                    let what = format!("level {level}");
                    refused_by_each_open(&dir, refusal, [&main, &log], &what);
                    assert_eq!(stored_level(&dir), level, "no raise");
                    write_over(&dir, &sound);
                    let store = SqliteStore::open(&dir, clock()).expect("the sound log opens");
                    for draw in 1..=4 {
                        whole(&store, subject(draw));
                    }
                    drop(store);
                    assert_eq!(stored_level(&dir), 3, "the later open raises the store");
                    remove(&dir);
                }
            }

            #[test]
            fn the_refusal_skips_the_cleanup_of_an_empty_log() {
                let refusal = OpenError::CommitsBehindFailingFrame;
                let stands = (0, Some(0), true);
                for (error, expected) in [(refusal, stands), (OpenError::Meta, (1, None, false))] {
                    let dir = closed_store("settled-refusal");
                    let connection = connect(&dir);
                    connection
                        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("hold the close checkpoint");
                    reading(&connection);
                    assert_eq!((len(&dir), shm(&dir).exists()), (Some(0), true), "laid");
                    let syncs = std::cell::Cell::new(0);
                    let sync = |_: &File| {
                        syncs.set(syncs.get() + 1);
                        Ok(())
                    };
                    let checked = Err(error.clone());
                    let answer =
                        SqliteStore::settle(connection, clock(), false, true, None, checked, &sync);
                    assert_eq!(answer.map(drop), Err(error.clone()), "the call's answer");
                    let left = (syncs.get(), len(&dir), shm(&dir).exists());
                    assert_eq!(left, expected, "behind {error:?}");
                    remove(&dir);
                }
            }

            const SALTS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

            /// An uppercase letter gives the frame a mark. `f` is a sound frame, `p` changes a page byte, `s` and `t` change
            /// a stored-sum word, `o` and `q` change a salt, `z` holds page number 0 and `x` breaks the chain ahead of it.
            /// `k` seeds the frame checksum with `broken`, the stored checksum of the last changed frame, and `j` with the
            /// checksum ahead of the previous frame.
            fn made(big: bool, frame: usize, letters: &str) -> (Vec<u8>, Vec<[u32; 2]>) {
                let mut log = vec![0; 32];
                log[..4].copy_from_slice(&(0x377f_0682 | u32::from(big)).to_be_bytes());
                let size = u32::try_from(frame - 24).expect("a page size");
                log[8..12].copy_from_slice(&size.to_be_bytes());
                log[16..24].copy_from_slice(&SALTS);
                let mut sum = crate::checksum([0, 0], &log[..24], big);
                log[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                let (mut sums, mut broken) = (vec![sum], sum);
                for letter in letters.chars() {
                    let mut each = vec![7; frame];
                    each[..8].fill(0);
                    each[2] = u8::from(!letter.eq_ignore_ascii_case(&'z'));
                    each[6] = u8::from(letter.is_ascii_uppercase());
                    each[8..16].copy_from_slice(&SALTS);
                    match letter.to_ascii_lowercase() {
                        'x' => sum[0] ^= 1,
                        'k' => sum = broken,
                        'j' => sum = sums[sums.len() - 2],
                        _ => {}
                    }
                    let head = crate::checksum(sum, &each[..8], big);
                    sum = crate::checksum(head, &each[24..], big);
                    each[16..24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                    match letter.to_ascii_lowercase() {
                        'f' | 'x' | 'z' | 'k' | 'j' => {}
                        'm' => each[6] ^= 1,
                        'n' => each[3] ^= 1,
                        'p' => each[24] ^= 1,
                        's' => each[16] ^= 1,
                        't' => each[20] ^= 1,
                        'o' => each[8] ^= 1,
                        'q' => each[12] ^= 1,
                        _ => unreachable!("a letter of the rows"),
                    }
                    let words = each.as_chunks::<4>().0;
                    let stored = [words[4], words[5]].map(u32::from_be_bytes);
                    if stored != sum {
                        broken = stored;
                    }
                    log.extend(each);
                    sums.push(sum);
                }
                (log, sums)
            }

            fn resized(log: &[u8], size: u32) -> Vec<u8> {
                let mut log = log.to_vec();
                log[8..12].copy_from_slice(&size.to_be_bytes());
                let sum = crate::checksum([0, 0], &log[..24], log[3] & 1 == 1);
                log[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                log
            }

            fn admitting(count: u32, salts: [u8; 8], sum: [u32; 2]) -> Vec<u8> {
                let mut copy = index_bytes(1, VERSION, 0)[..48].to_vec();
                copy[16..20].copy_from_slice(&count.to_ne_bytes());
                copy[24..32].copy_from_slice(&sum.map(u32::to_ne_bytes).concat());
                copy[32..40].copy_from_slice(&salts);
                let seal = crate::checksum([0, 0], &copy[..40], cfg!(target_endian = "big"));
                copy[40..48].copy_from_slice(&seal.map(u32::to_ne_bytes).concat());
                [&copy[..], &copy, &[0; 4]].concat()
            }

            #[test]
            fn the_walk_judges_each_failing_frame_by_its_own_mark_and_three_sums() {
                let (dir, share) = made_store("walked-frames");
                let refused = Err(OpenError::CommitsBehindFailingFrame);
                let unlike = Err(OpenError::setting(COMPARE));
                let first = Err(OpenError::FirstBlockNotAsWritten);
                let judge = |bytes: &[u8], index: Vec<u8>| compared(&dir, bytes, index);
                let rows = [
                    ("", false),
                    ("fFfF", false),
                    ("pfF", false),
                    ("pfFF", true),
                    ("PfF", true),
                    ("P", false),
                    ("sfF", false),
                    ("sfFfF", true),
                    ("SfF", true),
                    ("fSfF", true),
                    ("SfSF", true),
                    ("SfK", false),
                    ("SfJ", false),
                    ("mF", true),
                    ("mf", false),
                    ("MF", false),
                    ("MFF", true),
                    ("nF", false),
                    ("NF", true),
                    ("SF", true),
                    ("TF", true),
                    ("sSF", true),
                    ("psSF", true),
                    ("ssSF", false),
                    ("sSFF", true),
                    ("zF", false),
                    ("zFF", true),
                    ("oF", false),
                    ("OF", true),
                    ("OxF", false),
                    ("QF", true),
                    ("xfFxfF", false),
                    ("XxFX", false),
                    ("ppFF", true),
                    ("pSF", true),
                    ("sPF", true),
                ];
                for (tail, stands) in rows {
                    for (big, ahead) in [(false, ""), (true, ""), (false, "fF"), (true, "fF")] {
                        let (log, sums) = made(big, 536, &format!("{ahead}{tail}"));
                        let what = format!("{tail:?} behind {ahead:?}; big-endian: {big}");
                        let count = u32::try_from(ahead.len()).expect("a count");
                        let start = if count == 0 {
                            [0, 0]
                        } else {
                            sums[ahead.len()]
                        };
                        let answer = judge(&log, admitting(count, SALTS, start));
                        let synced = usize::from(count > 0 && !stands);
                        let expected = if stands { refused.clone() } else { Ok(()) };
                        assert_eq!(answer, (expected, synced), "{what}");
                        let mut torn = log.clone();
                        torn[24] ^= 1;
                        let answer = judge(&torn, admitting(count, SALTS, start));
                        assert_eq!(answer, (unlike.clone(), 0), "a torn header; {what}");
                        let answer = judge(&log, admitting(count, [9; 8], start));
                        let other = if count == 0 { Ok(()) } else { unlike.clone() };
                        assert_eq!(answer, (other, 0), "an index of other salts; {what}");
                        if count > 0 {
                            let mut index = admitting(count, SALTS, start);
                            index[96..].copy_from_slice(&(count + 1).to_ne_bytes());
                            let answer = judge(&log, index);
                            assert_eq!(answer, (unlike.clone(), 0), "a copied count above; {what}");
                        }
                    }
                }
                let (commits, _) = made(false, 536, "fFfFfFfFFF");
                let zeroed = |bytes: usize| [vec![0; bytes], commits[bytes..].to_vec()].concat();
                let mut other = commits.clone();
                other[0] ^= 1;
                let sum = crate::checksum([0, 0], &other[..24], false);
                other[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                let one = 32 + 536;
                let headers = [
                    ("32 zero bytes ahead of whole commits", zeroed(32), true),
                    (
                        "4,096 zero bytes ahead of whole commits",
                        zeroed(4_096),
                        true,
                    ),
                    ("zeros alone", zeroed(commits.len()), false),
                    ("no whole frame", zeroed(32)[..one - 1].to_vec(), false),
                    ("one whole frame", zeroed(32)[..one].to_vec(), true),
                    ("another first word ahead of whole commits", other, true),
                ];
                for (what, log, stands) in headers {
                    let answer = judge(&log, admitting(0, [0; 8], [0, 0]));
                    let expected = if stands { first.clone() } else { Ok(()) };
                    assert_eq!(answer, (expected, 0), "a header without the magic: {what}");
                }
                for (size, stands) in [
                    (0, true),
                    (256, true),
                    (4_095, true),
                    (131_072, true),
                    (512, false),
                    (65_536, false),
                ] {
                    for salts in [[0; 8], SALTS] {
                        let log = resized(&commits, size);
                        let sum = [24, 28].map(|at| log[at..].first_chunk().copied());
                        let sum = sum.map(|word| word.map_or(0, u32::from_be_bytes));
                        let answer = judge(&log, admitting(0, salts, sum));
                        let chained = size == 512 || salts != SALTS;
                        let expected = match (stands, chained) {
                            (true, _) => first.clone(),
                            (false, true) => Ok(()),
                            (false, false) => refused.clone(),
                        };
                        let what = format!("a page size of {size}; salts {salts:?}");
                        assert_eq!(answer, (expected, 0), "{what}");
                    }
                    let answer = judge(
                        &resized(&commits, size)[..one - 1],
                        admitting(0, [0; 8], [0, 0]),
                    );
                    assert_eq!(answer, (Ok(()), 0), "a page size of {size}, no whole frame");
                }
                drop(share);
                remove(&dir);
            }

            fn made_store(name: &str) -> (PathBuf, crate::Share) {
                let dir = fresh(name);
                fs::create_dir(&dir).expect("make the store directory");
                let main = dir.join(FILE_NAME);
                File::create(&main).expect("make the store file");
                let share = crate::Share::take(&fs::metadata(&main).expect("read the store file"));
                (dir, share)
            }

            fn compared(
                dir: &Path,
                bytes: &[u8],
                index: Vec<u8>,
            ) -> (Result<(), OpenError>, usize) {
                fs::write(log(dir), bytes).expect("make the log");
                fs::write(shm(dir), index).expect("write the index");
                let file = File::options().read(true).write(true).open(log(dir));
                let file = file.expect("open the log");
                file.set_modified(fixed()).expect("set the log's time");
                let syncs = std::cell::Cell::new(0);
                let sync = |_: &File| {
                    syncs.set(syncs.get() + 1);
                    Ok(())
                };
                let answer =
                    crate::compare(crate::tests::at(&dir.join(FILE_NAME)), &file, 536, &sync);
                let time = file.metadata().and_then(|found| found.modified());
                assert!(
                    answer.is_ok() || time.is_ok_and(|time| time == fixed()),
                    "a refusal writes nothing"
                );
                assert!(
                    fs::read(log(dir)).is_ok_and(|log| log == bytes),
                    "the log's bytes"
                );
                (answer, syncs.get())
            }

            fn inspected_beside_other_salts(name: &str, letters: &str, salts: [u8; 8]) {
                let (dir, share) = made_store(name);
                let main = dir.join(FILE_NAME);
                let (bytes, sums) = made(false, 536, letters);
                fs::write(log(&dir), bytes).expect("write the log");
                let file = File::open(log(&dir)).expect("open the log read-only");
                let both = || [log(&dir), main.clone()].map(|path| fs::read(path).ok());
                let laid = both();
                for count in [0, 1] {
                    let index = admitting(count, salts, sums[count as usize]);
                    fs::write(shm(&dir), index).expect("write the index");
                    let answer = crate::inspect(crate::tests::at(&main), &file, 536);
                    let expected = if count == 0 {
                        Ok(None)
                    } else {
                        Err(OpenError::setting(COMPARE))
                    };
                    assert_eq!(answer, expected, "admitted frames: {count}");
                    assert!(both() == laid, "both files' bytes at a count of {count}");
                }
                assert!(laid.iter().all(Option::is_some), "both files were read");
                drop(share);
                remove(&dir);
            }

            #[test]
            fn inspection_refuses_other_salts_before_a_pending_step() {
                for letters in ["F", "FPF"] {
                    inspected_beside_other_salts("pending-other-salts", letters, [9; 8]);
                }
            }

            #[test]
            fn inspection_refuses_a_first_salt_that_alone_differs_from_the_index() {
                let salts = [0, 2, 3, 4, 5, 6, 7, 8];
                inspected_beside_other_salts("pending-first-salt", "FPF", salts);
            }

            #[test]
            fn inspection_refuses_a_second_salt_that_alone_differs_from_the_index() {
                let salts = [1, 2, 3, 4, 4, 6, 7, 8];
                inspected_beside_other_salts("pending-second-salt", "FPF", salts);
            }

            #[test]
            fn numbered_reports_a_short_page_number_read_at_the_log_sync_step() {
                let dir = fresh("short-page-number");
                fs::create_dir(&dir).expect("make the directory");
                let file = File::create_new(log(&dir)).expect("create the log");
                file.set_len(32 + 536).expect("one whole frame");
                let length = file.metadata().expect("read the log length").len();
                file.set_len(34).expect("leave half the page number");
                let answer = crate::not_as_written(&file, 32..length, 536, &[0; 32]);
                let error = OpenError::Failed {
                    step: "sync the store's log",
                    class: ErrorClass::Io,
                    code: 0,
                };
                assert_eq!(answer, Err(error));
                remove(&dir);
            }

            #[test]
            fn above_a_count_of_0_a_header_without_the_magic_is_judged_by_the_walk() {
                let (dir, share) = made_store("walked-other-word");
                for (big, size) in [(false, 512), (true, 512), (false, 768), (true, 768)] {
                    let (mut bytes, sums) = made(big, 536, "fFpfFF");
                    bytes[0] ^= u8::from(size == 512);
                    let bytes = resized(&bytes, size);
                    let what = format!("big-endian: {big}; a page size of {size}");
                    let answer = compared(&dir, &bytes, admitting(2, SALTS, sums[2]));
                    let refused = Err(OpenError::CommitsBehindFailingFrame);
                    assert_eq!(answer, (refused, 0), "a count of 2; {what}");
                    let answer = compared(&dir, &bytes, admitting(0, SALTS, [0, 0]));
                    let first = Err(OpenError::FirstBlockNotAsWritten);
                    assert_eq!(answer, (first, 0), "a count of 0; {what}");
                }
                drop(share);
                remove(&dir);
            }

            #[test]
            fn at_a_count_of_1_a_copied_count_above_it_and_a_log_one_byte_short_are_refused() {
                let (dir, share) = made_store("walked-count-of-1");
                let unlike = Err(OpenError::setting(COMPARE));
                for big in [false, true] {
                    let (bytes, sums) = made(big, 536, "FfF");
                    let index = || admitting(1, SALTS, sums[1]);
                    let answer = compared(&dir, &bytes, index());
                    assert_eq!(answer, (Ok(()), 1), "the log as made; big-endian: {big}");
                    let mut copied = index();
                    copied[96..].copy_from_slice(&2_u32.to_ne_bytes());
                    let answer = compared(&dir, &bytes, copied);
                    assert_eq!(answer, (unlike.clone(), 0), "a copied count of 2");
                    let answer = compared(&dir, &bytes[..32 + 536 - 1], index());
                    assert_eq!(answer, (unlike.clone(), 0), "a log one byte short");
                }
                drop(share);
                remove(&dir);
            }

            #[test]
            fn the_walk_reads_whole_frames_in_pieces_of_at_most_1_mib() {
                struct Pieces {
                    bytes: Vec<u8>,
                    fails: u64,
                    reads: RefCell<Vec<(u64, usize)>>,
                }
                impl FileExt for Pieces {
                    fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
                        if at == self.fails {
                            return Err(std::io::Error::from_raw_os_error(5));
                        }
                        self.reads.borrow_mut().push((at, into.len()));
                        let at = usize::try_from(at).expect("an offset");
                        into.copy_from_slice(&self.bytes[at..at + into.len()]);
                        Ok(into.len())
                    }

                    fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
                        unreachable!("the walk writes nothing")
                    }
                }
                impl crate::Log for Pieces {}
                let frames = format!("P{}F", "f".repeat(598));
                let (mut log, sums) = made(false, FRAME, &frames);
                log.extend([7; 100]);
                let head: [u8; 32] = log[..32].try_into().expect("the log's header");
                let walk = |fails: u64| {
                    let (bytes, reads) = (log.clone(), RefCell::default());
                    let file = Pieces {
                        bytes,
                        fails,
                        reads,
                    };
                    let answer = crate::later_commit(
                        &file,
                        32..log.len() as u64,
                        4_120,
                        &head,
                        sums[0],
                        false,
                    );
                    (answer, file.reads.into_inner())
                };
                let pieces = [(0, 254), (254, 254), (508, 92)];
                let pieces = pieces.map(|(frame, count)| (at(frame) as u64, count * FRAME));
                assert_eq!(walk(0), (Ok(true), pieces.to_vec()), "600 whole frames");
                let (step, class, code) = ("sync the store's log", ErrorClass::Io, 5);
                let error = Err(OpenError::Failed { step, class, code });
                let failed = (error, pieces[..1].to_vec());
                assert_eq!(
                    walk(pieces[1].0),
                    failed,
                    "a failed read of the second piece"
                );
                let (bytes, fails, reads) = (Vec::new(), 0, RefCell::default());
                let file = Pieces {
                    bytes,
                    fails,
                    reads,
                };
                let asked = crate::Log::next_data(&file, 0);
                assert_eq!(asked, Err(rustix::io::Errno::NOSYS), "the trait's default");
            }

            struct Holed {
                log: File,
                asks: bool,
                reads: RefCell<Vec<(u64, usize)>>,
            }

            impl FileExt for Holed {
                fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
                    self.reads.borrow_mut().push((at, into.len()));
                    self.log.read_exact_at(into, at).map(|()| into.len())
                }

                fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
                    unreachable!("the walk writes nothing")
                }
            }

            impl crate::Log for Holed {
                fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
                    let last = self.reads.borrow().last().copied();
                    let (at, length) = last.expect("a piece read ahead of the seek");
                    let mut piece = vec![1; length];
                    self.log.read_exact_at(&mut piece, at).expect("the piece");
                    let zeros = piece.iter().all(|byte| *byte == 0);
                    assert!(zeros, "a seek behind the piece at {at}, which holds data");
                    let asked = self.asks.then(|| self.log.next_data(from));
                    asked.unwrap_or(Err(rustix::io::Errno::INVAL))
                }
            }

            const BEHIND: u64 = 70 << 20;
            const HAS_DATA_SEEK: bool = cfg!(any(
                target_vendor = "apple",
                target_os = "linux",
                target_os = "android",
                target_os = "freebsd",
                target_os = "dragonfly",
                target_os = "illumos",
                target_os = "solaris"
            ));

            type Writes<'a> = &'a [(u64, &'a [u8])];

            fn over_a_hole<T: std::fmt::Debug + PartialEq>(
                path: &std::path::Path,
                each: usize,
                walk: impl Fn(&Holed, std::ops::Range<u64>) -> T,
            ) -> impl Fn(u64, Writes<'_>, T, &[u64]) {
                move |end, writes, answer, read| {
                    let start = BEHIND - 66 * each as u64;
                    fs::write(path, [7; 32]).expect("make the log");
                    let file = File::options().read(true).write(true).open(path);
                    let file = file.expect("open the log");
                    file.set_len(end + (1 << 20)).expect("set the length");
                    for (at, bytes) in [&[(start, &[0; 9_000][..])], writes].concat() {
                        file.write_all_at(bytes, at).expect("write the log");
                    }
                    let every = (start..end).step_by(each);
                    let every = every.map(|at| (at, each.min((end - at) as usize)));
                    let every: Vec<_> = every.collect();
                    let read: Vec<_> = read.iter().map(|n| every[*n as usize]).collect();
                    let read = if HAS_DATA_SEEK { read } else { every.clone() };
                    for (asks, expected) in [(true, read), (false, every)] {
                        let (log, reads) = (file.try_clone().expect("the log"), RefCell::default());
                        let log = Holed { log, asks, reads };
                        assert_eq!(walk(&log, start..end), answer, "to {end}; asks: {asks}");
                        assert_eq!(log.reads.into_inner(), expected, "to {end}; asks: {asks}");
                    }
                }
            }

            #[test]
            fn each_walk_passes_a_hole_and_answers_as_the_walk_that_reads_every_piece() {
                const DATA: u64 = BEHIND + 100 * FRAME as u64;
                const LAST: u64 = DATA + (4 << 20);
                const EDGE: u64 = BEHIND + (6 << 16);
                let dir = fresh("passed-hole");
                fs::create_dir(&dir).expect("make the directory");
                let path = log(&dir);
                let passes = over_a_hole(&path, 1 << 20, |log, within| {
                    crate::past_zeros(log, within).expect("read the log")
                });
                let parts: Writes = &[(DATA, &[0; 1 << 20]), (LAST, &[8])];
                passes(DATA + 9, &[(DATA, &[8])], DATA, &[0, 66]);
                passes(DATA, &[], DATA, &[0]);
                passes(DATA, &[(DATA + (1 << 17), &[8])], DATA, &[0]);
                passes(LAST + 1, parts, LAST, &[0, 66, 67, 70]);
                passes(EDGE, &[(EDGE, &[8])], EDGE, &[0]);
                let (made, _) = made(false, FRAME, "XFFxFF");
                let head = made.first_chunk().expect("the log's header");
                let span = (1 << 20) / FRAME * FRAME;
                let passes = over_a_hole(&path, span, |log, behind| {
                    crate::later_commit(log, behind, FRAME as u64, head, [0, 0], false)
                });
                let commits = &made[at(3)..];
                let end = DATA + commits.len() as u64;
                passes(end, &[(DATA, commits)], Ok(true), &[0, 66]);
                passes(DATA, &[], Ok(false), &[0]);
                let failing = (BEHIND - (65 * span + FRAME) as u64, &made[at(0)..at(1)]);
                let chained = (BEHIND, &made[at(1)..at(2)]);
                passes(DATA, &[failing, chained], Ok(false), &[0, 1, 66]);
                remove(&dir);
            }

            #[test]
            fn behind_a_piece_of_fewer_than_three_frames_later_commit_reads_the_next_piece() {
                let dir = fresh("wide-frames");
                fs::create_dir(&dir).expect("make the directory");
                let path = log(&dir);
                for (frame, read) in [(65_560, vec![0, 66]), (400_024, (0..67).collect())] {
                    let over = |sum: [u32; 2], frame: &[u8]| {
                        let head = crate::checksum(sum, &frame[..8], false);
                        crate::checksum(head, &frame[24..], false)
                    };
                    let marked = |sum: [u32; 2]| {
                        let mut each = vec![7; frame];
                        each[..8].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
                        each[8..16].copy_from_slice(&SALTS);
                        let sum = over(sum, &each).map(u32::to_be_bytes);
                        each[16..24].copy_from_slice(&sum.concat());
                        each
                    };
                    let blank = vec![0; frame];
                    let mut both = marked(over(over([1, 2], &blank), &blank));
                    both.extend(marked(over([0, 0], &both)));
                    let (made, _) = made(false, frame, "");
                    let head = made.first_chunk().expect("the log's header");
                    let passes = over_a_hole(&path, (1 << 20) / frame * frame, |log, behind| {
                        crate::later_commit(log, behind, frame as u64, head, [1, 2], false)
                    });
                    let end = BEHIND + both.len() as u64;
                    passes(end, &[(BEHIND, &both)], Ok(true), &read);
                }
                remove(&dir);
            }

            #[test]
            fn over_a_log_cut_inside_a_hole_a_walk_ends_where_the_seek_finds_no_data() {
                const END: u64 = 32 + (10 << 20);
                let dir = fresh("cut-log");
                fs::create_dir(&dir).expect("make the directory");
                let (mut bytes, _) = made(false, 536, "");
                let head = *bytes.first_chunk().expect("the log's header");
                bytes.resize(9_000, 0);
                fs::write(log(&dir), bytes).expect("write the log");
                let file = File::options().write(true).read(true).open(log(&dir));
                let file = file.expect("open the log");
                file.set_len(3 << 20).expect("cut the log");
                let asked = crate::Log::next_data(&file, 32 + (1 << 20));
                let errno = if HAS_DATA_SEEK {
                    rustix::io::Errno::NXIO
                } else {
                    rustix::io::Errno::NOSYS
                };
                assert_eq!(asked, Err(errno));
                let short = || std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
                for asks in [true, false] {
                    let (first, later) = if asks && HAS_DATA_SEEK {
                        (Ok(END), Ok(false))
                    } else {
                        (
                            Err(short().kind()),
                            Err(OpenError::io("sync the store's log")(short())),
                        )
                    };
                    let log = || Holed {
                        log: file.try_clone().expect("the log"),
                        asks,
                        reads: RefCell::default(),
                    };
                    let walked = crate::past_zeros(&log(), 32..END);
                    let walked = walked.map_err(|error| error.kind());
                    assert_eq!(walked, first, "the first-block test; asks: {asks}");
                    let walked = crate::later_commit(&log(), 32..END, 536, &head, [0, 0], false);
                    assert_eq!(walked, later, "the walk for a later commit; asks: {asks}");
                }
                remove(&dir);
            }

            #[test]
            fn an_open_reads_a_few_pieces_of_a_log_that_holds_a_hole_of_128() {
                let (dir, share) = made_store("holed-open");
                let (bytes, _) = made(false, 536, "");
                fs::write(log(&dir), bytes).expect("write the log");
                let file = File::options().write(true).read(true).open(log(&dir));
                let file = file.expect("open the log");
                file.set_len(32 + (128 << 20)).expect("set the length");
                fs::write(shm(&dir), admitting(0, SALTS, [0, 0])).expect("write the index");
                let before = thread_io("rchar");
                let answer = crate::inspect(crate::tests::at(&dir.join(FILE_NAME)), &file, 536);
                let read = thread_io("rchar").zip(before);
                let read = read.map(|(after, before)| after - before);
                assert_eq!(answer, Ok(None), "a log of zeros behind its header");
                assert!(
                    read.is_none_or(|read| (read < 8 << 20) == HAS_DATA_SEEK),
                    "bytes: {read:?}"
                );
                drop(share);
                remove(&dir);
            }

            struct Told<'a> {
                bytes: Writes<'a>,
                zeros: u64,
                data: rustix::io::Result<u64>,
                reads: RefCell<Vec<u64>>,
            }

            impl FileExt for Told<'_> {
                fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
                    self.reads.borrow_mut().push(at);
                    assert!(self.reads.borrow().len() < 9, "the walk ends");
                    into.fill(0);
                    for (from, bytes) in self.bytes.iter().filter(|held| held.0 >= at) {
                        let skip = (from - at) as usize;
                        if let Some(held) = into.get_mut(skip..skip + bytes.len()) {
                            held.copy_from_slice(bytes);
                        }
                    }
                    Ok(into.len())
                }

                fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
                    unreachable!("the walk writes nothing")
                }
            }

            impl crate::Log for Told<'_> {
                fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
                    if from <= self.zeros {
                        return Ok(self.zeros);
                    }
                    self.data
                }
            }

            #[test]
            fn each_walk_judges_an_answer_at_its_ranges_end_below_the_asked_offset_or_failed() {
                let (made, _) = made(false, FRAME, "XFF");
                let head = made.first_chunk().expect("the log's header");
                type Finds<'a> = &'a dyn Fn(&Told<'_>, u64) -> bool;
                let rows: [(u64, &[u8], Finds); 2] = [
                    (1 << 20, &[8], &|log, end| {
                        crate::past_zeros(log, 32..end).expect("read the log") == end - 1
                    }),
                    (254 * FRAME as u64, &made[32..], &|log, end| {
                        let walked =
                            crate::later_commit(log, 32..end, FRAME as u64, head, [0, 0], false);
                        walked.expect("read the log")
                    }),
                ];
                for (each, bytes, finds) in rows {
                    let ends = |pieces: u64| 32 + pieces * each + 100 * FRAME as u64;
                    let judged = |end: u64,
                                  zeros,
                                  data: rustix::io::Result<u64>,
                                  found: bool,
                                  read: &[u64]| {
                        let (bytes, reads) =
                            (&[(end - bytes.len() as u64, bytes)], RefCell::default());
                        let log = Told {
                            bytes,
                            zeros,
                            data,
                            reads,
                        };
                        assert_eq!(finds(&log, end), found, "{data:?}, pieces of {each}");
                        let read: Vec<_> = read.iter().map(|n| 32 + n * each).collect();
                        assert_eq!(log.reads.into_inner(), read, "{data:?}, pieces of {each}");
                    };
                    let (zeros, end) = (32 + 2 * each, ends(4));
                    judged(end, zeros, Ok(end - 1), true, &[0, 2, 4]);
                    let end = ends(2);
                    judged(end, 0, Ok(end - 1), true, &[0, 2]);
                    judged(end, 0, Ok(end), false, &[0]);
                    judged(end, 0, Ok(end + 1), false, &[0]);
                    judged(end, 0, Ok(0), true, &[0, 1, 2]);
                    for code in [1, 5, 9, 22, 29, 38, 75, 95, 117] {
                        let failed = rustix::io::Errno::from_raw_os_error(code);
                        judged(end, 0, Err(failed), true, &[0, 1, 2]);
                    }
                }
            }

            #[test]
            fn behind_a_hole_later_commit_holds_no_sum_and_no_mark_of_a_frame_ahead_of_it() {
                let (made, sums) = made(false, FRAME, "XFF");
                let head = made.first_chunk().expect("the log's header");
                let frame = |n: usize| &made[at(n)..at(n + 1)];
                let summed = |sum, n| {
                    let (mut each, sum) =
                        (frame(n).to_vec(), crate::frame_sum(sum, frame(n), false));
                    each[16..24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                    each
                };
                let (each, size) = (254 * FRAME as u64, FRAME as u64);
                let (ahead, behind) = ((32 + each - size, frame(0)), 32 + 3 * each);
                let of_zeros = summed([0, 0], 1);
                let later = summed(crate::frame_sum([0, 0], frame(1), false), 2);
                let computed = summed(crate::frame_sum([0, 0], frame(0), false), 1);
                let on_zeros = summed(crate::frame_sum(sums[1], &[0; FRAME], false), 1);
                let rows: [(Writes, bool); 4] = [
                    (&[ahead, (behind, &of_zeros)], false),
                    (&[ahead, (behind, frame(1)), (behind + size, &later)], true),
                    (&[ahead, (behind, &computed), (behind + size, &later)], true),
                    (&[ahead, (behind, &on_zeros), (behind + size, &later)], true),
                ];
                for (bytes, stands) in rows {
                    let every = Err(rustix::io::Errno::INVAL);
                    for (data, read) in [(Ok(behind), &[0, 1, 3][..]), (every, &[0, 1, 2, 3])] {
                        let reads = RefCell::default();
                        let log = Told {
                            bytes,
                            zeros: 0,
                            data,
                            reads,
                        };
                        let within = 32..behind + 2 * size;
                        let walked = crate::later_commit(&log, within, size, head, [0, 0], false);
                        assert_eq!(walked, Ok(stands), "{} frames, {data:?}", bytes.len());
                        let read: Vec<_> = read.iter().map(|n| 32 + n * each).collect();
                        assert_eq!(log.reads.into_inner(), read, "the reads, {data:?}");
                    }
                }
            }

            #[test]
            fn a_mark_and_a_page_number_of_256_are_read_by_their_whole_fields() {
                for anew in [false, true] {
                    let kill = Kill::of(anew, &[0, 0, 0]);
                    let (ahead, last) = (kill.ends[1] - 1, kill.ends[2] - 1);
                    assert_eq!(last, ahead + 1, "two commits of one frame");
                    let ends = [ahead, last].map(|frame| marked(&kill.log[at(frame)..]));
                    assert_eq!(ends, [true; 2], "each frame ends a commit");
                    kill.opens(&kill.log, 3, &format!("the log as left; anew: {anew}"));
                    let mut log = kill.log.clone();
                    log[at(ahead) + 4..at(ahead) + 8].copy_from_slice(&[0, 0, 1, 0]);
                    let what = format!("a mark of 256 in the failing frame; anew: {anew}");
                    kill.refuses(&log, &what);
                    for (field, name) in [(4, "a mark"), (0, "a page number")] {
                        let mut log = kill.changed(at(ahead) + PAGE_BYTE);
                        let (frame, stored) = (at(last), at(ahead) + STORED_SUM);
                        log[frame + field..frame + field + 4].copy_from_slice(&[0, 0, 1, 0]);
                        let words = log[stored..stored + 8].as_chunks::<4>().0;
                        let sum = [words[0], words[1]].map(u32::from_be_bytes);
                        let big = log[3] & 1 == 1;
                        let sum = crate::checksum(sum, &log[frame..frame + 8], big);
                        let sum = crate::checksum(sum, &log[frame + 24..frame + FRAME], big);
                        let sum = sum.map(u32::to_be_bytes).concat();
                        log[frame + 16..frame + 24].copy_from_slice(&sum);
                        let what = format!("{name} of 256 in the later frame; anew: {anew}");
                        kill.refuses(&log, &what);
                    }
                    remove(&kill.dir);
                }
            }

            mod a_first_block_not_as_written {
                use std::ops::Range;

                use super::*;

                const REFUSED: OpenError = OpenError::FirstBlockNotAsWritten;

                struct Filling {
                    first: Kill,
                    last: Kill,
                    version: u64,
                }

                mod salts {
                    include!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../fixtures/sqlite/fillings.rs"
                    ));
                }

                fn fillings() -> (PathBuf, Vec<Filling>) {
                    let dir = closed_store("first-block");
                    let store = SqliteStore::open(&dir, Arc::new(|| Timestamp::from_millis(1)));
                    let store = store.expect("the handle");
                    salts::before_three_fillings(
                        store.raw().connection.as_ref().unwrap(),
                        &log(&dir),
                    );
                    let image = || {
                        let (main, log) = bytes(&dir);
                        let frames = log[32..].as_chunks::<FRAME>().0.iter();
                        let live = frames.take_while(|frame| frame[8..16] == log[16..24]);
                        Kill {
                            dir: dir.clone(),
                            main,
                            index: read_live(&shm(&dir)),
                            ahead: Vec::new(),
                            ends: vec![live.count()],
                            log,
                            commits: Vec::new(),
                        }
                    };
                    let commit = |threshold, record, expected| {
                        store.raw().threshold = threshold;
                        let put = Transaction::new().put(record, expected);
                        store.commit(put).expect("a commit of the case");
                    };
                    let mut version = 1;
                    let mut fillings: Vec<Filling> = Vec::new();
                    for (filling, updates) in [6, 4, 2].into_iter().enumerate() {
                        commit(i64::MAX, note(filling + 1, 500), Expect::Absent);
                        let first = image();
                        if filling == 0 {
                            commit(i64::MAX, large(1_001), Expect::Absent);
                        }
                        if let Some(earlier) = fillings.last() {
                            let salt = |kill: &Kill| {
                                let salt = kill.log[16..].first_chunk().expect("a salt");
                                u32::from_be_bytes(*salt)
                            };
                            let next = salt(&earlier.last).wrapping_add(1);
                            assert_eq!(salt(&first), next, "the log started anew");
                        }
                        for left in (0..updates).rev() {
                            let last = left == 0 && filling < 2;
                            let threshold = if last { 1 } else { i64::MAX };
                            commit(threshold, subject(1), Expect::Version(version));
                            version += 1;
                        }
                        let last = image();
                        fillings.push(Filling {
                            first,
                            last,
                            version,
                        });
                    }
                    drop(store);
                    (dir, fillings)
                }

                #[test]
                fn the_header_of_an_earlier_filling_is_refused() {
                    let text = "the first block of the store's log does not stand as it was written; copy the data \
                                directory aside with the service stopped and run no word on this root";
                    assert_eq!(REFUSED.to_string(), text, "the whole text");
                    let (dir, fillings) = fillings();
                    let present = &fillings[2].last;
                    let (cut, left) = (at(present.ends[0]), present.log.len());
                    assert!(cut < left, "an earlier filling behind the live end");
                    for (age, length) in [(1, cut), (1, left), (2, cut)] {
                        let mut log = present.log[..length].to_vec();
                        log[..4_096].copy_from_slice(&fillings[2 - age].last.log[..4_096]);
                        let what = format!("{age} old, {length} of {left} bytes");
                        present.answers(REFUSED, &log, &what);
                        log[24] ^= 1;
                        let what = format!("a torn header, {what}");
                        present.answers(OpenError::setting(COMPARE), &log, &what);
                    }
                    remove(&dir);
                }

                #[test]
                fn earlier_frames_admitted_under_their_header_are_refused_with_no_write_ahead() {
                    let (dir, fillings) = fillings();
                    let present = &fillings[2].last;
                    for age in [1, 2] {
                        let earlier = &fillings[2 - age].first;
                        let own = at(earlier.ends[0]);
                        let mut log = present.log[..at(present.ends[0])].to_vec();
                        assert!(own < log.len(), "frames of the present filling behind");
                        log[..own].copy_from_slice(&earlier.log[..own]);
                        present.answers(REFUSED, &log, &format!("{age} old"));
                        let index = read_live(&shm(&dir));
                        let count =
                            u32::from_ne_bytes(*index[16..].first_chunk().expect("a count"));
                        assert_eq!(count as usize, earlier.ends[0], "admitted, {age} old");
                    }
                    remove(&dir);
                }

                #[test]
                fn an_admitted_commit_of_fewer_pages_than_the_file_keeps_the_engines_refusal() {
                    let dir = closed_store("first-block-fewer-pages");
                    let store = SqliteStore::open(&dir, Arc::new(|| Timestamp::from_millis(1)));
                    let store = store.expect("the handle");
                    let commit = |threshold, record, expected| {
                        store.raw().threshold = threshold;
                        let put = Transaction::new().put(record, expected);
                        store.commit(put).expect("a commit of the case");
                    };
                    commit(i64::MAX, large(1_001), Expect::Absent);
                    commit(1, subject(1), Expect::Version(1));
                    commit(1, subject(1), Expect::Version(2));
                    let earlier = bytes(&dir).1;
                    commit(1, large(1_002), Expect::Absent);
                    for version in 3..9 {
                        commit(i64::MAX, subject(1), Expect::Version(version));
                    }
                    let (main, mut log) = bytes(&dir);
                    let index = read_live(&shm(&dir));
                    drop(store);
                    let frames = earlier[32..].as_chunks::<FRAME>().0;
                    let first = frames.iter().position(|frame| marked(frame));
                    let first = first.expect("the earlier filling's first commit");
                    let pages =
                        u32::from_be_bytes(*frames[first][4..].first_chunk().expect("a mark"));
                    assert!(
                        main.len() > pages as usize * 4_096,
                        "{pages} pages of {}",
                        main.len()
                    );
                    let own = at(first + 1);
                    assert_eq!(
                        log[own + 8..own + 16],
                        log[16..24],
                        "a present frame behind"
                    );
                    log.truncate(own + FRAME);
                    log[..own].copy_from_slice(&earlier[..own]);
                    let kill = Kill {
                        dir,
                        main,
                        index,
                        ahead: Vec::new(),
                        log,
                        ends: Vec::new(),
                        commits: Vec::new(),
                    };
                    let refusal = OpenError::Damaged { code: 11 };
                    kill.answers(refusal, &kill.log, "an earlier commit of fewer pages");
                    remove(&kill.dir);
                }

                #[test]
                fn a_newer_frame_is_refused_behind_the_copied_count_and_the_salts() {
                    let (dir, share) = made_store("first-block-order");
                    let (mut log, sums) = made(false, 536, "Ff");
                    let salt = u32::from_be_bytes(*SALTS.first_chunk().expect("a salt"));
                    log[32 + 536 + 8..][..4].copy_from_slice(&(salt + 1).to_be_bytes());
                    let unlike = OpenError::setting(COMPARE);
                    for (count, copied, salts, answer) in [
                        (1, 1, SALTS, REFUSED),
                        (1, 2, SALTS, unlike.clone()),
                        (1, 1, [9; 8], unlike),
                        (0, 1, [9; 8], REFUSED),
                    ] {
                        let mut index = admitting(count, salts, sums[count as usize]);
                        index[96..].copy_from_slice(&u32::to_ne_bytes(copied));
                        let what = format!("a count of {count}, {copied} copied, {salts:?}");
                        assert_eq!(compared(&dir, &log, index), (Err(answer), 0), "{what}");
                    }
                    drop(share);
                    remove(&dir);
                }

                #[test]
                fn the_refusal_skips_the_cleanup_of_an_empty_log() {
                    let dir = closed_store("settled-first-block");
                    let connection = connect(&dir);
                    connection
                        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("hold the close checkpoint");
                    reading(&connection);
                    let stands = || (len(&dir), shm(&dir).exists());
                    assert_eq!(stands(), (Some(0), true), "laid");
                    let sync = |_: &File| panic!("a sync of the cleanup");
                    let checked = Err(REFUSED);
                    let answer =
                        SqliteStore::settle(connection, clock(), false, true, None, checked, &sync);
                    assert_eq!(answer.map(drop), Err(REFUSED));
                    assert_eq!(stands(), (Some(0), true), "behind the refusal");
                    remove(&dir);
                }

                #[test]
                fn no_tail_of_a_log_that_starts_anew_is_refused() {
                    let (dir, fillings) = fillings();
                    for start in [1, 2] {
                        let (ahead, anew) = (&fillings[start - 1], &fillings[start].first);
                        let count = anew.ends[0];
                        assert!(count > 2, "{count} frames in the first commit");
                        let opens = |log: &[u8], what: &str| {
                            ahead.last.lay(log);
                            let store = SqliteStore::open(&dir, clock());
                            let store = store.unwrap_or_else(|error| panic!("{what}: {error}"));
                            let read = |record: &Record| store.get(&record.key());
                            let updated = Versioned::new(subject(1), ahead.version);
                            assert_eq!(read(&subject(1)), Ok(Some(updated)), "{what}");
                            let spilled = Versioned::new(large(1_001), 1);
                            assert_eq!(read(&large(1_001)), Ok(Some(spilled)), "{what}");
                            for filling in 1..=start + 1 {
                                let record = note(filling, 500);
                                let written = log.get(..at(count)) == Some(&anew.log[..at(count)]);
                                let stored = (filling <= start || written)
                                    .then(|| Versioned::new(record.clone(), 1));
                                assert_eq!(read(&record), Ok(stored), "note {filling}: {what}");
                            }
                        };
                        let over = |writes: &[Range<usize>]| {
                            let mut log = ahead.last.log.clone();
                            for bytes in writes {
                                log[bytes.clone()].copy_from_slice(&anew.log[bytes.clone()]);
                            }
                            log
                        };
                        let frames = (0..count).flat_map(|frame| {
                            [at(frame)..at(frame) + 24, at(frame) + 24..at(frame + 1)]
                        });
                        let writes: Vec<_> = std::iter::once(0..32).chain(frames).collect();
                        for written in 0..=writes.len() {
                            opens(
                                &over(&writes[..written]),
                                &format!("{written} writes, {start}"),
                            );
                        }
                        for frame in 0..count {
                            let alone = over(&[0..32, at(frame)..at(frame + 1)]);
                            opens(&alone, &format!("frame {frame} alone, {start}"));
                            let others = over(&[0..at(frame), at(frame + 1)..at(count)]);
                            opens(&others, &format!("all but frame {frame}, {start}"));
                        }
                        for length in [0, 1, 31, 32, at(1) - 1] {
                            opens(&anew.log[..length], &format!("{length} bytes, {start}"));
                        }
                    }
                    remove(&dir);
                }

                struct Firsts {
                    log: Vec<u8>,
                    reads: RefCell<Vec<(u64, usize)>>,
                }

                impl FileExt for Firsts {
                    fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
                        self.reads.borrow_mut().push((at, into.len()));
                        let at = usize::try_from(at).expect("an offset");
                        let bytes = self.log.get(at..at + into.len());
                        let bytes = bytes.ok_or_else(|| std::io::Error::from_raw_os_error(5))?;
                        into.copy_from_slice(bytes);
                        Ok(into.len())
                    }

                    fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
                        unreachable!("the test writes nothing")
                    }
                }

                impl crate::Log for Firsts {}

                #[test]
                fn the_test_refuses_a_numbered_frame_1_to_65_536_fillings_above_its_header() {
                    const SIZE: usize = 536;
                    const MAGIC: u32 = 0x377f_0682;
                    let judged =
                        |[magic, page, salt]: [u32; 3], count: usize, frames: &[[u32; 2]]| {
                            let mut log = vec![0; 32 + SIZE * frames.len() + SIZE - 1];
                            for (at, word) in [(0, magic), (8, page), (16, salt)] {
                                log[at..at + 4].copy_from_slice(&word.to_be_bytes());
                            }
                            for (frame, [number, first]) in frames.iter().enumerate() {
                                let at = 32 + frame * SIZE;
                                log[at..at + 4].copy_from_slice(&number.to_be_bytes());
                                log[at + 8..at + 12].copy_from_slice(&first.to_be_bytes());
                            }
                            let partial = 32 + SIZE * frames.len();
                            log[partial..partial + 12].fill(1);
                            let header = *log.first_chunk().expect("a header");
                            let behind = (32 + count * SIZE) as u64..log.len() as u64;
                            let log = Firsts {
                                log,
                                reads: RefCell::default(),
                            };
                            let answer = crate::not_as_written(&log, behind, SIZE as u64, &header);
                            let reads = log.reads.into_inner();
                            let each = |(read, found): (usize, &(u64, usize))| {
                                *found == ((32 + (count + read) * SIZE) as u64, 12)
                            };
                            assert!(reads.iter().enumerate().all(each), "{reads:?}");
                            (answer, reads.len())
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
                        let behind =
                            judged(header, 1, &[[1, 8], [1, salt], [256, first], [1, salt]]);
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
                }

                #[test]
                fn a_run_of_zero_frames_is_read_in_pieces_up_to_the_next_frame_that_holds_a_byte() {
                    const PIECE: usize = 1 << 20;
                    let judged = |frame: usize, length: usize, bytes: &[usize]| {
                        let mut log = vec![0; 32 + length];
                        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
                        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
                        log[19] = 7;
                        for at in bytes {
                            log[32 + at] = 8;
                        }
                        let (header, end) =
                            (*log.first_chunk().expect("a header"), log.len() as u64);
                        let log = Firsts {
                            log,
                            reads: RefCell::default(),
                        };
                        let answer = crate::not_as_written(&log, 32..end, frame as u64, &header);
                        (answer, log.reads.into_inner())
                    };
                    let heads = |frame: usize, frames: Range<usize>| -> Vec<_> {
                        frames.map(|n| ((32 + n * frame) as u64, 12)).collect()
                    };
                    let piece = |at: usize, length: usize| vec![((32 + at) as u64, length)];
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
                    let log = Firsts {
                        log: vec![0; 32 + 300 * 536],
                        reads: RefCell::default(),
                    };
                    let end = log.log.len() as u64;
                    assert_eq!(
                        crate::not_as_written(&log, 32..end + 1, 536, &[0; 32]),
                        Ok(false)
                    );
                    let past = end + 536;
                    let short = crate::not_as_written(&log, 32..past, 536, &[0; 32]);
                    assert_eq!(
                        short,
                        Err(OpenError::Failed {
                            step: "sync the store's log",
                            class: ErrorClass::Io,
                            code: 5
                        }),
                        "a refused read of a piece"
                    );
                }

                #[test]
                fn a_page_number_that_ends_a_piece_is_judged_with_its_salt_in_the_next_piece() {
                    const PIECE: usize = 1 << 20;
                    let (edge, over) = (1_279 * 1_025, 256 * 1_025 + PIECE);
                    assert_eq!(edge + 1, over, "the frame's first byte ends a piece");
                    let mut log = vec![0; 32 + 1_300 * 1_025];
                    log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
                    log[8..12].copy_from_slice(&512_u32.to_be_bytes());
                    log[19] = 7;
                    log[32 + edge] = 8;
                    log[32 + edge + 11] = 8;
                    let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
                    let log = Firsts {
                        log,
                        reads: RefCell::default(),
                    };
                    let answer = crate::not_as_written(&log, 32..end, 1_025, &header);
                    assert_eq!(
                        answer,
                        Ok(true),
                        "a newer frame whose first byte ends a piece"
                    );
                    let reads = log.reads.into_inner();
                    let behind = [((32 + 256 * 1_025) as u64, PIECE), ((32 + edge) as u64, 12)];
                    assert_eq!(reads[256..], behind, "one piece, then the frame's 12 bytes");
                }

                #[test]
                fn a_frame_that_holds_a_byte_starts_the_count_of_zero_frames_anew() {
                    let mut log = vec![0; 32 + 400 * 536];
                    log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
                    log[8..12].copy_from_slice(&512_u32.to_be_bytes());
                    log[19] = 7;
                    log[32 + 100 * 536 + 11] = 7;
                    let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
                    let log = Firsts {
                        log,
                        reads: RefCell::default(),
                    };
                    let answer = crate::not_as_written(&log, 32..end, 536, &header);
                    assert_eq!(answer, Ok(false), "a salt and no page number");
                    let heads = (0..357).map(|n| ((32 + n * 536) as u64, 12));
                    let piece = ((32 + 357 * 536) as u64, 43 * 536);
                    let reads: Vec<_> = heads.chain([piece]).collect();
                    assert!(
                        log.reads.into_inner() == reads,
                        "256 zero frames behind the frame that holds a byte"
                    );
                }

                #[test]
                fn the_refusal_leaves_the_main_files_time_as_it_was() {
                    let (dir, fillings) = fillings();
                    let present = &fillings[2].last;
                    let mut log = present.log[..at(present.ends[0])].to_vec();
                    log[..4_096].copy_from_slice(&fillings[1].last.log[..4_096]);
                    present.lay(&log);
                    let path = dir.join(FILE_NAME);
                    let file = File::options().write(true).open(&path);
                    let file = file.expect("open the main file");
                    file.set_modified(fixed())
                        .expect("set the main file's time");
                    drop(file);
                    let opened = SqliteStore::open(&dir, clock()).map(drop);
                    assert_eq!(opened, Err(REFUSED), "refused");
                    let main = fs::read(&path).expect("read the main file");
                    assert!(main == present.main, "the main file keeps its bytes");
                    assert!(read_log(&dir, u64::MAX) == log, "the log keeps its bytes");
                    let time = fs::metadata(&path).and_then(|found| found.modified());
                    assert_eq!(time.ok(), Some(fixed()), "the main file's time");
                    remove(&dir);
                }
            }
        }
    }

    mod standing_files {
        use std::cell::Cell;
        use std::ffi::OsString;
        use std::fs::{self, File, OpenOptions};
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use std::path::Path;

        use super::super::{clock, fresh, remove};
        use super::open_empties_the_log::{holds, logged_store};
        use super::{closed_store, log};
        use crate::{
            ErrorClass, FILE_NAME, OpenError, SqliteStore, one_name_and_owner, owner_only,
            preflight,
        };

        const OPEN_FILE: &str = "open the store file";
        const LOG_LENGTH: &str = "check the log's length";
        const OWNER: &str = "check a store file's owner";
        const JOURNAL: &str = "refuse a rollback journal beside the store file";

        fn refused(step: &'static str) -> OpenError {
            OpenError::Failed {
                step,
                class: ErrorClass::Other,
                code: 0,
            }
        }

        fn set_mode(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set the mode");
        }

        fn mode(path: &Path) -> u32 {
            fs::symlink_metadata(path).expect("read the mode").mode() & 0o777
        }

        fn standing(path: &Path) -> bool {
            match fs::symlink_metadata(path) {
                Ok(_) => true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => panic!("read an entry's metadata: {error}"),
            }
        }

        type Listed = (OsString, u64, u64, u32, u64);

        fn entries(dir: &Path) -> Vec<Listed> {
            let listed = |name: OsString, path: &Path| {
                let found = fs::symlink_metadata(path).expect("read an entry's metadata");
                (name, found.ino(), found.nlink(), found.mode(), found.len())
            };
            let mut all: Vec<_> = fs::read_dir(dir)
                .expect("read the directory")
                .map(|found| {
                    let found = found.expect("read an entry");
                    listed(found.file_name(), &found.path())
                })
                .collect();
            all.push(listed(".".into(), dir));
            all.sort();
            all
        }

        fn counted(dir: &Path) -> (Result<SqliteStore, OpenError>, usize) {
            let opens = Cell::new(0);
            let open = |path: &Path| {
                opens.set(opens.get() + 1);
                File::open(path)
            };
            let store = SqliteStore::enter(dir, clock(), &open, &File::sync_all);
            (store, opens.get())
        }

        fn read(path: &Path) -> Vec<u8> {
            fs::read(path).expect("read a file")
        }

        fn contents(dir: &Path, skipped: &str) -> Vec<(OsString, Vec<u8>)> {
            let mut all: Vec<_> = fs::read_dir(dir)
                .expect("read the directory")
                .map(|found| found.expect("read an entry"))
                .filter(|found| found.file_type().expect("read an entry's type").is_file())
                .filter(|found| found.file_name() != skipped)
                .map(|found| (found.file_name(), read(&found.path())))
                .collect();
            all.sort();
            all
        }

        #[test]
        fn an_empty_masked_log_stands_at_0600_ahead_of_the_directory_handle_and_the_record_reads() {
            for (masked, main) in [
                (0o000, 0o600),
                (0o400, 0o600),
                (0o200, 0o600),
                (0o400, 0o700),
            ] {
                let dir = closed_store("masked-empty-log");
                let row = format!("{masked:o} beside {main:o}");
                set_mode(&dir.join(FILE_NAME), main);
                let path = log(&dir);
                File::create_new(&path).expect("make an empty log");
                set_mode(&path, masked);
                let made = fs::symlink_metadata(&path).expect("read the log").ino();
                let index = dir.join(format!("{FILE_NAME}-shm"));
                let journal = dir.join(format!("{FILE_NAME}-journal"));
                let skipped = format!("{FILE_NAME}-wal");
                for (blocker, planted, step) in
                    [(&journal, 0o600, JOURNAL), (&index, 0o400, OPEN_FILE)]
                {
                    File::create_new(blocker).expect("make a blocking file");
                    if blocker == &index {
                        fs::write(blocker, [0]).expect("write the index's one byte");
                    }
                    set_mode(blocker, planted);
                    let before = (entries(&dir), contents(&dir, &skipped));
                    let (answer, opens) = counted(&dir);
                    assert_eq!(
                        (answer.map(drop), opens),
                        (Err(refused(step)), 0),
                        "{row}: {step} beside the empty masked log answers ahead of the repair"
                    );
                    assert!(
                        (entries(&dir), contents(&dir, &skipped)) == before,
                        "{row}: the log keeps its mode and every file its bytes"
                    );
                    fs::remove_file(blocker).expect("remove the blocking file");
                }
                let seen = Cell::new(None);
                let open = |at: &Path| {
                    let found = fs::symlink_metadata(&path).expect("the log stands");
                    let state = (found.ino(), found.len(), found.mode() & 0o777);
                    seen.set(Some((state, standing(&index))));
                    File::open(at)
                };
                let store = SqliteStore::enter(&dir, clock(), &open, &File::sync_all)
                    .unwrap_or_else(|error| panic!("{row}: the store opens: {error}"));
                assert_eq!(
                    seen.get(),
                    Some(((made, 0, 0o600), false)),
                    "{row}: when the directory's handle opens, the same empty log stands at 0600 and no \
                     index stands"
                );
                assert_eq!(
                    mode(&path),
                    main,
                    "{row}: behind the open the engine gives the empty log the store file's mode"
                );
                assert!(holds(&store, 1), "{row}: the record reads");
                assert_eq!(store.fault(), None, "{row}: the handle has no fault");
                drop(store);
                remove(&dir);
            }
        }

        /// When `owner_only` sets the mode to `OWNER_FILE`, the permission write clears the sticky bit planted beside
        /// 0600. The test detects the permission write by checking the sticky bit independently of `ctime`. Linux
        /// lets a file's owner set that bit, and the case needs a file system under the tests' directory that keeps it.
        #[cfg(target_os = "linux")]
        #[test]
        fn an_empty_log_at_0600_is_left_as_found_ahead_of_the_directory_handle() {
            let dir = closed_store("empty-log-at-0600");
            let path = log(&dir);
            File::create_new(&path).expect("make an empty log");
            set_mode(&path, 0o1600);
            let planted = fs::symlink_metadata(&path).expect("read the planted log");
            assert_eq!(
                planted.mode() & 0o7777,
                0o1600,
                "the planted log holds 0600 in its nine bits and the sticky bit beside them"
            );
            let seen = Cell::new(None);
            let open = |at: &Path| {
                let found = fs::symlink_metadata(&path).expect("the log stands");
                let state = (found.len(), found.mode() & 0o7777);
                seen.set(Some((
                    found.ino(),
                    state,
                    found.ctime(),
                    found.ctime_nsec(),
                )));
                File::open(at)
            };
            let store = SqliteStore::enter(&dir, clock(), &open, &File::sync_all)
                .unwrap_or_else(|error| panic!("the store opens: {error}"));
            assert_eq!(
                seen.get(),
                Some((
                    planted.ino(),
                    (0, 0o1600),
                    planted.ctime(),
                    planted.ctime_nsec()
                )),
                "when the directory's handle opens, the empty log keeps its inode, its mode and its time of change"
            );
            drop(store);
            remove(&dir);
        }

        #[test]
        fn a_log_that_holds_frames_at_a_masked_mode_is_refused_and_keeps_its_frames() {
            for masked in [0o200, 0o400, 0o000] {
                let dir = logged_store("masked-log-with-frames");
                let path = log(&dir);
                let files = contents(&dir, "");
                set_mode(&path, masked);
                let before = entries(&dir);
                let (answer, opens) = counted(&dir);
                assert_eq!(
                    (answer.map(drop), opens),
                    (Err(refused(OPEN_FILE)), 0),
                    "{masked:o}: the refusal comes ahead of the directory's handle"
                );
                assert_eq!(entries(&dir), before, "{masked:o}: the listing as found");
                set_mode(&path, 0o600);
                assert!(
                    contents(&dir, "") == files,
                    "{masked:o}: the log keeps its frames and every other file its bytes"
                );
                let store = SqliteStore::open(&dir, clock())
                    .unwrap_or_else(|error| panic!("{masked:o}: the store opens: {error}"));
                assert!(
                    holds(&store, 1) && holds(&store, 2),
                    "{masked:o}: both records read"
                );
                drop(store);
                remove(&dir);
            }
        }

        #[test]
        fn open_refuses_a_store_file_with_a_second_name_ahead_of_the_directory_handle() {
            let dir = closed_store("second-name-of-the-store-file");
            let outside = fresh("second-name-of-the-store-file-outside");
            fs::create_dir(&outside).expect("make the second name's directory");
            set_mode(&outside, 0o700);
            let (main, second) = (dir.join(FILE_NAME), outside.join(FILE_NAME));
            let single = fs::symlink_metadata(&main).expect("read the store file");
            fs::hard_link(&main, &second).expect("a second name");
            let found = fs::symlink_metadata(&main).expect("read the store file");
            let (own, other) = (single.uid(), single.uid() ^ 1);
            assert_eq!(
                [
                    one_name_and_owner(&single, own),
                    one_name_and_owner(&single, other),
                    one_name_and_owner(&found, other)
                ],
                [Ok(()), Err(refused(OWNER)), Err(OpenError::NotRegularFile)],
                "one name of this user's, one name of another's, and two names of another's"
            );
            let bytes = read(&main);
            let before = [&dir, &outside].map(|at| entries(at));
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(OpenError::NotRegularFile), 0),
                "the count answers ahead of the directory's handle"
            );
            assert_eq!([&dir, &outside].map(|at| entries(at)), before);
            assert!(read(&main) == bytes, "the store file keeps its bytes");
            set_mode(&main, 0o640);
            let masked = [&dir, &outside].map(|at| entries(at));
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(OpenError::NotRegularFile), 0),
                "the count answers ahead of a group bit"
            );
            assert_eq!([&dir, &outside].map(|at| entries(at)), masked);
            assert_eq!(read(&main), bytes);
            set_mode(&main, 0o600);
            assert_eq!([&dir, &outside].map(|at| entries(at)), before);
            fs::remove_file(&second).expect("remove the second name");
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(|store| holds(&store, 1)), opens),
                (Ok(true), 1),
                "with one name the store opens and reads its record"
            );
            let path = log(&dir);
            File::create_new(&path).expect("make an empty log");
            set_mode(&path, 0o400);
            fs::hard_link(&path, outside.join(format!("{FILE_NAME}-wal"))).expect("a second name");
            let before = [&dir, &outside].map(|at| entries(at));
            let bytes = (read(&main), read(&path));
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(OpenError::NotRegularFile), 0),
                "an empty masked log with a second name keeps its landed answer"
            );
            assert_eq!(
                preflight(&path),
                Err(OpenError::NotRegularFile),
                "on the adopted route the count answers ahead of a file of 0 bytes"
            );
            assert_eq!([&dir, &outside].map(|at| entries(at)), before);
            assert!(
                (read(&main), read(&path)) == bytes,
                "both files keep their bytes"
            );
            fs::remove_file(outside.join(format!("{FILE_NAME}-wal")))
                .expect("remove the log's second name");
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(|store| holds(&store, 1)), opens),
                (Ok(true), 1),
                "with one name the store opens beside its empty masked log and reads its record"
            );
            remove(&outside);
            remove(&dir);
        }

        #[test]
        fn the_repair_s_second_read_passes_a_vanished_name_and_refuses_new_bytes_or_another_file() {
            let dir = fresh("the-repair-s-second-read");
            fs::create_dir(&dir).expect("make the directory");
            set_mode(&dir, 0o700);
            let path = log(&dir);
            let made = |at: &Path, mode: u32| {
                drop(File::create_new(at).expect("make an empty file"));
                set_mode(at, mode);
                fs::symlink_metadata(at).expect("read the file")
            };
            let found = made(&path, 0o400);
            fs::remove_file(&path).expect("the name vanishes");
            assert_eq!(owner_only(&path, &found), Ok(()), "a vanished name");
            assert!(!standing(&path), "the name stays absent");

            for bytes in [&b"a"[..], b"a frame"] {
                let found = made(&path, 0o400);
                set_mode(&path, 0o600);
                fs::write(&path, bytes).expect("the same file gains bytes");
                set_mode(&path, 0o400);
                let before = (entries(&dir), read(&path));
                assert_eq!(
                    owner_only(&path, &found),
                    Err(refused(OPEN_FILE)),
                    "{} bytes at 0400",
                    bytes.len()
                );
                assert_eq!(
                    (entries(&dir), read(&path)),
                    before,
                    "{} bytes at 0400 as found",
                    bytes.len()
                );
                set_mode(&path, 0o600);
                assert_eq!(owner_only(&path, &found), Ok(()), "bytes at 0600");
                assert_eq!((mode(&path), read(&path)), (0o600, bytes.to_vec()));
                fs::remove_file(&path).expect("remove the log");
            }

            let other = dir.join(format!("{FILE_NAME}-shm"));
            for planted in [0o400, 0o600] {
                let found = made(&path, 0o400);
                made(&other, planted);
                fs::rename(&other, &path).expect("another file takes the name");
                let before = entries(&dir);
                assert_eq!(
                    owner_only(&path, &found),
                    Err(refused(OPEN_FILE)),
                    "another file at {planted:o}"
                );
                assert_eq!(
                    entries(&dir),
                    before,
                    "another file at {planted:o} as found"
                );
                fs::remove_file(&path).expect("remove the other file");
            }

            let second = dir.join(FILE_NAME);
            for planted in [0o400, 0o600] {
                let found = made(&path, 0o400);
                set_mode(&path, planted);
                fs::hard_link(&path, &second).expect("a second name");
                let before = entries(&dir);
                assert_eq!(
                    owner_only(&path, &found),
                    Err(refused(OPEN_FILE)),
                    "a second name at {planted:o}"
                );
                assert_eq!(
                    entries(&dir),
                    before,
                    "a second name at {planted:o} as found"
                );
                fs::remove_file(&second).expect("remove the second name");
                fs::remove_file(&path).expect("remove the log");
            }

            let found = made(&path, 0o400);
            fs::rename(&path, &second).expect("the log's file moves to another name");
            std::os::unix::fs::symlink(&second, &path).expect("a link at the log's name");
            let before = entries(&dir);
            assert_eq!(
                owner_only(&path, &found),
                Err(OpenError::NotRegularFile),
                "a link to the same file"
            );
            assert_eq!(entries(&dir), before, "the link and its target as found");
            remove(&dir);
        }

        #[test]
        fn a_link_at_the_log_s_name_passes_the_preflight_at_a_text_past_the_frame_bound() {
            let dir = closed_store("long-log-link");
            let (main, path) = (dir.join(FILE_NAME), log(&dir));
            crate::FRAMES.with(|bound| bound.set(0));
            let text = "t".repeat(32 + 536);
            std::os::unix::fs::symlink(&text, &path).expect("a link at the log's name");
            let found = fs::symlink_metadata(&path).expect("read the link");
            assert_eq!(found.len(), 568, "the link's length");
            assert_eq!(preflight(&main), Ok(()), "a link of that length");
            fs::remove_file(&path).expect("remove the link");
            fs::write(&path, &text).expect("a log of that length");
            let long = Err(refused(LOG_LENGTH));
            assert_eq!(preflight(&main), long, "a file of that length");
            remove(&dir);
        }

        #[test]
        fn a_log_past_the_frame_bound_is_refused_ahead_of_the_directory_handle() {
            const AT_THE_BOUND: u64 = 32 + 268_402_654 * 536;
            let dir = logged_store("log-past-the-frame-bound");
            let (path, main) = (log(&dir), dir.join(FILE_NAME));
            let skipped = format!("{FILE_NAME}-wal");
            let (frames, files) = (read(&path), contents(&dir, &skipped));
            let sized = |length: u64| {
                let file = OpenOptions::new().write(true).open(&path);
                let file = file.expect("open the log to set its length");
                file.set_len(length).expect("set the log's length");
            };
            sized(AT_THE_BOUND + 536);
            let before = entries(&dir);
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(refused(LOG_LENGTH)), 0),
                "one smallest frame past the bound answers ahead of the directory's handle"
            );
            assert_eq!(
                preflight(&main),
                Err(refused(LOG_LENGTH)),
                "the adopted route's preflight"
            );
            assert_eq!(entries(&dir), before, "the listing as found");
            assert!(
                contents(&dir, &skipped) == files,
                "every file but the log keeps its bytes"
            );
            let second = dir.join("second-name");
            for (named, row) in [(&path, "the log"), (&main, "the store file")] {
                fs::hard_link(named, &second).expect("a second name");
                let linked = entries(&dir);
                let (answer, opens) = counted(&dir);
                assert_eq!(
                    (answer.map(drop), opens),
                    (Err(OpenError::NotRegularFile), 0),
                    "a second name of {row} answers ahead of the log's length on the direct route"
                );
                assert_eq!(entries(&dir), linked);
                for (name, bytes) in &files {
                    assert_eq!(&read(&dir.join(name)), bytes);
                }
                fs::remove_file(&second).expect("remove the second name");
            }
            fs::hard_link(&main, &second).expect("a second name");
            let linked = (entries(&dir), contents(&dir, &skipped));
            assert_eq!(
                preflight(&main),
                Err(OpenError::NotRegularFile),
                "a second name of the store file answers ahead of the log's length on the adopted route"
            );
            assert_eq!((entries(&dir), contents(&dir, &skipped)), linked);
            fs::remove_file(&second).expect("remove the second name");
            let kept = dir.join("kept-store-file");
            fs::rename(&main, &kept).expect("move the store file");
            fs::write(&main, [0]).expect("a store file of one byte");
            set_mode(&main, 0o600);
            let snapshot = || (entries(&dir), contents(&dir, &skipped));
            let planted = snapshot();
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(refused(LOG_LENGTH)), 0),
                "the log's length answers ahead of a store file of one byte on the direct route"
            );
            assert_eq!(snapshot(), planted);
            assert_eq!(
                preflight(&main),
                Err(refused(LOG_LENGTH)),
                "the log's length answers ahead of a store file of one byte on the adopted route"
            );
            assert_eq!(snapshot(), planted);
            fs::remove_file(&main).expect("remove the store file of one byte");
            fs::rename(&kept, &main).expect("move the store file back");
            assert_eq!(
                entries(&dir),
                before,
                "the listing as found behind the rows"
            );
            set_mode(&path, 0o640);
            let before = entries(&dir);
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(refused(LOG_LENGTH)), 0),
                "the length answers ahead of a group bit"
            );
            assert_eq!(entries(&dir), before, "the listing at 0640 as found");
            assert!(
                contents(&dir, &skipped) == files,
                "every file but the log keeps its bytes at 0640"
            );
            sized(AT_THE_BOUND + 535);
            let partial = snapshot();
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(OpenError::ModeBits), 0),
                "the last byte before the next whole frame passes the length on the direct route"
            );
            assert_eq!(snapshot(), partial);
            set_mode(&path, 0o600);
            assert_eq!(preflight(&main), Ok(()), "a part of the next frame passes");
            sized(AT_THE_BOUND + 536);
            let moved = dir.join("moved-log");
            fs::rename(&path, &moved).expect("move the log");
            std::os::unix::fs::symlink(&moved, &path).expect("a link at the log's name");
            let linked = entries(&dir);
            assert_eq!(preflight(&main), Ok(()), "the preflight follows no link");
            let (answer, opens) = counted(&dir);
            assert_eq!(
                (answer.map(drop), opens),
                (Err(OpenError::NotRegularFile), 0),
                "a link at the log's name on the direct route"
            );
            assert_eq!(entries(&dir), linked);
            assert_eq!(fs::read_link(&path).expect("read the link"), moved);
            for (name, bytes) in &files {
                assert_eq!(&read(&dir.join(name)), bytes);
            }
            fs::remove_file(&path).expect("remove the link");
            fs::rename(&moved, &path).expect("move the log back");
            sized(AT_THE_BOUND);
            assert_eq!(preflight(&main), Ok(()), "the bound's own length passes");
            sized(u64::try_from(frames.len()).expect("a length"));
            assert!(read(&path) == frames, "the log's bytes are its frames");
            let store = SqliteStore::open(&dir, clock()).expect("the store opens");
            assert!(holds(&store, 1) && holds(&store, 2), "both records read");
            drop(store);
            remove(&dir);
        }
    }

    mod a_pair_of_two_lives {
        use std::collections::BTreeSet;
        use std::fs::{self, File};
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::path::Path;

        use rusqlite::Connection;
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        use tod_core::ports::record_store::{Expect, RecordStore, Transaction};

        use super::super::{clock, connect, remove, subject};
        use super::open_empties_the_log::{commit_frame, locks, put, write_image};
        use super::{closed_store, log};
        use crate::{
            FILE_NAME, PIECE, SqliteStore, checksum, read_held, read_pair, same_file, uncovered,
            walk,
        };

        const PAGE: usize = 4_096;
        const FRAME: usize = PAGE + 24;

        const fn frame(n: usize) -> usize {
            32 + n * FRAME
        }

        fn word(bytes: &[u8], at: usize) -> u32 {
            u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
        }

        #[derive(Clone)]
        struct Files {
            main: Vec<u8>,
            log: Vec<u8>,
            index: Vec<u8>,
        }

        impl Files {
            fn of(dir: &Path) -> Self {
                let read = |end| fs::read(dir.join(format!("{FILE_NAME}{end}"))).expect("a file");
                Self {
                    main: read(""),
                    log: read("-wal"),
                    index: read("-shm"),
                }
            }

            fn frame(&self, n: usize) -> (usize, usize) {
                let size = match usize::from(u16::from_be_bytes([self.main[16], self.main[17]])) {
                    1 => 65_536,
                    size => size,
                };
                (32 + n * (size + 24), size)
            }

            fn pass(&mut self, n: usize) {
                self.pass_front(n, self.frame(n).1);
            }

            fn pass_front(&mut self, n: usize, length: usize) {
                let (at, size) = self.frame(n);
                let page = usize::try_from(word(&self.log, at)).expect("a page's number");
                let image = &self.log[at + 24..][..length];
                let stands = &mut self.main[(page - 1) * size..][..length];
                assert!(stands != image, "frame {n} holds another image");
                stands.copy_from_slice(image);
            }

            fn seal(&mut self, n: usize, behind: usize) {
                let ((at, size), (ahead, _)) = (self.frame(n), self.frame(behind));
                let big = self.log[3] & 1 == 1;
                let sum = [word(&self.log, ahead + 16), word(&self.log, ahead + 20)];
                let sum = checksum(sum, &self.log[at..at + 8], big);
                let sum = checksum(sum, &self.log[at + 24..][..size], big);
                self.log[at + 16..at + 24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
            }

            fn count(&mut self, copied: u32) {
                self.index[96..100].copy_from_slice(&copied.to_ne_bytes());
            }

            fn uncommit(&mut self, n: usize) {
                let at = self.frame(n).0;
                self.log[at + 4..at + 8].fill(0);
            }
        }

        fn image(main: &[u8], log: &[u8], index: &[u8]) -> std::path::PathBuf {
            let files = [("", main), ("-wal", log), ("-shm", index)];
            let files = files.map(|(end, bytes)| (format!("{FILE_NAME}{end}"), bytes.to_vec()));
            write_image("pair", &files)
        }

        fn answer(main: &[u8], log: &[u8], index: &[u8]) -> Option<&'static str> {
            let dir = image(main, log, index);
            let read = read_pair(&dir.join(FILE_NAME));
            remove(&dir);
            read
        }

        fn read(files: &Files) -> Option<&'static str> {
            answer(&files.main, &files.log, &files.index)
        }

        fn unindexed(main: &[u8], log: &[u8]) -> Option<&'static str> {
            let dir = image(main, log, &[]);
            fs::remove_file(dir.join(format!("{FILE_NAME}-shm"))).expect("take the index away");
            let read = read_pair(&dir.join(FILE_NAME));
            remove(&dir);
            read
        }

        fn recovered(files: &Files, query: &str) -> i64 {
            let dir = image(&files.main, &files.log, &files.index);
            let engine = Connection::open(dir.join(FILE_NAME)).expect("the engine opens");
            let found = engine.query_row(query, [], |row| row.get(0));
            engine.close().expect("a clean close");
            remove(&dir);
            found.expect("a value")
        }

        fn held(dir: &Path) -> Connection {
            let connection = connect(dir);
            connection
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the close checkpoint");
            connection
        }

        fn grow(store: &SqliteStore) {
            for from in [100, 200, 300, 400] {
                let puts = (from..from + 64).fold(Transaction::new(), |puts, draw| {
                    puts.put(subject(draw), Expect::Absent)
                });
                store.commit(puts).expect("commit the records");
            }
        }

        fn main_of(dir: &Path) -> Vec<u8> {
            fs::read(dir.join(FILE_NAME)).expect("the main file")
        }

        fn older_main() -> (Vec<u8>, Files) {
            let dir = closed_store("pair-grown");
            let older = main_of(&dir);
            let store = SqliteStore::open(&dir, clock()).expect("the store opens");
            grow(&store);
            drop(store);
            assert!(!log(&dir).exists(), "a clean close removes the log");
            let more = (main_of(&dir).len() - older.len()) / PAGE;
            assert!(more >= 8, "the main file grew by {more} pages");
            let writer = SqliteStore::from_connection(held(&dir), clock()).expect("the writer");
            writer.commit(put(1_000)).expect("commit one record more");
            drop(writer);
            let files = Files::of(&dir);
            let frames = (files.log.len() - 32) / FRAME;
            assert!(0 < frames && frames < more, "{frames} frames, {more} pages");
            remove(&dir);
            (older, files)
        }

        fn whole_pass(connection: &Connection) -> [u32; 3] {
            let pass = connection.query_row("PRAGMA main.wal_checkpoint(FULL)", [], |row| {
                Ok([row.get(0)?, row.get(1)?, row.get(2)?])
            });
            pass.expect("a whole pass")
        }

        #[derive(Clone, Copy, PartialEq)]
        enum Second {
            Passes,
            PassesAndCommits,
            PassesAndCommitsTwice,
        }

        fn lives(marks: u16, second: Second) -> (Files, Files) {
            let dir = closed_store("pair-marks");
            lives_of(&dir, marks, second, |connection, _| {
                commit_frame(connection)
            })
        }

        fn lives_of(
            dir: &Path,
            marks: u16,
            then: Second,
            write: impl Fn(&Connection, u16),
        ) -> (Files, Files) {
            let older = main_of(dir);
            let first = held(dir);
            let sync = first.pragma_update(None, "synchronous", "OFF");
            sync.expect("no sync of the first life's commits");
            for n in 0..marks {
                write(&first, n);
            }
            drop(first);
            let first = Files::of(dir);
            assert!(first.main == older, "no pass of the first life");
            let end = first.frame(usize::from(marks)).0;
            assert_eq!(first.log.len(), end, "a frame for each mark");
            let second = held(dir);
            let count = u32::from(marks);
            assert_eq!(whole_pass(&second), [0, count, count]);
            let more = match then {
                Second::Passes => 0,
                Second::PassesAndCommits => 1,
                Second::PassesAndCommitsTwice => 2,
            };
            for n in marks..marks + more {
                write(&second, n);
            }
            drop(second);
            let second = Files::of(dir);
            remove(dir);
            assert_eq!(second.main.len(), older.len(), "the file's size is kept");
            assert_eq!(second.log.len(), first.log.len(), "each frame stands");
            let anew = second.log[..32] != first.log[..32];
            assert_eq!(anew, then != Second::Passes, "a log anew");
            (first, second)
        }

        fn wide_store(size: u32) -> std::path::PathBuf {
            let dir = closed_store("pair-wide");
            let wide = connect(&dir);
            wide.execute_batch(&format!(
                "PRAGMA journal_mode = DELETE; PRAGMA page_size = {size}; VACUUM;
                 PRAGMA journal_mode = WAL;
                 CREATE TABLE wide (body BLOB NOT NULL); INSERT INTO wide VALUES (zeroblob({size} - 384));"
            ))
            .expect("a store of wider pages");
            drop(wide);
            dir
        }

        fn write_wide(connection: &Connection, n: u16) {
            let length =
                connection.query_row("SELECT length(body) FROM wide", [], |row| row.get(0));
            let length: u32 = length.expect("the row's length");
            let mark = u8::try_from(n).expect("a mark") + 1;
            let body = vec![mark; usize::try_from(length).expect("a length")];
            connection
                .execute("UPDATE wide SET body = ?1", [body])
                .expect("commit a frame of the wide table");
        }

        #[test]
        fn a1_cover_tells_an_older_main_file_that_lacks_pages_its_log_counts() {
            let (older, files) = older_main();
            assert_eq!(answer(&older, &files.log, &files.index), Some("cover"));
            assert_eq!(unindexed(&older, &files.log), Some("cover"), "no index");
            assert_eq!(read(&files), None, "the later main file");
            let frames = (files.log.len() - 32) / FRAME;
            let named: BTreeSet<u32> = (0..frames).map(|n| word(&files.log, frame(n))).collect();
            let last = word(&files.log, frame(frames - 1) + 4);
            let lacked = (1..=last).rev().find(|page| !named.contains(page));
            let lacked = lacked.expect("a page that no frame names");
            let lacked = usize::try_from(lacked).expect("a page's number");
            let whole = lacked * PAGE;
            assert!(
                whole <= files.main.len(),
                "the main file holds page {lacked}"
            );
            let cut = answer(&files.main[..whole - 1], &files.log, &files.index);
            assert_eq!(cut, Some("cover"), "a last page that lacks one byte");
        }

        #[test]
        fn a2_index_tells_an_older_main_file_that_lacks_frames_its_index_counts_as_copied() {
            let (first, second) = lives(3, Second::Passes);
            let read = answer(&first.main, &first.log, &second.index);
            assert_eq!(read, Some("index"));
            let cut = &first.log[..frame(2) + 1_000];
            let kept = answer(&first.main, cut, &first.index);
            assert_eq!(kept, None, "a log that ends inside its third frame");
            let told = answer(&first.main, cut, &second.index);
            assert_eq!(told, Some("index"), "the two whole frames of that log");
        }

        #[test]
        fn a3_tail_tells_an_older_main_file_that_lacks_a_left_over_frames_page() {
            let (first, second) = lives(4, Second::PassesAndCommits);
            let read = |index: &[u8]| answer(&first.main, &second.log, index);
            assert_eq!(read(&second.index), Some("tail"));
            assert_eq!(read(&second.index[..100]), Some("tail"), "a short index");
            assert_eq!(
                unindexed(&first.main, &second.log),
                Some("tail"),
                "no index"
            );
            let (first, mut six) = lives(6, Second::PassesAndCommits);
            let mut ended = six.clone();
            ended.log.copy_within(16..24, frame(4) + 8);
            assert_eq!(
                self::read(&ended),
                None,
                "older frames ahead of such a frame"
            );
            let sound = six.main.clone();
            six.main = first.main;
            let told = Some("tail");
            let salt = word(&six.log, 16).wrapping_sub(2).to_be_bytes();
            let mut other = six.clone();
            other.log[frame(5) + 8..frame(5) + 12].copy_from_slice(&salt);
            assert_eq!(self::read(&other), told, "ahead of an older first salt");
            let mut other = six.clone();
            other.log[frame(5) + 12] ^= 1;
            assert_eq!(self::read(&other), told, "ahead of another second salt");
            six.log.copy_within(16..24, frame(1) + 8);
            assert_eq!(
                self::read(&six),
                told,
                "behind a frame of the header's salts"
            );
            six.pass(1);
            assert_eq!(self::read(&six), told, "that frame fails the checksum");
            six.log
                .copy_within(frame(3) + 8..frame(3) + 16, frame(1) + 8);
            six.log.copy_within(16..24, frame(2) + 8);
            assert_eq!(self::read(&six), told, "on both sides of such a frame");
            six.main = sound;
            six.log[frame(3)..frame(3) + 4].copy_from_slice(&1_u32.to_be_bytes());
            assert_eq!(self::read(&six), None, "a cut header behind such a frame");
        }

        #[test]
        fn a4_a_pair_that_one_life_left_is_told_by_no_read() {
            let (first, mut second) = lives(3, Second::Passes);
            assert_eq!(read(&first), None, "a kill at rest");
            assert_eq!(read(&second), None, "a kill between a pass and a commit");
            second.count(2);
            assert_eq!(read(&second), None, "a kill inside a second pass");
            let (first, restarted) = lives(5, Second::PassesAndCommits);
            assert_eq!(
                read(&restarted),
                None,
                "a kill behind a log that started anew"
            );
            for (length, place) in [
                (32, "a new log header ahead of the whole generation before"),
                (56, "a new frame header ahead of an old page"),
            ] {
                let log = [&restarted.log[..length], &first.log[length..]].concat();
                let sound = answer(&restarted.main, &log, &restarted.index);
                assert_eq!(sound, None, "{place}");
                let told = answer(&first.main, &log, &restarted.index);
                assert_eq!(told, Some("tail"), "{place}: an older main file");
            }
            let mut anew = restarted.clone();
            anew.pass(0);
            assert_eq!(read(&anew), None, "a kill inside the next pass");
            anew.count(1);
            assert_eq!(read(&anew), None, "a kill behind the next pass");
            let mut cut = restarted.clone();
            cut.uncommit(4);
            cut.seal(4, 3);
            let behind = "a frame of the generation before, behind its last commit frame";
            assert_eq!(read(&cut), Some("tail"), "{behind}: its image");
            cut.pass(3);
            assert_eq!(read(&cut), None, "{behind}");
            let mut mixed = restarted.clone();
            for n in [3, 4] {
                mixed.log[frame(n) + 12] ^= 1;
            }
            mixed.pass(2);
            assert_eq!(read(&mixed), None, "frames of a third pair of salts");
            let mut old = restarted;
            let salt = word(&old.log, 16).wrapping_sub(2).to_be_bytes();
            for n in 1..5 {
                old.log[frame(n) + 8..frame(n) + 12].copy_from_slice(&salt);
            }
            old.pass(2);
            assert_eq!(read(&old), None, "frames of two generations before");
            let dir = closed_store("pair-covered");
            let older = main_of(&dir);
            let writer = SqliteStore::from_connection(held(&dir), clock()).expect("the writer");
            grow(&writer);
            drop(writer);
            let files = Files::of(&dir);
            assert!(files.main == older, "no pass of the writer");
            assert_eq!(read(&files), None, "the log names each page past the end");
            let passed = held(&dir);
            let [busy, frames, copied] = whole_pass(&passed);
            assert_eq!([busy, frames], [0, copied], "each frame is copied");
            drop(passed);
            let mut files = Files::of(&dir);
            remove(&dir);
            assert_eq!(
                read(&files),
                None,
                "a kill behind the pass over those pages"
            );
            files.main.truncate(files.main.len() - PAGE);
            assert_eq!(read(&files), Some("index"), "a copied page past the end");
        }

        #[test]
        fn a5_cover_leaves_the_lock_page_out() {
            for (size, pages, last) in [(4_096, 262_144, 262_146), (512, 2_097_152, 2_097_154)] {
                let named = BTreeSet::from([u64::from(last)]);
                assert!(!uncovered(size, pages, last, &named), "pages of {size}");
                let below = uncovered(size, pages - 1, last, &named);
                assert!(below, "pages of {size}: the page below the lock page");
                let above = uncovered(size, pages, last, &BTreeSet::new());
                assert!(above, "pages of {size}: the page above the lock page");
                let whole = uncovered(size, u64::from(last), last, &BTreeSet::new());
                assert!(!whole, "pages of {size}: the main file holds each page");
            }
        }

        #[test]
        fn a6_a_link_at_the_logs_name_and_a_short_main_file_are_silence() {
            let (older, files) = older_main();
            let dir = image(&older, &files.log, &files.index);
            let (name, moved) = (log(&dir), dir.join("moved-log"));
            fs::rename(&name, &moved).expect("move the log");
            symlink(&moved, &name).expect("a link at the log's name");
            assert_eq!(read_pair(&dir.join(FILE_NAME)), None, "a link");
            fs::rename(&moved, &name).expect("move the log back over the link");
            remove(&dir);
            let short = answer(&older[..50], &files.log, &files.index);
            assert_eq!(short, None, "a main file of 50 bytes");
        }

        #[test]
        fn a7_a_log_of_more_frames_than_the_bound_is_not_walked() {
            let (first, _) = lives(3, Second::Passes);
            let dir = image(&first.main, &first.log, &first.index);
            let file = File::open(log(&dir)).expect("the log");
            let valid = |bound| walk(&file, 4_096, bound).map(|walked| walked.valid.frames.len());
            assert_eq!([valid(2), valid(3)], [None, Some(3)]);
            remove(&dir);
        }

        #[test]
        fn a8_tail_leaves_out_the_first_frame_of_the_generation_before_whose_header_was_cut() {
            let (_, mut anew) = lives(4, Second::PassesAndCommits);
            let named = word(&anew.log, frame(1));
            assert_ne!(named, 1, "the marks name another page");
            let pages = u32::try_from(anew.main.len() / PAGE).expect("a count");
            let cut = [1_u32.to_be_bytes(), pages.to_be_bytes()].concat();
            anew.log[frame(1)..frame(1) + 8].copy_from_slice(&cut);
            assert_ne!(
                anew.log[frame(2) + 4..frame(2) + 8],
                [0; 4],
                "a commit behind it"
            );
            assert_eq!(answer(&anew.main, &anew.log, &anew.index), None);
        }

        #[test]
        fn a9_index_judges_the_frames_that_its_count_covers() {
            let (first, second) = lives(3, Second::Passes);
            let mut part = Files {
                index: second.index,
                ..first
            };
            part.pass(0);
            for (count, told) in [(1, None), (2, Some("index")), (3, Some("index"))] {
                part.count(count);
                assert_eq!(read(&part), told, "a copied count of {count}");
            }
            part.count(9);
            assert_eq!(read(&part), Some("index"), "a count above the valid frames");
            let mut torn = part.clone();
            torn.index[50] ^= 1;
            assert_eq!(read(&torn), None, "two copies of the header that differ");
            let mut other = part.clone();
            for at in [32, 80] {
                other.index[at] ^= 1;
            }
            assert_eq!(read(&other), None, "the salts of another log");
            part.pass(2);
            assert_eq!(read(&part), None, "the last image under a count above");
        }

        #[test]
        fn a10_each_read_judges_a_log_of_two_pieces_and_two_pages() {
            for (then, told) in [
                (Second::Passes, "index"),
                (Second::PassesAndCommits, "tail"),
            ] {
                let dir = closed_store("pair-pieces");
                let (rest, mut files) = lives_of(&dir, 300, then, |connection, n| {
                    if n == 2 {
                        connection
                            .pragma_update(None, "user_version", 37)
                            .expect("commit a frame of page 1");
                    } else {
                        commit_frame(connection);
                    }
                });
                let page = |n| word(&files.log, frame(n));
                assert!(files.log.len() > 32 + PIECE, "a log of two pieces");
                let high = page(299);
                assert_eq!([page(2), page(3)], [1, high], "two pages");
                assert_eq!(read(&rest), None, "{told}: a kill at rest");
                assert_eq!(read(&files), None, "{told}: a kill behind the pass");
                if then == Second::PassesAndCommits {
                    let edge = PIECE / FRAME;
                    let mut failed = files.clone();
                    failed.seal(edge, 3);
                    for n in edge + 1..300 {
                        failed.seal(n, n - 1);
                    }
                    failed.pass(edge - 1);
                    let place = "a failed commit's frames from the second piece on";
                    assert_eq!(read(&failed), None, "{place}");
                    let mut passed = files.clone();
                    passed.pass(0);
                    passed.count(1);
                    assert_eq!(read(&passed), None, "a kill behind the next pass");
                    passed.main[..PAGE].copy_from_slice(&rest.main[..PAGE]);
                    assert_eq!(read(&passed), Some(told), "an older image of page 1");
                }
                files.pass(3);
                assert_eq!(
                    read(&files),
                    Some(told),
                    "an older image of the higher page"
                );
                let at = (usize::try_from(high).expect("a page's number") - 1) * PAGE;
                files.main.copy_within(..PAGE, at);
                assert_eq!(read(&files), Some(told), "the image of page 1 there");
            }
        }

        #[test]
        fn a11_tail_passes_by_a_page_that_the_main_file_does_not_hold() {
            let (first, second) = lives(4, Second::PassesAndCommits);
            let mut files = Files {
                main: first.main,
                ..second
            };
            assert_eq!(read(&files), Some("tail"), "a page that it holds");
            let past = u32::try_from(files.main.len() / PAGE).expect("a count") + 1;
            files.log[frame(2)..frame(2) + 4].copy_from_slice(&past.to_be_bytes());
            files.seal(2, 1);
            files.seal(3, 2);
            assert_eq!(read(&files), None, "the page behind its last");
        }

        #[test]
        fn a12_the_valid_frames_end_where_the_engines_do() {
            let (first, _) = lives(3, Second::Passes);
            let valid = |edit: &dyn Fn(&mut Files)| {
                let mut files = first.clone();
                edit(&mut files);
                let dir = image(&files.main, &files.log, &files.index);
                let log = File::open(log(&dir)).expect("the log");
                let count = walk(&log, 4_096, 3).map(|walked| walked.valid.frames.len());
                remove(&dir);
                count
            };
            let zero = |files: &mut Files, at: usize| {
                files.log[frame(2) + at..frame(2) + at + 4].fill(0);
                files.seal(2, 1);
            };
            assert_eq!(valid(&|files| files.seal(2, 1)), Some(3), "as they stand");
            let edits: [(&str, usize, Option<usize>); 6] = [
                ("a stored checksum", frame(1) + 16, Some(1)),
                ("a second salt", frame(2) + 12, Some(2)),
                ("the header's checksum", 24, Some(0)),
                ("the magic", 0, None),
                ("the page size", 10, None),
                ("an image", frame(2) + 100, Some(2)),
            ];
            for (name, at, count) in edits {
                assert_eq!(valid(&|files| files.log[at] ^= 1), count, "{name}");
            }
            assert_eq!(valid(&|files| zero(files, 0)), Some(2), "page 0");
            assert_eq!(valid(&|files| zero(files, 4)), Some(2), "no commit");
        }

        #[test]
        fn the_valid_frames_of_a_log_in_either_checksum_order_are_walked() {
            let (Files { main, mut log, .. }, _) = lives(3, Second::Passes);
            for big in [false, true] {
                log[3] = 0x82 | u8::from(big);
                let mut sum = checksum([0, 0], &log[..24], big);
                log[24..32].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                for n in 0..3 {
                    sum = crate::frame_sum(sum, &log[frame(n)..frame(n + 1)], big);
                    let stored = frame(n) + 16..frame(n) + 24;
                    log[stored].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
                }
                let dir = image(&main, &log, &[]);
                let file = File::open(super::log(&dir)).expect("the log");
                let count = walk(&file, 4_096, 3).map(|walked| walked.valid.frames.len());
                assert_eq!(count, Some(3), "big-endian words: {big}");
                remove(&dir);
            }
        }

        #[test]
        fn a13_a_page_of_8192_bytes_that_a_kill_cut_is_told_by_no_read() {
            let (first, mut second) = lives_of(&wide_store(8_192), 3, Second::Passes, write_wide);
            assert_eq!(second.frame(0).1, 8_192, "the page size");
            second.count(2);
            let mut cut = second.clone();
            cut.pass(1);
            cut.pass_front(2, PAGE);
            assert_eq!(read(&cut), None, "a kill inside a second pass");
            second.pass_front(1, PAGE);
            let told = Some("index");
            assert_eq!(
                read(&second),
                told,
                "an earlier front ahead of a later rest"
            );
            second.main.clone_from(&first.main);
            second.pass_front(2, PAGE);
            assert_eq!(read(&second), told, "a front ahead of an unknown rest");
            let (first, mut anew) =
                lives_of(&wide_store(8_192), 4, Second::PassesAndCommits, write_wide);
            anew.pass_front(0, PAGE);
            assert_eq!(read(&anew), None, "a kill inside the next pass");
            anew.main = first.main;
            anew.pass_front(0, PAGE);
            let read = read(&anew);
            assert_eq!(read, Some("tail"), "a front ahead of an unknown rest");
        }

        #[test]
        fn a14_a_broken_checksum_between_two_older_frames_silences_tail() {
            let mark = |files: &Files| recovered(files, "SELECT clock_mark FROM meta");
            let (first, sound) = lives(6, Second::PassesAndCommits);
            let mut failed = sound.clone();
            failed.seal(4, 2);
            failed.seal(5, 4);
            failed.pass(3);
            assert_eq!(read(&failed), None, "the frames of two failed commits");
            failed.uncommit(4);
            failed.seal(4, 2);
            failed.seal(5, 4);
            assert_eq!(read(&failed), None, "a failed commit's frames");
            for (n, place) in [(5, "last"), (4, "inner")] {
                let mut damaged = sound.clone();
                damaged.log[frame(n) + 2_000..frame(n) + 2_100].fill(0xa5);
                assert_eq!(read(&damaged), None, "{place}: a partly replaced image");
                assert_eq!(mark(&damaged), mark(&sound), "{place}: what recovery reads");
            }
            let mut chained = sound.clone();
            chained.pass(4);
            let place = "a failed commit behind the last one that the engine counted";
            assert_eq!(read(&chained), None, "{place}");
            assert_eq!(mark(&chained), mark(&sound), "{place}");
            let mut alone = sound.clone();
            for n in 1..5 {
                alone.uncommit(n);
                alone.seal(n, n - 1);
            }
            alone.seal(5, 4);
            alone.main = first.main;
            let place = "the end of a failed commit alone";
            assert_eq!(read(&alone), None, "{place}");
            assert_eq!(mark(&alone), mark(&sound), "{place}");
        }

        #[test]
        fn a15_the_first_read_that_speaks_is_the_answer() {
            let (first, second) = lives(4, Second::PassesAndCommits);
            let mut files = Files {
                main: first.main,
                ..second
            };
            assert_eq!(read(&files), Some("tail"), "tail alone");
            files.count(1);
            assert_eq!(read(&files), Some("index"), "index and tail");
            let page = word(&files.log, frame(0));
            assert!(page < word(&files.log, frame(0) + 4), "a later page");
            let kept = usize::try_from(page).expect("a page's number") * PAGE;
            files.main.truncate(kept);
            assert_eq!(read(&files), Some("cover"), "all three");
            files.count(0);
            assert_eq!(read(&files), Some("cover"), "cover and tail");
        }

        #[test]
        fn a16_a_log_with_no_frame_ends_the_call_ahead_of_any_open() {
            let dir = closed_store("pair-live");
            let live = held(&dir);
            live.query_row("SELECT clock_mark FROM meta", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("a first read");
            let before = locks(&dir);
            assert!(before.is_none_or(|[main, ..]| main.1 > 0), "a lock is held");
            for length in [0, 31, 32] {
                fs::write(log(&dir), vec![0; length]).expect("write the log");
                assert_eq!(read_pair(&dir.join(FILE_NAME)), None, "{length} bytes");
                assert_eq!(locks(&dir), before, "{length} bytes: the locks stand");
            }
            drop(live);
            remove(&dir);
        }

        #[test]
        fn a17_a_log_of_two_to_the_twentieth_frames_is_read_and_one_of_a_frame_more_is_not() {
            let (older, files) = older_main();
            let dir = image(&older, &files.log, &files.index);
            let longer = File::options().write(true).open(log(&dir));
            let longer = longer.expect("the log");
            let length = |frames: u64| 32 + frames * u64::try_from(FRAME).expect("a frame");
            longer.set_len(length(1 << 20)).expect("a longer log");
            let read = read_pair(&dir.join(FILE_NAME));
            assert_eq!(read, Some("cover"), "2^20 frames by the log's length");
            longer.set_len(length((1 << 20) + 1)).expect("a longer log");
            assert_eq!(read_pair(&dir.join(FILE_NAME)), None, "one frame more");
            drop(longer);
            remove(&dir);
        }

        #[test]
        fn a18_pages_of_65536_bytes_are_read_by_the_main_file_s_size_word_of_1() {
            let (first, second) = lives_of(&wide_store(65_536), 3, Second::Passes, write_wide);
            assert_eq!(first.main[16..18], [0, 1], "the size word");
            assert_eq!(second.frame(0).1, 65_536, "the page size");
            assert_eq!(read(&first), None, "a kill at rest");
            assert_eq!(read(&second), None, "a kill between a pass and a commit");
            let read = answer(&first.main, &first.log, &second.index);
            assert_eq!(read, Some("index"));
            let mut cut = second;
            cut.count(2);
            cut.pass(1);
            cut.pass_front(2, 15 * PAGE);
            assert_eq!(self::read(&cut), None, "a kill behind the fifteenth part");
            let page = usize::try_from(word(&cut.log, cut.frame(0).0)).expect("a page's number");
            cut.main[(page - 1) * 65_536 + 8 * PAGE] ^= 1;
            let told = self::read(&cut);
            assert_eq!(told, Some("index"), "a byte that no image holds");
        }

        #[test]
        fn a19_a_page_that_one_kill_or_two_cut_at_any_byte_is_told_by_no_read() {
            for size in [4_096_u16, 8_192, 16_384] {
                let part = usize::from(size / 4);
                let store = || wide_store(u32::from(size));
                let (_, mut index) = lives_of(&store(), 3, Second::Passes, write_wide);
                index.count(1);
                let (_, tail) = lives_of(&store(), 5, Second::PassesAndCommitsTwice, write_wide);
                assert_eq!(tail.frame(0).1, usize::from(size), "the page size");
                for (told, files, [oldest, middle, newest], mark) in
                    [("index", index, [0, 1, 2], 3), ("tail", tail, [3, 0, 1], 7)]
                {
                    let laid = |fronts: &[(usize, usize)]| {
                        let mut files = files.clone();
                        files.pass(oldest);
                        for (n, parts) in fronts {
                            files.pass_front(*n, parts * part);
                        }
                        files
                    };
                    let one = laid(&[(newest, 2)]);
                    assert_eq!(read(&one), None, "{told}, {size}: one cut");
                    let mut two = laid(&[(middle, 3), (newest, 1)]);
                    assert_eq!(read(&two), None, "{told}, {size}: two cuts");
                    let query = format!("SELECT length(rtrim(hex(body), '0{mark}')) FROM wide");
                    assert_eq!(recovered(&two, &query), 0, "{told}, {size}: recovery");
                    let swapped = laid(&[(newest, 3), (middle, 1)]);
                    let place = "an earlier front ahead of a later middle";
                    assert_eq!(read(&swapped), Some(told), "{told}, {size}: {place}");
                    let at = files.frame(0).0;
                    let page = usize::try_from(word(&files.log, at)).expect("a page's number");
                    two.main[(page - 1) * usize::from(size) + 2 * part] ^= 0x80;
                    let place = "a byte that no image holds";
                    assert_eq!(read(&two), Some(told), "{told}, {size}: {place}");
                }
            }
        }

        #[test]
        fn a20_an_index_that_cannot_be_opened_ends_the_call() {
            let (rest, _) = lives(3, Second::Passes);
            let (first, second) = lives(4, Second::PassesAndCommits);
            let laid = Files {
                main: first.main,
                ..second
            };
            for (files, readable) in [(rest, None), (laid, Some("tail"))] {
                assert_eq!(read(&files), readable, "an index that opens");
                let dir = image(&files.main, &files.log, &files.index);
                let index = dir.join(format!("{FILE_NAME}-shm"));
                fs::set_permissions(&index, fs::Permissions::from_mode(0o000)).expect("mode 0000");
                let told = File::open(&index).ok().and(readable);
                assert_eq!(read_pair(&dir.join(FILE_NAME)), told, "mode 0000");
                remove(&dir);
            }
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a21_a_name_that_changes_behind_its_check_opens_no_other_file() {
            let dir = closed_store("pair-names");
            let (name, moved) = (dir.join(FILE_NAME), dir.join("moved"));
            let named = fs::symlink_metadata(&name).expect("the main file's entry");
            let opens = || same_file(&name, &named).is_some();
            assert!(opens(), "the file that was named");
            fs::rename(&name, &moved).expect("move the main file");
            symlink(&moved, &name).expect("a link at its name");
            assert!(!opens(), "a link to the file that was named");
            fs::remove_file(&name).expect("take the link away");
            fs::copy(&moved, &name).expect("a copy at its name");
            assert!(!opens(), "another file of the same bytes");
            fs::remove_file(&name).expect("take the copy away");
            let made = std::process::Command::new("mkfifo").arg(&name).status();
            assert!(made.expect("run mkfifo").success(), "a pipe at its name");
            assert!(!opens(), "a pipe with no writer");
            fs::rename(&moved, &name).expect("move the main file back over the pipe");
            assert!(opens(), "the file that was named, back at its name");
            remove(&dir);
        }

        mod the_rows_of_the_table {
            use std::collections::BTreeMap;
            use std::ops::Range;
            use std::path::PathBuf;
            use std::sync::Arc;
            use std::sync::atomic::{AtomicU64, Ordering};

            use tod_core::ports::record_store::Record;
            use tod_core::records::{
                CompartmentId, ContentHash, Note, NoteId, ScopeId, SourceCursor, SourceId,
                SubjectId, Timestamp,
            };

            use super::super::super::live;
            use super::*;
            use crate::rows::{self, Counts};
            use crate::{HostClock, Pair};

            const SEEDED: i64 = 44;
            const NAMED: i64 = 2;
            const LONG: i64 = 17;
            const ROWS: Option<&str> = Some("rows");

            fn rising() -> HostClock {
                let at = AtomicU64::new(4_102_444_800_000);
                Arc::new(move || Timestamp::from_millis(at.fetch_add(1, Ordering::Relaxed)))
            }

            fn record(draw: i64, subjects: usize, turn: u64) -> Record {
                let at = Timestamp::from_millis(1_700_000_000_000);
                let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
                if draw == NAMED {
                    let name = SourceId::new(&"s".repeat(SourceId::MAX_LEN));
                    let name = name.expect("the longest name");
                    let compartment = CompartmentId::of(scope);
                    let cursor = SourceCursor::new(name, 60_000, scope, compartment, at);
                    return Record::SourceCursor(cursor);
                }
                let a_subject = draw < 2;
                let draw = u128::from(draw.unsigned_abs());
                if a_subject {
                    return super::super::super::subject(draw);
                }
                let id = NoteId::mint(at, draw).expect("an id time inside the id range");
                let subject = SubjectId::mint(at, draw).expect("an id time inside the id range");
                let body = ContentHash::of(&turn.to_be_bytes());
                let mut note = Note::new(id, body, scope, CompartmentId::of(scope), at);
                note.subjects = vec![subject; subjects];
                Record::Note(note)
            }

            fn same(draw: i64) -> (i64, usize) {
                (draw, if draw % 12 == LONG % 12 { 300 } else { 20 })
            }

            fn commit(store: &SqliteStore, puts: impl IntoIterator<Item = (i64, usize)>) {
                let mut all = Transaction::new();
                for (draw, subjects) in puts {
                    let record = |turn| record(draw, subjects, turn);
                    let held = store.get(&record(0).key()).expect("a read");
                    let held = held.map(|held| held.version());
                    let expect = held.map_or(Expect::Absent, Expect::Version);
                    all = all.put(record(held.unwrap_or(0)), expect);
                }
                store.now().expect("the store's time");
                store.commit(all).expect("a commit of the case");
            }

            #[derive(Default)]
            struct Tree {
                interior: Vec<u32>,
                leaves: Vec<(u32, Vec<i64>)>,
                overflow: usize,
            }

            fn tree(engine: &Connection) -> Tree {
                let mut tree = Tree::default();
                let mut rowids = engine
                    .prepare("SELECT rowid FROM record ORDER BY rowid")
                    .expect("the rowids");
                let mut rowids = rowids.query_map([], |row| row.get(0)).expect("the rowids");
                let mut pages = engine
                    .prepare(
                        "SELECT pageno, pagetype, ncell, path LIKE '%+000000' FROM dbstat
                         WHERE name = 'record' ORDER BY path",
                    )
                    .expect("the table's pages");
                let mut pages = pages.query([]).expect("the table's pages");
                while let Some(page) = pages.next().expect("a page of the table") {
                    let number = page.get(0).expect("a page's number");
                    let kind: String = page.get(1).expect("a page's type");
                    match kind.as_str() {
                        "internal" => tree.interior.push(number),
                        "leaf" => {
                            let cells: u16 = page.get(2).expect("a count of cells");
                            let rows = rowids.by_ref().take(cells.into());
                            let rows = rows.collect::<Result<_, _>>().expect("a leaf's rows");
                            tree.leaves.push((number, rows));
                        }
                        _ => tree.overflow += usize::from(page.get::<_, bool>(3).expect("a chain")),
                    }
                }
                tree
            }

            fn engine<T>(main: &[u8], log: &[u8], ask: impl Fn(&Connection) -> T) -> T {
                let dir = image(main, log, &[]);
                let engine = Connection::open(dir.join(FILE_NAME)).expect("the engine opens");
                let answer = ask(&engine);
                engine.close().expect("a clean close");
                remove(&dir);
                answer
            }

            fn seed(name: &str, clock: &HostClock) -> (PathBuf, Vec<u8>, Tree) {
                let dir = closed_store(name);
                let store = SqliteStore::open(&dir, clock.clone()).expect("the store opens");
                commit(&store, (2..=SEEDED).map(same));
                commit(&store, (1..=SEEDED).map(same));
                drop(store);
                assert!(!log(&dir).exists(), "a clean close removes the log");
                let main = main_of(&dir);
                let tree = engine(&main, &[], tree);
                assert_eq!(tree.interior.len(), 1, "one interior page");
                assert!(tree.leaves.len() >= 5, "{} leaves", tree.leaves.len());
                assert!(tree.overflow >= 3, "{} rows overflow", tree.overflow);
                (dir, main, tree)
            }

            fn life(dir: &Path, clock: &HostClock, write: impl FnOnce(&SqliteStore)) -> Files {
                let main = main_of(dir);
                assert!(!log(dir).exists(), "a life starts behind a clean close");
                let store = SqliteStore::from_connection(held(dir), clock.clone());
                let store = store.expect("the life's handle");
                write(&store);
                let query = "SELECT max(pageno) FROM dbstat WHERE name = 'meta'";
                let meta = live(&store.raw()).query_row(query, [], |row| row.get(0));
                drop(store);
                let files = Files::of(dir);
                assert!(files.main == main, "no pass of the life");
                let named = named(&files, 0..frames(&files));
                let lowest = named.into_iter().find(|page| *page > 1);
                assert_eq!(meta, Ok(lowest), "meta's leaf is the lowest");
                files
            }

            fn fold(dir: &Path, clock: &HostClock) -> Vec<u8> {
                drop(SqliteStore::open(dir, clock.clone()).expect("a clean open"));
                assert!(!log(dir).exists(), "a clean close removes the log");
                main_of(dir)
            }

            fn frames(files: &Files) -> usize {
                (files.log.len() - 32) / FRAME
            }

            fn page_of(files: &Files, n: usize) -> u32 {
                word(&files.log, frame(n))
            }

            fn named(files: &Files, among: Range<usize>) -> BTreeSet<u32> {
                among.map(|n| page_of(files, n)).collect()
            }

            fn commits(files: &Files) -> Vec<Range<usize>> {
                let last = |n: &usize| word(&files.log, frame(*n) + 4) > 0;
                let ends = (0..frames(files)).filter(last).map(|n| n + 1);
                let mut from = 0;
                ends.map(|end| std::mem::replace(&mut from, end)..end)
                    .collect()
            }

            fn last_of(files: &Files, page: u32, among: Range<usize>) -> usize {
                let found = among.rev().find(|n| page_of(files, *n) == page);
                found.expect("a frame of the page")
            }

            fn start_of(page: u32) -> usize {
                (usize::try_from(page).expect("a page's number") - 1) * PAGE
            }

            fn write_page(main: &mut Vec<u8>, files: &Files, n: usize) {
                write_front(main, files, n, PAGE);
            }

            fn write_front(main: &mut Vec<u8>, files: &Files, n: usize, length: usize) {
                let at = start_of(page_of(files, n));
                main.resize(main.len().max(at + length), 0);
                main[at..at + length].copy_from_slice(&files.log[frame(n) + 24..][..length]);
            }

            #[derive(Debug, Default)]
            struct Swept {
                whole: usize,
                edge: usize,
                interior: usize,
                ahead: Vec<(u32, usize)>,
            }

            fn swept(files: &Files, first: u32) -> Swept {
                let all = 0..frames(files);
                let (mut main, mut swept) = (files.main.clone(), Swept::default());
                let pages = named(files, all.clone());
                let lowest = pages.range(2..).next().expect("a page above page 1");
                let lowest = start_of(*lowest)..start_of(lowest + 1);
                for page in pages.range(first..) {
                    let n = last_of(files, *page, all.clone());
                    let own = start_of(*page)..start_of(page + 1);
                    // Byte 12 ends an interior page's header and a leaf's second cell pointer.
                    let ordered_cut = (files.log[frame(n) + 24] == 5).then_some(4_085);
                    let fronts = [12, 100, 1_000, 3_000].into_iter().chain(ordered_cut);
                    for front in fronts.filter(|_| *page > 1) {
                        let mut cut = main.clone();
                        write_front(&mut cut, files, n, front);
                        let read = counts(&cut, &files.log);
                        let silent = read.odd == read.unjudged || read.unread > 0;
                        assert!(silent, "page {page} cut at {front}: {read:?}");
                        if read.ahead > 0 {
                            swept.ahead.push((*page, front));
                        }
                        let mixed = main.get(own.clone()) != cut.get(own.clone());
                        if mixed && read.odd > 0 && read.unread == 0 {
                            cut[lowest.clone()].copy_from_slice(&files.main[lowest.clone()]);
                            let moved = counts(&cut, &files.log);
                            let by_the_edge = usize::from(moved.odd > moved.unjudged);
                            swept.edge += by_the_edge;
                            swept.interior +=
                                by_the_edge * usize::from(files.log[frame(n) + 24] == 5);
                        }
                    }
                    write_page(&mut main, files, n);
                    assert_eq!(unindexed(&main, &files.log), None, "behind page {page}");
                    let read = counts(&main, &files.log);
                    assert_eq!(read.odd, read.unjudged, "behind page {page}: {read:?}");
                    swept.whole += usize::from(read.odd > 0 && read.unread == 0);
                }
                swept
            }

            fn passed(files: &Files) -> Vec<u8> {
                let (mut main, all) = (files.main.clone(), 0..frames(files));
                for page in named(files, all.clone()) {
                    write_page(&mut main, files, last_of(files, page, all.clone()));
                }
                main
            }

            fn counts(main: &[u8], log: &[u8]) -> Counts {
                within(main, log, rows::BUDGET).expect("a state that the read knows")
            }

            fn within(main: &[u8], log: &[u8], budget: usize) -> Option<Counts> {
                let dir = image(main, log, &[]);
                let open = |path| File::open(path).expect("a file of the pair");
                let pair = Pair {
                    main: open(dir.join(FILE_NAME)),
                    log: open(super::log(&dir)),
                    size: 4_096,
                    pages: u64::try_from(main.len() / PAGE).expect("a count of pages"),
                };
                let valid = walk(&pair.log, 4_096, 1 << 20).expect("a walk").valid;
                let header = main.first_chunk().expect("the header");
                let counts = rows::read(header, &pair, &valid, budget);
                remove(&dir);
                counts.expect("each page loads")
            }

            #[test]
            fn r1_a_newer_main_file_beside_an_older_log_is_told_by_a_row_ahead() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-ahead", &clock);
                let small = tree.leaves[1].1[0];
                let wide = connect(&dir).execute("UPDATE record SET version = 255", []);
                assert_eq!(wide, Ok(tree.leaves.iter().map(|leaf| leaf.1.len()).sum()));
                let pairs = [small, LONG, NAMED].map(|draw| {
                    let older = life(&dir, &clock, |store| commit(store, [same(draw)]));
                    fold(&dir, &clock);
                    older
                });
                life(&dir, &clock, |store| {
                    commit(store, [small, LONG, NAMED].map(same))
                });
                let newer = fold(&dir, &clock);
                let places = [
                    "a row in its leaf",
                    "a row that overflows",
                    "the longest source name",
                ];
                for (older, place) in pairs.iter().zip(places) {
                    assert_eq!(unindexed(&older.main, &older.log), None, "{place}: at rest");
                    assert_eq!(unindexed(&newer, &older.log), ROWS, "{place}");
                    assert_eq!(counts(&newer, &older.log).ahead, 1, "{place}");
                    let whole = passed(older);
                    assert_eq!(unindexed(&whole, &older.log), None, "{place}: a whole pass");
                    let swept = swept(older, 2);
                    assert_eq!((swept.whole, swept.edge), (0, 0), "{place}: no odd row");
                    assert_eq!(swept.ahead, [], "{place}: cuts that the first arm tells");
                }
                let (older, page) = (&pairs[0], tree.leaves[1].0);
                let mut cut = older.main.clone();
                for n in (0..frames(older)).filter(|n| page_of(older, *n) < page) {
                    write_page(&mut cut, older, n);
                }
                let n = last_of(older, page, 0..frames(older));
                let (leaf, image) = (start_of(page), &older.log[frame(n) + 24..frame(n + 1)]);
                let high = (0..PAGE).find(|at| cut[leaf + at] != image[*at]);
                let high = high.expect("the version's first byte");
                assert_eq!(cut[leaf + high..][..2], [0, 255], "the version at rest");
                assert_eq!(image[high..high + 2], [1, 0], "the version in the log");
                write_front(&mut cut, older, n, high + 1);
                let limit = "a stated limit on a sound root, and no wanted refusal: version 511";
                assert_eq!(unindexed(&cut, &older.log), ROWS, "{limit}");
                remove(&dir);
            }

            #[test]
            fn r1_a_row_is_read_at_every_width_of_its_version_and_past_127_rows() {
                let dir = closed_store("rows-widths");
                let store = SqliteStore::open(&dir, clock()).expect("the store opens");
                grow(&store);
                drop(store);
                let rows = 1 + 4 * 64;
                let set = |connection: Connection, version: i64| {
                    let set = connection.execute("UPDATE record SET version = ?1", [version]);
                    assert_eq!(set, Ok(rows), "each row");
                };
                for bits in [7, 15, 23, 31, 47] {
                    let version = 1_i64 << bits;
                    set(connect(&dir), version - 1);
                    set(held(&dir), version);
                    let older = Files::of(&dir);
                    let read = counts(&older.main, &older.log);
                    let found = (read.found, read.ahead, read.odd, read.unread);
                    assert_eq!(found, (rows, 0, 0, 0), "2^{bits} at rest");
                    set(connect(&dir), version + 1);
                    let read = counts(&main_of(&dir), &older.log);
                    assert_eq!((read.found, read.ahead), (rows, rows), "2^{bits}");
                }
                let turned = connect(&dir).execute("UPDATE record SET rowid = -rowid", []);
                assert_eq!(turned, Ok(rows), "a rowid below 0 takes nine bytes");
                set(held(&dir), 5);
                let nine = Files::of(&dir);
                let read = counts(&nine.main, &nine.log);
                let place = "the ninth byte alone parts the rowids -1 and -129";
                assert_eq!((read.found, read.unread), (rows, 0), "{place}");
                remove(&dir);
            }

            fn raise(connection: Connection) {
                let raised = connection.execute("UPDATE record SET version = version + 1", []);
                assert_eq!(raised, Ok(1), "one row");
                connection.close().expect("a close");
            }

            #[test]
            fn r1_a_version_is_read_up_to_byte_489_of_its_payload() {
                let dir = closed_store("rows-window");
                let keyed = |length: usize| {
                    let set = "UPDATE record SET key = ?1, version = 1";
                    let set = connect(&dir).execute(set, [vec![0; length]]);
                    assert_eq!(set, Ok(1), "one row");
                    raise(held(&dir));
                    let older = Files::of(&dir);
                    raise(connect(&dir));
                    let newer = main_of(&dir);
                    let leaf = start_of(page_of(&older, 0));
                    let header = usize::from(newer[leaf + payload_of(&newer[leaf..], 0)]);
                    (header + 1 + length + 1, unindexed(&newer, &older.log))
                };
                let length = 400 + 489 - keyed(400).0;
                assert_eq!(keyed(length), (489, ROWS), "the version's last byte");
                assert_eq!(keyed(length + 1), (490, None), "a byte further");
                remove(&dir);
            }

            #[test]
            fn r2_an_older_main_file_beside_a_later_log_is_told_by_a_row_that_does_not_follow() {
                let clock = rising();
                let (dir, main, tree) = seed("rows-odd", &clock);
                let (small, new) = (same(tree.leaves[1].1[0]), same(SEEDED + 1));
                let judged = |main: &[u8], log: &[u8], place: &str| {
                    let read = counts(main, log);
                    let found = (read.ahead, read.odd, read.unjudged, read.unread);
                    assert_eq!(found, (0, 1, 0, 0), "{place}: {read:?}");
                    assert_eq!(unindexed(main, log), ROWS, "{place}");
                };
                life(&dir, &clock, |store| commit(store, [small]));
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, [small]));
                judged(&main, &later.log, "two versions above");
                fold(&dir, &clock);
                let added = life(&dir, &clock, |store| commit(store, [new]));
                assert_eq!(unindexed(&main, &added.log), None, "a new row at version 1");
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, [new]));
                judged(&main, &later.log, "a row that the main file lacks");
                let bytes = |draw| record(draw, 0, 0).key().to_bytes();
                assert_eq!(bytes(-new.0), bytes(new.0), "a subject of the note's key");
                for (other, place) in [(90, "another key"), (-new.0, "another kind")] {
                    let main = [(FILE_NAME.to_owned(), added.main.clone())];
                    let fork = write_image("rows-fork", &main);
                    let store = SqliteStore::open(&fork, clock.clone()).expect("the fork opens");
                    commit(&store, [same(other)]);
                    commit(&store, [same(other)]);
                    drop(store);
                    judged(&main_of(&fork), &added.log, place);
                    remove(&fork);
                }
                remove(&dir);
            }

            fn spread(store: &SqliteStore, leaf: &[i64], more: Option<i64>) {
                commit(store, leaf.iter().copied().chain(more).map(same));
                commit(store, [(leaf[0], 120)]);
            }

            fn assert_spread(files: &Files, tree: &Tree) {
                let commits = commits(files);
                let [first, second] = [0, 1].map(|n| named(files, commits[n].clone()));
                assert!(
                    !first.contains(&tree.interior[0]),
                    "the interior page rests"
                );
                let anew = tree.leaves.iter().filter(|leaf| second.contains(&leaf.0));
                assert!(
                    second.contains(&tree.interior[0]) && anew.count() >= 3,
                    "{second:?}"
                );
            }

            #[test]
            fn r3_no_state_of_a_pass_is_told() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-pass", &clock);
                let leaf = &tree.leaves[2].1;
                let files = life(&dir, &clock, |store| spread(store, leaf, None));
                assert_spread(&files, &tree);
                for first in [1, 2] {
                    let swept = swept(&files, first);
                    assert!(swept.whole > 0, "from page {first}: {swept:?}");
                    assert_eq!(swept.ahead, [], "cuts that the first arm tells");
                    assert_eq!(
                        swept.interior > 0,
                        first == 2,
                        "from page {first}: {swept:?}"
                    );
                }
                remove(&dir);
            }

            #[test]
            fn r4_a_row_with_no_verdict_leaves_the_judged_row_beside_it() {
                let clock = rising();
                let (dir, main, tree) = seed("rows-bound", &clock);
                let ((page, leaf), other) = (&tree.leaves[2], tree.leaves[5].1[0]);
                life(&dir, &clock, |store| commit(store, [same(other)]));
                fold(&dir, &clock);
                let files = life(&dir, &clock, |store| {
                    spread(store, leaf, Some(other));
                    commit(store, leaf[1..].iter().copied().map(same));
                });
                assert_spread(&files, &tree);
                let [_, before, last] = &commits(&files)[..] else {
                    panic!("three commits")
                };
                let image = last_of(&files, *page, before.clone());
                let behind = last_of(&files, *page, last.clone());
                let bytes = |n: usize| &files.log[frame(n) + 24..frame(n + 1)];
                assert!(bytes(image) != bytes(behind), "the last commit's own image");
                let laid = |main: &[u8]| {
                    let mut main = main.to_vec();
                    write_page(&mut main, &files, image);
                    (counts(&main, &files.log), unindexed(&main, &files.log))
                };
                let (read, told) = laid(&files.main);
                assert!(read.odd > 0 && read.unread == 0, "{read:?}");
                assert_eq!((read.odd, told), (read.unjudged, None), "{read:?}");
                let (beside, told) = laid(&main);
                assert_eq!((beside.odd, beside.unjudged), (read.odd + 1, read.unjudged));
                assert_eq!((beside.unread, told), (0, ROWS), "{beside:?}");
                let mut first = main.clone();
                write_page(&mut first, &files, last_of(&files, 1, 0..frames(&files)));
                let (read, told) = laid(&first);
                assert_eq!((read.odd, read.unjudged), (beside.odd, beside.odd));
                assert_eq!(told, None, "each row is read through an image of page 1");
                remove(&dir);
            }

            #[test]
            fn r5_a_page_that_a_kill_cut_is_not_told() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-edge", &clock);
                let (page, leaf) = tree.leaves.last().expect("the last leaf");
                let (row, length) = same(SEEDED);
                let files = life(&dir, &clock, |store| {
                    commit(store, [(row, length + 1)]);
                    commit(store, [(row, length + 1)]);
                });
                let stays = frames(&files) == 4 && page_of(&files, 3) == *page;
                assert!(stays, "the row stays in its leaf");
                let (low, image) = (page_of(&files, 0), |n| frame(n) + 24..frame(n + 1));
                assert!(1 < low && low < *page && low == page_of(&files, 2), "{low}");
                assert!(files.log[image(0)] != files.log[image(2)], "two images");
                for (n, place) in [(0, "the first image"), (2, "the last image")] {
                    let mut laid = files.clone();
                    laid.pass(n);
                    laid.pass_front(3, 8 + 2 * leaf.len());
                    let read = counts(&laid.main, &laid.log);
                    let found = (read.ahead, read.odd, read.unjudged, read.unread);
                    let place = format!("laid by hand, the lower page at {place}");
                    assert_eq!(found, (0, 1, 1, 0), "{place}: {read:?}");
                    assert_eq!(unindexed(&laid.main, &laid.log), None, "{place}");
                }
                remove(&dir);
            }

            #[test]
            fn r5_the_edge_is_the_lowest_page_above_page_1_that_holds_no_image() {
                let clock = rising();
                let (dir, older, tree) = seed("rows-lowest", &clock);
                let [(left, first), _, (right, third), ..] = &tree.leaves[..] else {
                    panic!("three leaves")
                };
                let rows = [first[0], third[0]].map(same);
                let before = life(&dir, &clock, |store| commit(store, rows));
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, rows));
                remove(&dir);
                let end = frames(&later);
                let at = |files: &Files, page: u32| last_of(files, page, 0..end);
                let (low, high) = (at(&later, *left), at(&later, *right));
                assert!(left < right && low < high, "the frames in page order");
                let silent = |main: &[u8], log: &[u8], odd: usize, place: &str| {
                    let read = counts(main, log);
                    let found = (read.ahead, read.odd, read.unjudged, read.unread);
                    assert_eq!(found, (0, odd, odd, 0), "{place}: {read:?}");
                    assert_eq!(unindexed(main, log), None, "{place}");
                };
                let mut edge = older.clone();
                for n in 0..low {
                    write_page(&mut edge, &later, n);
                }
                let mut above = edge.clone();
                write_page(&mut above, &later, high);
                silent(&above, &later.log, 1, "the page above holds its image");
                write_page(&mut edge, &before, at(&before, *right));
                silent(&edge, &later.log, 1, "the page above holds no image");

                let mut three = older.clone();
                let below = deepen(&mut three, tree.interior[0]);
                let place = "judged rows below two interior pages";
                assert_eq!(unindexed(&three, &later.log), ROWS, "{place}");
                let mut copied = later.clone();
                copied.log.extend_from_within(frame(end - 1)..frame(end));
                let head = [below.to_be_bytes(); 2].concat();
                copied.log[frame(end)..frame(end) + 8].copy_from_slice(&head);
                copied.log[frame(end) + 24..].copy_from_slice(&three[start_of(below)..]);
                copied.seal(end, end - 1);
                let place = "the lower interior page holds its image";
                silent(&three, &copied.log, 2, place);

                let own = [low, high].map(|n| later.log[frame(n) + 24..frame(n + 1)].to_vec());
                let mut turned = later.clone();
                for (n, page, image) in [(low, right, &own[1]), (high, left, &own[0])] {
                    turned.log[frame(n)..frame(n) + 4].copy_from_slice(&page.to_be_bytes());
                    turned.log[frame(n) + 24..frame(n + 1)].copy_from_slice(image);
                }
                for n in low..end {
                    turned.seal(n, n - 1);
                }
                let place = "laid by hand: the higher page's frame ahead of the lower one's";
                silent(&edge, &turned.log, 1, place);
            }

            #[test]
            fn r5_page_1_is_never_the_edge() {
                let dir = closed_store("rows-first-page");
                let older = main_of(&dir);
                let raise = "UPDATE record SET version = version + 1;";
                connect(&dir).execute_batch(raise).expect("a first raise");
                assert!(!log(&dir).exists(), "a clean close removes the log");
                let both = format!("BEGIN; CREATE TABLE more (one INTEGER); {raise} COMMIT;");
                held(&dir).execute_batch(&both).expect("one commit");
                let files = Files::of(&dir);
                remove(&dir);
                let leaf = engine(&older, &[], tree).leaves[0].0;
                let pages: Vec<_> = (0..frames(&files)).map(|n| page_of(&files, n)).collect();
                assert_eq!(
                    pages[..2],
                    [1, leaf],
                    "page 1 and the row's leaf: {pages:?}"
                );
                assert!(pages[2..].iter().all(|page| *page > leaf), "{pages:?}");
                assert!(files.log[frame(0) + 24..frame(1)] != older[..PAGE]);
                let read = counts(&older, &files.log);
                let found = (read.odd, read.unjudged, read.unread);
                assert_eq!(found, (1, 1, 0), "{read:?}");
                assert_eq!(unindexed(&older, &files.log), None);
            }

            #[test]
            fn a_read_that_spends_its_budget_is_silence() {
                let dir = closed_store("rows-budget");
                raise(held(&dir));
                let older = Files::of(&dir);
                raise(connect(&dir));
                let newer = main_of(&dir);
                remove(&dir);
                assert_eq!(frames(&older), 1, "one leaf");
                let cell = rows::CELL + subject(1).key().to_bytes().len();
                let first = cell + PAGE + cell + 1;
                let spent = first + cell + 1;
                let read = within(&newer, &older.log, spent).expect("the whole budget");
                assert!(read.ahead == 1 && read.tell(), "a row ahead: {read:?}");
                for (budget, charge) in [
                    (0, "the log's cell"),
                    (cell + PAGE - 1, "the main page"),
                    (cell + PAGE, "the main page's cell"),
                    (first - 1, "the search"),
                    (spent - 2, "the log's cell in the second arm"),
                    (spent - 1, "the search in the second arm"),
                ] {
                    let read = within(&newer, &older.log, budget);
                    assert!(read.is_none(), "{charge}, at {budget} bytes: {read:?}");
                }

                let shared = 1_500;
                let mut leaf = older.log[frame(0) + 24..frame(1)].to_vec();
                let one = [leaf[8], leaf[9]];
                let behind = usize::from(u16::from_be_bytes(one)) > 8 + 2 * shared;
                assert!(behind, "the cell stands behind the pointers");
                leaf[3..5].copy_from_slice(&u16::try_from(shared).expect("a count").to_be_bytes());
                leaf[8..8 + 2 * shared].copy_from_slice(&one.repeat(shared));
                let built = |more: usize| {
                    let mut files = older.clone();
                    for n in 1..=more {
                        let page = u32::try_from(newer.len() / PAGE + n).expect("a page");
                        files.log.extend_from_within(frame(0)..frame(1));
                        let head = [page.to_be_bytes(); 2].concat();
                        files.log[frame(n)..frame(n) + 8].copy_from_slice(&head);
                        files.log[frame(n) + 24..].copy_from_slice(&leaf);
                        files.seal(n, n - 1);
                    }
                    files.log
                };
                let past = rows::BUDGET / (shared * cell) + 1;
                let (inside, over) = (built(past / 2), built(past));
                assert_eq!(unindexed(&newer, &inside), ROWS, "half of `BUDGET`");
                let wider = within(&newer, &over, 4 * rows::BUDGET).expect("a wider budget");
                assert_eq!(wider.ahead, 1, "{wider:?}");
                assert_eq!(unindexed(&newer, &over), None, "past `BUDGET`");
            }

            #[test]
            fn the_budget_counts_each_cell_each_search_and_each_page_load() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-charges", &clock);
                let [(left, first), _, (right, third), ..] = &tree.leaves[..] else {
                    panic!("three leaves")
                };
                let rows = [first[0], third[0]].map(same);
                let older = life(&dir, &clock, |store| commit(store, rows));
                fold(&dir, &clock);
                life(&dir, &clock, |store| commit(store, rows));
                let newer = fold(&dir, &clock);
                remove(&dir);
                let mut pages: Vec<_> = (0..frames(&older))
                    .filter(|n| older.log[frame(*n) + 24] == 13)
                    .map(|n| page_of(&older, n))
                    .collect();
                pages.retain(|page| page != left && page != right);
                assert_eq!(pages.len(), 1, "meta's leaf beside the two: {pages:?}");
                let bytes = |leaf: &[i64]| -> usize {
                    let key = "SELECT key FROM record WHERE rowid = ?1";
                    let key = |rowid: &i64| {
                        engine(&newer, &[], |engine| {
                            engine.query_row(key, [rowid], |row| row.get::<_, Vec<u8>>(0))
                        })
                    };
                    let cells = leaf
                        .iter()
                        .map(|rowid| rows::CELL + key(rowid).expect("a key").len());
                    cells.sum()
                };
                let (cells, meta) = (bytes(first) + bytes(third), rows::CELL);
                let searches = first.len().pow(2) + third.len().pow(2);
                assert!(
                    first.len() > 1 && third.len() > 1,
                    "cells beside the row's own"
                );
                let log = meta + cells;
                let leaves = 2 * PAGE + cells + searches;
                let spent = PAGE + 2 * (log + leaves);
                let read = within(&newer, &older.log, spent).expect("the whole budget");
                assert_eq!((read.ahead, read.odd), (2, 0), "{read:?}");
                let less = within(&newer, &older.log, spent - 1);
                assert!(less.is_none(), "one byte less: {less:?}");
            }

            #[test]
            fn the_engine_is_the_one_whose_pass_was_read() {
                assert_eq!(
                    rusqlite::version_number(),
                    3_054_001,
                    "read the engine's checkpoint loop again: a pass writes each page's last image in rising page \
                     number, with one write a page; then raise this number and decision 493's \"The order of a pass\""
                );
            }

            fn deepen(main: &mut Vec<u8>, root: u32) -> u32 {
                let (root, end) = (start_of(root), main.len());
                let below = u32::try_from(end / PAGE).expect("a page's number") + 1;
                main.extend_from_within(root..root + PAGE);
                main[root + 3..root + 5].fill(0);
                main[root + 8..root + 12].copy_from_slice(&below.to_be_bytes());
                below
            }

            fn payload_of(page: &[u8], cell: usize) -> usize {
                let pointer = [page[8 + 2 * cell], page[9 + 2 * cell]];
                let behind = |at: usize| {
                    let more = page[at..].iter().take_while(|byte| **byte > 0x7f);
                    at + 1 + more.count()
                };
                behind(behind(usize::from(u16::from_be_bytes(pointer))))
            }

            #[test]
            fn r6_a_state_that_the_read_does_not_know_is_silence() {
                let clock = rising();
                let (dir, older, tree) = seed("rows-unknown", &clock);
                let [(left, first), _, (right, third), ..] = &tree.leaves[..] else {
                    panic!("three leaves")
                };
                let (one, two) = (same(first[0]), same(third[0]));
                let alone = life(&dir, &clock, |store| commit(store, [one]));
                fold(&dir, &clock);
                let both = life(&dir, &clock, |store| commit(store, [one, two]));
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, [one, two]));
                let newer = fold(&dir, &clock);
                remove(&dir);
                let edited = |main: &[u8], (at, byte): (usize, u8), log: &[u8]| {
                    let mut main = main.to_vec();
                    assert_ne!(main[at], byte, "an edit of the byte at {at}");
                    main[at] = byte;
                    unindexed(&main, log)
                };
                assert_eq!(unindexed(&newer, &alone.log), ROWS, "a row ahead");
                let (root, leaf) = (start_of(tree.interior[0]), start_of(*left));
                let child =
                    root + usize::from(u16::from_be_bytes([newer[root + 12], newer[root + 13]]));
                assert_eq!(word(&newer, child), *left, "the root's left-most child");
                let second =
                    root + usize::from(u16::from_be_bytes([older[root + 14], older[root + 15]]));
                let mut unordered = older.clone();
                unordered[second + 4] = 0;
                assert_eq!(
                    unindexed(&unordered, &alone.log),
                    None,
                    "unordered separators"
                );
                let read = counts(&unordered, &alone.log);
                assert!(read.unread > 0 && read.odd == 0, "{read:?}");
                let schema = newer[..PAGE]
                    .windows(17)
                    .position(|at| at == b"tablerecordrecord");
                let name = schema.expect("the table's row of the schema") + 5;
                let row = leaf + payload_of(&newer[leaf..], 0);
                assert_eq!(
                    newer[row - 1..row + 4],
                    [1, 21, 1, 44, 1],
                    "a rowid, then the header's length and the types of kind, key and version"
                );
                let count = usize::from(u16::from_be_bytes([newer[103], newer[104]]));
                let schema_cell = 108 + 2 * (count - 1);
                let cells = newer[108..108 + 2 * count].as_chunks::<2>().0;
                let mut cells = cells.iter().map(|at| usize::from(u16::from_be_bytes(*at)));
                let named = cells.clone().filter(|at| *at < name).max();
                assert_ne!(named, cells.next_back(), "another row ends the schema");
                let itself = tree.interior[0].to_be_bytes()[3];
                let mut deep = newer.clone();
                for more in 1..=15 {
                    deepen(&mut deep, tree.interior[0]);
                    let told = unindexed(&deep, &alone.log);
                    assert_eq!(
                        told,
                        ROWS.filter(|_| more < 15),
                        "{more} interior pages more"
                    );
                }
                for (place, edit) in [
                    ("an index page at the root", (root, 10)),
                    ("an index page at the leaf", (leaf, 10)),
                    ("the root below itself", (child + 3, itself)),
                    ("a record header past the page", (row, 255)),
                    ("no row of the table in the schema", (name, b'q')),
                    ("no table of that name in the schema", (name - 5, b'q')),
                    ("a cell past the page of the schema", (schema_cell, 255)),
                    ("a cell past the page of the root", (root + 14, 255)),
                    ("the root's child at page 0", (child + 3, 0)),
                    ("a count of cells past the leaf", (leaf + 3, 255)),
                    ("a record header that ends behind the kind", (row, 2)),
                    ("a key that is a text", (row + 2, newer[row + 2] + 1)),
                    (
                        "a version past the payload's end",
                        (row - 2, newer[row] + 1 + 16),
                    ),
                    ("another application id", (71, 0x49)),
                    ("an interior page of the schema", (100, 5)),
                    ("the layout number 3", (63, 3)),
                    ("the text encoding 2", (59, 2)),
                ] {
                    assert_eq!(edited(&newer, edit, &alone.log), None, "{place}");
                }
                let mut short = newer.clone();
                short[leaf + 10..leaf + 12].copy_from_slice(&4_094_u16.to_be_bytes());
                short[leaf + PAGE - 2..leaf + PAGE].copy_from_slice(&[1, 0x81]);
                let place = "a rowid that runs out at the page's end";
                assert_eq!(unindexed(&short, &alone.log), None, "{place}");
                let ended = frames(&alone) == 2 && page_of(&alone, 1) == *left;
                assert!(ended, "the leaf's image ends the log");
                let mut torn = alone.clone();
                torn.log[frame(1) + 24 + 10] = 255;
                torn.seal(1, 0);
                let place = "a cell past the page in the log's leaf";
                assert_eq!(unindexed(&newer, &torn.log), None, "{place}");
                assert_eq!(unindexed(&newer, &both.log), ROWS, "two rows ahead");
                assert!(newer.len() / PAGE < 250, "page 250 is past the end");
                for edit in [(leaf, 10), (child + 3, 250)] {
                    let beside = edited(&newer, edit, &both.log);
                    assert_eq!(beside, ROWS, "a row ahead beside an unread one");
                }
                let row = leaf + payload_of(&older[leaf..], 0);
                let mut edge = older.clone();
                assert!(left < right, "the first row's leaf is the edge");
                for n in (0..frames(&later)).filter(|n| page_of(&later, *n) < *left) {
                    write_page(&mut edge, &later, n);
                }
                for (main, of) in [(&older, "at rest"), (&edge, "at the edge")] {
                    assert_eq!(unindexed(main, &later.log), ROWS, "{of}: a judged row");
                    for (place, edit) in [
                        ("an index page at a row's leaf", (leaf, 10)),
                        ("a cell past the page of a row's leaf", (leaf + 10, 255)),
                        ("no kind in a row", (row + 1, 0)),
                        ("a kind that is a float", (row + 1, 7)),
                        ("a key of a type below a blob's", (row + 2, 8)),
                        ("no version in a row", (row + 3, 0)),
                    ] {
                        assert_eq!(edited(main, edit, &later.log), None, "{of}: {place}");
                    }
                }
            }

            #[test]
            fn r1_a_row_with_a_key_of_no_byte_is_read() {
                let dir = closed_store("rows-no-key");
                let set = connect(&dir).execute("UPDATE record SET key = x''", []);
                assert_eq!(set, Ok(1), "one row");
                raise(held(&dir));
                let older = Files::of(&dir);
                raise(connect(&dir));
                assert_eq!(unindexed(&main_of(&dir), &older.log), ROWS, "a row ahead");
                remove(&dir);
            }

            #[test]
            fn r7_a_store_of_another_page_size_is_not_told() {
                let dir = wide_store(8_192);
                raise(held(&dir));
                let older = Files::of(&dir);
                raise(connect(&dir));
                assert!(!log(&dir).exists(), "a clean close removes the log");
                let newer = main_of(&dir);
                remove(&dir);
                assert_eq!(older.log[older.frame(0).0 + 24], 13, "a leaf of a table");
                assert_eq!(unindexed(&newer, &older.log), None);
            }

            #[test]
            fn r6_a_row_is_read_by_its_leafs_type_its_sign_and_the_values_inside_the_page() {
                let dir = closed_store("rows-format");
                raise(held(&dir));
                let older = Files::of(&dir);
                raise(connect(&dir));
                let newer = main_of(&dir);
                remove(&dir);
                assert_eq!(unindexed(&newer, &older.log), ROWS, "a row ahead");
                let leaf = start_of(page_of(&older, 0));
                let cell = usize::from(u16::from_be_bytes([newer[leaf + 8], newer[leaf + 9]]));
                let row = payload_of(&newer[leaf..], 0);
                let size = usize::from(newer[leaf + cell]);
                assert!(size < 127 && row + size == PAGE, "the cell ends its page");
                let shared = older.log[frame(0) + 24 + cell] == newer[leaf + cell];
                let one = shared && frames(&older) == 1;
                assert!(one, "the cell in the log's one image");
                let relaid = |at: usize, byte: u8| {
                    let mut laid = older.clone();
                    laid.log.extend_from_within(frame(0)..frame(1));
                    laid.log[frame(1) + 24 + at] = byte;
                    laid.seal(1, 0);
                    unindexed(&newer, &laid.log)
                };
                let mut long = newer.clone();
                long[leaf + cell] = 127;
                let place = "a payload length past the page, the row's values inside it";
                assert_eq!(unindexed(&long, &older.log), ROWS, "{place}: the main file");
                assert_eq!(relaid(cell, 127), ROWS, "{place}: the log");
                for kind in [2, 5, 10] {
                    let place = "a page's last image that is no table leaf";
                    assert_eq!(relaid(0, kind), None, "{place}: type {kind}");
                }
                let key = subject(1).key().to_bytes().len();
                let version = leaf + row + usize::from(newer[leaf + row]) + 1 + key;
                assert_eq!(newer[version], 3, "the version of one byte");
                let mut below = newer.clone();
                below[version] = 0xff;
                let read = counts(&below, &older.log);
                assert_eq!((read.found, read.ahead), (1, 0), "version -1: {read:?}");
                assert_eq!(unindexed(&below, &older.log), None, "version -1");
            }

            #[test]
            fn r6_a_version_that_the_payloads_end_cuts_is_not_read() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-cut-version", &clock);
                let (page, leaf) = &tree.leaves[1];
                let wide = connect(&dir).execute("UPDATE record SET version = 255", []);
                assert_eq!(wide, Ok(tree.leaves.iter().map(|leaf| leaf.1.len()).sum()));
                let later = life(&dir, &clock, |store| commit(store, [same(leaf[0])]));
                remove(&dir);
                let ended = frames(&later) == 2 && page_of(&later, 1) == *page;
                assert!(ended, "the leaf's image ends the log");
                assert_eq!(unindexed(&later.main, &later.log), None, "at rest");
                let cut = |bytes: &mut [u8], high: u8| {
                    let row = payload_of(bytes, 0);
                    let types = "a rowid, a header's length and the types of kind, key and version";
                    assert_eq!(i64::from(bytes[row - 1]), leaf[0], "{types}");
                    assert_eq!(bytes[row + 1..row + 4], [1, 44, 2], "{types}");
                    let version = row + usize::from(bytes[row]) + 1 + 16;
                    assert_eq!(bytes[version], high, "the version's first byte");
                    let wide = bytes[row - 3] > 0x7f && bytes[row - 2] < 0x80;
                    assert!(wide, "a size of two bytes");
                    let front = u8::try_from(version + 1 - row).expect("a size of one byte");
                    bytes[row - 3..row - 1].copy_from_slice(&[0x80, front]);
                };
                let mut main = later.main.clone();
                cut(&mut main[start_of(*page)..], 0);
                let read = counts(&main, &later.log);
                let found = (read.ahead, read.odd, read.unread);
                assert_eq!(found, (0, 0, 1), "the main file's row, 255 cut: {read:?}");
                assert_eq!(unindexed(&main, &later.log), None, "the main file's row");
                let mut laid = later.clone();
                cut(&mut laid.log[frame(1) + 24..], 1);
                laid.seal(1, 0);
                let read = counts(&later.main, &laid.log);
                let found = (read.found + 1, read.ahead, read.unread);
                assert_eq!(found, (leaf.len(), 0, 0), "the log's row: {read:?}");
                assert_eq!(unindexed(&later.main, &laid.log), None, "the log's row");
            }

            fn two_above(name: &str) -> (Vec<u8>, Files, Tree) {
                let clock = rising();
                let (dir, main, tree) = seed(name, &clock);
                let small = same(tree.leaves[1].1[0]);
                life(&dir, &clock, |store| commit(store, [small]));
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, [small]));
                remove(&dir);
                assert_eq!(unindexed(&main, &later.log), ROWS, "a judged row");
                (main, later, tree)
            }

            #[test]
            fn r6_a_count_of_cells_past_the_pointers_and_two_equal_separators_are_silence() {
                let (main, later, tree) = two_above("rows-count");
                let (leaf, fits) = (start_of(tree.leaves[1].0), (PAGE - 8) / 2);
                for (count, told) in [(fits, ROWS), (fits + 1, None)] {
                    let mut full = main.clone();
                    let cells = u16::try_from(count).expect("a count of cells");
                    full[leaf + 3..leaf + 5].copy_from_slice(&cells.to_be_bytes());
                    full[leaf + 8..leaf + PAGE].copy_from_slice(&[0x0f, 0].repeat(fits));
                    let place = "cells of the rowid 0 that each read and are no row";
                    assert_eq!(unindexed(&full, &later.log), told, "{count} {place}");
                }
                let root = start_of(tree.interior[0]);
                let key = |n: usize| {
                    let cell = [main[root + 12 + 2 * n], main[root + 13 + 2 * n]];
                    root + usize::from(u16::from_be_bytes(cell)) + 4
                };
                let ordered = main[key(0)] < main[key(1)] && main[key(1)] < 0x80;
                assert!(ordered, "two separators of one byte");
                let mut equal = main.clone();
                equal[key(1)] = main[key(0)];
                assert_eq!(unindexed(&equal, &later.log), None, "two equal separators");
            }

            #[test]
            fn r5_page_2_can_be_the_edge() {
                let (mut main, later, tree) = two_above("rows-second-page");
                let (low, leaf) = (page_of(&later, 0), tree.leaves[1].0);
                let named = frames(&later) == 2 && page_of(&later, 1) == leaf;
                let above = named && 2 < low && low < leaf;
                assert!(above, "a page above page 2, then the row's leaf");
                write_page(&mut main, &later, 0);
                let found = |log: &[u8]| {
                    let read = counts(&main, log);
                    let found = (read.ahead, read.odd, read.unjudged, read.unread);
                    (found, unindexed(&main, log))
                };
                let place = "the lower page holds its image, and the row's leaf is the edge";
                assert_eq!(found(&later.log), ((0, 1, 1, 0), None), "{place}");
                let mut laid = later.clone();
                laid.log.extend_from_within(frame(1)..frame(2));
                laid.log[frame(2)..frame(2) + 4].copy_from_slice(&2_u32.to_be_bytes());
                laid.seal(2, 1);
                let other = main[start_of(2)..start_of(3)] != laid.log[frame(2) + 24..];
                assert!(other, "page 2 holds no image of its own");
                let place = "laid by hand: a frame that names page 2, which is the edge";
                assert_eq!(found(&laid.log), ((0, 1, 0, 0), ROWS), "{place}");
            }

            #[test]
            fn the_answer_of_tail_stands_ahead_of_rows() {
                let dir = closed_store("rows-tail");
                let (_, mut files) =
                    lives_of(&dir, 4, Second::PassesAndCommits, |connection, _| {
                        let raised =
                            connection.execute("UPDATE record SET version = version + 1", []);
                        assert_eq!(raised, Ok(1), "one row");
                    });
                assert_eq!(read(&files), None, "a sound pair");
                let leaf = start_of(page_of(&files, 0));
                let row = leaf + payload_of(&files.main[leaf..], 0);
                let key = subject(1).key().to_bytes().len();
                let version = row + usize::from(files.main[row]) + 1 + key;
                assert_eq!(files.main[version], 5, "the version behind the pass");
                files.main[version] = 100;
                assert_eq!(counts(&files.main, &files.log).ahead, 1);
                assert_eq!(read(&files), Some("tail"));
                let alone = unindexed(&files.main, &files.log[..frame(1)]);
                assert_eq!(alone, ROWS, "a row ahead whose leaf is the edge");
            }

            #[test]
            fn r8_a_rowid_in_two_leaf_images_is_taken_at_its_higher_version() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-twice", &clock);
                let (page, leaf) = &tree.leaves[1];
                let row = same(leaf[0]);
                let mut files = life(&dir, &clock, |store| {
                    commit(store, [row]);
                    commit(store, [row]);
                });
                remove(&dir);
                let found: Vec<_> = (0..4).map(|n| page_of(&files, n)).collect();
                assert!(frames(&files) == 4 && found[2] < *page, "{found:?}");
                assert_eq!([found[1], found[3]], [*page; 2], "the leaf's frames");
                let main = passed(&files);
                let image = |n: usize| frame(n) + 24..frame(n + 1);
                let [lower, higher] = [1, 3].map(|n| files.log[image(n)].to_vec());
                for (ahead, behind, place) in [
                    (&lower, &higher, "the higher version on the higher page"),
                    (&higher, &lower, "the higher version on the lower page"),
                ] {
                    files.log[image(2)].copy_from_slice(ahead);
                    files.log[image(3)].copy_from_slice(behind);
                    files.seal(2, 1);
                    files.seal(3, 2);
                    let read = counts(&main, &files.log);
                    assert_eq!((read.found, read.ahead), (leaf.len(), 0), "{place}");
                    assert_eq!(unindexed(&main, &files.log), None, "{place}");
                }
            }

            #[test]
            fn r8_a_rowid_in_two_leaf_images_at_one_version_takes_the_row_of_the_lower_page() {
                let dir = closed_store("rows-twice-at-one-version");
                raise(held(&dir));
                let mut files = Files::of(&dir);
                raise(connect(&dir));
                let newer = main_of(&dir);
                remove(&dir);
                assert_eq!(frames(&files), 1, "the leaf's one image");
                files.log.extend_from_within(frame(0)..frame(1));
                let first = page_of(&files, 0);
                let leaf = &mut files.log[frame(1) + 24..];
                let row = payload_of(leaf, 0);
                let key = row + usize::from(leaf[row]) + 1;
                leaf[key] ^= 1;
                for (second, expected) in [(first + 1, (1, 1)), (first - 1, (0, 0))] {
                    files.log[frame(1)..frame(1) + 4].copy_from_slice(&second.to_be_bytes());
                    files.seal(1, 0);
                    let read = counts(&newer, &files.log);
                    assert_eq!(
                        (read.found, read.ahead),
                        expected,
                        "frame pages: {first}, {second}"
                    );
                }
            }

            type Versions = BTreeMap<(i64, Vec<u8>), i64>;

            fn versions(engine: &Connection, pages: Option<&BTreeSet<u32>>) -> Versions {
                let query = "SELECT kind, key, version FROM record WHERE rowid = ?1";
                let mut row = engine.prepare(query).expect("a row of the table");
                let named = |page: u32| pages.is_none_or(|pages| pages.contains(&page));
                let leaves = tree(engine).leaves.into_iter();
                let rowids = leaves.filter(|leaf| named(leaf.0)).flat_map(|leaf| leaf.1);
                let read = rowids.map(|rowid| {
                    row.query_row([rowid], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))
                });
                read.collect::<Result<_, _>>().expect("the rows")
            }

            fn judged(main: &[u8], own: &Files) -> [usize; 3] {
                let stands = engine(main, &[], |engine| versions(engine, None));
                let rows = |frames: usize| {
                    let (pages, log) = (named(own, 0..frames), &own.log[..frame(frames)]);
                    engine(&own.main, log, |engine| versions(engine, Some(&pages)))
                };
                let (all, first) = (rows(frames(own)), rows(commits(own)[0].end));
                let found = all
                    .iter()
                    .filter_map(|(key, row)| Some((row, stands.get(key)?)));
                let ahead = found.clone().filter(|(row, held)| held > row).count();
                let odd = first.iter().filter(|(key, row)| {
                    stands.get(*key).map_or(**row > 1, |held| **row > held + 1)
                });
                [found.count(), ahead, odd.count()]
            }

            #[test]
            fn j1_the_read_and_the_engine_count_the_same_rows() {
                let (mut ahead, mut odd, mut interior) = (0, 0, 0);
                let (mut within_a_pass, mut by_the_edge) = (0, 0);
                for seed in 1..=8_u64 {
                    let mut state = seed;
                    let mut random = |below: usize| {
                        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                        usize::try_from(state >> 33).expect("31 bits") % below
                    };
                    let (clock, dir) = (rising(), closed_store("rows-engine"));
                    let mut drawn = 1;
                    let lives = [(); 3].map(|()| {
                        let files = life(&dir, &clock, |store| {
                            for _ in 0..3 + random(4) {
                                let mut puts = BTreeMap::new();
                                for _ in 0..1 + random(6) {
                                    let old = i64::try_from(random(80)).expect("a draw") + 2;
                                    drawn += i64::from(old > drawn);
                                    let long = [0, 12, 40, 400][random(4)];
                                    puts.insert(old.min(drawn), random(long + 1));
                                }
                                commit(store, puts);
                            }
                        });
                        fold(&dir, &clock);
                        files
                    });
                    let last = main_of(&dir);
                    remove(&dir);
                    interior += engine(&last, &[], tree).interior.len();
                    let [first, second, third] = &lives;
                    let agreed = |main: &[u8], own: &Files, place: &str| {
                        let read = counts(main, &own.log);
                        let found = [read.found, read.ahead, read.odd];
                        assert_eq!(found, judged(main, own), "seed {seed}, {place}: {read:?}");
                        read
                    };
                    for own in &lives {
                        for (main, place) in [(&own.main, "rest"), (&passed(own), "a pass")] {
                            let told = (agreed(main, own, place).ahead, unindexed(main, &own.log));
                            assert_eq!(told, (0, None), "seed {seed}, {place}");
                        }
                        let swept = swept(own, 2);
                        assert_eq!(
                            swept.ahead,
                            [],
                            "seed {seed}: cuts that the first arm tells"
                        );
                        within_a_pass += swept.whole;
                        by_the_edge += swept.edge;
                    }
                    for (main, own, place) in [
                        (&third.main, first, "newer"),
                        (&last, first, "newest"),
                        (&last, second, "newest beside the second"),
                        (&first.main, second, "older"),
                        (&first.main, third, "oldest"),
                        (&second.main, third, "older beside the third"),
                    ] {
                        let read = agreed(main, own, place);
                        ahead += read.ahead;
                        odd += read.odd;
                    }
                }
                assert!(
                    ahead > 0 && odd > 0 && interior > 0,
                    "{ahead}, {odd}, {interior}"
                );
                assert!(
                    within_a_pass > 0 && by_the_edge > 0,
                    "{within_a_pass} states of a pass in which a row reads odd, {by_the_edge} cuts that the edge silences"
                );
            }

            #[test]
            fn a22_the_read_over_held_descriptors_answers_as_the_read_of_the_two_names_does() {
                let clock = rising();
                let (dir, seeded, tree) = seed("rows-held", &clock);
                let row = same(tree.leaves[1].1[0]);
                life(&dir, &clock, |store| commit(store, [row]));
                fold(&dir, &clock);
                let later = life(&dir, &clock, |store| commit(store, [row]));
                remove(&dir);
                let (older, grown) = older_main();
                let (first, passed) = lives(3, Second::Passes);
                let (before, anew) = lives(4, Second::PassesAndCommits);
                let laid = |main: &[u8], of: &Files| Files {
                    main: main.to_vec(),
                    ..of.clone()
                };
                let mut short = anew.clone();
                short.log.truncate(32);
                let rows = [
                    (laid(&older, &grown), Some("cover")),
                    (laid(&first.main, &passed), Some("index")),
                    (laid(&before.main, &anew), Some("tail")),
                    (laid(&seeded, &later), ROWS),
                    (grown, None),
                    (passed, None),
                    (anew, None),
                    (later, None),
                    (short, None),
                ];
                for (at, (files, word)) in rows.into_iter().enumerate() {
                    let dir = image(&files.main, &files.log, &files.index);
                    let main = dir.join(FILE_NAME);
                    let log = super::log(&dir);
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    assert_eq!(read_pair(&main), word, "row {at}: by the names");
                    for path in [&main, &log] {
                        fs::remove_file(path).expect("take the name away");
                    }
                    for turn in ["first", "second"] {
                        let read = read_held(&held[0], &held[1], &main).expect("a judged pair");
                        assert_eq!(read.word(), word, "row {at}: the {turn} read");
                    }
                    remove(&dir);
                }
            }

            #[test]
            fn a23_a_held_pair_that_the_read_could_not_judge_is_told_from_a_silent_one() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-unjudged", &clock);
                let row = same(tree.leaves[1].1[0]);
                let records = life(&dir, &clock, |store| commit(store, [row]));
                remove(&dir);
                let (_, wide) = lives_of(&wide_store(65_536), 3, Second::Passes, write_wide);
                for (kind, files) in [("a record store", records), ("another store", wide)] {
                    let dir = image(&files.main, &files.log, &files.index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let (index, moved) = (dir.join(format!("{FILE_NAME}-shm")), dir.join("moved"));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    let unread = [&main, &log].map(|path| {
                        let file = File::options().write(true).open(path);
                        file.expect("a descriptor that reads nothing")
                    });
                    let read = |stands: &File, logged: &File| read_held(stands, logged, &main);
                    let silent = Some(crate::HeldRead::Silent);
                    assert_eq!(read(&held[0], &held[1]), silent, "{kind}: each file reads");
                    assert_eq!(read(&unread[0], &held[1]), None, "{kind}: the main file");
                    assert_eq!(read(&held[0], &unread[1]), None, "{kind}: the log");
                    fs::rename(&index, &moved).expect("move the index");
                    assert_eq!(read(&held[0], &held[1]), silent, "{kind}: no index");
                    symlink(&moved, &index).expect("a link at the index's name");
                    assert_eq!(read(&held[0], &held[1]), None, "{kind}: a linked index");
                    fs::rename(&moved, &index).expect("move the index back over the link");
                    remove(&dir);
                }
            }

            #[test]
            fn a24_a_held_pair_whose_rows_cannot_load_a_page_is_not_judged() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-held-unread-page", &clock);
                let row = same(tree.leaves[1].1[0]);
                let files = life(&dir, &clock, |store| commit(store, [row]));
                remove(&dir);
                for (length, answer) in [
                    (files.main.len(), Some(crate::HeldRead::Silent)),
                    (2_048, None),
                ] {
                    let dir = image(&files.main[..length], &files.log[..32], &files.index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    let read = read_held(&held[0], &held[1], &main);
                    assert_eq!(read, answer, "a main file of {length} bytes");
                    remove(&dir);
                }
            }

            #[test]
            fn a25_a_held_pair_whose_index_counts_more_frames_than_its_log_holds_is_not_judged() {
                let (_, passed) = lives(3, Second::Passes);
                for (copied, answer) in [(3_u32, Some(crate::HeldRead::Silent)), (4, None)] {
                    let mut index = passed.index.clone();
                    index[96..100].copy_from_slice(&copied.to_ne_bytes());
                    let dir = image(&passed.main, &passed.log, &index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    let read = read_held(&held[0], &held[1], &main);
                    let of_three = format!("{copied} copied of 3 frames");
                    assert_eq!((read, read_pair(&main)), (answer, None), "{of_three}");
                    remove(&dir);
                }
            }

            #[test]
            fn a26_the_word_of_an_unsynced_copy_leaves_index_no_frame_and_needs_every_counted_one()
            {
                use crate::HeldRead::{Mismatch, ShortIndex, Silent};

                let (first, passed) = lives(3, Second::Passes);
                let (older, grown) = older_main();
                let (before, anew) = lives(4, Second::PassesAndCommits);
                let beside = |main: &[u8], of: &Files, frames: usize| {
                    let mut files = of.clone();
                    files.main = main.to_vec();
                    files.log.truncate(files.frame(frames).0.min(of.log.len()));
                    files
                };
                let mut other = beside(&passed.main, &passed, 2);
                for at in [32, 80] {
                    other.index[at] ^= 1;
                }
                let mut apart = beside(&passed.main, &passed, 2);
                apart.index[48] ^= 1;
                let mut more = passed.clone();
                more.count(4);
                let [index, cover, tail] =
                    ["index", "cover", "tail"].map(|word| Some(Mismatch(word)));
                let (silent, short) = (Some(Silent), Some(ShortIndex));
                let rows = [
                    (beside(&first.main, &passed, 3), index, silent),
                    (beside(&passed.main, &passed, 3), silent, silent),
                    (beside(&passed.main, &passed, 2), short, short),
                    (more, None, short),
                    (beside(&first.main, &passed, 2), short, short),
                    (beside(&older, &grown, 99), cover, cover),
                    (beside(&before.main, &anew, 99), tail, tail),
                    (other, silent, silent),
                    (apart, silent, silent),
                ];
                for (at, (files, unset, set)) in rows.into_iter().enumerate() {
                    for (word, answer) in [(0, unset), (1, set), (u32::MAX, set)] {
                        let mut index = files.index.clone();
                        index[132..136].copy_from_slice(&word.to_ne_bytes());
                        let dir = image(&files.main, &files.log, &index);
                        let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                        let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                        let read = read_held(&held[0], &held[1], &main);
                        assert_eq!(read, answer, "row {at} at the word {word}");
                        let named = answer.and_then(crate::HeldRead::word);
                        assert_eq!(read_pair(&main), named, "row {at} at the word {word}");
                        fs::remove_file(&log).expect("take the log away");
                        assert_eq!(read_pair(&main), None, "row {at}: beside no log");
                        remove(&dir);
                    }
                }
            }

            #[test]
            fn a_held_pair_is_judged_at_a_page_of_512_bytes_and_at_no_smaller_or_uneven_one() {
                let silent = Some(crate::HeldRead::Silent);
                for (size, answer) in [(512_u16, silent), (256, None), (1_536, None)] {
                    let (mut main, mut log) = ([0; 1_536], [0; 32]);
                    main[16..18].copy_from_slice(&size.to_be_bytes());
                    log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
                    log[8..12].copy_from_slice(&u32::from(size).to_be_bytes());
                    let dir = image(&main, &log, &[]);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    let read = read_held(&held[0], &held[1], &main);
                    assert_eq!(read, answer, "a page of {size} bytes");
                    remove(&dir);
                }
            }

            #[test]
            fn a_partial_checkpoint_needs_the_uncopied_commit_in_the_held_log() {
                let (mut files, _) = lives(3, Second::Passes);
                files.count(2);
                let older = files.main.clone();
                files.pass(1);
                let prefix = files.frame(2).0;
                for (main, length, answer, word) in [
                    (
                        &files.main,
                        files.log.len(),
                        Some(crate::HeldRead::Silent),
                        None,
                    ),
                    (&files.main, prefix, None, None),
                    (
                        &older,
                        prefix,
                        Some(crate::HeldRead::ShortIndex),
                        Some("index"),
                    ),
                ] {
                    let dir = image(main, &files.log[..length], &files.index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    assert_eq!(read_pair(&main), word);
                    assert_eq!(read_held(&held[0], &held[1], &main), answer);
                    remove(&dir);
                }
            }

            #[test]
            fn an_index_that_counts_more_frames_copied_than_admitted_is_not_judged() {
                let (_, passed) = lives(3, Second::Passes);
                for (admitted, answer) in [(3_u32, Some(crate::HeldRead::Silent)), (2, None)] {
                    let mut index = passed.index.clone();
                    for at in [16, 64] {
                        index[at..at + 4].copy_from_slice(&admitted.to_ne_bytes());
                    }
                    let dir = image(&passed.main, &passed.log, &index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    let read = read_held(&held[0], &held[1], &main);
                    assert_eq!(read, answer, "{admitted} frames admitted beside 3 copied");
                    remove(&dir);
                }
            }

            #[test]
            fn a_tail_is_told_over_an_index_that_counts_more_frames_copied_than_admitted() {
                let write = |connection: &Connection, n: u16| match n {
                    2 => write_wide(connection, n),
                    _ => commit_frame(connection),
                };
                let (first, second) =
                    lives_of(&wide_store(8_192), 4, Second::PassesAndCommits, write);
                let mut files = Files {
                    main: first.main,
                    ..second
                };
                files.pass(0);
                for copied in [1, 2] {
                    files.count(copied);
                    let dir = image(&files.main, &files.log, &files.index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    assert_eq!(read_pair(&main), Some("tail"), "{copied} copied");
                    let read = read_held(&held[0], &held[1], &main);
                    let tail = Some(crate::HeldRead::Mismatch("tail"));
                    assert_eq!(read, tail, "{copied} copied");
                    remove(&dir);
                }
            }

            #[test]
            fn rows_tell_over_an_index_that_admits_a_frame_more_than_its_log_holds() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-more-admitted", &clock);
                let row = same(tree.leaves[1].1[0]);
                let older = life(&dir, &clock, |store| commit(store, [row]));
                fold(&dir, &clock);
                life(&dir, &clock, |store| commit(store, [row]));
                let newer = fold(&dir, &clock);
                remove(&dir);
                let mut files = Files {
                    main: newer,
                    ..older
                };
                files.pass(0);
                files.count(1);
                let all = u32::try_from(frames(&files)).expect("a count of frames");
                for admitted in [all, all + 1] {
                    for at in [16, 64] {
                        files.index[at..at + 4].copy_from_slice(&admitted.to_ne_bytes());
                    }
                    let dir = image(&files.main, &files.log, &files.index);
                    let (main, log) = (dir.join(FILE_NAME), super::log(&dir));
                    let held = [&main, &log].map(|path| File::open(path).expect("a held file"));
                    assert_eq!(read_pair(&main), ROWS, "{admitted} admitted of {all}");
                    let read = read_held(&held[0], &held[1], &main);
                    let rows = Some(crate::HeldRead::Mismatch("rows"));
                    assert_eq!(read, rows, "{admitted} admitted of {all}");
                    remove(&dir);
                }
            }

            #[test]
            fn a_page_that_the_rows_cannot_load_is_an_error_and_no_silence() {
                let clock = rising();
                let (dir, _, tree) = seed("rows-unread-page", &clock);
                let row = same(tree.leaves[1].1[0]);
                let files = life(&dir, &clock, |store| commit(store, [row]));
                remove(&dir);
                let dir = image(&files.main, &files.log, &files.index);
                let main = File::options()
                    .read(true)
                    .write(true)
                    .open(dir.join(FILE_NAME));
                let pair = Pair {
                    main: main.expect("the main file"),
                    log: File::open(super::log(&dir)).expect("the log"),
                    size: 4_096,
                    pages: u64::try_from(files.main.len() / PAGE).expect("a count of pages"),
                };
                let valid = walk(&pair.log, 4_096, 1 << 20).expect("a walk").valid;
                let header = files.main.first_chunk().expect("the header");
                let read = || {
                    let counts = rows::read(header, &pair, &valid, rows::BUDGET);
                    let counts = counts.map(|counts| counts.is_some_and(|counts| counts.found > 0));
                    counts.map_err(|error| error.kind())
                };
                assert_eq!(read(), Ok(true), "each page loads");
                for length in [4_096, 0] {
                    pair.main.set_len(length).expect("a shorter main file");
                    let failed = Err(std::io::ErrorKind::UnexpectedEof);
                    assert_eq!(read(), failed, "a main file of {length} bytes");
                }
                remove(&dir);
            }
        }
    }
}

#[test]
fn a_second_link_is_two_names_or_more() {
    use std::os::unix::fs::MetadataExt;
    let dir = fresh("second-link-count");
    fs::create_dir(&dir).expect("make the directory");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    let names = ["", "-wal", "-shm"].map(|suffix| dir.join(format!("{FILE_NAME}{suffix}")));
    let held = fs::File::create_new(&names[0]).expect("make the file");
    let counted = |links: u64| {
        let found = held.metadata().expect("read the held file");
        assert_eq!(found.nlink(), links, "the fixture's count of links");
        super::has_second_link(&found)
    };
    assert!(!counted(1));
    fs::hard_link(&names[0], &names[1]).expect("a second name");
    assert!(counted(2));
    fs::hard_link(&names[0], &names[2]).expect("a third name");
    assert!(counted(3));
    for name in &names {
        fs::remove_file(name).expect("remove a name");
    }
    assert!(!counted(0));
    remove(&dir);
}

mod one_path {
    use std::cell::Cell;
    use std::fs::{self, File};
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};

    use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};

    use super::scratch::{Dir, Scratch};
    use super::{clock, store_and_log, subject};
    use crate::{ErrorClass, FILE_NAME, OpenError, Phase, SqliteStore};

    fn owner_only(path: &Path, mode: u32) {
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))
            .expect("set the mode");
    }

    fn stored(case: &mut Scratch, name: &str, draw: u128) -> (Dir, PathBuf) {
        let above = case.made_dir(Scratch::CASE, name);
        fs::create_dir(case.dir_path(above)).expect("make the directory above the store");
        owner_only(&case.dir_path(above), 0o700);
        let dir = case.store_in(above, "store");
        let store = SqliteStore::create(&dir, clock()).expect("create");
        let put = Transaction::new().put(subject(draw), Expect::Absent);
        store.commit(put).expect("commit one record");
        drop(store);
        (above, dir)
    }

    fn fixture(name: &str) -> (Scratch, [PathBuf; 5]) {
        let mut case = Scratch::new(&super::unit_parent(), name);
        owner_only(case.path(), 0o700);
        let (checked_above, checked) = stored(&mut case, "checked", 1);
        let (other_above, other) = stored(&mut case, "other", 2);
        let outside = case.store("outside");
        fs::create_dir(&outside).expect("make the linked file's directory");
        owner_only(&outside, 0o700);
        let linked = outside.join(FILE_NAME);
        fs::write(&linked, [0x5a_u8; 8192]).expect("write the linked file");
        owner_only(&linked, 0o600);
        fs::hard_link(&linked, other.join(format!("{FILE_NAME}-wal")))
            .expect("link the log's name");
        assert_eq!(
            SqliteStore::open(&other, clock()).map(drop),
            Err(OpenError::NotRegularFile),
            "the other store is one that the checks refuse"
        );
        let above = [checked_above, other_above].map(|dir| case.dir_path(dir));
        let [checked_above, other_above] = above;
        (case, [checked_above, checked, other_above, other, linked])
    }

    fn main_file(store: &SqliteStore) -> Option<PathBuf> {
        let inner = store.raw();
        inner.connection.as_ref()?.path().map(PathBuf::from)
    }

    #[test]
    fn a_store_opens_through_a_link_above_it_at_its_canonical_path() {
        let (mut case, [checked_above, checked, ..]) = fixture("one-path-stable-link");
        let link = case.path().join("link");
        symlink(&checked_above, &link).expect("link to the directory above the checked store");
        case.planted("link");
        let canonical = fs::canonicalize(&checked).expect("the checked store's canonical path");
        let store = SqliteStore::open(&link.join("store"), clock()).expect("open through the link");
        assert_eq!(main_file(&store), Some(canonical.join(FILE_NAME)));
        assert_eq!(store.fault(), None);
        assert!(store.get(&subject(1).key()).expect("get").is_some());
        drop(store);
        case.remove();
    }

    #[test]
    fn the_comparison_admits_one_directory_and_refuses_two_directories_or_none() {
        let (mut case, [checked_above, checked, _, other, _]) = fixture("one-path-identity");
        let link = case.path().join("link");
        symlink(&checked_above, &link).expect("link to the directory above the checked store");
        case.planted("link");
        let refused = Err(OpenError::NotRegularFile);
        owner_only(&other, 0o300);
        let directories = [
            crate::same_directory(&checked, &checked),
            crate::same_directory(&link.join("store"), &checked),
            crate::same_directory(&checked, &other),
            crate::same_directory(&other, &checked),
        ];
        owner_only(&other, 0o700);
        assert_eq!(
            directories,
            [Ok(()), Ok(()), refused.clone(), refused.clone()],
            "one directory by its path and through a link, then two directories, one of mode 0300"
        );
        let file = checked.join(FILE_NAME);
        let pipe = case.fifo(Scratch::CASE, "pipe");
        let others = [
            crate::same_directory(&checked, &checked.join("absent")),
            crate::same_directory(&checked, &file),
            crate::same_directory(&file, &file),
            crate::same_directory(&checked, &pipe),
        ];
        assert_eq!(
            others,
            [(); 4].map(|()| refused.clone()),
            "no entry, a regular file, a regular file beside itself, and a FIFO with no writer"
        );
        case.remove();
    }

    /// The hook runs between the checks and the engine's open and points the link above the store at the
    /// other directory.
    #[test]
    fn a_link_above_the_store_that_moves_behind_the_checks_leaves_the_engine_on_the_checked_store()
    {
        let (mut case, [checked_above, checked, other_above, other, linked]) =
            fixture("one-path-moved-link");
        let link = case.path().join("link");
        symlink(&checked_above, &link).expect("link to the directory above the checked store");
        case.planted("link");
        let before = (store_and_log(&other), fs::read(&linked).expect("read"));
        let moved = Cell::new(0);
        let moves = |path: &Path| {
            let handle = File::open(path);
            fs::remove_file(&link).expect("remove the link");
            symlink(&other_above, &link).expect("point the link at the other directory");
            moved.set(moved.get() + 1);
            handle
        };
        let store = SqliteStore::enter(&link.join("store"), clock(), &moves, &File::sync_all)
            .expect("the store the checks read opens");
        assert_eq!(
            (moved.get(), fs::read_link(&link).expect("read the link")),
            (1, other_above),
            "the hook ran once and left the link at the other directory"
        );
        let canonical = fs::canonicalize(&checked).expect("the checked store's canonical path");
        assert_eq!(
            main_file(&store),
            Some(canonical.join(FILE_NAME)),
            "the engine opened the file of the directory the checks read"
        );
        assert_eq!(store.fault(), None);
        assert!(store.get(&subject(1).key()).expect("get").is_some());
        assert!(store.get(&subject(2).key()).expect("get").is_none());
        drop(store);
        let after = (store_and_log(&other), fs::read(&linked).expect("read"));
        assert!(
            after == before,
            "the other store or the linked file changed"
        );
        assert!(!other.join(format!("{FILE_NAME}-shm")).exists());
        case.remove();
    }

    /// The hook moves the directory above the store aside and puts a link to the other directory at its name.
    /// The named path and the previously resolved path both reach the other store when the engine attempts the
    /// open. The engine rejects the symlink, and both stores keep their bytes.
    #[test]
    fn a_link_that_takes_a_name_of_the_resolved_path_behind_the_checks_is_refused_by_the_engine() {
        let (case, [checked_above, checked, other_above, other, linked]) =
            fixture("one-path-planted-link");
        let aside = case.path().join("aside");
        let before = (
            store_and_log(&checked),
            store_and_log(&other),
            fs::read(&linked).expect("read"),
        );
        let takes = |path: &Path| {
            let handle = File::open(path);
            fs::rename(&checked_above, &aside).expect("move the directory aside");
            symlink(&other_above, &checked_above).expect("put a link at the directory's name");
            handle
        };
        let answer = SqliteStore::enter(&checked, clock(), &takes, &File::sync_all).map(drop);
        fs::remove_file(&checked_above).expect("remove the link");
        fs::rename(&aside, &checked_above).expect("move the directory back");
        assert_eq!(
            answer,
            Err(OpenError::Failed {
                step: "open the store file",
                class: ErrorClass::Other,
                code: 1550,
            }),
            "the engine refuses a link in the name by its code for one"
        );
        let after = (
            store_and_log(&checked),
            store_and_log(&other),
            fs::read(&linked).expect("read"),
        );
        assert!(after == before, "a store or the linked file changed");
        for dir in [&checked, &other] {
            assert!(!dir.join(format!("{FILE_NAME}-shm")).exists());
        }
        case.remove();
    }

    /// When mode 0300 prevents `File::open` from reading the directory, `SqliteStore::open` returns a
    /// quarantined store handle with a `Phase::DirectorySync` fault. When `File::open` reads the directory, as
    /// for a privileged process, the handle has no fault.
    #[test]
    fn a_store_directory_that_cannot_be_opened_for_reading_gives_a_quarantined_handle() {
        let (mut case, [_, checked, ..]) = fixture("one-path-unreadable");
        let empty = case.store("empty");
        fs::create_dir(&empty).expect("make a directory with no store file");
        let before = store_and_log(&checked);
        owner_only(&checked, 0o300);
        owner_only(&empty, 0o300);
        let privileged = File::open(&checked).is_ok();
        let sound = SqliteStore::open(&checked, clock()).map(|store| {
            let fault = store.fault();
            let put = Transaction::new().put(subject(3), Expect::Absent);
            (
                fault.map(|fault| (fault.phase(), fault.class(), fault.code())),
                store.get(&subject(1).key()).map(|found| found.is_some()),
                store.now().is_ok(),
                store.commit(put),
            )
        });
        let lone = SqliteStore::open(&empty, clock()).map(drop);
        owner_only(&checked, 0o700);
        owner_only(&empty, 0o700);
        let fault = (!privileged).then_some((Phase::DirectorySync, ErrorClass::Io, 13));
        let committed = if privileged {
            Ok(())
        } else {
            Err(CommitError::Unavailable)
        };
        assert_eq!(
            (sound, lone),
            (
                Ok((fault, Ok(true), true, committed)),
                Err(OpenError::NotRegularFile)
            ),
            "a sound store's fault, its record, its clock and its commit; then a directory with no store file"
        );
        assert_eq!(
            store_and_log(&checked) == before,
            !privileged,
            "the store's bytes change with a committed record alone"
        );
        case.remove();
    }
}
