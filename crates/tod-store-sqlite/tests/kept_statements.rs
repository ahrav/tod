//! The case reads the engine's run and recompile counters of each statement through the trace, on a
//! connection that `SqliteStore::from_connection` adopts.

mod scratch;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, StatementStatus};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, Record, RecordKind, RecordStore,
    Transaction,
};
use tod_core::records::{
    ClaimId, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId,
    EffectKind, Event, EventId, EventKind, EventStatus, Key, LinkId, OperationId, ScopeId, Serves,
    SourceId, SubjectId, Task, TaskId, TaskState, Timestamp,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;

/// At statement completion, the trace records the statement's SQL text, run count and recompile count.
type Ran = Arc<Mutex<Vec<(String, i32, i32)>>>;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn fixed() -> HostClock {
    Arc::new(|| at(AT))
}

fn scope() -> ScopeId {
    ScopeId::mint(at(AT), 1).expect("a scope id")
}

fn page() -> PageLimit {
    PageLimit::new(8).expect("a limit in range")
}

fn source(draw: u128) -> SourceId {
    SourceId::new(&format!("source-{draw}")).expect("a source")
}

fn delivery(draw: u128, key: &str) -> DeliveryId {
    DeliveryId::new(source(draw), DeliveryKey::new(key).expect("a delivery key"))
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

fn event(draw: u128) -> Event {
    let id = EventId::mint(at(AT), draw).expect("an event id");
    let kind = EventKind::new("report").expect("a valid label");
    let hash = ContentHash::of(&draw.to_le_bytes());
    let compartment = CompartmentId::of(scope());
    let first = delivery(draw, "first");
    let mut event = Event::new(id, first, kind, hash, scope(), compartment, at(AT));
    event.correlation_id = CorrelationId::mint(at(AT), draw);
    event.task = Some(task(draw).id);
    event
}

fn key_of(kind: RecordKind, draw: u128) -> Key {
    let task = task(draw).id;
    match kind {
        RecordKind::Event => Key::Event(EventId::mint(at(AT), draw).expect("an event id")),
        RecordKind::Task => Key::Task(task),
        RecordKind::Wait => Key::Wait(CorrelationId::mint(at(AT), draw).expect("a correlation")),
        RecordKind::Operation => {
            let effect = EffectKind::new("effect").expect("a valid label");
            let destination = DestinationId::new("tracker").expect("a valid label");
            let compartment = CompartmentId::of(scope());
            let id = OperationId::derive(compartment, task, Serves::Goal, &effect, &destination);
            Key::Operation(id)
        }
        RecordKind::Link => Key::Link(LinkId::mint(at(AT), draw).expect("a link id")),
        RecordKind::Claim => Key::Claim(ClaimId::mint(at(AT), draw).expect("a claim id")),
        RecordKind::SourceCursor => Key::SourceCursor(source(draw)),
        other => panic!("no paged read holds records of {other:?}"),
    }
}

fn entries(draw: u128) -> [IndexEntry; 14] {
    let (task, subject) = (
        task(draw).id,
        SubjectId::mint(at(AT), draw).expect("a subject"),
    );
    let correlation = CorrelationId::mint(at(AT), draw).expect("a correlation");
    let time = at(AT + u64::try_from(draw).expect("a small draw"));
    [
        IndexEntry::Delivery(delivery(draw, "first")),
        IndexEntry::PendingSource(source(draw)),
        IndexEntry::PendingCorrelation(correlation),
        IndexEntry::OpenWaitTask(task),
        IndexEntry::OperationTask(task),
        IndexEntry::OwnerLinkTo(subject),
        IndexEntry::ResultOf(subject),
        IndexEntry::ChildOf(task),
        IndexEntry::PendingEventTask(task),
        IndexEntry::WaitTask(task),
        IndexEntry::ClaimableFrom(time),
        IndexEntry::OpenWaitDeadline(time),
        IndexEntry::AtRestartBound(time),
        IndexEntry::Source,
    ]
}

fn adopted(dir: &Path) -> (SqliteStore, Ran, Arc<AtomicBool>) {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    let ran = Ran::default();
    let sink = Arc::clone(&ran);
    let record = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event {
            let run = statement.get_status(StatementStatus::Run);
            let recompiled = statement.get_status(StatementStatus::RePrepare);
            let mut ran = sink.lock().expect("the trace's record");
            ran.push((statement.sql().into_owned(), run, recompiled));
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(record))
        .expect("install the trace");
    let refuse = Arc::new(AtomicBool::new(false));
    let refused = Arc::clone(&refuse);
    connection
        .commit_hook(Some(move || refused.load(Ordering::SeqCst)))
        .expect("install the commit hook");
    let store = SqliteStore::from_connection(connection, fixed()).expect("adopt the connection");
    ran.lock().expect("the trace's record").clear();
    (store, ran, refuse)
}

fn commit(store: &SqliteStore, transaction: Transaction) {
    assert_eq!(store.commit(transaction), Ok(()));
}

fn drive(store: &SqliteStore, draw: u128) {
    let (mut held, mut taken) = (task(draw), event(draw));
    let put = |record, expect| Transaction::new().put(record, expect);
    commit(store, put(Record::Task(held.clone()), Expect::Absent));
    commit(store, put(Record::Event(taken.clone()), Expect::Absent));
    held.state = TaskState::Waiting;
    commit(store, put(Record::Task(held.clone()), Expect::Version(1)));
    taken.delivery_id = delivery(draw, "second");
    commit(store, put(Record::Event(taken.clone()), Expect::Version(1)));
    taken.status = EventStatus::Handled;
    let guarded = put(Record::Event(taken.clone()), Expect::Version(2))
        .check(Key::Task(held.id), Expect::Version(2))
        .fence(held.id, held.fencing_token);
    commit(store, guarded);
    let read = "a read on the adopted connection";
    store.get(&Key::Task(held.id)).expect(read);
    store.scan(RecordKind::Event).expect(read);
    store.event_by_delivery(&taken.delivery_id).expect(read);
    store.pending_event_summary(&source(draw)).expect(read);
    let correlation = taken.correlation_id.expect("a correlation");
    for after in [None, Some(taken.id)] {
        let page = page();
        store
            .pending_events_by_correlation(correlation, after, page)
            .expect(read);
        store.pending_of(&source(draw), after, page).expect(read);
        let waits = after.map(|_| correlation);
        store.open_waits_of_task(held.id, waits, page).expect(read);
    }
    for entry in entries(draw) {
        for after in [None, Some(key_of(entry.kind(), draw))] {
            store
                .records_with(&entry, after.as_ref(), page())
                .expect(read);
        }
    }
    let through = at(AT + u64::try_from(draw).expect("a small draw"));
    for index in [
        DueIndex::ClaimableFrom,
        DueIndex::OpenWaitDeadline,
        DueIndex::AtRestartBound,
    ] {
        let earlier = key_of(RecordKind::Event, draw);
        let starts = [None, Some(key_of(index.kind(), draw)), Some(earlier)];
        for after in starts.map(|key| key.map(|key| (through, key))) {
            store
                .records_due(index, through, after.as_ref(), page())
                .expect(read);
        }
    }
    store.now().expect(read);
}

fn is_data(sql: &str) -> bool {
    let word = sql.split_whitespace().next().unwrap_or_default();
    ["SELECT", "INSERT", "UPDATE", "DELETE"].contains(&word)
}

const COMMIT_READS: [&str; 2] = ["PRAGMA main.data_version", "PRAGMA main.schema_version"];

#[test]
fn each_data_statement_of_a_serving_path_runs_compiled_from_its_first_use() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "kept-statements");
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, fixed()).expect("create the store"));
    let (store, ran, _) = adopted(&dir);
    drive(&store, 1);
    let peer = SqliteStore::open(&dir, fixed()).expect("open a second handle");
    commit(
        &peer,
        Transaction::new().put(Record::Task(task(3)), Expect::Absent),
    );
    drop(peer);
    drive(&store, 2);
    let ran = std::mem::take(&mut *ran.lock().expect("the trace's record"));
    let recompiled: Vec<_> = ran.iter().filter(|(_, _, again)| *again != 0).collect();
    assert_eq!(
        recompiled,
        Vec::<&(String, i32, i32)>::new(),
        "recompiled statements"
    );
    let mut runs = BTreeMap::<&str, Vec<i32>>::new();
    let mut others = Vec::new();
    for (sql, run, _) in &ran {
        if is_data(sql) || COMMIT_READS.contains(&sql.as_str()) {
            runs.entry(sql).or_default().push(*run);
        } else if *run != 1 {
            others.push((sql.as_str(), *run));
        }
    }
    assert_eq!(
        others,
        Vec::<(&str, i32)>::new(),
        "other statements past their first run"
    );
    for (sql, counted) in &runs {
        let uses = i32::try_from(counted.len().max(2)).expect("a short trace");
        let expected: Vec<i32> = (1..=uses).collect();
        assert_eq!(*counted, expected, "the run counters of {sql}");
    }
    let commits = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let catalog =
        "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";
    assert_eq!(runs.get(catalog).map(Vec::as_slice), Some(&[1, 2][..]));
    let both = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    for (sql, uses) in COMMIT_READS.into_iter().zip([&both[..], &commits[..]]) {
        let counted = runs.get(sql).map(Vec::as_slice);
        assert_eq!(
            counted,
            Some(uses),
            "{sql}: the data version ran 10 times for the commits and runs 12 with the two summaries, \
             the schema version 10 as before"
        );
    }
    let first = runs
        .iter()
        .find(|(sql, _)| is_data(sql))
        .map(|(_, counted)| counted[0]);
    assert_eq!(first, Some(1), "the trace shows the data statements");
    let data = runs.keys().filter(|sql| is_data(sql)).count();
    assert_eq!(
        (data, runs.len()),
        (55, 57),
        "the data texts and the kept texts of the trace: 57 kept texts ahead of the take of #415 and 57 \
         behind it, the 55 data texts and the two reads of a commit"
    );
    println!("the trace showed {} kept texts", runs.len());
    drop(store);
    case.remove();
}

fn data_counters(ran: &Ran) -> Vec<(i32, i32)> {
    let ran = std::mem::take(&mut *ran.lock().expect("the trace's record"));
    ran.into_iter()
        .filter(|(sql, _, _)| is_data(sql))
        .map(|(_, run, recompiled)| (run, recompiled))
        .collect()
}

#[test]
fn a_quarantined_handle_compiles_each_read_at_its_use() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "kept-quarantine");
    let dir = case.store("store");
    let seeded = SqliteStore::create(&dir, fixed()).expect("create the store");
    commit(
        &seeded,
        Transaction::new().put(Record::Task(task(1)), Expect::Absent),
    );
    drop(seeded);
    let held = Key::Task(task(1).id);
    let absent = Key::Task(task(9).id);
    for refused_commit in [true, false] {
        let (store, ran, refuse) = adopted(&dir);
        for _ in 0..2 {
            assert!(store.get(&held).is_ok_and(|row| row.is_some()), "a read");
        }
        assert_eq!(
            data_counters(&ran),
            [(1, 0), (2, 0)],
            "a healthy handle keeps its read"
        );
        if refused_commit {
            refuse.store(true, Ordering::SeqCst);
            let later = Transaction::new().put(Record::Task(task(2)), Expect::Absent);
            assert_eq!(store.commit(later), Err(CommitError::Unavailable));
        } else {
            Connection::open(dir.join(FILE_NAME))
                .and_then(|peer| peer.execute_batch("UPDATE record SET body = x'00ff'"))
                .expect("damage the body");
            assert!(store.get(&held).is_err(), "the damaged body");
        }
        assert!(store.fault().is_some(), "the handle is quarantined");
        data_counters(&ran);
        for _ in 0..2 {
            assert_eq!(
                store.get(&absent),
                Ok(None),
                "a read of the quarantined handle"
            );
        }
        assert_eq!(
            data_counters(&ran),
            [(1, 0), (1, 0)],
            "each read of the quarantined handle compiles its statement (refused commit: {refused_commit})"
        );
        drop(store);
    }
    case.remove();
}
