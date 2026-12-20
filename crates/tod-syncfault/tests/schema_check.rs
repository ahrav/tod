//! If the rows of `main.sqlite_schema` change between two commits of a record store handle, the handle's
//! next commit quarantines it; if a peer's change leaves those rows as they were, the handle stays usable.
//! Each case commits twice before the change, so one commit has compared the catalog before the change arrives.

use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, OpenFlags, ffi};
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ScopeId, Subject, SubjectId, SubjectKind, Timestamp};
use tod_store_sqlite::{ErrorClass, FILE_NAME, Phase, SqliteStore};

const AT: u64 = 1_700_000_000_000;
const TRIGGER: &str = "CREATE TRIGGER noted AFTER INSERT ON record BEGIN SELECT 1; END";
/// The trailing space changes the catalog row while preserving the index definition's meaning.
const EDIT: &str = "UPDATE sqlite_schema SET sql = sql || ' ' WHERE name = 'record_delivery'";

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn clock() -> tod_store_sqlite::HostClock {
    Arc::new(tod_store_sqlite::system_clock)
}

fn put(draw: u128) -> Transaction {
    Transaction::new().put(subject(draw), Expect::Absent)
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("schema-check-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make the case's directory");
    dir.join("records")
}

fn peer(records: &Path) -> Connection {
    Connection::open(records.join(FILE_NAME)).expect("open the store's file as a peer")
}

fn cookie(connection: &Connection) -> i64 {
    connection
        .query_row("PRAGMA main.schema_version", [], |row| row.get(0))
        .expect("the schema cookie")
}

fn catalog(connection: &Connection) -> Vec<String> {
    let mut statement = connection
        .prepare("SELECT type || ' ' || name || ' ' || ifnull(sql, '') FROM main.sqlite_schema ORDER BY 1")
        .expect("read the catalog");
    let rows = statement.query_map([], |row| row.get(0));
    rows.expect("the catalog's rows")
        .collect::<Result<_, _>>()
        .expect("each row is text")
}

fn held(records: &Path, draw: u128) -> bool {
    let key = subject(draw).key().to_bytes();
    peer(records)
        .query_row(
            "SELECT count(*) FROM main.record WHERE key = ?1",
            [key],
            |row| row.get::<_, i64>(0),
        )
        .expect("count the subject's rows")
        == 1
}

fn store_of(name: &str) -> (PathBuf, SqliteStore) {
    let records = scratch(name);
    let store = SqliteStore::create(&records, clock()).expect("create the record store");
    assert_eq!(store.commit(put(1)), Ok(()), "{name}: the first commit");
    assert_eq!(store.commit(put(2)), Ok(()), "{name}: the second commit");
    (records, store)
}

/// The handle reports `(Phase::Meta, ErrorClass::Other, 0)` when the catalog rows differ.
fn refused(name: &str, records: &Path, store: &SqliteStore) {
    assert_eq!(
        store.commit(put(3)),
        Err(CommitError::Unavailable),
        "{name}: the commit behind the change"
    );
    let fault = store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()));
    assert_eq!(
        fault,
        Some((Phase::Meta, ErrorClass::Other, 0)),
        "{name}: the handle's fault"
    );
    assert!(!held(records, 3), "{name}: the refused put is absent");
    assert_eq!(
        store.commit(put(4)),
        Err(CommitError::Unavailable),
        "{name}: a later commit"
    );
    assert!(
        held(records, 1) && held(records, 2),
        "{name}: the earlier puts stand"
    );
}

fn usable(name: &str, records: &Path, store: &SqliteStore) {
    assert_eq!(
        store.commit(put(3)),
        Ok(()),
        "{name}: the commit behind the change"
    );
    assert!(store.fault().is_none(), "{name}: no fault");
    assert!(held(records, 3), "{name}: the put stands");
}

fn peer_change(name: &str, sql: &str) {
    let (records, store) = store_of(name);
    let other = peer(&records);
    let before = catalog(&other);
    other.execute_batch(sql).expect(sql);
    assert_ne!(
        catalog(&other),
        before,
        "{name}: the catalog's rows changed"
    );
    drop(other);
    refused(name, &records, &store);
}

#[test]
fn a_table_added_by_a_peer_quarantines_the_next_commit() {
    peer_change("table", "CREATE TABLE extra (x)");
}

#[test]
fn an_index_added_by_a_peer_quarantines_the_next_commit() {
    peer_change("index", "CREATE INDEX extra ON record (body)");
}

#[test]
fn a_trigger_added_by_a_peer_quarantines_the_next_commit() {
    peer_change("trigger", TRIGGER);
}

#[test]
fn a_view_added_by_a_peer_quarantines_the_next_commit() {
    peer_change("view", "CREATE VIEW extra AS SELECT 1");
}

#[test]
fn an_index_dropped_by_a_peer_quarantines_the_next_commit() {
    peer_change("drop", "DROP INDEX record_delivery");
}

/// Direct catalog edits under `writable_schema` preserve the schema cookie.
#[test]
fn a_stored_text_edited_by_a_peer_at_the_same_cookie_quarantines_the_next_commit() {
    let name = "edit";
    let (records, store) = store_of(name);
    let other = peer(&records);
    let (before, rows) = (cookie(&other), catalog(&other));
    other
        .execute_batch(&format!("PRAGMA writable_schema = ON; {EDIT}"))
        .expect("edit the stored text");
    assert_ne!(catalog(&other), rows, "{name}: the catalog's rows changed");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    drop(other);
    refused(name, &records, &store);
}

/// Resetting the schema cookie models wraparound: a changed schema can have the same cookie as before.
#[test]
fn a_trigger_added_by_a_peer_that_sets_the_cookie_back_quarantines_the_next_commit() {
    let name = "cookie-back";
    let (records, store) = store_of(name);
    let other = peer(&records);
    let before = cookie(&other);
    other.execute_batch(TRIGGER).expect("add the trigger");
    assert_ne!(
        cookie(&other),
        before,
        "{name}: the trigger moved the cookie"
    );
    other
        .execute_batch(&format!("PRAGMA main.schema_version = {before}"))
        .expect("set the cookie back");
    assert_eq!(
        cookie(&other),
        before,
        "{name}: the cookie reads its earlier value"
    );
    drop(other);
    refused(name, &records, &store);
}

fn attached(records: &Path) -> Connection {
    let other = peer(records);
    let side = records.with_file_name("side.db");
    let side = side.to_str().expect("a path of text");
    other
        .execute("ATTACH DATABASE ?1 AS side", [side])
        .expect("attach a second file");
    other
}

#[test]
fn a_trigger_added_by_a_peer_in_one_transaction_with_an_attached_database_quarantines_the_next_commit()
 {
    let name = "attached";
    let (records, store) = store_of(name);
    let other = attached(&records);
    other
        .execute_batch(&format!(
            "BEGIN; CREATE TABLE side.extra (x); {TRIGGER}; COMMIT"
        ))
        .expect("change both schemas");
    drop(other);
    refused(name, &records, &store);
}

#[test]
fn a_table_added_to_a_peers_attached_database_leaves_the_handle_usable() {
    let name = "attached-alone";
    let (records, store) = store_of(name);
    let other = attached(&records);
    other
        .execute_batch("CREATE TABLE side.extra (x)")
        .expect("change the attached schema");
    drop(other);
    usable(name, &records, &store);
}

#[test]
fn a_read_between_a_peers_trigger_and_the_commit_leaves_the_commit_quarantined() {
    let name = "read-between";
    let (records, store) = store_of(name);
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    let read = store.get(&subject(1).key()).expect("the read answers");
    assert_eq!(
        read.map(|held| held.version()),
        Some(1),
        "{name}: the handle reads"
    );
    refused(name, &records, &store);
}

#[test]
fn a_vacuum_by_a_peer_leaves_the_handle_usable() {
    let name = "vacuum";
    let (records, store) = store_of(name);
    let other = peer(&records);
    let (before, rows) = (cookie(&other), catalog(&other));
    other.execute_batch("VACUUM").expect("vacuum");
    assert_ne!(
        cookie(&other),
        before,
        "{name}: the vacuum moved the cookie"
    );
    assert_eq!(catalog(&other), rows, "{name}: the catalog's rows stand");
    drop(other);
    usable(name, &records, &store);
}

#[test]
fn a_table_added_and_dropped_by_a_peer_leaves_the_handle_usable() {
    let name = "add-drop";
    let (records, store) = store_of(name);
    let other = peer(&records);
    let (before, rows) = (cookie(&other), catalog(&other));
    other
        .execute_batch("CREATE TABLE extra (x); DROP TABLE extra")
        .expect("add and drop a table");
    assert_ne!(cookie(&other), before, "{name}: the cookie moved");
    assert_eq!(catalog(&other), rows, "{name}: the catalog's rows stand");
    drop(other);
    usable(name, &records, &store);
}

fn connection_of(name: &str) -> (PathBuf, Connection) {
    let records = scratch(name);
    drop(SqliteStore::create(&records, clock()).expect("create the record store"));
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let file = records.join(FILE_NAME);
    let connection = Connection::open_with_flags(file, flags).expect("open the store's file");
    (records, connection)
}

fn adopt(name: &str, connection: Connection) -> SqliteStore {
    let store = SqliteStore::from_connection(connection, clock()).expect("adopt the connection");
    assert_eq!(store.commit(put(1)), Ok(()), "{name}: the first commit");
    assert_eq!(store.commit(put(2)), Ok(()), "{name}: the second commit");
    store
}

fn through_the_handles_connection(name: &str, sql: &str) {
    let (records, connection) = connection_of(name);
    // SAFETY: the alias and the store run on this thread alone, the alias runs no statement while a call
    // of the store runs, and it is dropped while the store keeps the connection open.
    let alias = unsafe { Connection::from_handle(connection.handle()) }.expect("a second handle");
    let store = adopt(name, connection);
    let before = catalog(&alias);
    alias.execute_batch(sql).expect(sql);
    assert_ne!(
        catalog(&alias),
        before,
        "{name}: the catalog's rows changed"
    );
    drop(alias);
    refused(name, &records, &store);
}

#[test]
fn a_trigger_added_through_the_handles_own_connection_quarantines_the_next_commit() {
    through_the_handles_connection("own-trigger", TRIGGER);
}

#[test]
fn a_stored_text_edited_through_the_handles_own_connection_quarantines_the_next_commit() {
    let edit = format!("PRAGMA writable_schema = ON; {EDIT}; PRAGMA writable_schema = OFF");
    through_the_handles_connection("own-edit", &edit);
}

struct Raw(*mut ffi::sqlite3);

// SAFETY: the pointer is read inside the trace callback alone, which the engine calls on the thread that
// runs the store's statement.
unsafe impl Send for Raw {}

/// The engine's profile event for `BEGIN IMMEDIATE` arrives with the commit's write transaction open and
/// its first read still ahead.
#[test]
fn a_trigger_added_inside_the_commits_own_transaction_quarantines_that_commit() {
    let name = "inside";
    let (records, mut connection) = connection_of(name);
    let (armed, ran) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    // SAFETY: the connection outlives the callback, since the store that adopts it keeps it open to the
    // end of the case.
    let raw = Raw(unsafe { connection.handle() });
    let (arm, done) = (Arc::clone(&armed), Arc::clone(&ran));
    let inside = move |event: TraceEvent<'_>| {
        let raw = &raw;
        let TraceEvent::Profile(statement, _) = event else {
            return;
        };
        if statement.sql() != "BEGIN IMMEDIATE" || !arm.swap(false, Ordering::SeqCst) {
            return;
        }
        let sql = CString::new(TRIGGER).expect("a statement without a zero byte");
        // SAFETY: The engine invokes the profile callback on the connection's thread as `BEGIN IMMEDIATE`
        // finishes. `sql` supplies a live, NUL-terminated string.
        let code = unsafe {
            ffi::sqlite3_exec(raw.0, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut())
        };
        done.store(code == ffi::SQLITE_OK, Ordering::SeqCst);
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(inside))
        .expect("install the trace");
    let store = adopt(name, connection);
    armed.store(true, Ordering::SeqCst);
    refused(name, &records, &store);
    assert!(
        ran.load(Ordering::SeqCst),
        "{name}: the trigger was added inside the transaction"
    );
    let rows = catalog(&peer(&records));
    assert!(
        !rows.iter().any(|row| row.contains("noted")),
        "{name}: the rollback took the trigger"
    );
}

const PEER_FILE: &str = "SCHEMA_CHECK_PEER_FILE";
const PEER_SQL: &str = "SCHEMA_CHECK_PEER_SQL";
const PEER: &str =
    "the_statements_named_by_the_environment_run_on_the_file_named_by_the_environment";

/// `second_process` runs this case alone in a child process of the test binary.
#[test]
fn the_statements_named_by_the_environment_run_on_the_file_named_by_the_environment() {
    let (Ok(file), Ok(sql)) = (std::env::var(PEER_FILE), std::env::var(PEER_SQL)) else {
        return;
    };
    let connection = Connection::open(file).expect("open the store's file");
    connection.execute_batch(&sql).expect("run the statements");
}

fn second_process(records: &Path, sql: &str) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let done = Command::new(exe)
        .args(["--exact", PEER, "--nocapture"])
        .env(PEER_FILE, records.join(FILE_NAME))
        .env(PEER_SQL, sql)
        .output()
        .expect("start the second process");
    let printed = String::from_utf8_lossy(&done.stdout);
    assert!(
        done.status.success() && printed.contains("1 passed"),
        "the second process: {printed}"
    );
}

#[test]
fn a_trigger_added_by_a_second_process_quarantines_the_next_commit() {
    let name = "process-trigger";
    let (records, store) = store_of(name);
    second_process(&records, TRIGGER);
    refused(name, &records, &store);
}

#[test]
fn a_stored_text_edited_by_a_second_process_at_the_same_cookie_quarantines_the_next_commit() {
    let name = "process-edit";
    let (records, store) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(&records, &format!("PRAGMA writable_schema = ON; {EDIT}"));
    assert_eq!(cookie(&peer(&records)), before, "{name}: the cookie stands");
    refused(name, &records, &store);
}

#[test]
fn a_trigger_added_by_a_second_process_that_sets_the_cookie_back_quarantines_the_next_commit() {
    let name = "process-cookie-back";
    let (records, store) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(
        &records,
        &format!("{TRIGGER}; PRAGMA main.schema_version = {before}"),
    );
    assert_eq!(
        cookie(&peer(&records)),
        before,
        "{name}: the cookie reads its earlier value"
    );
    refused(name, &records, &store);
}

#[test]
fn a_vacuum_by_a_second_process_leaves_the_handle_usable() {
    let name = "process-vacuum";
    let (records, store) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(&records, "VACUUM");
    assert_ne!(
        cookie(&peer(&records)),
        before,
        "{name}: the vacuum moved the cookie"
    );
    usable(name, &records, &store);
}

const TRUNCATE: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";

#[test]
fn a_trigger_added_by_a_peer_that_then_truncates_the_log_quarantines_the_next_commit() {
    let name = "truncate-trigger";
    let (records, store) = store_of(name);
    let other = peer(&records);
    other
        .execute_batch(&format!("{TRIGGER}; {TRUNCATE}"))
        .expect("add the trigger");
    drop(other);
    let log = records.join(format!("{FILE_NAME}-wal"));
    assert_eq!(
        fs::metadata(log).expect("the log").len(),
        0,
        "{name}: the log is empty"
    );
    refused(name, &records, &store);
}

#[test]
fn a_stored_text_edited_by_a_peer_that_then_truncates_the_log_quarantines_the_next_commit() {
    let name = "truncate-edit";
    let (records, store) = store_of(name);
    let other = peer(&records);
    let before = cookie(&other);
    other
        .execute_batch(&format!("PRAGMA writable_schema = ON; {EDIT}; {TRUNCATE}"))
        .expect("edit the stored text");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    drop(other);
    refused(name, &records, &store);
}

#[test]
fn a_truncating_checkpoint_by_a_peer_leaves_the_handle_usable() {
    let name = "truncate-alone";
    let (records, store) = store_of(name);
    peer(&records)
        .execute_batch(TRUNCATE)
        .expect("truncate the log");
    usable(name, &records, &store);
}

#[test]
fn a_trigger_added_by_a_peer_behind_a_refused_commit_quarantines_the_next_commit() {
    let name = "behind-a-conflict";
    let (records, store) = store_of(name);
    let conflict = store.commit(put(1));
    assert_eq!(
        conflict,
        Err(CommitError::Conflict(subject(1).key())),
        "{name}: the put of a held key"
    );
    assert!(
        store.fault().is_none(),
        "{name}: a conflict leaves no fault"
    );
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(name, &records, &store);
}

#[test]
fn a_trigger_added_by_a_peer_quarantines_the_next_commit_of_each_of_two_handles() {
    let name = "two-handles";
    let (records, first) = store_of(name);
    let second = SqliteStore::open(&records, clock()).expect("open a second handle");
    assert_eq!(
        second.commit(put(5)),
        Ok(()),
        "{name}: the second handle commits"
    );
    assert_eq!(
        first.commit(put(6)),
        Ok(()),
        "{name}: the first handle commits behind it"
    );
    assert_eq!(
        second.commit(put(7)),
        Ok(()),
        "{name}: the second handle commits again"
    );
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(name, &records, &first);
    assert_eq!(
        second.commit(put(8)),
        Err(CommitError::Unavailable),
        "{name}: the second handle"
    );
    let fault = second
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()));
    assert_eq!(
        fault,
        Some((Phase::Meta, ErrorClass::Other, 0)),
        "{name}: the second handle's fault"
    );
    assert!(
        !held(&records, 8),
        "{name}: the second handle's put is absent"
    );
}

/// If `added.load` returns `true`, the peer has already committed the trigger, so the following
/// `store.commit` must return `Err(CommitError::Unavailable)`.
#[test]
fn no_commit_that_starts_behind_a_peers_trigger_answers_ok_in_60_races() {
    let name = "race";
    for round in 0..60_u128 {
        let (records, store) = store_of(name);
        let second = SqliteStore::open(&records, clock()).expect("open a second handle");
        let added = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let other = peer(&records);
                other
                    .busy_timeout(Duration::from_secs(30))
                    .expect("set the peer's timeout");
                for nth in 0..round % 5 {
                    // If `second.commit` times out waiting for the write lock, `second.fault()` remains `None`.
                    loop {
                        let answer = second.commit(put(1_000_000 + nth));
                        if answer == Ok(()) {
                            break;
                        }
                        assert_eq!(
                            answer,
                            Err(CommitError::Unavailable),
                            "{name} {round}: a wait"
                        );
                        assert!(
                            second.fault().is_none(),
                            "{name} {round}: the second handle's fault"
                        );
                    }
                }
                other.execute_batch(TRIGGER).expect("add the trigger");
                added.store(true, Ordering::SeqCst);
            });
            for draw in 10_u128..20_000 {
                let behind = added.load(Ordering::SeqCst);
                let answer = store.commit(put(draw));
                if answer == Ok(()) {
                    assert!(
                        !behind,
                        "{name} {round}: draw {draw} committed behind the trigger"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                assert_eq!(
                    answer,
                    Err(CommitError::Unavailable),
                    "{name} {round}: draw {draw}"
                );
                if store.fault().is_some() {
                    break;
                }
            }
        });
        let fault = store
            .fault()
            .map(|fault| (fault.phase(), fault.class(), fault.code()));
        assert_eq!(
            fault,
            Some((Phase::Meta, ErrorClass::Other, 0)),
            "{name} {round}: the fault"
        );
        let later = second.commit(put(2_000_000));
        assert_eq!(
            later,
            Err(CommitError::Unavailable),
            "{name} {round}: the second handle"
        );
    }
}
