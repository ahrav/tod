mod scratch;

use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::hooks::{AuthContext, Authorization};
use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::RecordKind;
use tod_core::records::Timestamp;
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, OpenError, SqliteStore, system_clock};

/// The record table as the first layout step writes it.
const RECORD_1: &str = "CREATE TABLE record (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1), body BLOB NOT NULL,
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT, WITHOUT ROWID";
/// `CREATED_SCHEMA` uses `RECORD` as the expected SQL text for the `record` table.
const RECORD: &str = "CREATE TABLE \"record\" (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1),
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  operation_task BLOB, owner_link_to BLOB, result_of BLOB, child_of BLOB, pending_event_task BLOB, wait_task BLOB,
  claimable_from BLOB, open_wait_deadline BLOB, pending_compartment BLOB, body BLOB NOT NULL, at_restart_bound BLOB,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT";
const META: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), layout INTEGER NOT NULL CHECK (layout >= 1),
  form_level INTEGER NOT NULL CHECK (form_level >= 1), clock_mark INTEGER NOT NULL CHECK (clock_mark >= 0)) STRICT";

/// The four indexes of the first layout step.
const INDEXES_1: [&str; 4] = [
    "CREATE INDEX record_delivery ON record (delivery) WHERE delivery IS NOT NULL",
    "CREATE INDEX record_open_wait_task ON record (open_wait_task) WHERE open_wait_task IS NOT NULL",
    "CREATE INDEX record_pending_correlation ON record (pending_correlation) WHERE pending_correlation IS NOT NULL",
    "CREATE INDEX record_pending_source ON record (pending_source, pending_since) WHERE pending_source IS NOT NULL",
];

const CREATED_SCHEMA: [(&str, &str, &str, Option<&str>); 16] = [
    (
        "index",
        "record_at_restart_bound",
        "record",
        Some(
            "CREATE INDEX record_at_restart_bound ON record (at_restart_bound, key, kind) WHERE at_restart_bound IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_child_of",
        "record",
        Some(
            "CREATE INDEX record_child_of ON record (child_of, kind, key) WHERE child_of IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_claimable_from",
        "record",
        Some(
            "CREATE INDEX record_claimable_from ON record (claimable_from, key, kind) WHERE claimable_from IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_delivery",
        "record",
        Some(
            "CREATE INDEX record_delivery ON record (delivery, kind, key) WHERE delivery IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_open_wait_deadline",
        "record",
        Some(
            "CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key, kind)
  WHERE open_wait_deadline IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_open_wait_task",
        "record",
        Some(
            "CREATE INDEX record_open_wait_task ON record (open_wait_task, kind, key) WHERE open_wait_task IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_operation_task",
        "record",
        Some(
            "CREATE INDEX record_operation_task ON record (operation_task, kind, key) WHERE operation_task IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_owner_link_to",
        "record",
        Some(
            "CREATE INDEX record_owner_link_to ON record (owner_link_to, kind, key) WHERE owner_link_to IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_pending_correlation",
        "record",
        Some(
            "CREATE INDEX record_pending_correlation ON record (pending_correlation, kind, key)
  WHERE pending_correlation IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_pending_event_task",
        "record",
        Some(
            "CREATE INDEX record_pending_event_task ON record (pending_event_task, kind, key)
  WHERE pending_event_task IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_pending_source",
        "record",
        Some(
            "CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_result_of",
        "record",
        Some(
            "CREATE INDEX record_result_of ON record (result_of, kind, key) WHERE result_of IS NOT NULL",
        ),
    ),
    (
        "index",
        "record_wait_task",
        "record",
        Some(
            "CREATE INDEX record_wait_task ON record (wait_task, kind, key) WHERE wait_task IS NOT NULL",
        ),
    ),
    ("index", "sqlite_autoindex_record_1", "record", None),
    ("table", "meta", "meta", Some(META)),
    ("table", "record", "record", Some(RECORD)),
];

fn fresh(name: &str) -> PathBuf {
    let run = format!("store-file-{name}-{}-{}", std::process::id(), nanos());
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(run);
    fs::create_dir(&dir).expect("make the test's own directory");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    dir
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    File(u32, Vec<u8>),
    Directory(u32),
    Link(PathBuf),
    Other(u32),
}

fn entry(path: &Path) -> Entry {
    let found = fs::symlink_metadata(path).expect("stat an entry");
    let kind = found.file_type();
    if kind.is_file() {
        Entry::File(mode(path), fs::read(path).expect("read a file"))
    } else if kind.is_dir() {
        Entry::Directory(mode(path))
    } else if kind.is_symlink() {
        Entry::Link(fs::read_link(path).expect("read a link"))
    } else {
        Entry::Other(found.mode() & 0o170_000)
    }
}

fn file(bytes: &[u8]) -> Entry {
    Entry::File(0o600, bytes.to_vec())
}

/// Store comparisons use `.` to check the directory's own mode alongside its contents.
fn listing(dir: &Path) -> Vec<(std::ffi::OsString, Entry)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read the store directory")
        .map(|found| {
            let path = found.expect("read an entry").path();
            (path.file_name().expect("a name").to_owned(), entry(&path))
        })
        .collect();
    entries.push((".".into(), Entry::Directory(mode(dir))));
    entries.sort();
    entries
}

/// When `SqliteStore::open` rejects an engine file with a second link, each entry of `dir` retains its inode
/// number and link count.
fn identities(dir: &Path) -> Vec<(std::ffi::OsString, (u64, u64), Entry)> {
    let numbered = |(name, entry): (std::ffi::OsString, Entry)| {
        let found = fs::symlink_metadata(dir.join(&name)).expect("stat an entry");
        (name, (found.ino(), found.nlink()), entry)
    };
    listing(dir).into_iter().map(numbered).collect()
}

fn store_alone(bytes: &[u8]) -> Vec<(std::ffi::OsString, Entry)> {
    vec![
        (".".into(), Entry::Directory(0o700)),
        (FILE_NAME.into(), file(bytes)),
    ]
}

fn remove(dir: &Path) {
    fs::remove_dir_all(dir).expect("remove the test's directory");
}

fn clock() -> HostClock {
    Arc::new(system_clock)
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .expect("stat")
        .permissions()
        .mode()
        & 0o7777
}

#[test]
fn created_schema_equals_the_pinned_rows() {
    let dir = fresh("schema").join("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let mut statement = connection
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .expect("prepare");
    let rows: Vec<(String, String, String, Option<String>)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the schema rows");
    let pinned: Vec<_> = CREATED_SCHEMA
        .iter()
        .map(|&(kind, name, table, sql)| {
            (kind.into(), name.into(), table.into(), sql.map(Into::into))
        })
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
    assert_eq!(header, (0x546F_6452, 4, "wal".to_owned(), (1, 4, 3, 0)));
    drop(store);
    drop(statement);
    drop(connection);
    remove(dir.parent().expect("the test's directory"));
}

#[test]
fn directory_and_every_file_are_owner_only() {
    let parent = fresh("modes");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o2700)).expect("set parent setgid");
    assert_eq!(mode(&parent), 0o2700, "new directories inherit setgid");
    let control = parent.join("control");
    File::create(&control).expect("create the control file with no mode request");
    let umask_leaves_bits = mode(&control) & 0o077 != 0;
    let dir = parent.join("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store.now().expect("read the clock");
    assert_open_store_modes(&dir);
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
fn a_handle_prints_its_type_name_alone() {
    let parent = fresh("debug");
    let store = SqliteStore::create(&parent.join("store"), clock()).expect("create");
    assert_eq!(
        format!("{store:?}"),
        "SqliteStore { .. }",
        "a handle's debug text holds no path"
    );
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
        "the run-time version equals the compiled-in version"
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

/// A negative or missing mark is damage to the record store's handle, which quarantines it and still reads.
const MARK_DAMAGED: &str = "a stored record is damaged";

#[test]
fn readings_hold_against_a_host_clock_that_steps_back() {
    let mut case =
        scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "store-file-clock");
    let dir = case.store("store");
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
    host.store(99_000, Ordering::SeqCst);
    let error = store.now().expect_err("a negative mark is unavailable");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert_eq!(error.detail(), MARK_DAMAGED);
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
    assert_eq!(error.detail(), MARK_DAMAGED);
    writer
        .execute_batch("DROP TABLE meta")
        .expect("drop the meta table");
    let error = store.now().expect_err("a missing table is unavailable");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert_eq!(
        error.detail(),
        "read failed: other error, code 1",
        "the detail holds the step and the engine's code, and none of its message"
    );
    drop((store, opened, writer));
    case.remove();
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
    let (root, page): (u32, u32) = Connection::open(base_dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.query_row(
                "SELECT rootpage, (SELECT page_size FROM pragma_page_size)
                 FROM sqlite_schema WHERE name = 'sqlite_autoindex_record_1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .expect("read the key index's root page");
    let page = usize::try_from(page).expect("a page size");
    let size = base.len();
    assert_eq!(
        usize::try_from(root).expect("a page number") * page,
        size,
        "the store's last page is the root of the record table's key index"
    );
    let mut lengths: Vec<usize> = (0..=64).collect();
    lengths.extend([99, 100, 101, 1024, 4095, 4096]);
    lengths.extend((1..size / page).flat_map(|at| [at * page - 1, at * page, at * page + 1]));
    lengths.extend(size - 64..size);
    lengths.sort_unstable();
    lengths.dedup();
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
            listing(&dir) == store_alone(&base[..cut]),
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
            OpenError::NewerLayout { found: 5, known: 4 },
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
        let before = listing(&dir);
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err(name),
            expected,
            "{name}"
        );
        assert_eq!(listing(&dir), before, "{name}");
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
    use std::os::fd::AsRawFd;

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
    let shared_bit = parent.join("shared_bit");
    owner_store(&shared_bit, &base);
    fs::set_permissions(&shared_bit, fs::Permissions::from_mode(0o740)).expect("a group bit");
    fs::set_permissions(
        shared_bit.join(FILE_NAME),
        fs::Permissions::from_mode(0o640),
    )
    .expect("the same group bit");
    mode_fixtures.push(shared_bit);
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
    let linked_directory = parent.join("linked_directory");
    std::os::unix::fs::symlink(&base_dir, &linked_directory).expect("link the store directory");
    let log_directory = parent.join("log_directory");
    owner_store(&log_directory, &base);
    fs::create_dir(log_directory.join(format!("{FILE_NAME}-wal"))).expect("a directory at the log");
    let index_directory = parent.join("index_directory");
    owner_store(&index_directory, &base);
    fs::create_dir(index_directory.join(format!("{FILE_NAME}-shm")))
        .expect("a directory at the shared-memory file");
    let index_socket = parent.join("index_socket");
    owner_store(&index_socket, &base);
    let index = index_socket.join(format!("{FILE_NAME}-shm"));
    // Linux limits a Unix socket's pathname to 107 bytes. The bind names the index through `/proc/self/fd`
    // and the descriptor of `held`, so the length of `index_socket` stays out of the bind's pathname.
    let held = File::open(&index_socket).expect("hold the store directory");
    let through = format!("/proc/self/fd/{}/{FILE_NAME}-shm", held.as_raw_fd());
    let listener = std::os::unix::net::UnixListener::bind(through)
        .expect("a socket at the shared-memory file");
    assert_eq!(
        entry(&index),
        Entry::Other(0o140_000),
        "a socket at the index"
    );
    let journal_link = parent.join("journal_link");
    owner_store(&journal_link, &base);
    std::os::unix::fs::symlink(
        base_dir.join(FILE_NAME),
        journal_link.join(format!("{FILE_NAME}-journal")),
    )
    .expect("a link at the journal");
    let under_a_file = file_as_dir.join("store");
    for dir in [
        &linked,
        &file_as_dir,
        &under_a_file,
        &linked_directory,
        &linked_directory.join(""),
        &log_directory,
        &index_directory,
        &index_socket,
        &journal_link,
    ] {
        let before = dir.is_dir().then(|| listing(dir));
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("no regular file"),
            OpenError::NotRegularFile,
            "{dir:?}"
        );
        assert_eq!(dir.is_dir().then(|| listing(dir)), before, "{dir:?}");
    }
    drop(listener);
    SqliteStore::open(&base_dir, clock()).expect("the base store opens");
    fs::remove_dir(index_directory.join(format!("{FILE_NAME}-shm")))
        .expect("remove the empty directory at the index");
    remove(&parent);
}

/// `open` refuses a store whose log, index or journal shares its inode with a file outside the store directory,
/// and the linked file keeps its bytes and the store directory its entries.
#[test]
fn open_refuses_an_engine_file_with_a_second_link() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-second-link",
    );
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let rows = [
        ("log", "-wal", 0o600, 0o600, 8192, None),
        ("index", "-shm", 0o600, 0o600, 8192, None),
        ("journal", "-journal", 0o600, 0o600, 8192, None),
        ("grouped_log", "-wal", 0o600, 0o640, 8192, None),
        ("grouped_store", "-wal", 0o640, 0o600, 8192, None),
        ("grouped_both", "-wal", 0o640, 0o640, 8192, None),
        ("empty_log", "-wal", 0o600, 0o600, 0, None),
        ("empty_index", "-shm", 0o600, 0o600, 0, None),
        ("empty_journal", "-journal", 0o600, 0o600, 0, None),
        (
            "log_beside_an_index",
            "-wal",
            0o600,
            0o600,
            8192,
            Some("-shm"),
        ),
        (
            "index_beside_a_log",
            "-shm",
            0o600,
            0o600,
            8192,
            Some("-wal"),
        ),
    ];
    let three_names = ("three_names", "-wal", 0o600, 0o600, 8192, None);
    let grouped_directory = ("grouped_directory", "-wal", 0o600, 0o600, 8192, None);
    let rows = rows
        .map(|row| (row, 2, 0o700))
        .into_iter()
        .chain([(three_names, 3, 0o700), (grouped_directory, 2, 0o750)]);
    for ((name, suffix, store_mode, mode, length, beside), names, dir_mode) in rows {
        let bytes = vec![0x5a_u8; length];
        let dir = case.store(name);
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(dir_mode))
            .expect("set the store directory's mode");
        fs::set_permissions(dir.join(FILE_NAME), fs::Permissions::from_mode(store_mode))
            .expect("set the store file's mode");
        if let Some(beside) = beside {
            let single = dir.join(format!("{FILE_NAME}{beside}"));
            File::create_new(&single).expect("make the engine file with one name");
            fs::set_permissions(&single, fs::Permissions::from_mode(0o600)).expect("set 0600");
        }
        let outside = case.store(&format!("{name}_outside"));
        owner_store(&outside, &bytes);
        let linked = outside.join(FILE_NAME);
        fs::set_permissions(&linked, fs::Permissions::from_mode(mode)).expect("set the mode");
        fs::hard_link(&linked, dir.join(format!("{FILE_NAME}{suffix}")))
            .expect("link the engine file's name");
        if names == 3 {
            fs::hard_link(&linked, outside.join(format!("{FILE_NAME}-wal"))).expect("a third name");
        }
        let links = fs::metadata(&linked).expect("read the linked file").nlink();
        assert_eq!(links, names, "{name}: the fixture's count of links");
        let before = [&dir, &outside].map(|at| identities(at));
        let opened = SqliteStore::open(&dir, clock());
        let found = fs::read(&linked).expect("read the linked file");
        assert!(
            found == bytes,
            "{name}: the linked file changed, to {} bytes",
            found.len()
        );
        assert_eq!(opened.expect_err(name), OpenError::NotRegularFile, "{name}");
        assert_eq!([&dir, &outside].map(|at| identities(at)), before, "{name}");
    }
    case.remove();
}

/// When `open` succeeds on a store at form level 1, it commits the change to level 2 before returning a
/// handle. `open` returns `NotRegularFile` for such a store whose log shares its inode with a file outside
/// the store directory. The linked file keeps its bytes, the store file keeps level 1, and both directories
/// keep their entries.
#[test]
fn open_refuses_a_level_1_store_whose_log_has_a_second_link() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-second-link-level-1",
    );
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let file = dir.join(FILE_NAME);
    Connection::open(&file)
        .and_then(|connection| connection.execute_batch("UPDATE meta SET form_level = 1"))
        .expect("lower the form level");
    assert_eq!(
        layout_of(&file),
        (pinned_schema(), 4, (1, 4, 1, 0)),
        "the fixture stands at form level 1"
    );
    let bytes = vec![0x5a_u8; 8192];
    let outside = case.store("outside");
    owner_store(&outside, &bytes);
    let linked = outside.join(FILE_NAME);
    fs::hard_link(&linked, dir.join(format!("{FILE_NAME}-wal"))).expect("link the log's name");
    let links = fs::metadata(&linked).expect("read the linked file").nlink();
    assert_eq!(links, 2, "the fixture's count of links");
    let before = [&dir, &outside].map(|at| identities(at));
    let opened = SqliteStore::open(&dir, clock());
    let found = fs::read(&linked).expect("read the linked file");
    assert!(
        found == bytes,
        "the linked file changed, to {} bytes",
        found.len()
    );
    assert_eq!(opened.expect_err("a linked log"), OpenError::NotRegularFile);
    assert_eq!([&dir, &outside].map(|at| identities(at)), before);
    case.remove();
}

#[test]
fn open_refuses_a_store_file_with_a_second_link() {
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{CompartmentId, ScopeId, Spend};

    let at = Timestamp::from_millis(1);
    let scope = ScopeId::mint(at, 1).expect("a scope id");
    let expected = Record::Spend(Spend::new(scope, CompartmentId::of(scope), at));
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-second-link-main",
    );
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let dir = case.store("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store
        .commit(Transaction::new().put(expected.clone(), Expect::Absent))
        .expect("commit the record");
    drop(store);
    let file = dir.join(FILE_NAME);
    let outside = case.store("outside");
    fs::create_dir(&outside).expect("make the second name's directory");
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).expect("set 0700");
    fs::hard_link(&file, outside.join(FILE_NAME)).expect("a second name");
    let links = fs::metadata(&file).expect("read the store file").nlink();
    assert_eq!(links, 2, "the fixture's count of links");
    let before = [&dir, &outside].map(|at| identities(at));
    assert_eq!(
        SqliteStore::open(&dir, clock()).map(drop),
        Err(OpenError::NotRegularFile),
        "a store file with a second name"
    );
    assert_eq!([&dir, &outside].map(|at| identities(at)), before);
    assert_eq!(
        OpenError::NotRegularFile.to_string(),
        "no regular store, or the store file or an engine file is irregular or hard-linked",
        "the refusal's text names the store file"
    );
    fs::remove_file(outside.join(FILE_NAME)).expect("remove the second name");
    let store = SqliteStore::open(&dir, clock()).expect("with one name the store opens");
    assert_eq!(
        store
            .get(&expected.key())
            .expect("read the record")
            .as_ref()
            .map(|row| row.record()),
        Some(&expected)
    );
    drop(store);
    case.remove();
}

#[test]
fn from_connection_refuses_a_store_file_with_a_second_link_and_keeps_the_log() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-second-link-adopted",
    );
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    case.store("source");
    let log = committed_log(case.path());
    let main = fs::read(case.path().join("source").join(FILE_NAME)).expect("read the store");
    let dir = case.store("store");
    store_beside_log(&dir, &main, 0, &log);
    let file = dir.join(FILE_NAME);
    let outside = case.store("outside");
    fs::create_dir(&outside).expect("make the second name's directory");
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).expect("set 0700");
    fs::hard_link(&file, outside.join(FILE_NAME)).expect("a second name");
    let before = [&dir, &outside].map(|at| identities(at));
    let connection = Connection::open(&file).expect("open the caller's connection");
    assert_eq!(
        SqliteStore::from_connection(connection, lagging()).map(drop),
        Err(OpenError::NotRegularFile),
        "a store file with a second name"
    );
    assert_eq!(
        [&dir, &outside].map(|at| identities(at)),
        before,
        "both directories as found: the log keeps its bytes and no index stands"
    );
    fs::remove_file(outside.join(FILE_NAME)).expect("remove the second name");
    let connection = Connection::open(&file).expect("open the caller's connection");
    let adopted = SqliteStore::from_connection(connection, lagging()).expect("the store adopts");
    assert_eq!(
        adopted.now().expect("a reading").as_millis(),
        7,
        "the frame's mark reads"
    );
    drop(adopted);
    case.remove();
}

const COVERED_CHILD: &str = "TOD_STORE_FILE_COVERED_CHILD";
/// The parent passes its `/proc/self/ns/mnt` link target in `COVERED_PARENT`.
const COVERED_PARENT: &str = "TOD_STORE_FILE_COVERED_PARENT";
/// The child prefixes handoff-rejection panics with `HANDOFF`.
const HANDOFF: &str = "refused handoff";
const COVERED_CASE: &str =
    "open_and_create_refuse_a_directory_that_its_canonical_path_does_not_name";
/// With these flags, `unshare` runs a command as the root of a new user namespace with its own mount
/// namespace.
const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const NO_USER_NAMESPACE: &str = "TOD_TEST_NO_USER_NAMESPACE";

/// The process keeps a descriptor for `covered` while mounting `mounted` over `covered`. The kernel's lookup
/// of the descriptor's path then reaches the covered directory, and the path's text names the mounted one.
/// `open` and `create` through the descriptor's path return `NotRegularFile`, and the stores of both
/// directories keep their entries and bytes.
fn refused_through_a_covered_directory(case: &Path) {
    use std::os::fd::AsRawFd;

    let (covered, mounted) = (case.join("covered"), case.join("mounted"));
    let held = File::open(&covered).expect("hold the covered directory");
    let bound = Command::new("mount")
        .arg("--bind")
        .args([&mounted, &covered])
        .status()
        .expect("run mount");
    assert!(
        bound.success(),
        "mount the other directory over the held one"
    );
    let through = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let inode = |path: &Path| fs::metadata(path).expect("stat a directory").ino();
    let canonical = fs::canonicalize(through.join("store")).expect("the canonical path");
    assert_eq!(inode(&canonical), inode(&mounted.join("store")));
    assert_ne!(
        inode(&through.join("store")),
        inode(&canonical),
        "the descriptor's path and its canonical path name two directories"
    );
    let stores = [
        through.join("store"),
        through.join("linked"),
        through.join("piped"),
        covered.join("store"),
        covered.join("linked"),
        covered.join("made"),
    ];
    let before = stores.each_ref().map(|dir| listing(dir));
    let pipes = || ["piped", "pipe_made"].map(|name| entry(&covered.join(name)));
    let fifo = Entry::Other(0o010_000);
    assert_eq!(pipes(), [fifo.clone(), fifo.clone()]);
    let refusals = [
        SqliteStore::open(&through.join("store"), clock()).map(drop),
        SqliteStore::open(&through.join("linked"), clock()).map(drop),
        SqliteStore::create(&through.join("made"), clock()).map(drop),
        SqliteStore::create(&through.join("lone"), clock()).map(drop),
        SqliteStore::open(&through.join("made"), clock()).map(drop),
        SqliteStore::open(&through.join("piped"), clock()).map(drop),
        SqliteStore::create(&through.join("pipe_made"), clock()).map(drop),
    ];
    assert_eq!(
        refusals,
        [(); 7].map(|()| Err(OpenError::NotRegularFile)),
        "open where the mounted store is sound and where its log is linked, create at a name the mounted \
         directory holds and at one it lacks, open where the mounted store file is empty, and open and \
         create where the mounted directory holds a FIFO with no writer at the name"
    );
    assert_eq!(stores.each_ref().map(|dir| listing(dir)), before);
    assert_eq!(pipes(), [fifo.clone(), fifo]);
    assert!(!covered.join("lone").exists());
    for made in ["made", "lone", "pipe_made"] {
        assert_eq!(
            listing(&through.join(made)),
            [(".".into(), Entry::Directory(0o700))],
            "create made the directory {made} under the covered one and nothing in it"
        );
    }
    File::create_new(case.join("refused")).expect("mark the end of the child's assertions");
}

fn mount_namespace() -> Option<std::ffi::OsString> {
    let link = fs::read_link("/proc/self/ns/mnt").ok();
    link.map(PathBuf::into_os_string)
}

/// The child accepts `named` only if its canonical path lies strictly beneath the canonical scratch root and
/// the child's mount namespace differs from the parent's. The child panics on any other handoff before its
/// first open and before the mount.
fn covered_case(named: &std::ffi::OsStr) -> PathBuf {
    let root = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("resolve the scratch root");
    let resolved = fs::canonicalize(named).ok();
    let beneath = resolved.filter(|case| *case != root && case.starts_with(&root));
    let (own, parent) = (mount_namespace(), std::env::var_os(COVERED_PARENT));
    match beneath {
        Some(case) if own.is_some() && parent.is_some() && own != parent => case,
        _ => panic!(
            "{HANDOFF}: the case directory {named:?} beneath {root:?}, in the mount namespace {own:?} beside \
             the parent's {parent:?}"
        ),
    }
}

/// `open` and `create` refuse a store directory whose canonical path names a different directory than the
/// caller's path. The case runs itself again as the root of a user namespace, where it mounts one directory
/// over another. If the host gives the unprivileged process no such namespace, the case fails with the cause.
/// On hosts with a known user-namespace or mount restriction, operators can set
/// `TOD_TEST_NO_USER_NAMESPACE=1` to waive the refusal checks if namespace setup fails; the case then prints
/// the cause.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the refusal runs in a Linux user namespace with a mount"
)]
fn open_and_create_refuse_a_directory_that_its_canonical_path_does_not_name() {
    use scratch::Scratch;

    if let Some(case) = std::env::var_os(COVERED_CHILD) {
        refused_through_a_covered_directory(&covered_case(&case));
        return;
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "store-file-covered");
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    case.store("source");
    let log = committed_log(case.path());
    let main = fs::read(case.path().join("source").join(FILE_NAME)).expect("read the store");
    // Closing a store folds its retained log. A listing that still holds the log shows a store that no call
    // opened.
    let twin = case.store("twin");
    store_beside_log(&twin, &main, 0, &log);
    let before = listing(&twin);
    let opened = SqliteStore::open(&twin, lagging()).expect("a store beside its log opens");
    assert_eq!(opened.now().expect("a reading").as_millis(), 7);
    drop(opened);
    assert_ne!(
        listing(&twin),
        before,
        "an open and its close change the listing"
    );
    // Each group pairs a store's parent directory with the paths of `store`, `made`, and `lone` under that
    // parent.
    let [covered, mounted] = ["covered", "mounted"].map(|name| {
        let above = case.made_dir(Scratch::CASE, name);
        fs::create_dir(case.dir_path(above)).expect("make a directory above a store");
        fs::set_permissions(case.dir_path(above), fs::Permissions::from_mode(0o700))
            .expect("set 0700");
        let inside = ["store", "made", "lone", "linked"].map(|store| case.store_in(above, store));
        (case.dir_path(above), inside, above)
    });
    store_beside_log(&covered.1[0], &main, 0, &log);
    owner_store(&mounted.1[0], &main);
    owner_store(&mounted.1[1], &[]);
    owner_store(&covered.1[3], &main);
    owner_store(&mounted.1[3], &main);
    let [piped, pipe_made] = ["piped", "pipe_made"].map(|name| {
        case.fifo(mounted.2, name);
        case.store_in(covered.2, name)
    });
    owner_store(&piped, &main);
    let outside = case.store("outside");
    owner_store(&outside, &[0x5a; 8192]);
    fs::hard_link(
        outside.join(FILE_NAME),
        mounted.1[3].join(format!("{FILE_NAME}-wal")),
    )
    .expect("link the log's name of the mounted store");
    assert_eq!(
        SqliteStore::open(&mounted.1[3], clock()).map(drop),
        Err(OpenError::NotRegularFile),
        "the mounted store with the linked log is one that the checks refuse"
    );
    let stores = [
        &covered.1[0],
        &covered.1[3],
        &piped,
        &mounted.1[0],
        &mounted.1[1],
        &mounted.1[3],
        &outside,
    ];
    let before = stores.map(|dir| listing(dir));
    let in_namespace = |command: &mut Command| {
        let run = command.stdout(Stdio::null()).output();
        run.map_err(|error| error.to_string()).and_then(|child| {
            let stderr = String::from_utf8_lossy(&child.stderr).into_owned();
            child.status.success().then_some(()).ok_or(stderr)
        })
    };
    let launch = |mut command: Command, named: &Path, parent: Option<std::ffi::OsString>| {
        command
            .args(["--exact", COVERED_CASE, "--test-threads", "1"])
            .arg("--nocapture")
            .env(COVERED_CHILD, named)
            .env_remove(COVERED_PARENT);
        if let Some(parent) = parent {
            command.env(COVERED_PARENT, parent);
        }
        in_namespace(&mut command)
    };
    let binary = std::env::current_exe().expect("the test binary's path");
    let scratch_root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (named, parent) in [(case.path(), mount_namespace()), (scratch_root, None)] {
        let refused = launch(Command::new(&binary), named, parent).expect_err("a refused handoff");
        assert!(refused.contains(HANDOFF), "{named:?}: {refused}");
    }
    assert!(!case.path().join("refused").exists());
    assert_eq!(stores.map(|dir| listing(dir)), before);
    let mut probe = Command::new("unshare");
    probe.args(NAMESPACE).args(["mount", "--bind"]);
    match in_namespace(probe.args([&mounted.0, &covered.0])) {
        Ok(()) => {
            let mut child = Command::new("unshare");
            child.args(NAMESPACE).arg(&binary);
            let child = launch(child, case.path(), mount_namespace());
            assert_eq!(child, Ok(()), "the case in the namespace");
            case.planted("refused");
            assert_eq!(stores.map(|dir| listing(dir)), before);
            for made in covered.1[1..3].iter().chain([&pipe_made]) {
                assert_eq!(listing(made), [(".".into(), Entry::Directory(0o700))]);
            }
            assert!(!mounted.1[2].exists());
        }
        Err(cause) => {
            let waived = std::env::var_os(NO_USER_NAMESPACE).is_some_and(|set| set == "1");
            assert!(
                waived,
                "{COVERED_CASE}: `unshare` gave no namespace with a mount, so no refusal can run: {}\n\
                 set {NO_USER_NAMESPACE}=1 on a host that is known to give no such namespace",
                cause.trim_end()
            );
            eprintln!("{COVERED_CASE}: no namespace with a mount, so no refusal ran: {cause}");
        }
    }
    case.remove();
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
    let before = listing(&dir);
    assert_eq!(
        SqliteStore::open(&dir, clock()).map(drop),
        Err(failed(OPEN_FILE)),
        "a write-protected file, whatever the process's privilege"
    );
    assert_eq!(listing(&dir), before);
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
    fs::create_dir(&foreign).expect("make the store directory");
    fs::set_permissions(&foreign, fs::Permissions::from_mode(0o700)).expect("set 0700");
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
    assert_eq!(listing(&dir), store_alone(&bytes));
    remove(&parent);
}

fn base_store(parent: &Path) -> Vec<u8> {
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    fs::read(base_dir.join(FILE_NAME)).expect("read the base store")
}

fn failed(step: &'static str) -> OpenError {
    OpenError::Failed {
        step,
        class: ErrorClass::Other,
        code: 0,
    }
}

#[test]
fn open_refuses_a_rollback_journal_beside_the_store_file() {
    let parent = fresh("journal");
    let base = base_store(&parent);
    let rollback = parent.join("rollback.db");
    let writer = Connection::open(&rollback).expect("open a rollback-mode database");
    writer
        .execute_batch(
            "CREATE TABLE t (a BLOB); INSERT INTO t VALUES (randomblob(100000));
             BEGIN IMMEDIATE; UPDATE t SET a = randomblob(100000);",
        )
        .expect("stage a write in rollback mode");
    let journal = fs::read(parent.join("rollback.db-journal")).expect("read the hot journal");
    writer.execute_batch("ROLLBACK").expect("roll back");
    assert!(journal.len() > 512, "the journal holds pages");
    let dir = parent.join("store");
    owner_store(&dir, &base);
    let path = dir.join(format!("{FILE_NAME}-journal"));
    fs::write(&path, &journal).expect("write the journal");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
    let before = listing(&dir);
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("a journal"),
        failed("refuse a rollback journal beside the store file")
    );
    assert_eq!(listing(&dir), before);
    drop(writer);
    remove(&parent);
}

#[test]
fn open_refuses_an_engine_file_without_the_owners_write_bit() {
    let parent = fresh("protected-engine-file");
    let base = base_store(&parent);
    for (suffix, mode, bytes) in [
        ("-wal", 0o400, &[0][..]),
        ("-shm", 0o400, &[]),
        ("-wal", 0o600, &[]),
    ] {
        let dir = parent.join(format!("{suffix}-{mode:o}"));
        owner_store(&dir, &base);
        let engine_file = dir.join(format!("{FILE_NAME}{suffix}"));
        fs::write(&engine_file, bytes).expect("write an engine file");
        fs::set_permissions(&engine_file, fs::Permissions::from_mode(mode)).expect("set the mode");
        if mode == 0o600 || suffix == "-shm" {
            let store =
                SqliteStore::open(&dir, clock()).expect("an owner-writable log or an empty index");
            let found = fs::metadata(&engine_file).expect("read the engine file");
            assert_eq!(found.permissions().mode() & 0o777, 0o600, "{suffix}");
            drop(store);
            continue;
        }
        let before = listing(&dir);
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err(suffix),
            failed("open the store file")
        );
        assert_eq!(listing(&dir), before, "{suffix}");
        fs::set_permissions(&engine_file, fs::Permissions::from_mode(0o600)).expect("set 0600");
    }
    remove(&parent);
}

#[test]
fn from_connection_refuses_a_connection_that_cannot_write_or_holds_an_attachment() {
    let parent = fresh("cannot-write");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    let before = listing(&dir);
    let read_only = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open read-only");
    let query_only = Connection::open(&path).expect("open");
    query_only
        .execute_batch("PRAGMA query_only = ON")
        .expect("set query_only");
    for connection in [read_only, query_only] {
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err("cannot write"),
            failed("check that the connection writes")
        );
    }
    assert_eq!(listing(&dir), before);
    let attached = Connection::open(&path).expect("open");
    attached
        .execute(
            "ATTACH DATABASE ?1 AS side",
            [parent.join("side.db").to_string_lossy()],
        )
        .expect("attach a database");
    assert_eq!(
        SqliteStore::from_connection(attached, clock()).expect_err("an attachment"),
        failed("check for attached databases")
    );
    SqliteStore::from_connection(Connection::open(&path).expect("open"), clock())
        .expect("a read-write connection");
    remove(&parent);
}

#[test]
fn from_connection_refuses_a_store_file_of_0_or_1_byte() {
    let parent = fresh("tiny-connection");
    for (name, bytes) in [("empty", &b""[..]), ("one_byte", &b"x"[..])] {
        let dir = parent.join(name);
        owner_store(&dir, bytes);
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            OpenError::ApplicationId { found: 0 }
        );
    }
    remove(&parent);
}

/// Writes at `path`, a new file, the store that the first layout step makes, in `encoding`, with an empty record
/// table.
fn layout_1(path: &Path, encoding: &str) {
    let connection = Connection::open(path).expect("open a new database");
    connection
        .execute_batch(&format!(
            "PRAGMA encoding = '{encoding}'; PRAGMA journal_mode = WAL;
             PRAGMA application_id = 1416586322; {RECORD_1};"
        ))
        .expect("start the layout");
    for sql in INDEXES_1 {
        connection.execute_batch(sql).expect("make an index");
    }
    connection
        .execute_batch(&format!(
            "{META}; INSERT INTO meta VALUES (1, 1, 1, 0); PRAGMA user_version = 1;"
        ))
        .expect("finish the layout");
    connection
        .close()
        .map_err(|(_, error)| error)
        .expect("close");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("set 0600");
}

/// The schema rows, `user_version` and `meta` row of a store file.
type Layout = (
    Vec<(String, String, String, Option<String>)>,
    i64,
    (i64, i64, i64, i64),
);

/// The layout of the store file at `path`.
fn layout_of(path: &Path) -> Layout {
    let connection = Connection::open(path).expect("open a reader");
    let mut statement = connection
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the schema rows");
    let version = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    let meta = connection
        .query_row("SELECT * FROM meta", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("meta");
    (rows, version, meta)
}

fn pinned_schema() -> Vec<(String, String, String, Option<String>)> {
    CREATED_SCHEMA
        .iter()
        .map(|&(kind, name, table, sql)| {
            (kind.into(), name.into(), table.into(), sql.map(Into::into))
        })
        .collect()
}

#[test]
fn a_store_in_utf16_opens() {
    let mut case =
        scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "store-file-utf16");
    for encoding in ["UTF-16le", "UTF-16be"] {
        let dir = case.store(encoding);
        fs::create_dir(&dir).expect("make the store directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
        let path = dir.join(FILE_NAME);
        layout_1(&path, encoding);
        let store = SqliteStore::open(&dir, clock()).expect(encoding);
        store.now().expect("read the clock");
        drop(store);
        assert_eq!(
            layout_of(&path),
            (pinned_schema(), 4, (1, 4, 3, 0)),
            "{encoding}: the empty store moves to layout 4"
        );
    }
    case.remove();
}

fn edit_meta_text(path: &Path, sql: &str) {
    let connection = Connection::open(path).expect("open the copy");
    connection
        .execute_batch(&format!("PRAGMA writable_schema = ON; {sql}"))
        .expect("edit the meta table's text");
    connection
        .close()
        .map_err(|(_, error)| error)
        .expect("close the copy");
}

#[test]
fn a_meta_cell_of_another_storage_class_is_refused() {
    let parent = fresh("storage-class");
    let base = base_store(&parent);
    let text_layout = parent.join("text_layout");
    owner_store(&text_layout, &base);
    let path = text_layout.join(FILE_NAME);
    edit_meta_text(
        &path,
        "UPDATE sqlite_schema SET sql = replace(sql, ') STRICT', ')') WHERE name = 'meta';",
    );
    Connection::open(&path)
        .and_then(|connection| connection.execute_batch("UPDATE meta SET layout = '1x'"))
        .expect("write a text layout");
    edit_meta_text(
        &path,
        "UPDATE sqlite_schema SET sql = sql || ' STRICT' WHERE name = 'meta';",
    );
    let blob_text = parent.join("blob_text");
    owner_store(&blob_text, &base);
    edit_meta_text(
        &blob_text.join(FILE_NAME),
        "UPDATE sqlite_schema SET sql = CAST(sql AS BLOB) WHERE name = 'meta';",
    );
    for (dir, expected) in [
        (&text_layout, OpenError::Meta),
        (&blob_text, OpenError::Schema),
    ] {
        let before = listing(dir);
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("a storage class"),
            expected
        );
        assert_eq!(listing(dir), before, "{dir:?}");
    }
    remove(&parent);
}

const RELAXED_META: &str =
    "CREATE TABLE meta (id INTEGER PRIMARY KEY, layout, form_level, clock_mark)";

fn write_meta_cells(path: &Path, assignment: &str) {
    let text = |sql: &str| format!("UPDATE sqlite_schema SET sql = '{sql}' WHERE name = 'meta';");
    edit_meta_text(path, &text(RELAXED_META));
    Connection::open(path)
        .and_then(|connection| connection.execute_batch(&format!("UPDATE meta SET {assignment}")))
        .expect("write the cells");
    edit_meta_text(path, &text(META));
}

#[test]
fn a_meta_row_with_a_cell_out_of_range_is_refused() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-meta-cells",
    );
    case.store("base");
    let base = base_store(case.path());
    for (name, assignment) in [
        ("null_level", "form_level = NULL"),
        ("text_level", "form_level = 'one'"),
        ("zero_level", "form_level = 0"),
        ("null_mark", "clock_mark = NULL"),
        ("real_mark", "clock_mark = 1.5"),
        ("negative_mark", "clock_mark = -1"),
    ] {
        let dir = case.store(name);
        owner_store(&dir, &base);
        write_meta_cells(&dir.join(FILE_NAME), assignment);
        let before = listing(&dir);
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err(name),
            OpenError::Meta,
            "{assignment}"
        );
        assert_eq!(listing(&dir), before, "{assignment}");
    }
    let dir = case.store("in_range");
    owner_store(&dir, &base);
    write_meta_cells(&dir.join(FILE_NAME), "form_level = 1, clock_mark = 777");
    let epoch: HostClock = Arc::new(|| Timestamp::from_millis(0));
    let store = SqliteStore::open(&dir, epoch).expect("cells in range, written the same way");
    assert_eq!(store.now().expect("read the clock").as_millis(), 777);
    drop(store);
    case.remove();
}

fn meta_rows(path: &Path) -> Vec<(i64, i64, i64, i64)> {
    let connection = Connection::open(path).expect("open a reader");
    let mut statement = connection
        .prepare("SELECT id, layout, form_level, clock_mark FROM meta ORDER BY id")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query");
    rows.collect::<Result<_, _>>().expect("read the meta rows")
}

fn a_second_meta_row_is_refused(case: &str, enter: fn(&Path) -> Result<SqliteStore, OpenError>) {
    let mut case = scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), case);
    case.store("base");
    let base = base_store(case.path());
    for (level, second) in [(1, 0), (1, 2), (2, 0), (2, 2), (3, 0), (3, 2)] {
        let name = format!("level_{level}_row_{second}");
        let dir = case.store(&name);
        owner_store(&dir, &base);
        let file = dir.join(FILE_NAME);
        let edit = |sql: &str| {
            Connection::open(&file)
                .and_then(|connection| connection.execute_batch(sql))
                .expect("edit the meta table");
        };
        edit(&format!(
            "PRAGMA ignore_check_constraints = ON; UPDATE meta SET form_level = {level};
             INSERT INTO meta (id, layout, form_level, clock_mark) VALUES ({second}, 4, {level}, 0);"
        ));
        let mut planted = vec![(1, 4, level, 0), (second, 4, level, 0)];
        planted.sort_unstable();
        assert_eq!(meta_rows(&file), planted, "{name}: the fixture's two rows");
        let before = listing(&dir);
        assert_eq!(enter(&dir).expect_err(&name), OpenError::Meta, "{name}");
        assert_eq!(listing(&dir), before, "{name}");
        edit(&format!("DELETE FROM meta WHERE id = {second}"));
        drop(enter(&dir).expect(&name));
        assert_eq!(meta_rows(&file), [(1, 4, 3, 0)], "{name}: the one row");
    }
    case.remove();
}

#[test]
fn open_refuses_a_meta_table_with_a_second_row() {
    a_second_meta_row_is_refused("store-file-meta-second-row-open", |dir| {
        SqliteStore::open(dir, clock())
    });
}

#[test]
fn from_connection_refuses_a_meta_table_with_a_second_row() {
    a_second_meta_row_is_refused("store-file-meta-second-row-adopted", |dir| {
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open the copy");
        SqliteStore::from_connection(connection, clock())
    });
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
    let settings = ["\"synchronous\"", "\"read_uncommitted\""];
    let counts_off = "Pragma { pragma_name: \"count_changes\", pragma_value: Some(\"0\") }";
    let reads = [
        "\"application_id\"",
        "\"user_version\"",
        "\"journal_mode\"",
        "\"locking_mode\"",
        "\"query_only\"",
        "\"page_size\"",
        "\"page_count\"",
        "\"count_changes\"",
    ];
    actions
        .iter()
        .filter(|action| {
            [
                "Insert", "Update", "Delete", "Create", "Drop", "Alter", "Reindex", "Analyze",
                "Attach", "Detach",
            ]
            .iter()
            .any(|write| action.starts_with(write))
                || (action.starts_with("Pragma")
                    && !settings.iter().any(|name| action.contains(name))
                    && action.as_str() != counts_off
                    && !action.contains("\"writable_schema\", pragma_value: Some(\"RESET\")")
                    && !(action.contains("pragma_value: None")
                        && reads.iter().any(|name| action.contains(name))))
        })
        .collect()
}

fn position(actions: &[String], start: &str, part: &str) -> Option<usize> {
    actions
        .iter()
        .position(|action| action.starts_with(start) && action.contains(part))
}

fn last_position(actions: &[String], start: &str, part: &str) -> Option<usize> {
    actions
        .iter()
        .rposition(|action| action.starts_with(start) && action.contains(part))
}

#[test]
fn from_connection_keeps_the_callers_hook_and_a_refusal_attempts_no_write() {
    let mut case =
        scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "store-file-hooks");
    let parent = case.path().to_path_buf();
    for store in [
        "base",
        "foreign",
        "no_layout",
        "newer_layout",
        "rollback_mode",
        "analyzed",
        "meta_layout_5",
        "damaged",
        "good",
    ] {
        case.store(store);
    }
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");
    let open = |dir: &Path| Connection::open(dir.join(FILE_NAME)).expect("open the copy");
    for (name, sql, expected) in [
        (
            "foreign",
            "PRAGMA application_id = 7",
            OpenError::ApplicationId { found: 7 },
        ),
        ("no_layout", "PRAGMA user_version = 0", OpenError::NoLayout),
        (
            "newer_layout",
            "PRAGMA user_version = 5",
            OpenError::NewerLayout { found: 5, known: 4 },
        ),
        (
            "rollback_mode",
            "PRAGMA journal_mode = DELETE",
            OpenError::JournalMode,
        ),
        ("analyzed", "ANALYZE", OpenError::Schema),
        (
            "meta_layout_5",
            "UPDATE meta SET layout = 5",
            OpenError::Meta,
        ),
    ] {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        open(&dir).execute_batch(sql).expect("edit the copy");
        let mut connection = open(&dir);
        connection
            .execute_batch("PRAGMA synchronous = OFF")
            .expect("lower synchronous");
        let seen = recorder(&mut connection);
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            expected
        );
        let actions = seen.lock().expect("lock the record").clone();
        assert!(
            writes(&actions).is_empty(),
            "{name}: {:?}",
            writes(&actions)
        );
        let full = position(
            &actions,
            "Pragma",
            "\"synchronous\", pragma_value: Some(\"2\")",
        );
        let uncommitted = position(
            &actions,
            "Pragma",
            "\"read_uncommitted\", pragma_value: Some",
        );
        let reset = position(
            &actions,
            "Pragma",
            "\"writable_schema\", pragma_value: Some(\"RESET\")",
        );
        assert!(
            matches!((reset, full), (Some(a), Some(b)) if a < b),
            "{name}: the schema reset comes before synchronous: {actions:?}"
        );
        let begin = position(&actions, "Transaction", "Begin");
        let schema = position(&actions, "Read", "sqlite_master");
        let last_read = last_position(&actions, "Read", "");
        let rollback = position(&actions, "Transaction", "Rollback");
        assert!(
            matches!(
                (full, uncommitted, begin, schema, last_read, rollback),
                (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f))
                    if a < c && b < c && c < d && d <= e && e < f
            ),
            "{name}: {actions:?}"
        );
        let transactions: Vec<_> = actions
            .iter()
            .filter(|action| action.starts_with("Transaction"))
            .collect();
        assert_eq!(
            transactions,
            [
                "Transaction { operation: Begin }",
                "Transaction { operation: Rollback }"
            ],
            "{name}: a refusal begins one transaction and rolls it back; \
             the binding reports a COMMIT as the operation Unknown"
        );
    }

    let damaged = parent.join("damaged");
    owner_store(&damaged, b"not a SQLite database");
    let mut connection = open(&damaged);
    let seen = recorder(&mut connection);
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("damaged header"),
        OpenError::Damaged { code: 26 }
    );
    let actions = seen.lock().expect("lock the record");
    assert!(
        !actions.is_empty() && writes(&actions).is_empty(),
        "{actions:?}"
    );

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
    writer
        .query_row("PRAGMA wal_checkpoint", [], |_| Ok(()))
        .expect("run a checkpoint");
    let written = written.lock().expect("lock the record").clone();
    assert_eq!(writes(&written).len(), 2, "{written:?}");
    drop((store, writer));
    case.remove();
}

#[test]
fn open_names_the_step_where_a_path_cannot_be_read() {
    let parent = fresh("unreadable");
    let base = base_store(&parent);
    let closed = parent.join("closed");
    fs::create_dir(&closed).expect("make a directory");
    owner_store(&closed.join("store"), &base);
    let unsearchable = parent.join("unsearchable");
    owner_store(&unsearchable, &base);
    let before = listing(&unsearchable);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("clear every bit");
    fs::set_permissions(&unsearchable, fs::Permissions::from_mode(0o600))
        .expect("clear the search bit");
    let reads_through = fs::symlink_metadata(closed.join("store")).is_ok();
    let refusals = [
        (closed.join("store"), "read the store directory's metadata"),
        (unsearchable.clone(), "read a store file's metadata"),
    ]
    .map(|(dir, step)| (SqliteStore::open(&dir, clock()).map(drop), step));
    for dir in [&closed, &unsearchable] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    }
    if reads_through {
        // The process reads through a directory without the search bit, so each store opens.
        for (opened, step) in refusals {
            assert_eq!(opened, Ok(()), "the process reads through: {step}");
        }
    } else {
        for (refusal, step) in refusals {
            assert_eq!(
                refusal,
                Err(OpenError::Failed {
                    step,
                    class: ErrorClass::Io,
                    code: 13,
                })
            );
        }
    }
    assert_eq!(listing(&unsearchable), before);
    remove(&parent);
}

const UMASK_CHILD: &str = "TOD_STORE_FILE_UMASK_CHILD";
const UMASK_CASE: &str = "the_modes_hold_under_a_umask_that_clears_owner_bits_and_under_none";

fn assert_open_store_modes(dir: &Path) {
    assert_eq!(mode(dir), 0o700, "the store directory");
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).expect("read the store directory") {
        let entry = entry.expect("read an entry");
        assert_eq!(mode(&entry.path()), 0o600, "{:?}", entry.file_name());
        names.push(entry.file_name().into_string().expect("a UTF-8 name"));
    }
    names.sort();
    assert_eq!(names, ["store.db", "store.db-shm", "store.db-wal"]);
}

/// The parent runs this case again in a child process under each umask; `UMASK_CHILD` names the
/// child's directory.
#[test]
fn the_modes_hold_under_a_umask_that_clears_owner_bits_and_under_none() {
    if let Some(parent) = std::env::var_os(UMASK_CHILD) {
        let parent = PathBuf::from(parent);
        File::create_new(parent.join("control"))
            .expect("create the control file with no mode request");
        let store = SqliteStore::create(&parent.join("store"), clock()).expect("create");
        store.now().expect("read the clock");
        assert_open_store_modes(&parent.join("store"));
        return;
    }
    let binary = std::env::current_exe().expect("the test binary's path");
    for (umask, control) in [("277", 0o400), ("000", 0o666)] {
        let parent = fresh(&format!("umask-{umask}"));
        let child = Command::new("sh")
            .args(["-c", "umask \"$1\" && shift && exec \"$@\"", "sh", umask])
            .arg(&binary)
            .args(["--exact", UMASK_CASE, "--test-threads", "1"])
            .env(UMASK_CHILD, &parent)
            .stdout(Stdio::null())
            .output()
            .expect("run the case under another umask");
        assert!(
            child.status.success(),
            "umask {umask}: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert_eq!(
            mode(&parent.join("control")),
            control,
            "the child ran under umask {umask}"
        );
        let store = parent.join("store");
        assert_eq!(
            listing(&store),
            store_alone(&fs::read(store.join(FILE_NAME)).expect("read the store")),
            "umask {umask}: the closed store is an owner-only directory with one owner-only file"
        );
        remove(&parent);
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

/// The commit frames of a write-ahead log: frames that carry the log's salts and a database size.
/// A frame that repeats the frame before it, which the engine writes to fill a sector, counts once.
fn commit_frames(log: &[u8]) -> usize {
    const HEADER: usize = 32;
    const FRAME_HEADER: usize = 24;
    assert!(log.len() >= HEADER, "the log holds its header");
    assert!(
        matches!(word(log, 0), 0x377f_0682 | 0x377f_0683),
        "the log's magic number"
    );
    let page = usize::try_from(word(log, 8)).expect("a page size");
    let salts = &log[16..24];
    let mut commits = 0;
    let mut previous: Option<&[u8]> = None;
    for frame in log[HEADER..].chunks_exact(FRAME_HEADER + page) {
        if &frame[8..16] != salts {
            break;
        }
        let content = (&frame[..8], &frame[FRAME_HEADER..]);
        let repeated =
            previous.is_some_and(|before| (&before[..8], &before[FRAME_HEADER..]) == content);
        if word(frame, 4) != 0 && !repeated {
            commits += 1;
        }
        previous = Some(frame);
    }
    commits
}

#[test]
fn create_writes_the_layout_in_one_transaction() {
    let parent = fresh("one-transaction");
    let dir = parent.join("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    // Closing a raw descriptor in SQLite's process can release its POSIX file locks.
    // The child reads only while the writer is idle.
    let read_live = |name: &str| {
        let child = Command::new("cat")
            .arg(dir.join(name))
            .output()
            .expect("read the live file in another process");
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        child.stdout
    };
    let reference = parent.join("pristine.db");
    Connection::open(&reference)
        .and_then(|connection| connection.execute_batch("PRAGMA journal_mode = WAL"))
        .expect("enable WAL on an empty reference database");
    assert!(
        read_live(FILE_NAME) == fs::read(reference).expect("read the closed reference"),
        "before checkpoint the main database must match a pristine WAL database"
    );
    let wal = format!("{FILE_NAME}-wal");
    let log = read_live(&wal);
    assert_eq!(
        commit_frames(&log),
        1,
        "the log of a created store holds one commit"
    );

    let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
    writer
        .execute("UPDATE meta SET clock_mark = 1", [])
        .expect("commit a second transaction");
    let log = read_live(&wal);
    assert_eq!(commit_frames(&log), 2, "the count follows a second commit");
    drop((store, writer));
    remove(&parent);
}

fn ignoring(connection: &mut Connection, start: &'static str, part: &'static str) {
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            let action = format!("{:?}", context.action);
            if action.starts_with(start) && action.contains(part) {
                Authorization::Ignore
            } else {
                Authorization::Allow
            }
        }))
        .expect("install the authorizer");
}

#[test]
fn adoption_preserves_the_callers_close_checkpoint_policy() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let parent = fresh("checkpoint-policy");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    for retain in [true, false] {
        let db = Connection::open(dir.join(FILE_NAME)).expect("open the store");
        db.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, retain)
            .expect("set the caller's close policy");
        let store = SqliteStore::from_connection(db, clock()).expect("adopt");
        let peer = Connection::open(dir.join(FILE_NAME)).expect("open a peer");
        peer.execute("UPDATE meta SET clock_mark = clock_mark + 1", [])
            .expect("commit a frame");
        drop(peer);
        drop(store);
        let wal = dir.join(format!("{FILE_NAME}-wal"));
        assert_eq!(wal.try_exists().expect("check the closed WAL"), retain);
        if retain {
            assert!(fs::metadata(wal).expect("stat the closed WAL").len() > 0);
        }
    }
    remove(&parent);
}

#[test]
fn from_connection_refuses_a_setting_or_a_transaction_that_took_no_effect() {
    let parent = fresh("no-effect");
    let base = base_store(&parent);
    for (name, start, part, step) in [
        (
            "synchronous",
            "Pragma",
            "\"synchronous\", pragma_value: Some",
            "set synchronous to FULL",
        ),
        (
            "read_uncommitted",
            "Pragma",
            "\"read_uncommitted\", pragma_value: Some",
            "turn off uncommitted reads",
        ),
        ("begin", "Transaction", "Begin", "run the checks"),
        ("commit", "Transaction", "Unknown", "run the checks"),
    ] {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the copy");
        connection
            .execute_batch("PRAGMA synchronous = OFF; PRAGMA read_uncommitted = ON;")
            .expect("lower synchronous and allow uncommitted reads");
        ignoring(&mut connection, start, part);
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            failed(step),
            "{name}"
        );
        if name == "synchronous" {
            // The caller vetoed FULL. A verified FULL connection owns checkpoint and cleanup.
            assert_held_empty_log(&dir, &base, name);
            drop(SqliteStore::open(&dir, clock()).expect("close at FULL"));
        }
        assert_eq!(listing(&dir), store_alone(&base), "{name}");
    }
    let dir = parent.join("control");
    owner_store(&dir, &base);
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the copy");
    ignoring(&mut connection, "Transaction", "Release");
    SqliteStore::from_connection(connection, clock())
        .expect("a hook that ignores nothing the constructor runs");
    remove(&parent);
}

#[test]
fn a_store_opens_while_another_connection_holds_the_write_lock() {
    let parent = fresh("write-lock");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    let writer = Connection::open(&path).expect("open a writer");
    writer
        .execute_batch("BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 5;")
        .expect("hold the write lock");
    let connection = Connection::open(&path).expect("open");
    connection
        .busy_timeout(Duration::from_millis(1))
        .expect("set a short timeout");
    let epoch: HostClock = Arc::new(|| Timestamp::from_millis(0));
    let store = SqliteStore::from_connection(connection, epoch)
        .expect("an open with no pending step takes no write lock");
    assert_eq!(
        store.now().expect("read the clock").as_millis(),
        0,
        "the staged mark is uncommitted"
    );
    writer.execute_batch("COMMIT").expect("commit the mark");
    assert_eq!(store.now().expect("read the clock").as_millis(), 5);
    drop((store, writer));
    remove(&parent);
}

const HISTORY: i64 = 5_000;
const OPERATION_SLACK: u64 = 64;

#[test]
fn an_open_reads_the_schema_table_and_one_row_whatever_the_history() {
    let parent = fresh("history");
    let base = base_store(&parent);
    let mut costs = Vec::new();
    for (name, rows) in [("short", 0), ("long", HISTORY)] {
        let dir = parent.join(name);
        owner_store(&dir, &base);
        let path = dir.join(FILE_NAME);
        let filler = Connection::open(&path).expect("open the copy");
        let held = filler
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 INSERT INTO record (kind, key, version, body, delivery, pending_source,
                                     pending_since, pending_correlation, open_wait_task)
                 SELECT 1, CAST(printf('%08d', i) AS BLOB), 1, zeroblob(200), randomblob(16),
                        x'73', i, randomblob(16), randomblob(16)
                 FROM n WHERE ?1 > 0",
                [rows],
            )
            .expect("write the history");
        assert_eq!(i64::try_from(held).expect("a row count"), rows, "{name}");
        filler
            .close()
            .map_err(|(_, error)| error)
            .expect("close the copy");

        let mut connection = Connection::open(&path).expect("open the store");
        let seen = recorder(&mut connection);
        let operations = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&operations);
        connection
            .progress_handler(
                1,
                Some(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                    false
                }),
            )
            .expect("count the engine's operations");
        let store = SqliteStore::from_connection(connection, clock()).expect(name);
        let opened = operations.load(Ordering::SeqCst);
        store.now().expect("read the clock");
        let read = operations.load(Ordering::SeqCst) - opened;
        let actions = seen.lock().expect("lock the record").clone();
        let foreign: Vec<_> = actions
            .iter()
            .filter(|action| {
                action.starts_with("Read")
                    && ![
                        "sqlite_master",
                        "sqlite_schema",
                        "sqlite_temp_master",
                        "meta",
                    ]
                    .iter()
                    .any(|table| action.contains(&format!("table_name: \"{table}\"")))
            })
            .collect();
        assert!(
            foreign.is_empty(),
            "{name}: an open reads the schema table and the meta row alone: {foreign:?}"
        );
        assert!(
            writes(&actions).is_empty(),
            "{name}: {:?}",
            writes(&actions)
        );
        assert!(opened > 0 && read > 0, "{name}: the handler counted");
        costs.push((opened, read));
        drop(store);
    }
    let [(short_open, short_read), (long_open, long_read)] = costs[..] else {
        panic!("two stores");
    };
    assert!(
        short_open.abs_diff(long_open) <= OPERATION_SLACK
            && short_read.abs_diff(long_read) <= OPERATION_SLACK,
        "an open and a reading cost the same with {HISTORY} rows of history: \
         open {short_open} and {long_open}, reading {short_read} and {long_read}"
    );
    assert!(
        u64::try_from(HISTORY).expect("a row count") > 16 * OPERATION_SLACK,
        "one walk of the history costs many times the slack"
    );
    remove(&parent);
}

const SCHEMA_INTERIOR_PAGE: u8 = 5;

#[test]
fn a_damaged_schema_table_is_damaged_before_a_header_reason() {
    let parent = fresh("damaged-schema");
    let base = base_store(&parent);
    let page = match u16::from_be_bytes([base[16], base[17]]) {
        1 => 65_536,
        size => usize::from(size),
    };

    let root = parent.join("root");
    owner_store(&root, &base);
    Connection::open(root.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch("PRAGMA application_id = 7; PRAGMA user_version = 0;")?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("a foreign id and no layout");
    let mut bytes = fs::read(root.join(FILE_NAME)).expect("read the copy");
    bytes[100..page].fill(0);
    fs::write(root.join(FILE_NAME), &bytes).expect("zero the schema table's root page");

    let leaf = parent.join("leaf");
    fs::create_dir(&leaf).expect("make the store directory");
    fs::set_permissions(&leaf, fs::Permissions::from_mode(0o700)).expect("set 0700");
    Connection::open(leaf.join(FILE_NAME))
        .and_then(|connection| {
            connection
                .execute_batch("PRAGMA application_id = 7; PRAGMA journal_mode = WAL; BEGIN;")?;
            for table in 0..300 {
                connection.execute_batch(&format!(
                    "CREATE TABLE note_{table} (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"
                ))?;
            }
            connection.execute_batch("COMMIT")?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("make another application's database with a schema table of several pages");
    fs::set_permissions(leaf.join(FILE_NAME), fs::Permissions::from_mode(0o600)).expect("set 0600");
    let mut bytes = fs::read(leaf.join(FILE_NAME)).expect("read the database");
    assert_eq!(
        bytes[100], SCHEMA_INTERIOR_PAGE,
        "the schema table's root is an interior page"
    );
    let last = usize::try_from(word(&bytes, 108)).expect("a page number");
    assert!(
        last > 1,
        "the schema table's last leaf is a page of its own"
    );
    bytes[(last - 1) * page..last * page].fill(0);
    fs::write(leaf.join(FILE_NAME), &bytes).expect("zero the schema table's last leaf");

    for dir in [&root, &leaf] {
        let before = listing(dir);
        assert_eq!(
            SqliteStore::open(dir, clock()).expect_err("a damaged schema table"),
            OpenError::Damaged { code: 11 },
            "{dir:?}"
        );
        assert_eq!(listing(dir), before, "{dir:?}");
    }

    let reread = parent.join("reread");
    owner_store(&reread, &base);
    let connection = Connection::open(reread.join(FILE_NAME)).expect("open the copy");
    let tables: i64 = connection
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .expect("load the schema");
    assert_eq!(tables, 16);
    Connection::open(reread.join(FILE_NAME))
        .and_then(|other| {
            other.execute_batch(
                "PRAGMA application_id = 7;
                 PRAGMA writable_schema = ON;
                 UPDATE sqlite_schema SET sql = 'CREATE TABLE' WHERE name = 'meta';
                 PRAGMA writable_schema = OFF;
                 CREATE TABLE later (a);",
            )?;
            other.close().map_err(|(_, error)| error)
        })
        .expect("another connection damages the schema text and sets a foreign id");
    assert_eq!(
        SqliteStore::from_connection(connection, clock())
            .expect_err("a schema damaged after the connection loaded it"),
        OpenError::Damaged { code: 11 },
        "the first check reads the schema table again"
    );
    remove(&parent);
}

#[test]
fn an_application_id_that_shares_bits_with_the_stores_is_foreign() {
    let parent = fresh("near-id");
    let base = base_store(&parent);
    for found in [
        0x546F_6453_i64,
        0x546F_6451,
        0x0000_6452,
        0x546F_0000,
        0x5400_0052,
        -0x546F_6452,
    ] {
        let dir = parent.join(format!("id-{found}"));
        owner_store(&dir, &base);
        Connection::open(dir.join(FILE_NAME))
            .and_then(|connection| {
                connection.execute_batch(&format!("PRAGMA application_id = {found}"))?;
                connection.close().map_err(|(_, error)| error)
            })
            .expect("set the id");
        let before = listing(&dir);
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err("a foreign id"),
            OpenError::ApplicationId { found },
            "{found:#x}"
        );
        assert_eq!(listing(&dir), before, "{found:#x}");
    }
    remove(&parent);
}

fn lagging() -> HostClock {
    Arc::new(|| Timestamp::from_millis(0))
}

/// A store closed cleanly with clock mark 777 and `rows` records, whose pages then stand last in the file.
fn marked_store(parent: &Path, name: &str, rows: i64) -> Vec<u8> {
    let dir = parent.join(name);
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    Connection::open(dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch("UPDATE meta SET clock_mark = 777")?;
            connection.execute(
                "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 INSERT INTO record (kind, key, version, body)
                 SELECT 1, CAST(i AS BLOB), 1, zeroblob(300) FROM n WHERE ?1 > 0",
                [rows],
            )?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("set the mark and write the records");
    assert!(
        !dir.join(format!("{FILE_NAME}-wal")).exists(),
        "closed cleanly"
    );
    fs::read(dir.join(FILE_NAME)).expect("read the store")
}

fn adopt_or_open(dir: &Path, adopt: bool, clock: HostClock) -> Result<SqliteStore, OpenError> {
    if adopt {
        let connection =
            Connection::open(dir.join(FILE_NAME)).expect("open the caller's connection");
        SqliteStore::from_connection(connection, clock)
    } else {
        SqliteStore::open(dir, clock)
    }
}

#[test]
fn a_store_file_that_lost_its_tail_is_damaged() {
    let parent = fresh("lost-tail");
    for (name, rows) in [("marked", 0), ("records", 200)] {
        let base = marked_store(&parent, name, rows);
        for adopt in [false, true] {
            let control = parent.join(format!("{name}-whole-{adopt}"));
            owner_store(&control, &base);
            let store = adopt_or_open(&control, adopt, lagging()).expect("the whole store opens");
            assert_eq!(store.now().expect("a reading").as_millis(), 777, "{name}");
            drop(store);
            for cut in 1..=8 {
                let bytes = &base[..base.len() - cut];
                let dir = parent.join(format!("{name}-{cut}-{adopt}"));
                owner_store(&dir, bytes);
                assert_eq!(
                    adopt_or_open(&dir, adopt, lagging()).expect_err("a store that lost its tail"),
                    OpenError::Damaged { code: 11 },
                    "{name} less {cut} bytes, adopted: {adopt}"
                );
                assert_eq!(listing(&dir), store_alone(bytes), "{name} less {cut} bytes");
            }
        }
    }
    remove(&parent);
}

/// The log of a store whose writer set clock mark 7 and kept its log at close: one commit frame.
fn committed_log(parent: &Path) -> Vec<u8> {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let source = parent.join("source");
    drop(SqliteStore::create(&source, clock()).expect("create"));
    let writer = Connection::open(source.join(FILE_NAME)).expect("open a writer");
    writer
        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("keep the log at close");
    writer
        .execute("UPDATE meta SET clock_mark = 7", [])
        .expect("commit a frame");
    drop(writer);
    let log = fs::read(source.join(format!("{FILE_NAME}-wal"))).expect("read the committed log");
    assert_eq!(commit_frames(&log), 1, "the log holds one commit");
    log
}

fn place_log(dir: &Path, log: &[u8]) {
    let path = dir.join(format!("{FILE_NAME}-wal"));
    fs::write(&path, log).expect("write the log");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
}

/// A copy of `store` beside `log`, with the store file cut by `cut` bytes.
fn store_beside_log(dir: &Path, store: &[u8], cut: usize, log: &[u8]) {
    owner_store(dir, &store[..store.len() - cut]);
    place_log(dir, log);
}

#[test]
fn a_store_file_cut_inside_a_page_is_damaged_beside_a_log() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let parent = fresh("cut-beside-log");
    let base = marked_store(&parent, "base", 200);
    let source = parent.join("source");
    owner_store(&source, &base);
    let writer = Connection::open(source.join(FILE_NAME)).expect("open a writer");
    writer
        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("keep the log at close");
    writer
        .execute("UPDATE meta SET clock_mark = 778", [])
        .expect("commit the mark to the log");
    drop(writer);
    let committed = fs::read(source.join(format!("{FILE_NAME}-wal"))).expect("read the log");
    assert_eq!(commit_frames(&committed), 1, "the log holds one commit");
    assert_eq!(
        fs::read(source.join(FILE_NAME)).expect("read the store"),
        base,
        "the store file stands as it was closed"
    );
    for adopt in [false, true] {
        let control = parent.join(format!("whole-{adopt}"));
        store_beside_log(&control, &base, 0, &committed);
        let store = adopt_or_open(&control, adopt, lagging()).expect("a whole store opens");
        assert_eq!(store.now().expect("a reading").as_millis(), 778);
        drop(store);
        for (name, log) in [("junk", vec![7_u8; 4096]), ("committed", committed.clone())] {
            for cut in [1, 8] {
                let dir = parent.join(format!("{name}-{cut}-{adopt}"));
                store_beside_log(&dir, &base, cut, &log);
                let before = store_and_log(&dir);
                assert_eq!(
                    before.0.as_ref().map(Vec::len),
                    Some(base.len() - cut),
                    "the cut stands"
                );
                for again in [adopt, false] {
                    assert_refusal_keeps_the_files(
                        &dir,
                        &before,
                        adopt_or_open(&dir, again, lagging()),
                        &OpenError::Damaged { code: 11 },
                        &format!("{name} log, less {cut} bytes, adopted: {again}"),
                    );
                }
            }
        }
    }
    remove(&parent);
}

#[test]
fn from_connection_keeps_a_log_beside_a_store_file_of_0_or_1_byte() {
    let parent = fresh("tiny-log");
    let log = committed_log(&parent);
    for (name, bytes) in [("empty", &b""[..]), ("one_byte", &b"x"[..])] {
        let dir = parent.join(name);
        owner_store(&dir, bytes);
        place_log(&dir, &log);
        let before = listing(&dir);
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            OpenError::ApplicationId { found: 0 },
            "{name}"
        );
        assert_eq!(listing(&dir), before, "{name}");
    }
    remove(&parent);
}

#[test]
fn from_connection_refuses_a_store_file_whose_name_moved_and_keeps_the_log() {
    let parent = fresh("moved-name");
    let log = committed_log(&parent);
    let dir = parent.join("store");
    owner_store(&dir, b"");
    place_log(&dir, &log);
    let moved = parent.join("moved.db");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
    fs::rename(dir.join(FILE_NAME), &moved).expect("move the name away");
    let before = listing(&dir);
    assert!(
        before.contains(&(format!("{FILE_NAME}-wal").into(), file(&log))),
        "the log stands beside the moved name"
    );
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("a moved name"),
        OpenError::Failed {
            step: "read the store file's metadata",
            class: ErrorClass::Io,
            code: 2,
        }
    );
    assert_eq!(listing(&dir), before, "the committed log stays");
    assert_eq!(entry(&moved), file(b""), "the moved file stands empty");
    remove(&parent);
}

/// The `unix` VFS follows the symbolic link to the inode already held by the connection.
#[test]
fn from_connection_refuses_a_symbolic_link_at_the_name_and_keeps_the_log() {
    let parent = fresh("linked-name");
    let log = committed_log(&parent);
    let dir = parent.join("store");
    owner_store(&dir, b"");
    place_log(&dir, &log);
    let moved = parent.join("moved.db");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
    fs::rename(dir.join(FILE_NAME), &moved).expect("move the name away");
    std::os::unix::fs::symlink(&moved, dir.join(FILE_NAME)).expect("link the name to the file");
    let before = listing(&dir);
    assert!(
        before.contains(&(format!("{FILE_NAME}-wal").into(), file(&log))),
        "the log stands beside the link"
    );
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("a link at the name"),
        OpenError::NotRegularFile
    );
    assert_eq!(listing(&dir), before, "the committed log stays");
    assert_eq!(entry(&moved), file(b""), "the moved file stands empty");
    remove(&parent);
}

#[test]
fn from_connection_refuses_schema_repair_mode() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA;

    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-repair-mode",
    );
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    Connection::open(&path)
        .and_then(|editor| {
            editor.set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)?;
            editor.execute(
                "UPDATE sqlite_schema SET rootpage = 9999 WHERE name = 'record_delivery'",
                [],
            )?;
            editor.close().map_err(|(_, error)| error)
        })
        .expect("give an index a root page past the file");
    let before = listing(&dir);
    let bytes = fs::read(&path).expect("read the closed store");
    let repair = Connection::open(&path).expect("open");
    repair
        .set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)
        .expect("turn on repair mode");
    assert_eq!(
        SqliteStore::from_connection(repair, clock()).expect_err("repair mode"),
        failed("check the schema repair setting")
    );
    assert_eq!(
        listing(&dir),
        before,
        "the refusal comes before the first read"
    );
    assert_eq!(
        SqliteStore::from_connection(Connection::open(&path).expect("open"), clock())
            .expect_err("a root page past the file"),
        OpenError::Damaged { code: 11 }
    );
    assert_held_empty_log(&dir, &bytes, "the cold refusal before FULL is verified");
    refused_open_leaves(&dir, &before, "after the cold refusal");
    let warm = Connection::open(&path).expect("open");
    warm.set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)
        .expect("turn on repair mode");
    let objects: i64 = warm
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .expect("load the schema in repair mode");
    assert_eq!(
        objects, 16,
        "repair mode loads the schema with its error suppressed"
    );
    assert!(
        !warm
            .set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, false)
            .expect("turn off repair mode"),
        "repair mode is off at adoption"
    );
    assert_eq!(
        SqliteStore::from_connection(warm, clock()).expect_err("a schema cached in repair mode"),
        OpenError::Damaged { code: 11 }
    );
    assert_held_empty_log(&dir, &bytes, "the warm refusal before FULL is verified");
    refused_open_leaves(&dir, &before, "after the warm refusal");
    case.remove();
}

/// A refused `open` of the damaged store beside the kept empty log and index closes at `FULL` and leaves the
/// directory as `before` lists it, its mode and the main file's bytes among it.
fn refused_open_leaves(dir: &Path, before: &[(std::ffi::OsString, Entry)], case: &str) {
    assert_eq!(
        SqliteStore::open(dir, clock()).expect_err(case),
        OpenError::Damaged { code: 11 },
        "{case}"
    );
    assert_eq!(listing(dir), before, "{case}");
}

#[test]
fn a_store_the_engine_reads_as_read_only_is_refused() {
    let parent = fresh("read-only-format");
    let base = base_store(&parent);
    assert_eq!(&base[18..20], &[2, 2], "a write-ahead-log store");
    let mut bytes = base.clone();
    bytes[18] = 3;
    for adopt in [false, true] {
        let dir = parent.join(format!("adopted-{adopt}"));
        owner_store(&dir, &bytes);
        assert_eq!(
            adopt_or_open(&dir, adopt, clock()).expect_err("a write version of 3"),
            failed("check that the store file writes"),
            "adopted: {adopt}"
        );
        assert_eq!(listing(&dir), store_alone(&bytes), "adopted: {adopt}");
        let control = parent.join(format!("control-{adopt}"));
        owner_store(&control, &base);
        adopt_or_open(&control, adopt, clock()).expect("an unmodified copy opens");
    }
    remove(&parent);
}

#[test]
fn a_query_only_refusal_of_a_warm_connection_leaves_the_directory_unchanged() {
    let parent = fresh("warm-query-only");
    let dir = parent.join("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let before = listing(&dir);
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
    connection
        .execute_batch("SELECT clock_mark FROM meta; PRAGMA query_only = ON;")
        .expect("read the store, then turn on query_only");
    assert!(
        dir.join(format!("{FILE_NAME}-wal")).exists(),
        "the read opened the log"
    );
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("query_only"),
        failed("check that the connection writes")
    );
    assert_eq!(listing(&dir), before);
    remove(&parent);
}

#[test]
fn refusal_preserves_an_empty_wal_for_a_reader_or_a_retention_policy() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-empty-wal-retention",
    );
    for (name, reader, keep, persist) in [
        ("default", false, false, false),
        ("reader", true, false, false),
        ("checkpoint-disabled", false, true, false),
        ("persistent-wal", false, false, true),
    ] {
        let dir = case.store(name);
        drop(SqliteStore::create(&dir, clock()).unwrap());
        let path = dir.join(FILE_NAME);
        let before = listing(&dir);
        let bytes = fs::read(&path).unwrap();
        let peer = reader.then(|| {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("BEGIN; SELECT clock_mark FROM meta")
                .unwrap();
            db
        });
        let db = Connection::open(&path).unwrap();
        db.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, keep)
            .unwrap();
        if persist {
            db.file_control(
                Some(rusqlite::MAIN_DB),
                rusqlite::FileControl::PersistWal(&mut 1),
            )
            .unwrap();
        }
        db.execute_batch("SELECT clock_mark FROM meta; PRAGMA query_only = ON")
            .unwrap();
        assert_eq!(
            SqliteStore::from_connection(db, clock()).unwrap_err(),
            failed("check that the connection writes")
        );
        if reader || keep || persist {
            assert_held_empty_log(&dir, &bytes, name);
        } else {
            assert_eq!(listing(&dir), before);
        }
        if let Some(peer) = peer {
            assert_eq!(
                peer.query_row("SELECT clock_mark FROM meta", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            peer.execute_batch("COMMIT").unwrap();
        }
    }
    case.remove();
}

/// When adoption fails before `FULL` verification, the empty log and its index remain beside the main file.
/// After `open` fails, only the main file remains.
#[test]
fn a_refusal_before_full_is_verified_beside_no_log_keeps_an_adopted_connections_empty_log() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-unverified-full",
    );
    case.store("base");
    let base = base_store(case.path());
    let bytes = &base[..1000];
    let dir = case.store("store");
    owner_store(&dir, bytes);
    for adopt in [true, false] {
        assert_eq!(
            adopt_or_open(&dir, adopt, clock()).expect_err("a cut first page"),
            OpenError::Damaged { code: 11 },
            "adopted: {adopt}"
        );
        if adopt {
            assert_held_empty_log(&dir, bytes, "adopted");
        } else {
            assert_eq!(listing(&dir), store_alone(bytes), "opened");
        }
    }
    case.remove();
}

/// `open` refuses a cleanly closed store with a foreign application id after its first read, which opened an
/// empty log and index beside the main file. Its close removes both beneath a directory whose name is UTF-8 and
/// beneath one whose name holds a byte that is no UTF-8, so the directory holds the main file alone, byte for
/// byte as it was. The byte stands in the name of the case's own directory, which `Scratch` makes.
#[test]
fn a_refused_open_beneath_a_directory_whose_name_is_no_utf8_creates_nothing() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

    for tail in [b"utf8".as_slice(), b"\xff"] {
        let mut name = OsString::from("store-file-name-bytes-");
        name.push(OsStr::from_bytes(tail));
        let mut case = scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), &name);
        let own = case.path().file_name().expect("the case's directory name");
        assert!(
            own.as_bytes().starts_with(name.as_bytes()),
            "{tail:?} stands in the case's own directory name {own:?}"
        );
        let dir = case.store("store");
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        Connection::open(dir.join(FILE_NAME))
            .and_then(|editor| {
                editor.execute_batch("PRAGMA application_id = 7")?;
                editor.close().map_err(|(_, error)| error)
            })
            .expect("give the store a foreign application id");
        let before = listing(&dir);
        let bytes = fs::read(dir.join(FILE_NAME)).expect("read the closed store");
        assert_eq!(before, store_alone(&bytes), "{tail:?}: the main file alone");
        assert_eq!(
            SqliteStore::open(&dir, clock()).expect_err("a foreign application id"),
            OpenError::ApplicationId { found: 7 },
            "{tail:?}"
        );
        assert_eq!(
            listing(&dir),
            before,
            "{tail:?}: the refusal creates nothing"
        );
        case.remove();
    }
}

fn assert_held_empty_log(dir: &Path, bytes: &[u8], case: &str) {
    let found = listing(dir);
    let names: Vec<_> = found.iter().map(|(name, _)| name.clone()).collect();
    let wal = format!("{FILE_NAME}-wal");
    let shm = format!("{FILE_NAME}-shm");
    assert_eq!(
        names,
        [".", FILE_NAME, &shm, &wal].map(std::ffi::OsString::from),
        "{case}"
    );
    assert!(found.contains(&(FILE_NAME.into(), file(bytes))), "{case}");
    assert!(found.contains(&(wal.into(), file(b""))), "{case}");
    assert!(
        found.contains(&(".".into(), Entry::Directory(0o700))),
        "{case}"
    );
    assert!(
        found
            .iter()
            .any(|(name, found)| *name == *shm && matches!(found, Entry::File(..))),
        "{case}: the index is a regular file"
    );
}

/// A checkpoint at `synchronous=OFF` would fold a peer's frames with no sync, so a connection refused before
/// `FULL` verification keeps the close checkpoint off, also as the sole connection beside an empty log.
#[test]
fn a_warm_connection_at_synchronous_off_refused_before_full_keeps_its_empty_log() {
    use rusqlite::config::DbConfig::{
        SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, SQLITE_DBCONFIG_WRITABLE_SCHEMA,
    };

    let parent = fresh("unverified-off");
    for (name, refusal) in [
        ("attachment", "check for attached databases"),
        ("repair", "check the schema repair setting"),
    ] {
        let dir = parent.join(name);
        drop(SqliteStore::create(&dir, clock()).expect("create"));
        let bytes = fs::read(dir.join(FILE_NAME)).expect("read the closed store");
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open");
        connection
            .execute_batch("SELECT clock_mark FROM meta; PRAGMA synchronous = OFF;")
            .expect("read the store, then lower synchronous");
        assert!(
            !connection
                .db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                .expect("read the close checkpoint setting"),
            "{name}: the caller's connection runs the close checkpoint"
        );
        if name == "attachment" {
            connection
                .execute_batch("ATTACH ':memory:' AS aux")
                .expect("attach a database");
        } else {
            connection
                .set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)
                .expect("turn on repair mode");
        }
        assert_held_empty_log(&dir, &bytes, &format!("{name}, before the call"));
        assert_eq!(
            SqliteStore::from_connection(connection, clock()).expect_err(name),
            failed(refusal),
            "{name}"
        );
        assert_held_empty_log(&dir, &bytes, name);
    }
    remove(&parent);
}

/// A peer's commit at `FULL` can reach the log after a refusal samples it and before the refused connection
/// closes last. A connection refused before `FULL` is verified therefore closes with its checkpoint off, and the
/// empty log and its index stay beside the file for the next connection that closes last.
#[test]
fn a_warm_refusal_before_full_is_verified_keeps_the_empty_log_and_index() {
    use rusqlite::config::DbConfig::{
        SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, SQLITE_DBCONFIG_WRITABLE_SCHEMA,
    };

    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-warm-unverified-full",
    );
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let warm = Connection::open(dir.join(FILE_NAME)).expect("open the caller's connection");
    warm.execute_batch("PRAGMA synchronous = OFF; SELECT clock_mark FROM meta;")
        .expect("read the store at synchronous OFF");
    let log = dir.join(format!("{FILE_NAME}-wal"));
    let index = dir.join(format!("{FILE_NAME}-shm"));
    assert_eq!(
        fs::metadata(&log).expect("the read opened the log").len(),
        0
    );
    assert!(
        !warm
            .db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
            .expect("read the close checkpoint setting"),
        "the caller's close checkpoint is on"
    );
    warm.set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)
        .expect("turn on repair mode");
    assert_eq!(
        SqliteStore::from_connection(warm, clock()).expect_err("repair mode"),
        failed("check the schema repair setting")
    );
    assert_eq!(
        fs::metadata(&log).expect("the close keeps the log").len(),
        0,
        "the kept log holds no frame"
    );
    assert!(
        index.try_exists().expect("check for the index"),
        "the close keeps the index"
    );
    drop(SqliteStore::open(&dir, clock()).expect("a connection at FULL opens the store"));
    assert_eq!(
        listing(&dir).len(),
        2,
        "the close at FULL removes the log and its index"
    );
    case.remove();
}

#[test]
fn a_rollback_mode_store_beside_a_log_opens_until_the_log_goes() {
    let parent = fresh("rollback-beside-log");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    Connection::open(base_dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch("PRAGMA journal_mode = DELETE")?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("switch the copy to rollback mode");
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the rollback-mode store");
    assert_eq!(&base[18..20], &[1, 1], "a rollback-mode header");
    let dir = parent.join("store");
    owner_store(&dir, &base);
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("rollback mode"),
        OpenError::JournalMode
    );
    let log = dir.join(format!("{FILE_NAME}-wal"));
    let mut made = vec![7_u8; 4096];
    made[24..28].fill(0x54);
    made[28..32].fill(0x8c);
    fs::write(&log, made).expect("write a log with no valid frame");
    fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).expect("set 0600");
    drop(SqliteStore::open(&dir, clock()).expect("the engine opens the file in the log's mode"));
    assert!(!log.exists(), "the sole connection's close removes the log");
    assert_eq!(
        SqliteStore::open(&dir, clock()).expect_err("rollback mode again"),
        OpenError::JournalMode
    );
    remove(&parent);
}

#[test]
fn a_rollback_mode_store_beside_a_log_whose_header_fails_its_checksum_is_refused_at_each_open() {
    let parent = fresh("rollback-beside-changed-log");
    let base_dir = parent.join("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    Connection::open(base_dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch("PRAGMA journal_mode = DELETE")?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("switch the copy to rollback mode");
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the rollback-mode store");
    assert_eq!(&base[18..20], &[1, 1], "a rollback-mode header");
    let dir = parent.join("store");
    let made = vec![7_u8; 4096];
    store_beside_log(&dir, &base, 0, &made);
    for open in ["the first open", "the second open"] {
        assert_eq!(
            (
                SqliteStore::open(&dir, clock()).map(drop),
                store_and_log(&dir)
            ),
            (
                Err(failed("compare the log with the engine's index")),
                (Some(base.clone()), Some(made.clone()))
            ),
            "{open}: the refusal at the comparison, and the store file and the log keep their bytes"
        );
    }
    remove(&parent);
}

#[test]
fn a_rollback_mode_store_whose_log_the_first_open_emptied_refuses_a_second_call() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-rollback-log-emptied",
    );
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let base_dir = case.store("base");
    drop(SqliteStore::create(&base_dir, clock()).expect("create"));
    Connection::open(base_dir.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch("PRAGMA journal_mode = DELETE")?;
            connection.close().map_err(|(_, error)| error)
        })
        .expect("switch the copy to rollback mode");
    let base = fs::read(base_dir.join(FILE_NAME)).expect("read the rollback-mode store");
    assert_eq!(
        base.get(18..20),
        Some(&[1, 1][..]),
        "a rollback-mode header"
    );
    let dir = case.store("store");
    let mut made = [7_u8; 4096];
    made[24..28].fill(0x54);
    made[28..32].fill(0x8c);
    store_beside_log(&dir, &base, 0, &made);
    let log = dir.join(format!("{FILE_NAME}-wal"));
    let first =
        SqliteStore::open(&dir, clock()).expect("the engine opens the file in the log's mode");
    let emptied = fs::metadata(&log).map(|found| found.len());
    assert_eq!(emptied.ok(), Some(0), "the first open emptied the log");
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    assert_eq!(opened, Err(OpenError::JournalMode), "a second open");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open a connection");
    let adopted = SqliteStore::from_connection(connection, clock()).map(drop);
    assert_eq!(adopted, Err(OpenError::JournalMode), "a second adoption");
    drop(first);
    case.remove();
}

/// The main file's bytes and the log's bytes, each `None` where no file stands at its name, so an absent file
/// and an empty one compare unequal.
fn store_and_log(dir: &Path) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let read = |name: &str| match fs::read(dir.join(name)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read {name}: {error}"),
    };
    (read(FILE_NAME), read(&format!("{FILE_NAME}-wal")))
}

/// A file's state as `store_and_log` reads it, for a message: "absent" or its length in bytes.
fn described(file: Option<&Vec<u8>>) -> String {
    file.map_or_else(
        || "absent".to_owned(),
        |bytes| format!("{} bytes", bytes.len()),
    )
}

/// The page numbers of a log's frames up to the first frame that carries other salts.
fn frame_pages(log: &[u8]) -> Vec<u32> {
    let page = usize::try_from(word(log, 8)).expect("a page size");
    log[32..]
        .chunks_exact(24 + page)
        .take_while(|frame| frame[8..16] == log[16..24])
        .map(|frame| word(frame, 0))
        .collect()
}

/// A store of 200 records closed cleanly, and the log of one commit that rewrote one record's body and that
/// its writer kept at close. The log holds no frame of the first page or of the `meta` table, so an edit of
/// the header, the schema or the `meta` row in the main file stands beside it.
fn store_with_record_log(parent: &Path) -> (Vec<u8>, Vec<u8>) {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let base = marked_store(parent, "base", 200);
    let source = parent.join("record-log-source");
    owner_store(&source, &base);
    let writer = Connection::open(source.join(FILE_NAME)).expect("open a writer");
    writer
        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("keep the log at close");
    let meta_root: u32 = writer
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = 'meta'",
            [],
            |row| row.get(0),
        )
        .expect("read the meta table's root page");
    let changed = writer
        .execute(
            "UPDATE record SET body = CAST(x'01' || zeroblob(299) AS BLOB) WHERE kind = 1 AND key = CAST(100 AS BLOB)",
            [],
        )
        .expect("rewrite one record's body");
    assert_eq!(changed, 1, "one record rewritten");
    drop(writer);
    let log = fs::read(source.join(format!("{FILE_NAME}-wal"))).expect("read the log");
    assert_eq!(commit_frames(&log), 1, "the log holds one commit");
    let pages = frame_pages(&log);
    assert!(
        !pages.is_empty() && !pages.contains(&1) && !pages.contains(&meta_root),
        "the log's frames are record pages: {pages:?}"
    );
    assert_eq!(
        fs::read(source.join(FILE_NAME)).expect("read the store"),
        base,
        "the writer's close left the store file as it was"
    );
    (base, log)
}

/// The store `base` after `sql` ran on a copy that closed cleanly; the copy keeps the store's length.
fn edited(parent: &Path, name: &str, base: &[u8], sql: &str) -> Vec<u8> {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA;

    let dir = parent.join(format!("edit-{name}"));
    owner_store(&dir, base);
    Connection::open(dir.join(FILE_NAME))
        .and_then(|editor| {
            editor.set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)?;
            editor.execute_batch(sql)?;
            editor.close().map_err(|(_, error)| error)
        })
        .expect("edit the copy");
    let bytes = fs::read(dir.join(FILE_NAME)).expect("read the edited copy");
    assert_eq!(bytes.len(), base.len(), "{name}: the edit keeps the length");
    assert_eq!(listing(&dir), store_alone(&bytes), "{name}: closed cleanly");
    bytes
}

/// Runs `call` on the store at `dir` and asserts its refusal, and that the main file and the log hold after
/// the refused handle or connection closed the bytes they held before, and a file absent before stays absent.
/// `before` is read before the caller's connection opens, since a read of the main file through the standard
/// library drops the locks that the process's connection holds on it.
fn assert_refusal_keeps_the_files(
    dir: &Path,
    before: &(Option<Vec<u8>>, Option<Vec<u8>>),
    refusal: Result<SqliteStore, OpenError>,
    expected: &OpenError,
    case: &str,
) {
    assert_eq!(refusal.expect_err(case), *expected, "{case}");
    let after = store_and_log(dir);
    assert!(
        after.0 == before.0,
        "{case}: the main file changed from {} to {}",
        described(before.0.as_ref()),
        described(after.0.as_ref())
    );
    assert!(
        after.1 == before.1,
        "{case}: the log changed from {} to {}",
        described(before.1.as_ref()),
        described(after.1.as_ref())
    );
}

/// `opened` is the expected `open` error; `adopted` is the expected `from_connection` error, and cases that
/// exercise `open` alone use `adopted: None`.
struct FileCase {
    name: &'static str,
    store: Option<Vec<u8>>,
    log_mode: u32,
    store_mode: u32,
    journal: bool,
    opened: OpenError,
    adopted: Option<OpenError>,
}

#[test]
fn every_refusal_of_a_store_beside_a_log_keeps_the_store_file_and_the_log() {
    let parent = fresh("refusals-keep-files");
    let (base, log) = store_with_record_log(&parent);
    let page = usize::from(u16::from_be_bytes([base[16], base[17]]));
    let meta_root = usize::try_from(
        Connection::open(parent.join("base").join(FILE_NAME))
            .and_then(|reader| {
                reader.query_row(
                    "SELECT rootpage FROM sqlite_schema WHERE name = 'meta'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
            })
            .expect("read the meta table's root page"),
    )
    .expect("a page number");
    let mut zeroed_meta = base.clone();
    zeroed_meta[(meta_root - 1) * page..meta_root * page].fill(0);
    let mut write_version_3 = base.clone();
    write_version_3[18] = 3;
    let case = |name, store: Option<&[u8]>, opened, adopted| FileCase {
        name,
        store: store.map(<[u8]>::to_vec),
        log_mode: 0o600,
        store_mode: 0o600,
        journal: false,
        opened,
        adopted,
    };
    let cases = [
        case("absent", None, OpenError::NotRegularFile, None),
        FileCase {
            log_mode: 0o644,
            ..case("log_mode_bits", Some(&base), OpenError::ModeBits, None)
        },
        FileCase {
            log_mode: 0o400,
            ..case("protected_log", Some(&base), failed(OPEN_FILE), None)
        },
        FileCase {
            store_mode: 0o400,
            ..case(
                "read_only_store_file",
                Some(&base),
                failed(OPEN_FILE),
                Some(failed(WRITES)),
            )
        },
        FileCase {
            journal: true,
            ..case(
                "journal",
                Some(&base),
                failed(JOURNAL),
                Some(failed(JOURNAL)),
            )
        },
        case(
            "empty",
            Some(b""),
            OpenError::ApplicationId { found: 0 },
            Some(OpenError::ApplicationId { found: 0 }),
        ),
        case(
            "two_bytes",
            Some(&base[..2]),
            OpenError::Damaged { code: 26 },
            Some(OpenError::Damaged { code: 26 }),
        ),
        case(
            "short_header",
            Some(&base[..10]),
            OpenError::Damaged { code: 26 },
            Some(OpenError::Damaged { code: 26 }),
        ),
        case(
            "cut_first_page",
            Some(&base[..1000]),
            OpenError::Damaged { code: 11 },
            Some(OpenError::Damaged { code: 11 }),
        ),
        case(
            "cut_1",
            Some(&base[..base.len() - 1]),
            OpenError::Damaged { code: 11 },
            Some(OpenError::Damaged { code: 11 }),
        ),
        case(
            "cut_8",
            Some(&base[..base.len() - 8]),
            OpenError::Damaged { code: 11 },
            Some(OpenError::Damaged { code: 11 }),
        ),
        case(
            "application_id",
            Some(&edited(&parent, "app", &base, "PRAGMA application_id = 7")),
            OpenError::ApplicationId { found: 7 },
            Some(OpenError::ApplicationId { found: 7 }),
        ),
        case(
            "no_layout",
            Some(&edited(
                &parent,
                "no-layout",
                &base,
                "PRAGMA user_version = 0",
            )),
            OpenError::NoLayout,
            Some(OpenError::NoLayout),
        ),
        case(
            "newer_layout",
            Some(&edited(&parent, "newer", &base, "PRAGMA user_version = 5")),
            OpenError::NewerLayout { found: 5, known: 4 },
            Some(OpenError::NewerLayout { found: 5, known: 4 }),
        ),
        case(
            "schema",
            Some(&edited(
                &parent,
                "schema",
                &base,
                "UPDATE sqlite_schema SET sql = replace(sql, ' WHERE delivery IS NOT NULL', '')
                 WHERE name = 'record_delivery'",
            )),
            OpenError::Schema,
            Some(OpenError::Schema),
        ),
        case(
            "meta",
            Some(&edited(&parent, "meta", &base, "DELETE FROM meta")),
            OpenError::Meta,
            Some(OpenError::Meta),
        ),
        case(
            "damaged_meta_page",
            Some(&zeroed_meta),
            OpenError::Damaged { code: 11 },
            Some(OpenError::Damaged { code: 11 }),
        ),
        case(
            "write_version_3",
            Some(&write_version_3),
            failed(STORE_WRITES),
            Some(failed(STORE_WRITES)),
        ),
    ];
    for adopt in [false, true] {
        let control = parent.join(format!("control-{adopt}"));
        owner_store(&control, &base);
        place_log(&control, &log);
        let store = adopt_or_open(&control, adopt, lagging()).expect("the store beside its log");
        assert_eq!(store.now().expect("a reading").as_millis(), 777);
        drop(store);
        assert_eq!(
            listing(&control),
            store_alone(&fs::read(control.join(FILE_NAME)).expect("read the store")),
            "adopted: {adopt}: the admitted handle takes back the close checkpoint and removes the log"
        );
    }
    for case in &cases {
        for adopt in [false, true] {
            let Some(expected) = (if adopt {
                case.adopted.as_ref()
            } else {
                Some(&case.opened)
            }) else {
                continue;
            };
            let name = format!("{}, adopted: {adopt}", case.name);
            let dir = parent.join(format!("{}-{adopt}", case.name));
            match &case.store {
                Some(bytes) => owner_store(&dir, bytes),
                None => {
                    fs::create_dir(&dir).expect("make the store directory");
                    set_mode(&dir, 0o700);
                }
            }
            place_log(&dir, &log);
            set_mode(&dir.join(format!("{FILE_NAME}-wal")), case.log_mode);
            if case.store.is_some() {
                set_mode(&dir.join(FILE_NAME), case.store_mode);
            }
            if case.journal {
                let journal = dir.join(format!("{FILE_NAME}-journal"));
                fs::write(&journal, b"").expect("write a journal");
                set_mode(&journal, 0o600);
            }
            let before = store_and_log(&dir);
            // A privileged process may write a 0400 file, so the caller's connection on a write-protected
            // store file asks for read-only access.
            let refusal = if adopt && case.store_mode & 0o200 == 0 {
                let connection = Connection::open_with_flags(
                    dir.join(FILE_NAME),
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .expect("open the caller's read-only connection");
                SqliteStore::from_connection(connection, lagging())
            } else {
                adopt_or_open(&dir, adopt, lagging())
            };
            assert_refusal_keeps_the_files(&dir, &before, refusal, expected, &name);
        }
    }
    remove(&parent);
}

const OPEN_FILE: &str = "open the store file";
const WRITES: &str = "check that the connection writes";
const STORE_WRITES: &str = "check that the store file writes";
const JOURNAL: &str = "refuse a rollback journal beside the store file";

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set a mode");
}

/// Readies the caller's connection for one refusal of `from_connection`.
type Prepare = fn(&mut Connection);

fn run(connection: &Connection, sql: &str) {
    connection.execute_batch(sql).expect("ready the connection");
}

fn deny_page_size(connection: &mut Connection) {
    connection
        .authorizer(Some(|context: AuthContext<'_>| {
            if format!("{:?}", context.action).contains("\"page_size\", pragma_value: None") {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .expect("install the authorizer");
}

#[test]
fn a_connection_refused_before_the_length_check_keeps_a_cut_store_and_its_log() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA;

    let parent = fresh("connection-refusals-keep-files");
    let (base, log) = store_with_record_log(&parent);
    let cases: [(&str, Prepare, OpenError); 13] = [
        (
            "transaction",
            |c| run(c, "BEGIN; SELECT clock_mark FROM meta;"),
            OpenError::InTransaction,
        ),
        (
            "write",
            |c| run(c, "BEGIN IMMEDIATE; UPDATE meta SET clock_mark = 99;"),
            OpenError::InTransaction,
        ),
        (
            "attachment",
            |c| run(c, "ATTACH ':memory:' AS other"),
            failed("check for attached databases"),
        ),
        (
            "exclusive_locking",
            |c| run(c, "PRAGMA locking_mode = EXCLUSIVE"),
            failed("check the main locking mode"),
        ),
        (
            "repair_mode",
            |c| {
                c.set_db_config(SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)
                    .expect("turn on repair mode");
            },
            failed("check the schema repair setting"),
        ),
        (
            "vetoed_synchronous",
            |c| {
                run(c, "PRAGMA synchronous = OFF");
                ignoring(c, "Pragma", "\"synchronous\", pragma_value: Some");
            },
            failed("set synchronous to FULL"),
        ),
        (
            "query_only",
            |c| run(c, "PRAGMA query_only = ON"),
            failed(WRITES),
        ),
        (
            "warm_query_only",
            |c| run(c, "SELECT clock_mark FROM meta; PRAGMA query_only = ON;"),
            failed(WRITES),
        ),
        (
            "vetoed_read_uncommitted",
            |c| {
                run(c, "PRAGMA read_uncommitted = ON");
                ignoring(c, "Pragma", "\"read_uncommitted\", pragma_value: Some");
            },
            failed("turn off uncommitted reads"),
        ),
        (
            "temp_object",
            |c| run(c, "CREATE TEMP TABLE scratch (x)"),
            failed("check the temporary schema"),
        ),
        (
            "vetoed_begin",
            |c| ignoring(c, "Transaction", "Begin"),
            failed("run the checks"),
        ),
        (
            "vetoed_commit",
            |c| ignoring(c, "Transaction", "Unknown"),
            failed("run the checks"),
        ),
        (
            "denied_page_size",
            deny_page_size,
            OpenError::Failed {
                step: "check the store file's length",
                class: ErrorClass::Other,
                code: 23,
            },
        ),
    ];
    for (name, prepare, expected) in cases {
        for cut in [0, 1, 8] {
            let case = format!("{name}, less {cut} bytes");
            let dir = parent.join(format!("{name}-{cut}"));
            store_beside_log(&dir, &base, cut, &log);
            let before = store_and_log(&dir);
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open");
            prepare(&mut connection);
            // The length check refuses a cut store before `COMMIT`.
            let expected = if cut > 0 && name == "vetoed_commit" {
                OpenError::Damaged { code: 11 }
            } else {
                expected.clone()
            };
            assert_refusal_keeps_the_files(
                &dir,
                &before,
                SqliteStore::from_connection(connection, lagging()),
                &expected,
                &case,
            );
        }
    }
    remove(&parent);
}

/// A peer opens the store, commits to the log and closes while `from_connection` runs its checks, so the
/// refused connection is the last one on the store when it closes. The peer's close cannot checkpoint while
/// the caller's connection holds the store, and the refused connection's close runs no checkpoint, so the
/// main file and the peer's log stand as the peer left them: the cut stays and the commit stays in the log.
#[test]
fn a_refused_connection_that_closes_last_keeps_a_peers_commit() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let parent = fresh("peer-commit");
    let base = marked_store(&parent, "base", 200);
    for cut in [1, 8] {
        let dir = parent.join(format!("cut-{cut}"));
        let bytes = &base[..base.len() - cut];
        owner_store(&dir, bytes);
        let path = dir.join(FILE_NAME);
        let log_path = dir.join(format!("{FILE_NAME}-wal"));
        let peer_log = Arc::new(Mutex::new(None::<Vec<u8>>));
        let sink = Arc::clone(&peer_log);
        let peer_path = path.clone();
        let mut connection = Connection::open(&path).expect("open the caller's connection");
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                let text = format!("{:?}", context.action);
                let mut held = sink.lock().expect("lock the peer's log");
                // The length check's read of the page size comes after the first read opened the log.
                if held.is_none() && text.contains("\"page_size\", pragma_value: None") {
                    let peer = Connection::open(&peer_path).expect("open a peer");
                    peer.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("keep the log at the peer's close");
                    peer.execute("UPDATE meta SET clock_mark = 9", [])
                        .expect("commit to the log");
                    drop(peer);
                    // The engine locks the main file and the index, so a read of the log drops no lock.
                    *held = Some(fs::read(&log_path).expect("read the peer's log"));
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        assert_eq!(
            SqliteStore::from_connection(connection, lagging()).expect_err("a cut store"),
            OpenError::Damaged { code: 11 },
            "less {cut} bytes"
        );
        let committed = peer_log
            .lock()
            .expect("lock the peer's log")
            .take()
            .expect("the peer committed during the checks");
        assert_eq!(
            commit_frames(&committed),
            1,
            "the peer's log holds one commit"
        );
        let (store, log) = store_and_log(&dir);
        assert!(
            store.as_deref() == Some(bytes),
            "less {cut} bytes: the main file changed from {} bytes to {}",
            bytes.len(),
            described(store.as_ref())
        );
        assert!(
            log.as_ref() == Some(&committed),
            "less {cut} bytes: the log changed from {} bytes to {}",
            committed.len(),
            described(log.as_ref())
        );
    }
    remove(&parent);
}

/// The caller opens a connection on a 0-byte file, and the name then comes to hold another store beside a log
/// that holds that store's commit. The preflight reads the entry at the name, a whole store, while the engine
/// holds the 0-byte file, whose first read would delete the log by name. `from_connection` refuses the
/// connection before its first read, so the store at the name, its log and the old file stand as they were,
/// and the store opens with the log's commit.
#[test]
fn from_connection_refuses_a_connection_whose_file_no_longer_stands_at_the_name() {
    let parent = fresh("replaced-name");
    let (base, log) = store_with_record_log(&parent);
    let dir = parent.join("store");
    owner_store(&dir, b"");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open the caller's connection");
    let old = parent.join("old.db");
    fs::rename(dir.join(FILE_NAME), &old).expect("move the 0-byte file away");
    fs::write(dir.join(FILE_NAME), &base).expect("write a store at the name");
    set_mode(&dir.join(FILE_NAME), 0o600);
    place_log(&dir, &log);
    let before = listing(&dir);
    assert_eq!(
        SqliteStore::from_connection(connection, clock()).expect_err("a replaced name"),
        failed("check that the store file stands at its name")
    );
    assert_eq!(
        listing(&dir),
        before,
        "the store at the name and its log stand"
    );
    assert_eq!(entry(&old), file(b""), "the old file stands empty");
    drop(SqliteStore::open(&dir, lagging()).expect("the store at the name opens"));
    let changed: Vec<u8> = Connection::open(dir.join(FILE_NAME))
        .and_then(|reader| {
            reader.query_row(
                "SELECT substr(body, 1, 1) FROM record WHERE kind = 1 AND key = CAST(100 AS BLOB)",
                [],
                |row| row.get(0),
            )
        })
        .expect("read the record that the log rewrote");
    assert_eq!(changed, [1], "the log's commit stands");
    remove(&parent);
}

/// The columns the second layout step adds, in their order in the record table.
const COLUMNS_2: [&str; 8] = [
    "operation_task",
    "owner_link_to",
    "result_of",
    "child_of",
    "pending_event_task",
    "wait_task",
    "claimable_from",
    "open_wait_deadline",
];

#[test]
fn the_second_step_adds_eight_nullable_blob_columns_on_a_fresh_store() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-second-step",
    );
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let path = dir.join(FILE_NAME);
    assert_eq!(layout_of(&path), (pinned_schema(), 4, (1, 4, 3, 0)));
    let connection = Connection::open(&path).expect("open a reader");
    let mut statement = connection
        .prepare(
            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('record')
             WHERE cid >= 8 AND cid < 16 ORDER BY cid",
        )
        .expect("prepare");
    let columns: Vec<(String, String, i64, Option<String>, i64)> = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("read the columns");
    let expected: Vec<_> = COLUMNS_2
        .iter()
        .map(|name| ((*name).to_owned(), "BLOB".to_owned(), 0, None, 0))
        .collect();
    assert_eq!(columns, expected, "nullable, with no default and no key");
    drop(statement);
    drop(connection);
    case.remove();
}

/// A store of layout 1 that holds a record is refused by `open` and by `from_connection` after every landed
/// reason, and the refusal leaves the store file and its log as they were and attempts no write. The same store
/// with its record deleted moves to layout 2.
#[test]
fn a_populated_store_of_layout_1_is_refused_and_an_empty_one_moves() {
    use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-populated-older",
    );
    let (dir, newer) = (case.store("store"), case.store("newer_form_level"));
    for at in [&dir, &newer] {
        fs::create_dir(at).expect("make the store directory");
        fs::set_permissions(at, fs::Permissions::from_mode(0o700)).expect("set 0700");
        layout_1(&at.join(FILE_NAME), "UTF-8");
    }
    let path = dir.join(FILE_NAME);
    let writer = Connection::open(&path).expect("open a writer");
    writer
        .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("keep the log at close");
    writer
        .execute_batch("INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, x'aa')")
        .expect("write a record at layout 1");
    drop(writer);
    let before = store_and_log(&dir);
    assert!(
        before.1.as_ref().is_some_and(|log| !log.is_empty()),
        "the record stands in the log"
    );
    let refused = OpenError::PopulatedOlderLayout { found: 1, least: 2 };
    let opened = SqliteStore::open(&dir, clock());
    assert_refusal_keeps_the_files(&dir, &before, opened, &refused, "open");
    let mut connection = Connection::open(&path).expect("open the store");
    let seen = recorder(&mut connection);
    let adopted = SqliteStore::from_connection(connection, clock());
    assert_refusal_keeps_the_files(&dir, &before, adopted, &refused, "from_connection");
    let actions = seen.lock().expect("lock the record").clone();
    assert!(writes(&actions).is_empty(), "{:?}", writes(&actions));
    let begin = last_position(&actions, "Transaction", "Begin");
    let check = position(&actions, "Read", "table_name: \"record\"");
    let rollback = last_position(&actions, "Transaction", "Rollback");
    assert!(
        matches!((begin, check, rollback), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "the first read of the record table stands inside the migration's transaction: {actions:?}"
    );

    Connection::open(&path)
        .expect("open the populated store")
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .expect("empty the log");
    let bytes = fs::read(&path).expect("read the checkpointed store");
    let mut connection = Connection::open(&path).expect("open for adoption");
    let committed = Arc::new(Mutex::new(None));
    let saved = Arc::clone(&committed);
    let wal = dir.join(format!("{FILE_NAME}-wal"));
    let peer_path = path.clone();
    connection
        .trace_v2(
            rusqlite::trace::TraceEventCodes::SQLITE_TRACE_CLOSE,
            Some(move |_: rusqlite::trace::TraceEvent<'_>| {
                assert!(fs::read(&wal).expect("read the empty log").is_empty());
                let peer = Connection::open(&peer_path).expect("open a peer at close");
                peer.execute_batch("UPDATE record SET version = version + 1")
                    .expect("commit at close");
                drop(peer);
                *saved.lock().unwrap() = Some(fs::read(&wal).expect("read the peer's log"));
            }),
        )
        .expect("install the close hook");
    let adopted = SqliteStore::from_connection(connection, clock());
    let frames = committed
        .lock()
        .unwrap()
        .take()
        .expect("peer committed at close");
    assert_eq!(commit_frames(&frames), 1);
    assert_refusal_keeps_the_files(
        &dir,
        &(Some(bytes), Some(frames)),
        adopted,
        &refused,
        "peer commit during close",
    );

    Connection::open(newer.join(FILE_NAME))
        .and_then(|connection| {
            connection.execute_batch(
                "INSERT INTO record (kind, key, version, body) VALUES (3, x'01', 1, x'aa');
                 UPDATE meta SET form_level = 4;",
            )
        })
        .expect("write a record and a newer form level");
    assert_eq!(
        SqliteStore::open(&newer, clock()).expect_err("two reasons"),
        OpenError::NewerFormLevel { found: 4, known: 3 },
        "a landed reason comes first"
    );

    Connection::open(&path)
        .and_then(|connection| connection.execute_batch("DELETE FROM record"))
        .expect("delete the record");
    drop(SqliteStore::open(&dir, clock()).expect("the empty store moves"));
    assert_eq!(layout_of(&path), (pinned_schema(), 4, (1, 4, 3, 0)));
    case.remove();
}

/// A store of layout 1 that holds one record is refused by `open` with its files as they were, for a record of
/// each kind.
#[test]
fn a_store_of_layout_1_with_one_record_of_any_kind_is_refused() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "store-file-populated-kinds",
    );
    let refused = OpenError::PopulatedOlderLayout { found: 1, least: 2 };
    for kind in RecordKind::ALL {
        let dir = case.store(&format!("kind_{}", kind.code()));
        fs::create_dir(&dir).expect("make the store directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
        let path = dir.join(FILE_NAME);
        layout_1(&path, "UTF-8");
        Connection::open(&path)
            .and_then(|connection| {
                connection.execute(
                    "INSERT INTO record (kind, key, version, body) VALUES (?1, x'01', 1, x'aa')",
                    [kind.code()],
                )
            })
            .expect("write a record at layout 1");
        let before = store_and_log(&dir);
        let opened = SqliteStore::open(&dir, clock());
        let name = format!("a store that holds one {kind:?}");
        assert_refusal_keeps_the_files(&dir, &before, opened, &refused, &name);
    }
    case.remove();
}
