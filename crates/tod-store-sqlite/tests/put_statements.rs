mod scratch;

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use rusqlite::ffi::SQLITE_AUTH;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::types::Value;
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    EventStatus, Key, ScopeId, Serves, SourceId, Task, TaskId, TaskState, Timestamp,
};
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, Phase, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;
const META: &str = "SELECT layout, form_level, clock_mark FROM main.meta WHERE id = 1";
const SCHEMA: &str =
    "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";
const DATA_VERSION: &str = "PRAGMA main.data_version";
const SCHEMA_VERSION: &str = "PRAGMA main.schema_version";
const COMPARED: [&str; 5] = [
    "BEGIN IMMEDIATE",
    META,
    DATA_VERSION,
    SCHEMA_VERSION,
    SCHEMA,
];
const REUSED: [&str; 4] = ["BEGIN IMMEDIATE", META, DATA_VERSION, SCHEMA_VERSION];
const INDEX_COLUMNS: [&str; 15] = [
    "delivery",
    "pending_source",
    "pending_since",
    "pending_correlation",
    "open_wait_task",
    "operation_task",
    "owner_link_to",
    "result_of",
    "child_of",
    "pending_event_task",
    "wait_task",
    "claimable_from",
    "open_wait_deadline",
    "pending_compartment",
    "at_restart_bound",
];
const COLUMNS_OF_OTHER_KINDS: [&str; 9] = [
    "open_wait_task",
    "operation_task",
    "owner_link_to",
    "result_of",
    "child_of",
    "wait_task",
    "claimable_from",
    "open_wait_deadline",
    "at_restart_bound",
];

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn fixed() -> HostClock {
    Arc::new(|| at(AT))
}

fn scope() -> ScopeId {
    ScopeId::mint(at(AT), 1).expect("a scope id")
}

fn task(draw: u128) -> Task {
    let id = TaskId::mint(at(AT), draw).expect("a task id");
    Task::new(
        id,
        Serves::Goal,
        scope(),
        CompartmentId::of(scope()),
        at(AT),
    )
}

fn delivery(source: &str, key: &str) -> DeliveryId {
    let source = SourceId::new(source).expect("a source");
    DeliveryId::new(source, DeliveryKey::new(key).expect("a delivery key"))
}

fn event(draw: u128, delivery: DeliveryId) -> Event {
    let id = EventId::mint(at(AT), draw).expect("an event id");
    let kind = EventKind::new("report").expect("a valid label");
    let hash = ContentHash::of(&draw.to_le_bytes());
    let compartment = CompartmentId::of(scope());
    Event::new(id, delivery, kind, hash, scope(), compartment, at(AT))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Full,
    Kept,
    Version,
    Unexpected(String),
}

fn step(sql: &str) -> Step {
    if sql == "SELECT version FROM main.record WHERE kind = ?1 AND key = ?2" {
        return Step::Version;
    }
    let Some((set, _)) = sql
        .strip_prefix("UPDATE main.record SET ")
        .and_then(|s| s.split_once(" WHERE "))
    else {
        return Step::Unexpected(sql.to_owned());
    };
    let full = set
        .split(',')
        .any(|assignment| assignment.trim_start().starts_with("delivery ="));
    if full { Step::Full } else { Step::Kept }
}

type Texts = Arc<Mutex<Vec<String>>>;

#[test]
fn the_trace_counts_an_unexpected_read_in_a_put() {
    let read = "SELECT delivery FROM main.record WHERE kind = ?1 AND key = ?2";
    assert_eq!(step(read), Step::Unexpected(read.to_owned()));
}

fn traced(dir: &Path) -> (SqliteStore, Texts) {
    adopted(Connection::open(dir.join(FILE_NAME)).expect("open the store file"))
}

fn adopted(mut connection: Connection) -> (SqliteStore, Texts) {
    let texts = Texts::default();
    let sink = Arc::clone(&texts);
    let record = move |event: TraceEvent<'_>| {
        if let TraceEvent::Stmt(statement, _) = event {
            let mut texts = sink.lock().expect("the trace's texts");
            texts.push(statement.sql().into_owned());
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))
        .expect("install the trace");
    let store = SqliteStore::from_connection(connection, fixed()).expect("adopt the connection");
    (store, texts)
}

fn put(
    (store, texts): &(SqliteStore, Texts),
    record: Record,
    held: u64,
    ahead: &[&str],
) -> (Result<(), CommitError>, Vec<Step>) {
    texts.lock().expect("the trace's texts").clear();
    let answer = store.commit(Transaction::new().put(record, Expect::Version(held)));
    let texts = texts.lock().expect("the trace's texts");
    let start = ahead.len().min(texts.len());
    let end = texts
        .iter()
        .rposition(|sql| sql == if answer.is_ok() { "COMMIT" } else { "ROLLBACK" })
        .expect("the transaction ends");
    assert_eq!(texts[..start], *ahead, "the statements ahead of the put");
    let word = if answer.is_ok() { "COMMIT" } else { "ROLLBACK" };
    assert_eq!(texts[end..], [word], "the statements from the end word on");
    let mut statements = &texts[start..end];
    if answer.is_ok() {
        let (mark, puts) = statements
            .split_last()
            .expect("the clock mark after the put");
        assert_eq!(
            mark,
            "UPDATE main.meta SET clock_mark = ?1 WHERE id = 1 AND clock_mark < ?1"
        );
        statements = puts;
    }
    (answer, statements.iter().map(|sql| step(sql)).collect())
}

fn fault_of(store: &SqliteStore) -> Option<(Phase, ErrorClass, i32)> {
    store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()))
}

fn edit(dir: &Path, sql: &str, key: &Key) {
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open an editor");
    connection
        .execute_batch("PRAGMA ignore_check_constraints = ON")
        .expect("switch the checks off");
    let changed = connection
        .execute(sql, rusqlite::params![key.kind().code(), key.to_bytes()])
        .expect("edit the row");
    assert_eq!(changed, 1, "the edit changes the key's row");
}

#[test]
fn a_put_under_a_version_runs_the_statements_of_the_row_it_meets() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "put-statements");
    let dir = case.store("store");
    let (first, other) = (delivery("source-a", "key-1"), delivery("source-a", "key-2"));
    let (owner, taken) = (task(1), event(2, first));
    let (owner_key, taken_key) = (Key::Task(owner.id), Key::Event(taken.id));
    let store = SqliteStore::create(&dir, fixed()).expect("create");
    let fill = Transaction::new()
        .put(Record::Task(owner.clone()), Expect::Absent)
        .put(Record::Event(taken.clone()), Expect::Absent);
    store.commit(fill).expect("the records land");
    drop(store);
    let handle = traced(&dir);
    let (mut waiting, mut handled) = (owner.clone(), taken.clone());
    waiting.state = TaskState::Waiting;
    handled.status = EventStatus::Handled;
    let mut moved = handled.clone();
    moved.delivery_id = other.clone();
    let conflict = |key: &Key| Err(CommitError::Conflict(key.clone()));
    let (kept, read) = (vec![Step::Kept], vec![Step::Kept, Step::Version]);
    let rows = [
        (
            "a task at the held version",
            Record::Task(waiting.clone()),
            1,
            Ok(()),
            kept.clone(),
        ),
        (
            "an event at the held version",
            Record::Event(handled.clone()),
            1,
            Ok(()),
            kept,
        ),
        (
            "a stale version",
            Record::Task(owner.clone()),
            1,
            conflict(&owner_key),
            read.clone(),
        ),
        (
            "a version ahead",
            Record::Event(handled.clone()),
            3,
            conflict(&taken_key),
            read.clone(),
        ),
        (
            "a missing row",
            Record::Task(task(3)),
            1,
            conflict(&Key::Task(task(3).id)),
            read.clone(),
        ),
        (
            "a held version of 0",
            Record::Task(waiting.clone()),
            0,
            conflict(&owner_key),
            vec![],
        ),
        (
            "a held version with no successor",
            Record::Task(waiting),
            i64::MAX.unsigned_abs(),
            conflict(&owner_key),
            vec![],
        ),
        (
            "another delivery at the held version",
            Record::Event(moved.clone()),
            2,
            Ok(()),
            vec![Step::Kept, Step::Version, Step::Full],
        ),
    ];
    let mut kept_cells = None;
    let mut ahead: &[&str] = &COMPARED;
    for (name, record, held, answer, steps) in rows {
        assert_eq!(put(&handle, record, held, ahead), (answer, steps), "{name}");
        ahead = &REUSED;
        assert_eq!(fault_of(&handle.0), None, "{name}");
        if name == "an event at the held version" {
            kept_cells = Some(cells(&dir, &taken_key));
        }
    }
    let kept_delivery = ("delivery", blob(taken.delivery_id.to_bytes()));
    let kept_put = Some((Value::Integer(2), vec![kept_delivery]));
    assert_eq!(kept_cells, kept_put, "the cells behind the kept put");
    drop(handle);
    let retype = |from: &str, to: &str| {
        let connection = Connection::open(dir.join(FILE_NAME)).expect("open an editor");
        let text = format!(
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = \
             replace(sql, 'version {from} NOT NULL', 'version {to} NOT NULL') WHERE name = 'record'"
        );
        connection
            .execute_batch(&text)
            .expect("rewrite the column's type");
    };
    for (planted, cell) in [("0", Value::Integer(0)), ("3.0", Value::Real(3.0))] {
        retype("INTEGER", "ANY");
        let sql = format!("UPDATE record SET version = {planted} WHERE kind = ?1 AND key = ?2");
        edit(&dir, &sql, &taken_key);
        retype("ANY", "INTEGER");
        for (name, record) in [("its delivery", &moved), ("another delivery", &handled)] {
            let handle = traced(&dir);
            let found = put(&handle, Record::Event(record.clone()), 3, &COMPARED);
            let damage = (Err(CommitError::Unavailable), read.clone());
            assert_eq!(found, damage, "a version cell of {planted}, {name}");
            let fault = Some((Phase::Put, ErrorClass::Corrupt, 0));
            assert_eq!(fault_of(&handle.0), fault, "{planted}, {name}");
            assert_eq!(cells(&dir, &taken_key).0, cell, "{planted}, {name}");
        }
    }
    case.remove();
}

fn cells(dir: &Path, key: &Key) -> (Value, Vec<(&'static str, Value)>) {
    let connection = Connection::open(dir.join(FILE_NAME)).expect("open a reader");
    let sql = format!(
        "SELECT version, {} FROM record WHERE kind = ?1 AND key = ?2",
        INDEX_COLUMNS.join(", ")
    );
    let mut row: Vec<Value> = connection
        .query_row(
            &sql,
            rusqlite::params![key.kind().code(), key.to_bytes()],
            |row| (0..=INDEX_COLUMNS.len()).map(|at| row.get(at)).collect(),
        )
        .expect("read the row's cells");
    let index = row.split_off(1);
    let held = INDEX_COLUMNS
        .into_iter()
        .zip(index)
        .filter(|(_, cell)| *cell != Value::Null);
    (row.remove(0), held.collect())
}

fn blob(bytes: impl Into<Vec<u8>>) -> Value {
    Value::Blob(bytes.into())
}

fn since(millis: u64) -> Value {
    Value::Integer(i64::try_from(millis).expect("a small time"))
}

/// `x'01'` makes stale values in `COLUMNS_OF_OTHER_KINDS` detectable after the put.
#[test]
fn a_put_that_changes_the_delivery_leaves_each_index_cell_at_the_put_s_value() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "put-cells");
    let dir = case.store("store");
    let deliveries = [
        delivery("source-a", "key-1"),
        delivery("source-b", "key-2"),
        delivery("source-c", "key-3"),
    ];
    let owner = TaskId::mint(at(AT), 4).expect("a task id");
    let correlation = CorrelationId::mint(at(AT), 5).expect("a correlation id");
    let taken = event(6, deliveries[0].clone());
    let key = Key::Event(taken.id);
    let compartment = blob(taken.compartment.scope().to_bytes());
    let twin = Record::Task(task(6));
    assert_eq!(twin.key().to_bytes(), key.to_bytes(), "one key's bytes");
    let mut bound = taken.clone();
    bound.delivery_id = deliveries[1].clone();
    bound.task = Some(owner);
    bound.correlation_id = Some(correlation);
    bound.created_at = at(AT + 7);
    let mut handled = bound.clone();
    handled.delivery_id = deliveries[2].clone();
    handled.status = EventStatus::Handled;
    let store = SqliteStore::create(&dir, fixed()).expect("create");
    let fill = Transaction::new()
        .put(Record::Event(taken), Expect::Absent)
        .put(twin.clone(), Expect::Absent);
    store.commit(fill).expect("the records land");
    drop(store);
    let model = vec![
        ("delivery", blob(deliveries[0].to_bytes())),
        ("pending_source", blob(*b"source-a")),
        ("pending_since", since(AT)),
        ("pending_compartment", compartment.clone()),
    ];
    assert_eq!(cells(&dir, &key), (Value::Integer(1), model), "the insert");
    let handle = traced(&dir);
    let puts = [
        (
            bound,
            vec![
                ("delivery", blob(deliveries[1].to_bytes())),
                ("pending_source", blob(*b"source-b")),
                ("pending_since", since(AT + 7)),
                ("pending_correlation", blob(correlation.to_bytes())),
                ("pending_event_task", blob(owner.to_bytes())),
                ("pending_compartment", compartment),
            ],
        ),
        (handled, vec![("delivery", blob(deliveries[2].to_bytes()))]),
    ];
    for (held, (record, model)) in (1..).zip(puts) {
        let stray = COLUMNS_OF_OTHER_KINDS.map(|column| format!("{column} = x'01'"));
        let stray = format!(
            "UPDATE record SET {} WHERE kind = ?1 AND key = ?2",
            stray.join(", ")
        );
        edit(&dir, &stray, &key);
        let strays = cells(&dir, &key)
            .1
            .into_iter()
            .filter(|(column, cell)| COLUMNS_OF_OTHER_KINDS.contains(column) && *cell == blob([1]));
        assert_eq!(
            strays.count(),
            9,
            "each column of another kind holds a value"
        );
        let steps = vec![Step::Kept, Step::Version, Step::Full];
        let record = Record::Event(record);
        let found = put(&handle, record.clone(), held, &COMPARED);
        assert_eq!(found, (Ok(()), steps), "the put under version {held}");
        let next = held + 1;
        let stored = Value::Integer(i64::try_from(next).expect("a small version"));
        assert_eq!(cells(&dir, &key), (stored, model), "behind version {held}");
        let read = handle.0.get(&key).expect("get answers");
        assert_eq!(read, Some(Versioned::new(record, next)), "version {next}");
    }
    let kept = handle.0.get(&twin.key()).expect("get answers");
    assert_eq!(kept, Some(Versioned::new(twin, 1)), "the task's row stays");
    drop(handle);
    case.remove();
}

#[test]
fn an_engine_error_of_each_update_is_a_fault_at_the_put() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "put-faults");
    let dir = case.store("store");
    let taken = event(7, delivery("source-a", "key-1"));
    let mut moved = taken.clone();
    moved.delivery_id = delivery("source-a", "key-2");
    let store = SqliteStore::create(&dir, fixed()).expect("create");
    let fill = Transaction::new().put(Record::Event(taken.clone()), Expect::Absent);
    store.commit(fill).expect("the event lands");
    drop(store);
    let rows = [
        ("body", taken, vec![]),
        ("delivery", moved, vec![Step::Kept, Step::Version]),
    ];
    for (denied, record, steps) in rows {
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let deny = move |context: AuthContext<'_>| match context.action {
            AuthAction::Update {
                table_name: "record",
                column_name,
            } if column_name == denied => Authorization::Deny,
            _ => Authorization::Allow,
        };
        connection
            .authorizer(Some(deny))
            .expect("install the authorizer");
        let handle = adopted(connection);
        let found = put(&handle, Record::Event(record), 1, &COMPARED);
        let refused = (Err(CommitError::Unavailable), steps);
        assert_eq!(found, refused, "an update of {denied} denied");
        let fault = Some((Phase::Put, ErrorClass::Other, SQLITE_AUTH));
        assert_eq!(fault_of(&handle.0), fault, "an update of {denied} denied");
    }
    case.remove();
}

#[test]
fn a_handle_reads_the_catalog_at_its_first_commit_behind_a_vacuum_and_at_the_bound() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "windows");
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, fixed()).expect("create"));
    let (store, texts) = traced(&dir);
    let mut compared = Vec::new();
    for count in 1..=1_028_u128 {
        if count == 2 {
            let peer = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
            let cookie = || -> i64 {
                peer.query_row("PRAGMA schema_version", [], |row| row.get(0))
                    .expect("the schema version")
            };
            let before = cookie();
            peer.execute_batch("VACUUM").expect("vacuum");
            assert_eq!(cookie(), before + 1, "the vacuum's schema version");
        }
        texts.lock().expect("the trace's texts").clear();
        let fill = Transaction::new().put(Record::Task(task(count)), Expect::Absent);
        assert_eq!(store.commit(fill), Ok(()), "commit {count}");
        let texts = texts.lock().expect("the trace's texts");
        assert_eq!(texts[..4], REUSED, "commit {count}");
        let reads = texts.iter().filter(|sql| *sql == SCHEMA).count();
        if reads != 0 {
            compared.push((count, reads));
        }
    }
    assert_eq!(compared, [(1, 1), (2, 1), (1_026, 1)]);
    drop(store);
    case.remove();
}

#[test]
fn a_denied_or_ignored_read_of_a_header_value_is_a_fault_at_the_meta_phase() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "header-faults");
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, fixed()).expect("create"));
    let rows: [(&str, Authorization, i32, &[&str]); 4] = [
        (
            "data_version",
            Authorization::Deny,
            SQLITE_AUTH,
            &REUSED[..2],
        ),
        ("data_version", Authorization::Ignore, 0, &REUSED[..3]),
        (
            "schema_version",
            Authorization::Deny,
            SQLITE_AUTH,
            &REUSED[..3],
        ),
        ("schema_version", Authorization::Ignore, 0, &REUSED),
    ];
    for (draw, (refused, answer, code, ahead)) in (1..).zip(rows) {
        let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
        let hook = move |context: AuthContext<'_>| match context.action {
            AuthAction::Pragma { pragma_name, .. } if pragma_name == refused => answer,
            _ => Authorization::Allow,
        };
        connection
            .authorizer(Some(hook))
            .expect("install the authorizer");
        let (store, texts) = adopted(connection);
        texts.lock().expect("the trace's texts").clear();
        let fill = Transaction::new().put(Record::Task(task(draw)), Expect::Absent);
        let found = store.commit(fill);
        assert_eq!(
            found,
            Err(CommitError::Unavailable),
            "{refused}, {answer:?}"
        );
        let fault = Some((Phase::Meta, ErrorClass::Other, code));
        assert_eq!(fault_of(&store), fault, "{refused}, {answer:?}");
        let texts = texts.lock().expect("the trace's texts");
        let ran = [ahead, &["ROLLBACK"]].concat();
        assert_eq!(texts[..], *ran, "{refused}, {answer:?}");
    }
    case.remove();
}
