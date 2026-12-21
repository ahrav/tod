//! If the rows of `main.sqlite_schema` change between two commits of a record store handle, the handle's
//! next commit quarantines it; if a peer's change leaves those rows as they were, the handle stays usable.
//! Each case commits twice before the change, so one commit has compared the catalog before the change arrives.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};
use std::time::Duration;

use rusqlite::auto_extension::register_auto_extension;
use rusqlite::hooks::Wal;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, OpenFlags, ffi};
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ScopeId, Subject, SubjectId, SubjectKind, Timestamp};
use tod_store_sqlite::{ErrorClass, FILE_NAME, Phase, SqliteStore};

const AT: u64 = 1_700_000_000_000;
const TRIGGER: &str = "CREATE TRIGGER noted AFTER INSERT ON record BEGIN SELECT 1; END";
/// The trailing space changes the catalog row while preserving the index definition's meaning.
const EDIT: &str = "UPDATE sqlite_schema SET sql = sql || ' ' WHERE name = 'record_delivery'";
const SCHEMA: &str =
    "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";
const STATEMENT: c_uint = ffi::SQLITE_TRACE_STMT;
const ROWS: &str = "SCHEMA_CHECK_ROWS";

thread_local! {
    static COMPARED: Cell<u32> = const { Cell::new(0) };
}

fn compared(sql: &[u8]) {
    if sql == SCHEMA.as_bytes() {
        COMPARED.set(COMPARED.get() + 1);
    }
}

unsafe extern "C" fn count(
    kind: c_uint,
    _: *mut c_void,
    _: *mut c_void,
    text: *mut c_void,
) -> c_int {
    if kind == STATEMENT && !text.is_null() {
        // SAFETY: SQLite passes a statement event's SQL as a NUL-terminated string that stays valid during
        // the callback.
        compared(unsafe { CStr::from_ptr(text.cast::<c_char>()) }.to_bytes());
    }
    0
}

unsafe extern "C" fn watch(
    db: *mut ffi::sqlite3,
    _: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite supplies the connection it is opening, and `count` dereferences only `text`.
    unsafe { ffi::sqlite3_trace_v2(db, STATEMENT, Some(count), ptr::null_mut()) }
}

fn watched() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: `watch` only installs a trace callback on the connection SQLite supplies.
        unsafe { register_auto_extension(watch) }.expect("register the statement counter");
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Every,
    Versions,
}

fn form() -> Form {
    static FORM: OnceLock<Form> = OnceLock::new();
    *FORM.get_or_init(|| {
        watched();
        let records = scratch(&format!("form-{}", std::process::id()));
        let store = SqliteStore::create(&records, clock()).expect("create the record store");
        let mut counts = [0; 3];
        for (count, draw) in counts.iter_mut().zip(1..) {
            let before = COMPARED.get();
            assert_eq!(store.commit(put(draw)), Ok(()), "the form's commit {draw}");
            *count = COMPARED.get() - before;
        }
        drop(store);
        let _ = fs::remove_dir_all(records.parent().expect("the case's directory"));
        match counts {
            [1, 1, 1] => Form::Every,
            [1, 0, 0] => Form::Versions,
            other => panic!("the comparisons of three commits: {other:?}"),
        }
    })
}

struct Row {
    name: String,
    commits: Vec<(&'static str, u32)>,
    note: String,
}

impl Row {
    fn new(name: &str) -> Self {
        form();
        Self {
            name: name.to_owned(),
            commits: Vec::new(),
            note: String::new(),
        }
    }

    fn commit(&mut self, store: &SqliteStore, transaction: Transaction) -> Result<(), CommitError> {
        let before = COMPARED.get();
        let answer = store.commit(transaction);
        let word = match &answer {
            Ok(()) => "ok",
            Err(CommitError::Conflict(_)) => "conflict",
            Err(CommitError::Unavailable) => "unavailable",
            Err(_) => "other",
        };
        self.commits.push((word, COMPARED.get() - before));
        answer
    }

    fn counts(&self) -> Vec<u32> {
        self.commits.iter().map(|(_, count)| *count).collect()
    }

    fn comparing(&self) -> Vec<usize> {
        let counts = self.commits.iter().zip(1..);
        counts
            .filter_map(|((_, count), at)| (*count != 0).then_some(at))
            .collect()
    }

    fn expect(&self, every: &[u32], versions: &[u32]) {
        let expected = match form() {
            Form::Every => every,
            Form::Versions => versions,
        };
        let name = &self.name;
        assert_eq!(
            self.counts(),
            expected,
            "{name}: the comparisons of each commit"
        );
    }

    fn line(&self) -> String {
        let mut runs: Vec<((&str, u32), usize)> = Vec::new();
        for commit in &self.commits {
            match runs.last_mut() {
                Some((last, times)) if last == commit => *times += 1,
                _ => runs.push((*commit, 1)),
            }
        }
        let commits: Vec<String> = runs
            .iter()
            .map(|((word, count), times)| match times {
                1 => format!("{word}:{count}"),
                _ => format!("{word}:{count}*{times}"),
            })
            .collect();
        let verdict = if std::thread::panicking() {
            "FAIL"
        } else {
            "pass"
        };
        let (name, form, note) = (&self.name, form(), &self.note);
        let commits = commits.join(" ");
        format!("{name}\t{form:?}\t{verdict}\t{commits}\t{note}\n")
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        let Ok(rows) = std::env::var(ROWS) else {
            return;
        };
        let file = fs::OpenOptions::new().create(true).append(true).open(rows);
        let written = file.and_then(|mut file| file.write_all(self.line().as_bytes()));
        if let Err(error) = written {
            eprintln!("{}: the row's line: {error}", self.name);
        }
    }
}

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

fn store_of(name: &str) -> (PathBuf, SqliteStore, Row) {
    let mut row = Row::new(name);
    let records = scratch(name);
    let store = SqliteStore::create(&records, clock()).expect("create the record store");
    assert_eq!(
        row.commit(&store, put(1)),
        Ok(()),
        "{name}: the first commit"
    );
    assert_eq!(
        row.commit(&store, put(2)),
        Ok(()),
        "{name}: the second commit"
    );
    (records, store, row)
}

/// The handle reports `(Phase::Meta, ErrorClass::Other, 0)` when the catalog rows differ.
fn refused(row: &mut Row, records: &Path, store: &SqliteStore) {
    let name = row.name.clone();
    assert_eq!(
        row.commit(store, put(3)),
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
        row.commit(store, put(4)),
        Err(CommitError::Unavailable),
        "{name}: a later commit"
    );
    assert!(
        held(records, 1) && held(records, 2),
        "{name}: the earlier puts stand"
    );
}

fn stopped(mut row: Row, records: &Path, store: &SqliteStore) {
    refused(&mut row, records, store);
    row.expect(&[1, 1, 1, 0], &[1, 0, 1, 0]);
}

fn usable(mut row: Row, records: &Path, store: &SqliteStore, versions: u32) {
    let name = row.name.clone();
    assert_eq!(
        row.commit(store, put(3)),
        Ok(()),
        "{name}: the commit behind the change"
    );
    assert!(store.fault().is_none(), "{name}: no fault");
    assert!(held(records, 3), "{name}: the put stands");
    row.expect(&[1, 1, 1], &[1, 0, versions]);
}

fn peer_change(name: &str, sql: &str) {
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let before = catalog(&other);
    other.execute_batch(sql).expect(sql);
    assert_ne!(
        catalog(&other),
        before,
        "{name}: the catalog's rows changed"
    );
    drop(other);
    stopped(row, &records, &store);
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
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let (before, rows) = (cookie(&other), catalog(&other));
    other
        .execute_batch(&format!("PRAGMA writable_schema = ON; {EDIT}"))
        .expect("edit the stored text");
    assert_ne!(catalog(&other), rows, "{name}: the catalog's rows changed");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    drop(other);
    stopped(row, &records, &store);
}

/// Resetting the schema cookie models wraparound: a changed schema can have the same cookie as before.
#[test]
fn a_trigger_added_by_a_peer_that_sets_the_cookie_back_quarantines_the_next_commit() {
    let name = "cookie-back";
    let (records, store, row) = store_of(name);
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
    stopped(row, &records, &store);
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
    let (records, store, row) = store_of(name);
    let other = attached(&records);
    other
        .execute_batch(&format!(
            "BEGIN; CREATE TABLE side.extra (x); {TRIGGER}; COMMIT"
        ))
        .expect("change both schemas");
    drop(other);
    stopped(row, &records, &store);
}

#[test]
fn a_table_added_to_a_peers_attached_database_leaves_the_handle_usable() {
    let name = "attached-alone";
    let (records, store, row) = store_of(name);
    let other = attached(&records);
    other
        .execute_batch("CREATE TABLE side.extra (x)")
        .expect("change the attached schema");
    drop(other);
    usable(row, &records, &store, 0);
}

#[test]
fn a_read_between_a_peers_trigger_and_the_commit_leaves_the_commit_quarantined() {
    let name = "read-between";
    let (records, store, row) = store_of(name);
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    let read = store.get(&subject(1).key()).expect("the read answers");
    assert_eq!(
        read.map(|held| held.version()),
        Some(1),
        "{name}: the handle reads"
    );
    stopped(row, &records, &store);
}

#[test]
fn a_vacuum_by_a_peer_leaves_the_handle_usable() {
    let name = "vacuum";
    let (records, store, row) = store_of(name);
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
    usable(row, &records, &store, 1);
}

#[test]
fn a_table_added_and_dropped_by_a_peer_leaves_the_handle_usable() {
    let name = "add-drop";
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let (before, rows) = (cookie(&other), catalog(&other));
    other
        .execute_batch("CREATE TABLE extra (x); DROP TABLE extra")
        .expect("add and drop a table");
    assert_ne!(cookie(&other), before, "{name}: the cookie moved");
    assert_eq!(catalog(&other), rows, "{name}: the catalog's rows stand");
    drop(other);
    usable(row, &records, &store, 1);
}

fn connection_of(name: &str) -> (PathBuf, Connection) {
    watched();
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

fn adopt(name: &str, connection: Connection) -> (SqliteStore, Row) {
    let mut row = Row::new(name);
    let store = SqliteStore::from_connection(connection, clock()).expect("adopt the connection");
    assert_eq!(
        row.commit(&store, put(1)),
        Ok(()),
        "{name}: the first commit"
    );
    assert_eq!(
        row.commit(&store, put(2)),
        Ok(()),
        "{name}: the second commit"
    );
    (store, row)
}

fn versions(connection: &Connection) -> [i64; 2] {
    ["PRAGMA main.data_version", "PRAGMA main.schema_version"]
        .map(|sql| connection.query_row(sql, [], |row| row.get(0)).expect(sql))
}

fn through_the_handles_connection(name: &str, sql: &str) {
    let (records, connection) = connection_of(name);
    // SAFETY: the alias and the store run on this thread alone, the alias runs no statement while a call
    // of the store runs, and it is dropped while the store keeps the connection open.
    let alias = unsafe { Connection::from_handle(connection.handle()) }.expect("a second handle");
    let (store, row) = adopt(name, connection);
    let before = (catalog(&alias), versions(&alias));
    alias.execute_batch(sql).expect(sql);
    assert_ne!(
        catalog(&alias),
        before.0,
        "{name}: the catalog's rows changed"
    );
    let [data, schema] = versions(&alias);
    assert_eq!(data, before.1[0], "{name}: the data version stands");
    assert_ne!(schema, before.1[1], "{name}: the schema version moved");
    drop(alias);
    stopped(row, &records, &store);
}

#[test]
fn a_trigger_added_through_the_handles_own_connection_quarantines_the_next_commit() {
    through_the_handles_connection("own-trigger", TRIGGER);
}

/// `sql` changes the catalog through the handle's own connection while preserving both the data version and the
/// schema version. `COOKIE` denotes the pre-change schema version. When `ahead` is true, a peer write triggers
/// a catalog comparison on the third commit, immediately before `sql` runs.
fn through_the_handles_connection_at_the_same_versions(name: &str, sql: &str, ahead: bool) {
    let (records, connection) = connection_of(name);
    // SAFETY: `alias` and `store` use the connection serially on the same thread. `store` keeps the connection
    // open until after `drop(alias)`.
    let alias = unsafe { Connection::from_handle(connection.handle()) }.expect("a second handle");
    let (store, mut row) = adopt(name, connection);
    if ahead {
        let [data, _] = versions(&alias);
        let write = "UPDATE meta SET clock_mark = clock_mark + 1 WHERE id = 1";
        peer(&records).execute_batch(write).expect(write);
        assert_eq!(
            row.commit(&store, put(5)),
            Ok(()),
            "{name}: the third commit"
        );
        assert_ne!(versions(&alias)[0], data, "{name}: the data version moved");
    }
    let before = (catalog(&alias), versions(&alias));
    let sql = sql.replace("COOKIE", &before.1[1].to_string());
    alias.execute_batch(&sql).expect(&sql);
    assert_ne!(
        catalog(&alias),
        before.0,
        "{name}: the catalog's rows changed"
    );
    assert_eq!(versions(&alias), before.1, "{name}: both versions stand");
    drop(alias);
    if form() == Form::Every {
        refused(&mut row, &records, &store);
        row.note = "passed=0".to_owned();
        let every: &[u32] = if ahead {
            &[1, 1, 1, 1, 0]
        } else {
            &[1, 1, 1, 0]
        };
        return assert_eq!(
            row.counts(),
            every,
            "{name}: the comparisons of each commit"
        );
    }
    let mut passed = 0_u32;
    while row.commit(&store, put(10 + u128::from(passed))) == Ok(()) {
        passed += 1;
        assert!(passed < 3_000, "{name}: a comparison within 3,000 commits");
    }
    row.note = format!("passed={passed}");
    let fault = store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()));
    assert_eq!(
        fault,
        Some((Phase::Meta, ErrorClass::Other, 0)),
        "{name}: the handle's fault"
    );
    let last = row.commits.len();
    let comparing = if ahead {
        vec![1, 3, last]
    } else {
        vec![1, last]
    };
    assert_eq!(
        row.comparing(),
        comparing,
        "{name}: the commits that compared"
    );
    assert_eq!(
        passed,
        1_022 + u32::from(ahead),
        "{name}: the commits that passed over the changed catalog"
    );
}

#[test]
fn a_stored_text_edited_through_the_handles_own_connection_is_refused_by_the_next_comparison() {
    let edit = format!("PRAGMA writable_schema = ON; {EDIT}; PRAGMA writable_schema = OFF");
    through_the_handles_connection_at_the_same_versions("own-edit", &edit, false);
}

#[test]
fn a_stored_text_edited_through_the_handles_own_connection_behind_a_comparison_is_refused_by_the_next()
 {
    let edit = format!("PRAGMA writable_schema = ON; {EDIT}; PRAGMA writable_schema = OFF");
    through_the_handles_connection_at_the_same_versions("own-edit-ahead", &edit, true);
}

#[test]
fn a_trigger_added_through_the_handles_own_connection_that_sets_the_cookie_back_is_refused_by_the_next_comparison()
 {
    let sql = format!("{TRIGGER}; PRAGMA main.schema_version = COOKIE");
    through_the_handles_connection_at_the_same_versions("own-cookie-back", &sql, false);
}

struct Raw(*mut ffi::sqlite3);

// SAFETY: the pointer is read inside the trace callback alone, which the engine calls on the thread that
// runs the store's statement.
unsafe impl Send for Raw {}

/// The engine's profile event for `BEGIN IMMEDIATE` arrives with the commit's write transaction open and
/// its first read still ahead.
fn changed_inside(
    name: &str,
    change: &'static str,
) -> (PathBuf, SqliteStore, Row, Arc<AtomicBool>) {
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
        let statement = match event {
            TraceEvent::Stmt(_, sql) => return compared(sql.as_bytes()),
            TraceEvent::Profile(statement, _) => statement,
            _ => return,
        };
        if statement.sql() != "BEGIN IMMEDIATE" || !arm.swap(false, Ordering::SeqCst) {
            return;
        }
        let sql = CString::new(change).expect("a statement without a zero byte");
        // SAFETY: The engine invokes the profile callback on the connection's thread as `BEGIN IMMEDIATE`
        // finishes. `sql` supplies a live, NUL-terminated string.
        let code = unsafe {
            ffi::sqlite3_exec(raw.0, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut())
        };
        done.store(code == ffi::SQLITE_OK, Ordering::SeqCst);
    };
    let events = TraceEventCodes::SQLITE_TRACE_PROFILE | TraceEventCodes::SQLITE_TRACE_STMT;
    connection
        .trace_v2(events, Some(inside))
        .expect("install the trace");
    let (store, row) = adopt(name, connection);
    armed.store(true, Ordering::SeqCst);
    (records, store, row, ran)
}

#[test]
fn a_trigger_added_inside_the_commits_own_transaction_quarantines_that_commit() {
    let name = "inside";
    let (records, store, row, ran) = changed_inside(name, TRIGGER);
    stopped(row, &records, &store);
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

const EDIT_INSIDE: &str = "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = sql || ' ' \
                           WHERE name = 'record_delivery'; PRAGMA writable_schema = OFF";

#[test]
fn a_stored_text_edited_inside_the_commits_own_transaction_is_refused_by_the_next_comparison() {
    let name = "own-edit-inside";
    let (records, store, mut row, ran) = changed_inside(name, EDIT_INSIDE);
    let before = catalog(&peer(&records));
    if form() == Form::Every {
        stopped(row, &records, &store);
        assert!(ran.load(Ordering::SeqCst), "{name}: the edit ran");
        let rows = catalog(&peer(&records));
        return assert_eq!(rows, before, "{name}: the rollback took the edit");
    }
    let mut passed = 0_u32;
    while row.commit(&store, put(10 + u128::from(passed))) == Ok(()) {
        if passed == 0 {
            assert!(ran.load(Ordering::SeqCst), "{name}: the edit ran");
            let rows = catalog(&peer(&records));
            assert_ne!(rows, before, "{name}: the commit carried the edit");
        }
        passed += 1;
        assert!(passed < 3_000, "{name}: a comparison within 3,000 commits");
    }
    row.note = format!("passed={passed}");
    let fault = store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()));
    assert_eq!(
        fault,
        Some((Phase::Meta, ErrorClass::Other, 0)),
        "{name}: the handle's fault"
    );
    assert_eq!(
        row.comparing(),
        [1, 1_025],
        "{name}: the commits that compared"
    );
    assert_eq!(passed, 1_022, "{name}: the commits behind the edit's start");
}

const PEER_FILE: &str = "SCHEMA_CHECK_PEER_FILE";
const PEER_SQL: &str = "SCHEMA_CHECK_PEER_SQL";
const PEER_END: &str = "SCHEMA_CHECK_PEER_END";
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
    if std::env::var_os(PEER_END).is_some() {
        std::process::exit(3);
    }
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
    let (records, store, row) = store_of(name);
    second_process(&records, TRIGGER);
    stopped(row, &records, &store);
}

#[test]
fn a_stored_text_edited_by_a_second_process_at_the_same_cookie_quarantines_the_next_commit() {
    let name = "process-edit";
    let (records, store, row) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(&records, &format!("PRAGMA writable_schema = ON; {EDIT}"));
    assert_eq!(cookie(&peer(&records)), before, "{name}: the cookie stands");
    stopped(row, &records, &store);
}

#[test]
fn a_trigger_added_by_a_second_process_that_sets_the_cookie_back_quarantines_the_next_commit() {
    let name = "process-cookie-back";
    let (records, store, row) = store_of(name);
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
    stopped(row, &records, &store);
}

#[test]
fn a_vacuum_by_a_second_process_leaves_the_handle_usable() {
    let name = "process-vacuum";
    let (records, store, row) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(&records, "VACUUM");
    assert_ne!(
        cookie(&peer(&records)),
        before,
        "{name}: the vacuum moved the cookie"
    );
    usable(row, &records, &store, 1);
}

const TRUNCATE: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";

#[test]
fn a_trigger_added_by_a_peer_that_then_truncates_the_log_quarantines_the_next_commit() {
    let name = "truncate-trigger";
    let (records, store, row) = store_of(name);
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
    stopped(row, &records, &store);
}

#[test]
fn a_stored_text_edited_by_a_peer_that_then_truncates_the_log_quarantines_the_next_commit() {
    let name = "truncate-edit";
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let before = cookie(&other);
    other
        .execute_batch(&format!("PRAGMA writable_schema = ON; {EDIT}; {TRUNCATE}"))
        .expect("edit the stored text");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    drop(other);
    stopped(row, &records, &store);
}

#[test]
fn a_truncating_checkpoint_by_a_peer_leaves_the_handle_usable() {
    let name = "truncate-alone";
    let (records, store, row) = store_of(name);
    peer(&records)
        .execute_batch(TRUNCATE)
        .expect("truncate the log");
    usable(row, &records, &store, 1);
}

#[test]
fn a_trigger_added_by_a_peer_behind_a_refused_commit_quarantines_the_next_commit() {
    let name = "behind-a-conflict";
    let (records, store, mut row) = store_of(name);
    let conflict = row.commit(&store, put(1));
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
    refused(&mut row, &records, &store);
    row.expect(&[1, 1, 1, 1, 0], &[1, 0, 0, 1, 0]);
}

#[test]
fn a_trigger_added_by_a_peer_quarantines_the_next_commit_of_each_of_two_handles() {
    let name = "two-handles";
    let (records, first, mut row) = store_of(name);
    let second = SqliteStore::open(&records, clock()).expect("open a second handle");
    assert_eq!(
        row.commit(&second, put(5)),
        Ok(()),
        "{name}: the second handle commits"
    );
    assert_eq!(
        row.commit(&first, put(6)),
        Ok(()),
        "{name}: the first handle commits behind it"
    );
    assert_eq!(
        row.commit(&second, put(7)),
        Ok(()),
        "{name}: the second handle commits again"
    );
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(&mut row, &records, &first);
    assert_eq!(
        row.commit(&second, put(8)),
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
    row.expect(&[1, 1, 1, 1, 1, 1, 0, 1], &[1, 0, 1, 1, 1, 1, 0, 1]);
}

/// If `added.load` returns `true`, the peer has already committed the trigger, so the following
/// `store.commit` must return `Err(CommitError::Unavailable)`.
#[test]
fn no_commit_that_starts_behind_a_peers_trigger_answers_ok_in_60_races() {
    let name = "race";
    let mut tally = Row::new(name);
    let (mut commits, mut comparisons) = (0_u32, 0_u32);
    for round in 0..60_u128 {
        let records = scratch(name);
        let store = SqliteStore::create(&records, clock()).expect("create the record store");
        for draw in [1, 2] {
            assert_eq!(store.commit(put(draw)), Ok(()), "{name}: commit {draw}");
        }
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
                let before = COMPARED.get();
                let answer = store.commit(put(draw));
                commits += 1;
                comparisons += COMPARED.get() - before;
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
                    assert_eq!(
                        COMPARED.get() - before,
                        1,
                        "{name} {round}: the refused commit compared the catalog"
                    );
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
    tally.note = format!("rounds=60 commits={commits} comparisons={comparisons}");
}

fn salts(records: &Path) -> Vec<u8> {
    let log = fs::read(records.join(format!("{FILE_NAME}-wal"))).expect("read the log");
    log.get(16..24).expect("the log's header").to_vec()
}

#[test]
fn a_stored_text_edited_by_a_peer_ahead_of_a_restart_of_the_log_quarantines_the_next_commit() {
    let name = "restart-edit";
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let before = (cookie(&other), salts(&records));
    let write = "UPDATE meta SET clock_mark = clock_mark + 1 WHERE id = 1";
    let edit =
        format!("PRAGMA writable_schema = ON; {EDIT}; PRAGMA main.wal_checkpoint(FULL); {write}");
    other.execute_batch(&edit).expect("edit the stored text");
    assert_eq!(cookie(&other), before.0, "{name}: the cookie stands");
    assert_ne!(
        salts(&records),
        before.1,
        "{name}: the peer's write restarted the log"
    );
    drop(other);
    stopped(row, &records, &store);
}

const NOOP: &str = "PRAGMA main.wal_checkpoint(NOOP)";
const FULL: &str = "PRAGMA main.wal_checkpoint(FULL)";

/// A peer adds the trigger when the handle's connection first starts the `hook` statement.
fn between_a_commit_and_its_pass(name: &str, hook: &'static str) {
    let (records, mut connection) = connection_of(name);
    let off = "PRAGMA wal_autocheckpoint = 0";
    let pages: i64 = connection.query_row(off, [], |row| row.get(0)).expect(off);
    assert_eq!(pages, 0, "{name}: the automatic checkpoint is off");
    let added = Arc::new(AtomicBool::new(false));
    let (done, file) = (Arc::clone(&added), records.join(FILE_NAME));
    let between = move |event: TraceEvent<'_>| {
        let TraceEvent::Stmt(_, sql) = event else {
            return;
        };
        compared(sql.as_bytes());
        if sql == hook && !done.swap(true, Ordering::SeqCst) {
            let other = Connection::open(&file).expect("open the store's file as a peer");
            other.execute_batch(TRIGGER).expect("add the trigger");
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(between))
        .expect("install the trace");
    let (store, mut row) = adopt(name, connection);
    let mut draw = 10_u128;
    while !added.load(Ordering::SeqCst) {
        assert_eq!(
            row.commit(&store, put(draw)),
            Ok(()),
            "{name}: commit {draw}"
        );
        draw += 1;
        assert!(draw < 3_000, "{name}: the pass ran within 3,000 commits");
    }
    row.note = format!("commits-ahead={}", row.commits.len());
    refused(&mut row, &records, &store);
    let last = row.commits.len();
    let comparing = match form() {
        Form::Every => (1..last).collect(),
        Form::Versions => vec![1, last - 1],
    };
    assert_eq!(
        row.comparing(),
        comparing,
        "{name}: the commits that compared"
    );
}

#[test]
fn a_trigger_added_by_a_peer_between_a_commit_and_its_checkpoint_reading_quarantines_the_next_commit()
 {
    between_a_commit_and_its_pass("own-reading", NOOP);
}

#[test]
fn a_trigger_added_by_a_peer_between_a_commit_and_its_checkpoint_pass_quarantines_the_next_commit()
{
    between_a_commit_and_its_pass("own-pass", FULL);
}

fn comparing_behind(row: &Row, versions: &[usize]) {
    let comparing = match form() {
        Form::Every => (1..=row.commits.len()).collect(),
        Form::Versions => versions.to_vec(),
    };
    let name = &row.name;
    assert_eq!(
        row.comparing(),
        comparing,
        "{name}: the commits that compared"
    );
}

#[test]
fn a_handle_with_no_peer_compares_the_catalog_once_in_1_024_commits() {
    let name = "bound";
    let (_, store, mut row) = store_of(name);
    for draw in 3..=2_100_u128 {
        let (transaction, answer) = if draw % 100 == 0 {
            (put(1), Err(CommitError::Conflict(subject(1).key())))
        } else {
            (put(draw), Ok(()))
        };
        assert_eq!(
            row.commit(&store, transaction),
            answer,
            "{name}: commit {draw}"
        );
    }
    assert!(store.fault().is_none(), "{name}: no fault");
    comparing_behind(&row, &[1, 1_025, 2_049]);
}

#[test]
fn a_trigger_added_by_a_peer_500_commits_behind_a_comparison_quarantines_the_next_commit() {
    let name = "far-behind";
    let (records, store, mut row) = store_of(name);
    for draw in 10..510_u128 {
        assert_eq!(
            row.commit(&store, put(draw)),
            Ok(()),
            "{name}: commit {draw}"
        );
    }
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(&mut row, &records, &store);
    let closed = row
        .commits
        .pop()
        .expect("the commit on the quarantined handle");
    assert_eq!(closed, ("unavailable", 0), "{name}: the last commit");
    comparing_behind(&row, &[1, 503]);
}

#[test]
fn a_handle_beside_a_handle_that_commits_between_its_commits_compares_in_each_commit() {
    let name = "beside-a-writer";
    let (records, first, mut row) = store_of(name);
    let second = SqliteStore::open(&records, clock()).expect("open a second handle");
    for draw in 0..50_u128 {
        for (store, base) in [(&second, 100), (&first, 200)] {
            let answer = row.commit(store, put(base + draw));
            assert_eq!(answer, Ok(()), "{name}: commit {}", base + draw);
        }
    }
    let behind: Vec<usize> = (3..=102).collect();
    comparing_behind(&row, &[&[1], &behind[..]].concat());
}

#[test]
fn a_stored_text_edited_by_a_second_process_that_then_truncates_the_log_quarantines_the_next_commit()
 {
    let name = "process-truncate-edit";
    let (records, store, row) = store_of(name);
    let before = cookie(&peer(&records));
    second_process(
        &records,
        &format!("PRAGMA writable_schema = ON; {EDIT}; {TRUNCATE}"),
    );
    assert_eq!(cookie(&peer(&records)), before, "{name}: the cookie stands");
    let log = records.join(format!("{FILE_NAME}-wal"));
    assert_eq!(
        fs::metadata(log).expect("the log").len(),
        0,
        "{name}: the log is empty"
    );
    stopped(row, &records, &store);
}

#[test]
fn a_trigger_that_a_second_process_rolled_back_leaves_the_handle_usable() {
    let name = "process-rollback";
    let (records, store, row) = store_of(name);
    let rows = catalog(&peer(&records));
    second_process(&records, &format!("BEGIN; {TRIGGER}; ROLLBACK"));
    assert_eq!(
        catalog(&peer(&records)),
        rows,
        "{name}: the catalog's rows stand"
    );
    usable(row, &records, &store, 0);
}

const BOUND: u64 = 256 << 20;

fn lengthened(records: &Path) -> PathBuf {
    let log = records.join(format!("{FILE_NAME}-wal"));
    let file = fs::OpenOptions::new().write(true).open(&log);
    let set = file.and_then(|file| file.set_len(BOUND));
    set.expect("lengthen the log to the store's bound");
    log
}

#[test]
fn a_trigger_added_by_a_peer_ahead_of_the_handles_pass_at_the_logs_bound_quarantines_the_commit() {
    let name = "bound-pass";
    let (records, store, row) = store_of(name);
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    let log = lengthened(&records);
    stopped(row, &records, &store);
    assert_eq!(
        fs::metadata(log).expect("the log").len(),
        0,
        "{name}: the pass truncated the log"
    );
}

#[test]
fn the_handles_pass_at_the_logs_bound_leaves_the_handle_usable() {
    let name = "bound-pass-alone";
    let (records, store, row) = store_of(name);
    let log = lengthened(&records);
    usable(row, &records, &store, 0);
    assert!(
        fs::metadata(log).expect("the log").len() < BOUND,
        "{name}: the pass truncated the log"
    );
}

#[test]
fn a_trigger_in_a_transaction_that_its_process_ended_inside_leaves_the_handle_usable() {
    let name = "process-ended";
    let (records, store, mut row) = store_of(name);
    let rows = catalog(&peer(&records));
    let log = records.join(format!("{FILE_NAME}-wal"));
    let before = fs::metadata(&log).expect("the log").len();
    let spill = "CREATE TABLE extra (x); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 \
                 FROM n WHERE i < 2000) INSERT INTO extra SELECT randomblob(400) FROM n";
    let sql = format!("PRAGMA cache_size = 1; BEGIN IMMEDIATE; {TRIGGER}; {spill}");
    let exe = std::env::current_exe().expect("the test binary's path");
    let done = Command::new(exe)
        .args(["--exact", PEER, "--nocapture"])
        .env(PEER_FILE, records.join(FILE_NAME))
        .env(PEER_SQL, sql)
        .env(PEER_END, "3")
        .output()
        .expect("start the second process");
    assert_eq!(
        done.status.code(),
        Some(3),
        "{name}: the second process ended"
    );
    let after = fs::metadata(&log).expect("the log").len();
    row.note = format!("log-bytes-ahead={before} behind={after}");
    assert_eq!(
        catalog(&peer(&records)),
        rows,
        "{name}: the catalog's rows stand"
    );
    usable(row, &records, &store, 0);
}

#[test]
fn a_stored_text_edited_by_a_peer_ahead_of_a_start_that_met_a_busy_lock_quarantines_the_next_commit()
 {
    let name = "busy-start-edit";
    let (records, connection) = connection_of(name);
    connection
        .busy_timeout(Duration::from_millis(50))
        .expect("set the handle's timeout");
    let (store, mut row) = adopt(name, connection);
    let other = peer(&records);
    let before = cookie(&other);
    other
        .execute_batch(&format!(
            "PRAGMA writable_schema = ON; {EDIT}; BEGIN IMMEDIATE"
        ))
        .expect("edit the stored text and take the write lock");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    assert_eq!(
        row.commit(&store, put(5)),
        Err(CommitError::Unavailable),
        "{name}: the start that met the lock"
    );
    assert!(
        store.fault().is_none(),
        "{name}: a busy start leaves no fault"
    );
    other
        .execute_batch("ROLLBACK")
        .expect("release the write lock");
    drop(other);
    refused(&mut row, &records, &store);
    row.expect(&[1, 1, 0, 1, 0], &[1, 0, 0, 1, 0]);
}

const HARNESS: &str = env!("CARGO_BIN_EXE_tod-syncfault");

/// The harness writes `judged/compared@at+at` for each connection on the record store's file, where each `at`
/// is the count of judged commits of that connection at one of its first eight comparisons.
fn connections(line: &str) -> Vec<(usize, usize, Vec<usize>)> {
    let number = |text: &str| text.parse::<usize>().expect("a count");
    let connection = |text: &str| {
        let (judged, rest) = text.split_once('/').expect("a connection's counts");
        let (compared, at) = rest.split_once('@').expect("a connection's comparisons");
        let at = at.split('+').filter(|at| !at.is_empty()).map(number);
        (number(judged), number(compared), at.collect())
    };
    line.trim().split('\t').map(connection).collect()
}

#[test]
fn the_services_loop_compares_the_catalog_as_the_form_of_each_handle_states() {
    let name = "served";
    let mut row = Row::new(name);
    let records = scratch(name);
    let dir = records.parent().expect("the case's directory");
    let (case, record, counts) = (dir.join("case"), dir.join("record"), dir.join("counts"));
    let made = Command::new(HARNESS)
        .args(["chunk", "case"])
        .arg(&case)
        .output();
    assert!(
        made.is_ok_and(|made| made.status.success()),
        "{name}: make the case"
    );
    fs::write(&record, "").expect("empty the record");
    let served = Command::new(HARNESS)
        .args(["chunk", "serve"])
        .arg(case.join("world"))
        .arg(&record)
        .args(["30"; 12])
        .env("TOD_SYNCFAULT_STATEMENTS", &counts)
        .output()
        .expect("run the service's loop");
    assert!(
        served.status.success(),
        "{name}: the service's loop: {served:?}"
    );
    let line = fs::read_to_string(&counts).expect("the statement counts");
    row.note = line.trim().replace('\t', " ");
    let found = connections(&line);
    let judged: usize = found.iter().map(|(judged, ..)| judged).sum();
    assert!(judged > 1_024, "{name}: the judged commits: {line}");
    for (judged, compared, at) in found {
        let expected: Vec<usize> = match form() {
            Form::Every => (1..=judged).collect(),
            Form::Versions => (1..=judged).step_by(1_024).collect(),
        };
        assert_eq!(compared, expected.len(), "{name}: the comparisons: {line}");
        let shown = expected.len().min(8);
        assert_eq!(
            at,
            expected[..shown],
            "{name}: the comparing commits: {line}"
        );
    }
}

/// Once `try_wait` reports a successful exit, the second process has committed its trigger, so the following
/// `store.commit` must return `Err(CommitError::Unavailable)`.
#[test]
fn no_commit_behind_the_end_of_a_second_process_that_added_a_trigger_answers_ok_in_20_races() {
    let name = "process-race";
    let mut tally = Row::new(name);
    let (mut commits, mut comparisons) = (0_u32, 0_u32);
    let exe = std::env::current_exe().expect("the test binary's path");
    for round in 0..20 {
        let records = scratch(name);
        let store = SqliteStore::create(&records, clock()).expect("create the record store");
        let mut child = Command::new(&exe)
            .args(["--exact", PEER, "--nocapture"])
            .env(PEER_FILE, records.join(FILE_NAME))
            .env(PEER_SQL, format!("PRAGMA busy_timeout = 60000; {TRIGGER}"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("start the second process");
        for draw in 1_u128..20_000 {
            let ended = child.try_wait().expect("read the second process");
            let added = ended.is_some_and(|status| status.success());
            if ended.is_some() && !added {
                break;
            }
            let before = COMPARED.get();
            let answer = store.commit(put(draw));
            commits += 1;
            comparisons += COMPARED.get() - before;
            if answer == Ok(()) {
                assert!(
                    !added,
                    "{name} {round}: draw {draw} committed behind the second process's trigger"
                );
                std::thread::sleep(Duration::from_micros(500));
                continue;
            }
            assert_eq!(
                answer,
                Err(CommitError::Unavailable),
                "{name} {round}: draw {draw}"
            );
            if store.fault().is_some() {
                assert_eq!(
                    COMPARED.get() - before,
                    1,
                    "{name} {round}: the refused commit compared the catalog"
                );
                break;
            }
        }
        let ended = child.wait_with_output().expect("the second process's end");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(
            ended.status.success(),
            "{name} {round}: the second process: {said}"
        );
        let fault = store
            .fault()
            .map(|fault| (fault.phase(), fault.class(), fault.code()));
        assert_eq!(
            fault,
            Some((Phase::Meta, ErrorClass::Other, 0)),
            "{name} {round}: the fault"
        );
    }
    tally.note = format!("rounds=20 commits={commits} comparisons={comparisons}");
}

/// `from_connection` preserves the caller's WAL hook. SQLite invokes the hook after each WAL commit on that
/// connection.
#[test]
fn a_trigger_added_by_a_peer_ahead_of_the_checkpoint_of_the_handles_log_hook_quarantines_the_next_commit()
 {
    let name = "own-log-hook";
    let (records, mut connection) = connection_of(name);
    let added = Arc::new(AtomicBool::new(false));
    let (done, file) = (Arc::clone(&added), records.join(FILE_NAME));
    let hook = move |log: &mut Wal, frames: c_int| {
        if frames >= 100 && !done.swap(true, Ordering::SeqCst) {
            Connection::open(&file)?.execute_batch(TRIGGER)?;
            log.checkpoint()?;
        }
        Ok(())
    };
    connection
        .wal_hook(Some(hook))
        .expect("install the log hook");
    let (store, mut row) = adopt(name, connection);
    let mut draw = 10_u128;
    while !added.load(Ordering::SeqCst) {
        assert_eq!(
            row.commit(&store, put(draw)),
            Ok(()),
            "{name}: commit {draw}"
        );
        draw += 1;
        assert!(draw < 3_000, "{name}: the hook ran within 3,000 commits");
    }
    row.note = format!("commits-ahead={}", row.commits.len());
    refused(&mut row, &records, &store);
    let last = row.commits.len();
    let comparing = match form() {
        Form::Every => (1..last).collect(),
        Form::Versions => vec![1, last - 1],
    };
    assert_eq!(
        row.comparing(),
        comparing,
        "{name}: the commits that compared"
    );
}

fn opened(name: &str) -> (PathBuf, SqliteStore, Row) {
    let row = Row::new(name);
    let records = scratch(name);
    let first = SqliteStore::create(&records, clock()).expect("create the record store");
    for draw in [1, 2] {
        assert_eq!(first.commit(put(draw)), Ok(()), "{name}: commit {draw}");
    }
    drop(first);
    let store = SqliteStore::open(&records, clock()).expect("open the record store");
    (records, store, row)
}

#[test]
fn a_trigger_added_by_a_peer_ahead_of_a_handles_first_commit_quarantines_that_commit() {
    let name = "first-commit";
    let (records, store, mut row) = opened(name);
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(&mut row, &records, &store);
    row.expect(&[1, 0], &[1, 0]);
}

#[test]
fn a_trigger_added_by_a_peer_behind_a_first_commit_that_conflicted_quarantines_the_next_commit() {
    let name = "first-conflict";
    let (records, store, mut row) = opened(name);
    assert_eq!(
        row.commit(&store, put(1)),
        Err(CommitError::Conflict(subject(1).key())),
        "{name}: the put of a held key"
    );
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    refused(&mut row, &records, &store);
    row.expect(&[1, 1, 0], &[1, 1, 0]);
}

#[test]
fn a_trigger_added_by_a_peer_quarantines_a_commit_that_would_conflict() {
    let name = "change-then-conflict";
    let (records, store, mut row) = store_of(name);
    peer(&records)
        .execute_batch(TRIGGER)
        .expect("add the trigger");
    assert_eq!(
        row.commit(&store, put(1)),
        Err(CommitError::Unavailable),
        "{name}: the put of a held key behind the change"
    );
    let fault = store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()));
    assert_eq!(
        fault,
        Some((Phase::Meta, ErrorClass::Other, 0)),
        "{name}: the handle's fault"
    );
    row.expect(&[1, 1, 1], &[1, 0, 1]);
}

#[test]
fn a_trigger_that_a_peer_rolled_back_leaves_the_handle_usable() {
    let name = "peer-rollback";
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let rows = catalog(&other);
    other
        .execute_batch(&format!("BEGIN; {TRIGGER}; ROLLBACK"))
        .expect("add the trigger and roll it back");
    assert_eq!(catalog(&other), rows, "{name}: the catalog's rows stand");
    drop(other);
    usable(row, &records, &store, 0);
}

#[test]
fn a_read_between_a_peers_edit_at_the_same_cookie_and_the_commit_leaves_the_commit_quarantined() {
    let name = "read-between-edit";
    let (records, store, row) = store_of(name);
    let other = peer(&records);
    let before = cookie(&other);
    other
        .execute_batch(&format!("PRAGMA writable_schema = ON; {EDIT}"))
        .expect("edit the stored text");
    assert_eq!(cookie(&other), before, "{name}: the cookie stands");
    drop(other);
    let read = store.get(&subject(1).key()).expect("the read answers");
    assert_eq!(
        read.map(|held| held.version()),
        Some(1),
        "{name}: the handle reads"
    );
    stopped(row, &records, &store);
}

fn asked() -> tod_core::records::SourceId {
    tod_core::records::SourceId::new("asked").expect("a source")
}

fn pending(draw: u128) -> Transaction {
    use tod_core::records::{ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind};
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = EventId::mint(at, draw).expect("an id time inside the id range");
    let key = DeliveryKey::new(&format!("key-{draw}")).expect("a delivery key");
    let kind = EventKind::new("report").expect("a valid label");
    let hash = ContentHash::of(&draw.to_le_bytes());
    let delivery = DeliveryId::new(asked(), key);
    let event = Event::new(
        id,
        delivery,
        kind,
        hash,
        scope,
        CompartmentId::of(scope),
        at,
    );
    Transaction::new().put(Record::Event(event), Expect::Absent)
}

fn figures(store: &SqliteStore) -> (usize, usize) {
    use tod_core::ports::record_store::{IndexEntry, PageLimit};
    let summary = store.pending_event_summary(&asked());
    let summary = summary.expect("the summary answers").count();
    let entry = IndexEntry::PendingSource(asked());
    let page = PageLimit::new(3).expect("a page limit");
    let (mut after, mut count) = (None, 0);
    loop {
        let rows = store.records_with(&entry, after.as_ref(), page);
        let rows = rows.expect("a page of pending events");
        let Some(last) = rows.last() else {
            break;
        };
        after = Some(last.record().key());
        count += rows.len();
    }
    (summary, count)
}

fn second_handle(records: &Path) -> SqliteStore {
    SqliteStore::open(records, clock()).expect("open a second handle")
}

#[test]
fn a_trigger_added_by_a_peer_between_a_summary_and_a_commit_quarantines_that_commit() {
    let (records, store, row) = store_of("summary-trigger");
    assert_eq!(figures(&store), (0, 0), "the summary ahead of the change");
    let other = peer(&records);
    other.execute_batch(TRIGGER).expect(TRIGGER);
    drop(other);
    assert_eq!(figures(&store), (0, 0), "the summary behind the change");
    stopped(row, &records, &store);
}

#[test]
fn a_summary_counts_a_peers_pending_event_ahead_of_and_behind_the_handles_commits() {
    let mut row = Row::new("summary-data");
    let records = scratch("summary-data");
    let store = SqliteStore::create(&records, clock()).expect("create the record store");
    assert_eq!(row.commit(&store, pending(1)), Ok(()), "the first commit");
    assert_eq!(row.commit(&store, pending(2)), Ok(()), "the second commit");
    assert_eq!(figures(&store), (2, 2), "behind the handle's two commits");
    let second = second_handle(&records);
    assert_eq!(second.commit(pending(3)), Ok(()), "the peer's commit");
    assert_eq!(figures(&store), (3, 3), "behind the peer's commit");
    assert_eq!(row.commit(&store, pending(4)), Ok(()), "the third commit");
    assert_eq!(figures(&store), (4, 4), "behind the handle's third commit");
    assert_eq!(
        second.commit(pending(5)),
        Ok(()),
        "the peer's second commit"
    );
    assert_eq!(
        figures(&store),
        (5, 5),
        "behind a peer's commit that follows a commit that compared"
    );
    assert_eq!(row.commit(&store, pending(6)), Ok(()), "the fourth commit");
    assert_eq!(figures(&store), (6, 6), "behind the handle's fourth commit");
    assert!(store.fault().is_none(), "no fault");
    row.expect(&[1, 1, 1, 1], &[1, 0, 1, 1]);
}

fn compared_then_asked(name: &str) -> (PathBuf, SqliteStore, Row, SqliteStore) {
    let (records, store, mut row) = store_of(name);
    let second = second_handle(&records);
    assert_eq!(
        second.commit(pending(10)),
        Ok(()),
        "{name}: the peer's commit"
    );
    assert_eq!(
        row.commit(&store, pending(11)),
        Ok(()),
        "{name}: the commit that compares"
    );
    assert_eq!(figures(&store), (2, 2), "{name}: the summary behind it");
    (records, store, row, second)
}

#[test]
fn a_trigger_added_by_a_peer_behind_a_summary_that_follows_a_comparison_quarantines_the_next_commit()
 {
    let (records, store, mut row, second) = compared_then_asked("summary-behind-trigger");
    drop(second);
    let other = peer(&records);
    other.execute_batch(TRIGGER).expect(TRIGGER);
    drop(other);
    assert_eq!(figures(&store), (2, 2), "the summary behind the change");
    refused(&mut row, &records, &store);
    row.expect(&[1, 1, 1, 1, 0], &[1, 0, 1, 1, 0]);
}

#[test]
fn a_summary_that_follows_a_comparison_counts_a_peers_pending_event_and_the_next_commit_passes() {
    let (records, store, mut row, second) = compared_then_asked("summary-behind-data");
    assert_eq!(
        second.commit(pending(12)),
        Ok(()),
        "the peer's second commit"
    );
    assert_eq!(
        figures(&store),
        (3, 3),
        "the summary behind the peer's commit"
    );
    assert_eq!(row.commit(&store, put(3)), Ok(()), "the commit behind it");
    assert!(store.fault().is_none(), "no fault");
    assert!(held(&records, 3), "the put stands");
    assert_eq!(
        figures(&store),
        (3, 3),
        "the summary behind the handle's commit"
    );
    row.expect(&[1, 1, 1, 1], &[1, 0, 1, 1]);
}

fn denying(name: &str, armed: bool) -> (PathBuf, Connection, Arc<AtomicBool>) {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let (records, mut connection) = connection_of(name);
    let switch = Arc::new(AtomicBool::new(armed));
    let seen = Arc::clone(&switch);
    let deny = move |context: AuthContext<'_>| {
        let version = matches!(
            context.action,
            AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("data_version")
        );
        if version && seen.load(Ordering::Relaxed) {
            Authorization::Deny
        } else {
            Authorization::Allow
        }
    };
    connection
        .authorizer(Some(deny))
        .expect("install the authorizer");
    (records, connection, switch)
}

fn asked_summary(store: &SqliteStore) -> Result<usize, String> {
    let summary = store.pending_event_summary(&asked());
    summary
        .map(|summary| summary.count())
        .map_err(|error| format!("{error:?}"))
}

fn paged(store: &SqliteStore) -> Result<usize, String> {
    use tod_core::ports::record_store::{IndexEntry, PageLimit};
    let entry = IndexEntry::PendingSource(asked());
    let page = PageLimit::new(3).expect("a page limit");
    let (mut after, mut count) = (None, 0);
    loop {
        let rows = store.records_with(&entry, after.as_ref(), page);
        let rows = rows.map_err(|error| format!("{error:?}"))?;
        let Some(last) = rows.last() else {
            return Ok(count);
        };
        after = Some(last.record().key());
        count += rows.len();
    }
}

fn stored(records: &Path) -> usize {
    paged(&second_handle(records)).expect("a second handle counts the pending events")
}

fn fault_word(store: &SqliteStore) -> String {
    store
        .fault()
        .map_or("none".to_owned(), |fault| format!("{fault:?}"))
}

fn asked_row(name: &str, step: &str, store: &SqliteStore, records: &Path) -> Result<usize, String> {
    let summary = asked_summary(store);
    let held = stored(records);
    println!(
        "AUTH|{:?}|{name}|{step}|summary={summary:?}|paged={:?}|stored={held}|fault={}",
        form(),
        paged(store),
        fault_word(store)
    );
    if let Ok(count) = summary {
        assert_eq!(count, held, "{name}: {step}: a summary that answers");
    }
    summary
}

#[test]
fn a_summary_of_an_adopted_connection_whose_authorizer_denies_the_data_version_answers_no_kept_figure()
 {
    let name = "auth-summary";
    let (records, connection, switch) = denying(name, true);
    let peer = second_handle(&records);
    assert_eq!(peer.commit(pending(1)), Ok(()), "the peer's first commit");
    assert_eq!(peer.commit(pending(2)), Ok(()), "the peer's second commit");
    let store = match SqliteStore::from_connection(connection, clock()) {
        Ok(store) => store,
        Err(error) => {
            println!("AUTH|{:?}|{name}|adopt|refused={error:?}", form());
            return;
        }
    };
    let first = asked_row(name, "the first summary, denied", &store, &records);
    let again = asked_row(name, "the second summary, denied", &store, &records);
    switch.store(false, Ordering::Relaxed);
    let lifted = asked_row(name, "the summary behind the lift", &store, &records);
    assert_eq!(peer.commit(pending(3)), Ok(()), "the peer's third commit");
    let moved = asked_row(name, "the summary behind a peer's commit", &store, &records);
    if first.is_err() && store.fault().is_none() {
        assert_eq!(
            (again.is_err(), lifted, moved),
            (true, Ok(2), Ok(3)),
            "{name}: a handle with no fault answers once its read is allowed"
        );
    }
}

#[test]
fn a_commit_of_an_adopted_connection_whose_authorizer_denies_the_data_version_leaves_no_usable_handle_over_an_unread_state()
 {
    let name = "auth-commit";
    let (records, connection, switch) = denying(name, true);
    let store = match SqliteStore::from_connection(connection, clock()) {
        Ok(store) => store,
        Err(error) => {
            println!("AUTH|{:?}|{name}|adopt|refused={error:?}", form());
            return;
        }
    };
    let first = store.commit(pending(1));
    let behind_first = stored(&records);
    println!(
        "AUTH|{:?}|{name}|the first commit, denied|commit={first:?}|stored={behind_first}|fault={}",
        form(),
        fault_word(&store)
    );
    switch.store(false, Ordering::Relaxed);
    let second = store.commit(pending(2));
    println!(
        "AUTH|{:?}|{name}|the second commit, lifted|commit={second:?}|stored={}|fault={}",
        form(),
        stored(&records),
        fault_word(&store)
    );
    asked_row(name, "the summary behind the lift", &store, &records).ok();
    assert_eq!(
        usize::from(first.is_ok()),
        behind_first,
        "{name}: the first commit's answer and its event"
    );
    if first.is_err() && store.fault().is_some() {
        assert_eq!(
            second,
            Err(CommitError::Unavailable),
            "{name}: a handle with a fault"
        );
    }
}

#[test]
fn a_summary_behind_an_authorizer_that_denies_the_data_version_from_the_second_summary_on_answers_no_kept_figure()
 {
    let name = "auth-later";
    let (records, connection, switch) = denying(name, false);
    let peer = second_handle(&records);
    assert_eq!(peer.commit(pending(1)), Ok(()), "the peer's first commit");
    assert_eq!(peer.commit(pending(2)), Ok(()), "the peer's second commit");
    let store = SqliteStore::from_connection(connection, clock()).expect("adopt the connection");
    asked_row(name, "the first summary", &store, &records).expect("the first summary answers");
    assert_eq!(peer.commit(pending(3)), Ok(()), "the peer's third commit");
    switch.store(true, Ordering::Relaxed);
    asked_row(name, "the second summary, denied", &store, &records).ok();
    asked_row(name, "the third summary, denied", &store, &records).ok();
    switch.store(false, Ordering::Relaxed);
    asked_row(name, "the summary behind the lift", &store, &records).ok();
}
