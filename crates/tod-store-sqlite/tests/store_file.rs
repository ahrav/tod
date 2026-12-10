use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use rusqlite::hooks::{AuthContext, Authorization};
use tod_core::port_error::PortErrorKind;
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
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    dir
}

fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read the store directory")
        .map(|entry| {
            let path = entry.expect("read an entry").path();
            let name = path
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            let bytes = if path.is_file() {
                fs::read(&path).expect("read a file")
            } else {
                Vec::new()
            };
            (name, bytes)
        })
        .collect();
    entries.sort();
    entries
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
    let version = rusqlite::version_number();
    assert!(
        version >= 3_051_003 && version != 3_052_000,
        "linked engine {}",
        rusqlite::version()
    );
    assert_eq!(
        version,
        rusqlite::ffi::SQLITE_VERSION_NUMBER,
        "the linked engine is the compiled-in one"
    );
}

#[test]
fn system_clock_reads_milliseconds_since_the_epoch() {
    let unix = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_millis()
    };
    let held = (0..3).any(|_| {
        let before = unix();
        let reading = u128::from(system_clock().as_millis());
        before <= reading && reading <= unix()
    });
    assert!(
        held,
        "system_clock reads outside two samples of the epoch milliseconds"
    );
}

#[test]
fn readings_hold_against_a_host_clock_that_steps_back() {
    let dir = fresh("clock").join("store");
    let host = Arc::new(AtomicU64::new(10_000));
    let reading = Arc::clone(&host);
    let host_clock: HostClock =
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::SeqCst)));
    let store = SqliteStore::create(&dir, Arc::clone(&host_clock)).expect("create");
    let read = |store: &SqliteStore, host_millis: u64| {
        host.store(host_millis, Ordering::SeqCst);
        store.now().expect("read the clock").as_millis()
    };
    for (host_millis, expected) in [
        (10_000, 10_000),
        (9_000, 10_000),
        (12_000, 12_000),
        (11_999, 12_000),
        (0, 12_000),
        (12_500, 12_500),
        (3, 12_500),
    ] {
        assert_eq!(read(&store, host_millis), expected, "host at {host_millis}");
    }

    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    let mark = || -> i64 {
        writer
            .query_row("SELECT clock_mark FROM meta", [], |row| row.get(0))
            .expect("read the mark")
    };
    assert_eq!(mark(), 0, "now leaves the mark as it was");
    writer
        .execute("UPDATE meta SET clock_mark = ?1", [40_000_i64])
        .expect("set the mark");
    assert_eq!(read(&store, 20_000), 40_000, "the mark is above the host");
    assert_eq!(read(&store, 45_000), 45_000, "the host overtakes the mark");
    assert_eq!(read(&store, 30_000), 45_000, "the last reading holds");

    let opened = SqliteStore::open(&dir, Arc::clone(&host_clock)).expect("open a second handle");
    assert_eq!(
        read(&opened, 1_000),
        40_000,
        "a handle built by open reads the mark"
    );
    writer
        .execute("UPDATE meta SET clock_mark = ?1", [60_000_i64])
        .expect("raise the mark");
    assert_eq!(read(&opened, 1_000), 60_000, "a mark committed after open");

    writer
        .execute_batch("PRAGMA ignore_check_constraints = ON; UPDATE meta SET clock_mark = -5;")
        .expect("plant a negative mark");
    let error = store.now().expect_err("a negative mark is unavailable");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    writer
        .execute_batch("UPDATE meta SET clock_mark = 0; PRAGMA ignore_check_constraints = OFF;")
        .expect("restore the mark");
    assert_eq!(
        read(&store, 0),
        45_000,
        "a failed reading leaves the last one"
    );

    writer
        .execute("DELETE FROM meta", [])
        .expect("delete the meta row");
    let error = store.now().expect_err("a missing mark is unavailable");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    drop((store, opened, writer));
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn two_readings_on_one_handle_call_the_host_clock_at_once() {
    let dir = fresh("clock-overlap").join("store");
    let entered = Arc::new(AtomicU64::new(0));
    let overlapped = Arc::new(AtomicU64::new(0));
    let (count, seen) = (Arc::clone(&entered), Arc::clone(&overlapped));
    let host_clock: HostClock = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while count.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        if count.load(Ordering::SeqCst) >= 2 {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        Timestamp::from_millis(1)
    });
    let store = SqliteStore::create(&dir, host_clock).expect("create");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| store.now().expect("read the clock"));
        let second = scope.spawn(|| store.now().expect("read the clock"));
        first.join().expect("the first reader");
        second.join().expect("the second reader");
    });
    assert_eq!(
        overlapped.load(Ordering::SeqCst),
        2,
        "both clock calls ran at once"
    );
    drop(store);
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
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
    connection
        .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;")
        .expect("stage a write");
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("inside a write"),
        OpenError::InTransaction
    );
    let reader = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let mark: i64 = reader
        .query_row("SELECT clock_mark FROM meta", [], |row| row.get(0))
        .expect("read the mark");
    assert_eq!(mark, 0, "the refused connection's write stays uncommitted");
    drop(reader);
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
        owner_store(&dir, &base[..cut]);
        let expected = match cut {
            0 | 1 => OpenError::ApplicationId { found: 0 },
            2..=23 => OpenError::Damaged { code: 26 },
            _ => OpenError::Damaged { code: 11 },
        };
        let refusal = SqliteStore::open(&dir, clock()).expect_err("a cut store");
        assert_eq!(refusal, expected, "cut at {cut} bytes");
        assert!(
            listing(&dir) == [(FILE_NAME.to_owned(), base[..cut].to_vec())],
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
    let mut mode_fixtures = vec![other_dir.clone(), other_file.clone()];
    for (name, suffix, mode) in [
        ("open_log", "-wal", 0o640),
        ("open_index", "-shm", 0o604),
        ("open_journal", "-journal", 0o620),
    ] {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        let engine_file = dir.join(format!("{FILE_NAME}{suffix}"));
        fs::write(&engine_file, []).expect("write an engine file");
        fs::set_permissions(&engine_file, fs::Permissions::from_mode(mode)).expect("a mode bit");
        mode_fixtures.push(dir);
    }
    for dir in &mode_fixtures {
        let before = listing(dir);
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("a mode bit"),
            OpenError::ModeBits,
            "{dir:?}"
        );
        assert_eq!(listing(dir), before, "{dir:?}");
    }

    let linked = parent.join("linked");
    fs::create_dir(&linked).expect("make the store directory");
    fs::set_permissions(&linked, fs::Permissions::from_mode(0o700)).expect("set 0700");
    std::os::unix::fs::symlink(base_dir.join(FILE_NAME), linked.join(FILE_NAME))
        .expect("link the store file");
    let file_as_dir = parent.join("file_as_dir");
    fs::write(&file_as_dir, b"").expect("write a file where the directory goes");
    let log_directory = parent.join("log_directory");
    owner_store(&log_directory, &base);
    fs::create_dir(log_directory.join(format!("{FILE_NAME}-wal"))).expect("a directory at the log");
    let index_socket = parent.join("index_socket");
    owner_store(&index_socket, &base);
    let listener =
        std::os::unix::net::UnixListener::bind(index_socket.join(format!("{FILE_NAME}-shm")))
            .expect("a socket at the shared-memory file");
    let journal_link = parent.join("journal_link");
    owner_store(&journal_link, &base);
    std::os::unix::fs::symlink(
        base_dir.join(FILE_NAME),
        journal_link.join(format!("{FILE_NAME}-journal")),
    )
    .expect("a link at the journal");
    for dir in [
        &linked,
        &file_as_dir,
        &log_directory,
        &index_socket,
        &journal_link,
    ] {
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("no regular file"),
            OpenError::NotRegularFile,
            "{dir:?}"
        );
    }
    drop(listener);
    SqliteStore::open(&base_dir, clock()).expect("the base store opens");
    remove(&parent);
}

#[test]
fn a_store_file_of_0_or_1_byte_keeps_the_engine_files_beside_it() {
    let parent = fresh("tiny");
    for (name, bytes, suffix) in [
        ("empty_log", &b""[..], "-wal"),
        ("one_byte_log", &b"x"[..], "-wal"),
        ("empty_journal", &b""[..], "-journal"),
        ("one_byte_journal", &b"x"[..], "-journal"),
    ] {
        let dir = parent.join(name);
        owner_store(&dir, bytes);
        let engine_file = dir.join(format!("{FILE_NAME}{suffix}"));
        fs::write(&engine_file, vec![7_u8; 4096]).expect("write an engine file");
        fs::set_permissions(&engine_file, fs::Permissions::from_mode(0o600)).expect("set 0600");
        let before = listing(&dir);
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err(name),
            OpenError::ApplicationId { found: 0 },
            "{name}"
        );
        assert_eq!(listing(&dir), before, "{name}");
    }
    remove(&parent);
}

#[test]
fn open_refuses_a_write_protected_store_file() {
    let parent = fresh("write-protected");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).expect("set 0400");
    if fs::OpenOptions::new().write(true).open(&path).is_ok() {
        eprintln!("the process writes a 0400 file; the test asserts no refusal");
    } else {
        let before = listing(&dir);
        let refusal = SqliteStore::open(&dir, clock()).expect_err("a write-protected file");
        assert!(
            matches!(
                refusal,
                OpenError::Failed {
                    step: "open the store file",
                    ..
                }
            ),
            "{refusal:?}"
        );
        assert_eq!(listing(&dir), before);
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
    remove(&parent);
}

fn set_schema_text(path: &Path, table: &str, sql: &[u8]) {
    let connection = Connection::open(path).expect("open the copy");
    connection
        .execute_batch(&format!(
            "CREATE TABLE {table} (a); PRAGMA writable_schema = ON;"
        ))
        .expect("add a table");
    connection
        .execute(
            "UPDATE sqlite_schema SET sql = CAST(?1 AS TEXT) WHERE name = ?2",
            (sql, table),
        )
        .expect("write the table's text");
    connection
        .close()
        .map_err(|(_, error)| error)
        .expect("close the copy");
}

#[test]
fn schema_text_that_is_not_utf8_meets_the_header_checks_first() {
    let parent = fresh("not-utf8");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let foreign = parent.join("foreign");
    owner_store(&foreign, &[]);
    fs::remove_file(foreign.join(FILE_NAME)).expect("remove the empty file");
    set_schema_text(
        &foreign.join(FILE_NAME),
        "note",
        b"CREATE TABLE note (a /* \xff */)",
    );
    Connection::open(foreign.join(FILE_NAME))
        .and_then(|connection| connection.execute_batch("PRAGMA application_id = 7"))
        .expect("a foreign id");
    fs::set_permissions(foreign.join(FILE_NAME), fs::Permissions::from_mode(0o600))
        .expect("set 0600");
    let tod = parent.join("tod");
    owner_store(&tod, &base);
    set_schema_text(
        &tod.join(FILE_NAME),
        "note",
        b"CREATE TABLE note (a /* \xff */)",
    );
    for (dir, expected) in [
        (&foreign, OpenError::ApplicationId { found: 7 }),
        (&tod, OpenError::Schema),
    ] {
        let before = listing(dir);
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("a schema"),
            expected
        );
        assert_eq!(listing(dir), before, "{dir:?}");
    }
    remove(&parent);
}

#[test]
fn a_damaged_meta_page_is_damaged() {
    let parent = fresh("damaged-page");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let (root, page): (i64, i64) = Connection::open(base_dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.query_row(
                "SELECT rootpage, (SELECT page_size FROM pragma_page_size)
                 FROM sqlite_schema WHERE name = 'meta'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .expect("read the meta table's root page");
    let mut bytes = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let start = usize::try_from((root - 1) * page).expect("an offset");
    let end = start + usize::try_from(page).expect("a page size");
    bytes[start..end].fill(0);
    let dir = parent.join("store");
    owner_store(&dir, &bytes);
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("a damaged page"),
        OpenError::Damaged { code: 11 }
    );
    assert_eq!(listing(&dir), [(FILE_NAME.to_owned(), bytes)]);
    remove(&parent);
}

fn recorder(connection: &mut Connection) -> Arc<Mutex<Vec<String>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            sink.lock()
                .expect("lock the record")
                .push(format!("{:?}", context.action));
            Authorization::Allow
        }))
        .expect("install the authorizer");
    seen
}

fn writes(actions: &[String]) -> Vec<&String> {
    let kept_settings = ["\"synchronous\"", "\"read_uncommitted\""];
    actions
        .iter()
        .filter(|action| {
            [
                "Insert", "Update", "Delete", "Create", "Drop", "Alter", "Reindex", "Analyze",
            ]
            .iter()
            .any(|write| action.starts_with(write))
                || (action.starts_with("Pragma")
                    && action.contains("pragma_value: Some")
                    && !kept_settings.iter().any(|name| action.contains(name)))
        })
        .collect()
}

fn position(actions: &[String], start: &str, part: &str) -> Option<usize> {
    actions
        .iter()
        .position(|action| action.starts_with(start) && action.contains(part))
}

#[test]
fn from_connection_keeps_the_callers_hook_and_a_refusal_attempts_no_write() {
    let parent = fresh("hooks");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let open = |dir: &Path| Connection::open(dir.join(FILE_NAME)).expect("open the copy");
    for (name, sql, expected) in [
        ("analyzed", "ANALYZE", OpenError::Schema),
        (
            "meta_layout_2",
            "UPDATE meta SET layout = 2",
            OpenError::Meta,
        ),
    ] {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        open(&dir).execute_batch(sql).expect("edit the copy");
        let mut connection = open(&dir);
        let seen = recorder(&mut connection);
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            expected
        );
        let actions = seen.lock().expect("lock the record").clone();
        let synchronous = position(&actions, "Pragma", "\"synchronous\"");
        let begin = position(&actions, "Transaction", "Begin");
        let schema = position(&actions, "Read", "sqlite_master");
        assert!(
            matches!((synchronous, begin, schema), (Some(a), Some(b), Some(c)) if a < b && b < c),
            "{name}: {actions:?}"
        );
        assert!(
            writes(&actions).is_empty(),
            "{name}: {:?}",
            writes(&actions)
        );
    }

    let good = parent.join("good");
    owner_store(&good, &base);
    let mut connection = open(&good);
    let seen = recorder(&mut connection);
    let store = SqliteStore::from_connection(connection, clock()).expect("from_connection");
    seen.lock().expect("lock the record").clear();
    store.now().expect("read the clock");
    let actions = seen.lock().expect("lock the record").clone();
    assert!(
        position(&actions, "Read", "clock_mark").is_some(),
        "the caller's hook sees the adopted handle's reads: {actions:?}"
    );
    let mut writer = open(&good);
    let written = recorder(&mut writer);
    writer
        .execute("UPDATE meta SET clock_mark = 1", [])
        .expect("write the mark");
    assert!(!writes(&written.lock().expect("lock the record")).is_empty());
    drop((store, writer));
    remove(&parent);
}
