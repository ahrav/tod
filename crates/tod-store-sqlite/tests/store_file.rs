use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tod_core::records::Timestamp;
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, OpenError, SqliteStore, system_clock};

const RECORD: &str = "CREATE TABLE record (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1), body BLOB NOT NULL,
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT, WITHOUT ROWID";
const META: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), layout INTEGER NOT NULL CHECK (layout >= 1),
  form_level INTEGER NOT NULL CHECK (form_level >= 1), clock_mark INTEGER NOT NULL CHECK (clock_mark >= 0)) STRICT";

const CREATED_SCHEMA: [(&str, &str, &str, &str); 6] = [
    (
        "index",
        "record_delivery",
        "record",
        "CREATE INDEX record_delivery ON record (delivery) WHERE delivery IS NOT NULL",
    ),
    (
        "index",
        "record_open_wait_task",
        "record",
        "CREATE INDEX record_open_wait_task ON record (open_wait_task) WHERE open_wait_task IS NOT NULL",
    ),
    (
        "index",
        "record_pending_correlation",
        "record",
        "CREATE INDEX record_pending_correlation ON record (pending_correlation) WHERE pending_correlation IS NOT NULL",
    ),
    (
        "index",
        "record_pending_source",
        "record",
        "CREATE INDEX record_pending_source ON record (pending_source, pending_since) WHERE pending_source IS NOT NULL",
    ),
    ("table", "meta", "meta", META),
    ("table", "record", "record", RECORD),
];

fn fresh(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("store-file-{name}"));
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove an earlier run's directory");
    }
    fs::create_dir_all(&dir).expect("make the test's directory");
    dir
}

fn remove(dir: &Path) {
    fs::remove_dir_all(dir).expect("remove the test's directory");
}

fn clock() -> HostClock {
    Arc::new(system_clock)
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("stat").permissions().mode() & 0o777
}

#[test]
fn created_schema_equals_the_pinned_rows() {
    let dir = fresh("schema").join("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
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
    let pinned: Vec<_> = CREATED_SCHEMA
        .iter()
        .map(|&(kind, name, table, sql)| (kind.into(), name.into(), table.into(), sql.into()))
        .collect();
    assert_eq!(rows, pinned);
    let header: (i64, i64, String, (i64, i64, i64, i64)) = (
        connection
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .expect("id"),
        connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version"),
        connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("mode"),
        connection
            .query_row("SELECT * FROM meta", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .expect("meta"),
    );
    assert_eq!(header, (0x546F_6452, 1, "wal".to_owned(), (1, 1, 1, 0)));
    drop(store);
    drop(statement);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn directory_and_every_file_are_owner_only() {
    let parent = fresh("modes");
    let control = parent.join("control");
    File::create(&control).expect("create the control file with no mode request");
    let umask_leaves_bits = mode(&control) & 0o077 != 0;
    let dir = parent.join("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store.now().expect("read the clock");
    assert_eq!(mode(&dir), 0o700, "the store directory");
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir).expect("read the store directory") {
        let entry = entry.expect("read an entry");
        assert_eq!(mode(&entry.path()), 0o600, "{:?}", entry.file_name());
        names.push(entry.file_name().into_string().expect("a UTF-8 name"));
    }
    names.sort();
    assert_eq!(names, ["store.db", "store.db-shm", "store.db-wal"]);
    if !umask_leaves_bits {
        eprintln!(
            "the process's umask leaves no group or other bit on the control file; \
             the test asserts the modes alone"
        );
    }
    drop(store);
    remove(&parent);
}

#[test]
fn linked_engine_is_at_least_3_51_3() {
    assert!(
        rusqlite::version_number() >= 3_051_003,
        "linked engine {}",
        rusqlite::version()
    );
}

#[test]
fn readings_hold_against_a_host_clock_that_steps_back() {
    let dir = fresh("clock").join("store");
    let host = Arc::new(AtomicU64::new(10_000));
    let reading = Arc::clone(&host);
    let store = SqliteStore::create(
        &dir,
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::SeqCst))),
    )
    .expect("create");
    let mut last = 0;
    for host_millis in [10_000, 9_000, 12_000, 11_999, 0, 12_500, 3] {
        host.store(host_millis, Ordering::SeqCst);
        let now = store.now().expect("read the clock").as_millis();
        assert!(now >= last, "a reading went back from {last} to {now}");
        assert!(now >= host_millis);
        last = now;
    }
    assert_eq!(last, 12_500);

    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    writer
        .execute("UPDATE meta SET clock_mark = ?1", [40_000_i64])
        .expect("set the mark");
    host.store(20_000, Ordering::SeqCst);
    assert_eq!(
        store.now().expect("read the clock"),
        Timestamp::from_millis(40_000)
    );
    writer
        .execute("DELETE FROM meta", [])
        .expect("delete the meta row");
    let error = store.now().expect_err("a missing mark is unavailable");
    assert_eq!(
        error.kind(),
        tod_core::port_error::PortErrorKind::Unavailable
    );
    drop((store, writer));
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn create_refuses_an_existing_path_and_a_missing_parent() {
    let parent = fresh("create");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let before = fs::read(dir.join(FILE_NAME)).expect("read the store");
    assert_eq!(
        SqliteStore::create(&dir, clock()).expect_err("an existing path"),
        OpenError::PathExists
    );
    assert_eq!(
        fs::read(dir.join(FILE_NAME)).expect("read the store"),
        before
    );
    File::create(parent.join("file")).expect("create a file");
    assert_eq!(
        SqliteStore::create(&parent.join("file"), clock()).expect_err("an existing file"),
        OpenError::PathExists
    );
    assert!(matches!(
        SqliteStore::create(&parent.join("missing").join("store"), clock()),
        Err(OpenError::Failed {
            step: "make the store directory",
            class: ErrorClass::Io,
            code: 2,
        })
    ));
    SqliteStore::open(&dir, clock()).expect("the created store opens");
    remove(&parent);
}

#[test]
fn from_connection_refuses_a_connection_inside_a_transaction() {
    let dir = fresh("transaction").join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
    connection.execute_batch("BEGIN").expect("begin");
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("inside a transaction"),
        OpenError::InTransaction
    );
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn refusal_reason_follows_the_cut_length() {
    let parent = fresh("lengths");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let mut lengths: Vec<usize> = (0..=64).collect();
    lengths.extend([99, 100, 101, 1024, 4095, 4096]);
    for cut in lengths {
        let dir = parent.join(format!("cut-{cut}"));
        fs::create_dir(&dir).expect("make the directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
        fs::write(dir.join(FILE_NAME), &base[..cut]).expect("write the cut");
        fs::set_permissions(dir.join(FILE_NAME), fs::Permissions::from_mode(0o600))
            .expect("set 0600");
        let expected = match cut {
            0 | 1 => OpenError::ApplicationId { found: 0 },
            2..=23 => OpenError::Damaged { code: 26 },
            _ => OpenError::Damaged { code: 11 },
        };
        let refusal = SqliteStore::open(&dir, clock()).expect_err("a cut store");
        assert_eq!(refusal, expected, "cut at {cut} bytes");
        assert!(
            fs::read(dir.join(FILE_NAME)).expect("read") == base[..cut],
            "the refusal changed the store cut at {cut} bytes"
        );
    }
    remove(&parent);
}

fn owner_store(dir: &Path, bytes: &[u8]) {
    fs::create_dir(dir).expect("make the store directory");
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    fs::write(dir.join(FILE_NAME), bytes).expect("write the store file");
    fs::set_permissions(dir.join(FILE_NAME), fs::Permissions::from_mode(0o600)).expect("set 0600");
}

#[test]
fn the_earlier_reason_wins_when_two_hold() {
    let parent = fresh("order");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let cases: [(&str, &str, OpenError); 6] = [
        (
            "foreign_and_no_layout",
            "PRAGMA application_id = 7; PRAGMA user_version = 0;",
            OpenError::ApplicationId { found: 7 },
        ),
        (
            "no_layout_and_delete",
            "PRAGMA user_version = 0; PRAGMA journal_mode = DELETE;",
            OpenError::NoLayout,
        ),
        (
            "negative_layout",
            "PRAGMA user_version = -1;",
            OpenError::NoLayout,
        ),
        (
            "newer_and_delete",
            "PRAGMA user_version = 5; PRAGMA journal_mode = DELETE;",
            OpenError::NewerLayout { found: 5, known: 1 },
        ),
        (
            "delete_and_analyzed",
            "ANALYZE; PRAGMA journal_mode = DELETE;",
            OpenError::JournalMode,
        ),
        (
            "analyzed_and_no_meta",
            "ANALYZE; DELETE FROM meta;",
            OpenError::Schema,
        ),
    ];
    for (name, sql, expected) in cases {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        Connection::open(dir.join(FILE_NAME))
            .and_then(|connection| connection.execute_batch(sql))
            .expect("edit the copy");
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err(name),
            expected,
            "{name}"
        );
    }

    let empty_with_group_bit = parent.join("empty_with_group_bit");
    owner_store(&empty_with_group_bit, &[]);
    fs::set_permissions(&empty_with_group_bit, fs::Permissions::from_mode(0o750))
        .expect("add a group bit");
    let directory_at_file = parent.join("directory_at_file");
    fs::create_dir(&directory_at_file).expect("make the store directory");
    fs::set_permissions(&directory_at_file, fs::Permissions::from_mode(0o750))
        .expect("add a group bit");
    fs::create_dir(directory_at_file.join(FILE_NAME)).expect("make a directory at the file");
    assert_eq!(
        SqliteStore::open(&empty_with_group_bit, clock()).expect_err("a group bit"),
        OpenError::ModeBits
    );
    assert_eq!(
        SqliteStore::open(&directory_at_file, clock()).expect_err("no regular file"),
        OpenError::NotRegularFile
    );
    remove(&parent);
}

#[test]
fn open_refuses_other_bits_engine_files_and_irregular_paths() {
    let parent = fresh("paths");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");

    let other_dir = parent.join("other_dir");
    owner_store(&other_dir, &base);
    fs::set_permissions(&other_dir, fs::Permissions::from_mode(0o701)).expect("an other bit");
    let other_file = parent.join("other_file");
    owner_store(&other_file, &base);
    fs::set_permissions(
        other_file.join(FILE_NAME),
        fs::Permissions::from_mode(0o604),
    )
    .expect("an other bit");
    let open_log = parent.join("open_log");
    owner_store(&open_log, &base);
    fs::write(open_log.join("store.db-wal"), []).expect("write a log file");
    fs::set_permissions(
        open_log.join("store.db-wal"),
        fs::Permissions::from_mode(0o640),
    )
    .expect("a group bit");
    for dir in [&other_dir, &other_file, &open_log] {
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("a mode bit"),
            OpenError::ModeBits,
            "{dir:?}"
        );
    }

    let linked = parent.join("linked");
    fs::create_dir(&linked).expect("make the store directory");
    fs::set_permissions(&linked, fs::Permissions::from_mode(0o700)).expect("set 0700");
    std::os::unix::fs::symlink(base_dir.join(FILE_NAME), linked.join(FILE_NAME))
        .expect("link the store file");
    let file_as_dir = parent.join("file_as_dir");
    fs::write(&file_as_dir, b"").expect("write a file where the directory goes");
    for dir in [&linked, &file_as_dir] {
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("no regular file"),
            OpenError::NotRegularFile,
            "{dir:?}"
        );
    }
    SqliteStore::open(&base_dir, clock()).expect("the base store opens");
    remove(&parent);
}
