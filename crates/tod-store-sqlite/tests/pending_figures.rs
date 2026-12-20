//! These tests check `pending_event_summary` against the count and oldest `created_at` from `records_with` pages
//! for the same source.

mod scratch;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use rusqlite::ffi::{self, SQLITE_AUTH, SQLITE_IOERR};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, Wal};
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus,
    Key, ScopeId, SourceId, TaskId, Timestamp,
};
use tod_store_sqlite::{FILE_NAME, HostClock, Phase, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn fixed() -> HostClock {
    Arc::new(|| at(AT))
}

fn scope() -> ScopeId {
    ScopeId::mint(at(AT), 1).expect("a scope id")
}

fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a source")
}

fn event(draw: u128, from: &SourceId, created: u64) -> Event {
    let id = EventId::mint(at(AT), draw).expect("an event id");
    let key = DeliveryKey::new(&format!("key-{draw}")).expect("a delivery key");
    let kind = EventKind::new("report").expect("a valid label");
    let hash = ContentHash::of(&draw.to_le_bytes());
    let delivery = DeliveryId::new(from.clone(), key);
    let compartment = CompartmentId::of(scope());
    Event::new(id, delivery, kind, hash, scope(), compartment, at(created))
}

fn counted(store: &SqliteStore, from: &SourceId) -> (usize, Option<Timestamp>) {
    let entry = IndexEntry::PendingSource(from.clone());
    let page = PageLimit::new(3).expect("a page limit");
    let (mut after, mut count, mut oldest) = (None, 0, None::<u64>);
    loop {
        let rows = store.records_with(&entry, after.as_ref(), page);
        let rows = rows.expect("a page of pending events");
        let Some(last) = rows.last() else {
            break;
        };
        after = Some(last.record().key());
        for row in &rows {
            let Record::Event(event) = row.record() else {
                panic!("a page of the pending index holds events alone");
            };
            let time = event.created_at.as_millis();
            count += 1;
            oldest = Some(oldest.map_or(time, |held| held.min(time)));
        }
    }
    (count, oldest.map(Timestamp::from_millis))
}

fn summary(store: &SqliteStore, from: &SourceId) -> (usize, Option<Timestamp>) {
    let summary = store.pending_event_summary(from);
    let summary = summary.expect("the summary answers");
    (summary.count(), summary.oldest())
}

fn stored(store: &SqliteStore, id: EventId) -> (Event, u64) {
    let row = store.get(&Key::Event(id)).expect("a read");
    let row = row.expect("the event's row");
    let held = row.version();
    match row.into_record() {
        Record::Event(event) => (event, held),
        other => panic!("an event's key holds {other:?}"),
    }
}

fn put(store: &SqliteStore, event: &Event, expect: Expect) -> Result<(), CommitError> {
    store.commit(Transaction::new().put(Record::Event(event.clone()), expect))
}

fn handle(store: &SqliteStore, id: EventId) {
    let (mut event, held) = stored(store, id);
    event.status = EventStatus::Handled;
    assert_eq!(put(store, &event, Expect::Version(held)), Ok(()), "{id:?}");
}

#[test]
fn the_pending_summary_equals_a_count_of_the_pending_events_behind_each_commit() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "pending-figures");
    let dir = case.store("store");
    let first = SqliteStore::create(&dir, fixed()).expect("create");
    let second = SqliteStore::open(&dir, fixed()).expect("open a second handle");
    let (a, b) = (source("source-a"), source("source-b"));
    let check = |step: &str| {
        for (name, handle) in [("first", &first), ("second", &second)] {
            for from in [&a, &b] {
                let count = counted(handle, from);
                let found = summary(handle, from);
                assert_eq!(
                    found, count,
                    "{step}: the {name} handle's summary of {from:?}"
                );
            }
        }
    };
    let late = 0x8000_0000_0000_0005;
    let times = [50, 10, 20, 20, 30, 40, 60, 70, 80, 90].map(|offset| AT + offset);
    let mut olds: Vec<Event> = (1..).zip(times).map(|(d, t)| event(d, &a, t)).collect();
    olds.push(event(11, &a, late));
    let others: Vec<Event> = [(21, 15), (22, 25), (23, 35)]
        .map(|(draw, offset)| event(draw, &b, AT + offset))
        .into();
    assert!(olds[0].id < olds[1].id, "the least key comes first");
    assert!(olds[0].created_at > olds[1].created_at, "at a later time");
    let ids = |events: &[Event]| events.iter().map(|event| event.id).collect::<Vec<_>>();
    let (old, other) = (ids(&olds), ids(&others));
    check("an empty store");
    for events in [&olds, &others] {
        let fill = events.iter().fold(Transaction::new(), |all, event| {
            all.put(Record::Event(event.clone()), Expect::Absent)
        });
        first.commit(fill).expect("the pending events land");
        check("the pending events of a source land");
    }
    for index in [2, 3, 4, 5, 7] {
        handle(&first, old[index]);
        check(&format!("the first handle handles event {index}"));
    }
    let mut done = event(18, &a, AT + 5);
    done.status = EventStatus::Handled;
    assert_eq!(put(&first, &done, Expect::Absent), Ok(()));
    check("a handled event lands");
    let news: Vec<Event> = (12..=16)
        .map(|draw| event(draw, &a, AT + 100 + draw as u64))
        .collect();
    for event in &news {
        assert_eq!(put(&second, event, Expect::Absent), Ok(()));
        check("the second handle inserts a later event");
    }
    handle(&second, other[0]);
    check("the second handle handles an event of the second source");
    let unseen = event(17, &a, AT + 150);
    assert_eq!(put(&second, &unseen, Expect::Absent), Ok(()));
    handle(&first, unseen.id);
    check("the first handle handles the second handle's insert");
    let (mut bound, held) = stored(&first, old[6]);
    bound.task = Some(TaskId::mint(at(AT), 9).expect("a task id"));
    assert_eq!(put(&first, &bound, Expect::Version(held)), Ok(()));
    check("a put sets an event's task and leaves it pending");
    let stale = put(&first, &bound, Expect::Version(held));
    assert_eq!(stale, Err(CommitError::Conflict(Key::Event(bound.id))));
    check("the same put at the stale version");
    let (mut taken, held) = stored(&first, old[8]);
    taken.status = EventStatus::Handled;
    let refused = Transaction::new()
        .put(Record::Event(taken), Expect::Version(held))
        .put(Record::Event(olds[9].clone()), Expect::Version(5));
    let answer = first.commit(refused);
    assert_eq!(answer, Err(CommitError::Conflict(Key::Event(old[9]))));
    check("a transaction whose second put is refused");
    handle(&first, old[1]);
    assert_eq!(counted(&first, &a).1, Some(at(AT + 50)), "the next time");
    check("the oldest event is handled");
    let (mut moved, held) = stored(&first, old[0]);
    moved.created_at = at(AT + 45);
    assert_eq!(put(&first, &moved, Expect::Version(held)), Ok(()));
    check("a put moves a pending event's time");
    let (again, held) = stored(&first, old[2]);
    assert_eq!(put(&first, &again, Expect::Version(held)), Ok(()));
    check("a handled event is put again as handled");
    let (mut back, held) = stored(&first, old[3]);
    back.status = EventStatus::Pending;
    assert_eq!(put(&first, &back, Expect::Version(held)), Ok(()));
    check("a handled event is put back to pending");
    let left = [0, 3, 6, 8, 9, 10].map(|index| old[index]);
    let left = left
        .into_iter()
        .chain(ids(&news))
        .chain(other[1..].iter().copied());
    for (turn, id) in left.enumerate() {
        let (name, handle_of) = [("first", &first), ("second", &second)][turn % 2];
        handle(handle_of, id);
        check(&format!("the {name} handle handles a remaining event"));
    }
    for store in [&first, &second] {
        for from in [&a, &b] {
            assert_eq!(summary(store, from), (0, None), "{from:?}");
        }
    }
    drop((first, second));
    case.remove();
}

#[test]
fn a_commit_of_another_connection_inside_a_summary_is_counted_by_the_next() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "pending-inside");
    let dir = case.store("store");
    let a = source("source-a");
    let peer = Arc::new(SqliteStore::create(&dir, fixed()).expect("create"));
    let fill = (1..=3).fold(Transaction::new(), |all, draw| {
        let created = AT + 10 * draw as u64;
        all.put(Record::Event(event(draw, &a, created)), Expect::Absent)
    });
    peer.commit(fill).expect("the pending events land");
    let armed = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (trace_armed, trace_seen) = (Arc::clone(&armed), Arc::clone(&seen));
    let (trace_peer, trace_source) = (Arc::clone(&peer), a.clone());
    let record = move |traced: TraceEvent<'_>| {
        let TraceEvent::Stmt(statement, _) = traced else {
            return;
        };
        if !trace_armed.load(Ordering::SeqCst) {
            return;
        }
        let mut seen = trace_seen.lock().expect("the trace's texts");
        let draw = 10 + seen.len() as u128;
        let landed = put(
            &trace_peer,
            &event(draw, &trace_source, AT - draw as u64),
            Expect::Absent,
        );
        seen.push((statement.sql().into_owned(), landed));
    };
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))
        .expect("install the trace");
    let store = SqliteStore::from_connection(connection, fixed()).expect("adopt the connection");
    armed.store(true, Ordering::SeqCst);
    let inside = store.pending_event_summary(&a).map(|_| ());
    armed.store(false, Ordering::SeqCst);
    assert_eq!(inside, Ok(()), "the summary under test answers");
    let seen = std::mem::take(&mut *seen.lock().expect("the trace's texts"));
    let landed: Vec<_> = seen.iter().map(|(_, landed)| landed.clone()).collect();
    assert_eq!(
        landed,
        [Ok(()), Ok(())],
        "one commit of the peer ahead of each statement"
    );
    for read in ["the next summary", "the summary after it"] {
        assert_eq!(summary(&store, &a), counted(&peer, &a), "{read}");
    }
    assert_eq!(
        counted(&peer, &a),
        (5, Some(at(AT - 11))),
        "the peer's commits land"
    );
    drop((store, peer));
    case.remove();
}

#[test]
fn behind_a_commit_of_unknown_outcome_the_summary_counts_anew() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "pending-unknown");
    let dir = case.store("store");
    let a = source("source-a");
    let second = SqliteStore::create(&dir, fixed()).expect("create");
    let events: Vec<Event> = (1..=4)
        .map(|draw| event(draw, &a, AT + 10 * draw as u64))
        .collect();
    let fill = events.iter().fold(Transaction::new(), |all, event| {
        all.put(Record::Event(event.clone()), Expect::Absent)
    });
    second.commit(fill).expect("the pending events land");
    let armed = Arc::new(AtomicBool::new(false));
    let hook_armed = Arc::clone(&armed);
    let log_hook = move |_: &mut Wal, _: i32| {
        if hook_armed.load(Ordering::SeqCst) {
            let refused = ffi::Error::new(SQLITE_IOERR);
            return Err(rusqlite::Error::SqliteFailure(refused, None));
        }
        Ok(())
    };
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    connection
        .wal_hook(Some(log_hook))
        .expect("install the log hook");
    let store = SqliteStore::from_connection(connection, fixed()).expect("adopt the connection");
    assert_eq!(
        summary(&store, &a),
        counted(&second, &a),
        "the first summary"
    );
    let mut oldest = events[0].clone();
    oldest.status = EventStatus::Handled;
    let moved = Transaction::new()
        .put(Record::Event(oldest), Expect::Version(1))
        .put(Record::Event(event(5, &a, AT + 100)), Expect::Absent)
        .put(Record::Event(event(6, &a, AT + 110)), Expect::Absent);
    armed.store(true, Ordering::SeqCst);
    let answer = store.commit(moved);
    armed.store(false, Ordering::SeqCst);
    assert_eq!(answer, Err(CommitError::Unavailable), "the commit's answer");
    let phase = store.fault().map(|fault| fault.phase());
    assert_eq!(
        phase,
        Some(Phase::Commit),
        "the handle is quarantined at the commit"
    );
    let read = counted(&second, &a);
    assert_eq!(read, (5, Some(at(AT + 20))), "the commit's rows are in");
    assert_eq!(
        summary(&store, &a),
        read,
        "the quarantined handle's next summary"
    );
    drop((store, second));
    case.remove();
}

#[test]
fn a_failed_read_of_the_version_behind_the_kept_update_is_a_fault_at_the_put() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "pending-version");
    let dir = case.store("store");
    let held = event(1, &source("source-a"), AT);
    let store = SqliteStore::create(&dir, fixed()).expect("create");
    assert_eq!(
        put(&store, &held, Expect::Absent),
        Ok(()),
        "the event lands"
    );
    drop(store);
    let (seen, armed) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AtomicBool::new(false)),
    );
    let (sink, gate, mut selecting) = (Arc::clone(&seen), Arc::clone(&armed), false);
    let deny = move |context: AuthContext<'_>| {
        match context.action {
            AuthAction::Select => selecting = true,
            AuthAction::Read {
                table_name: "record",
                column_name: "version",
            } if gate.load(Ordering::SeqCst) => {
                sink.lock().expect("the reads").push(selecting);
                if selecting {
                    return Authorization::Deny;
                }
            }
            AuthAction::Read { .. } => {}
            _ => selecting = false,
        }
        Authorization::Allow
    };
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    connection
        .authorizer(Some(deny))
        .expect("install the authorizer");
    let store = SqliteStore::from_connection(connection, fixed()).expect("adopt the connection");
    let mut handled = held.clone();
    handled.status = EventStatus::Handled;
    armed.store(true, Ordering::SeqCst);
    let answer = put(&store, &handled, Expect::Version(5));
    armed.store(false, Ordering::SeqCst);
    assert_eq!(answer, Err(CommitError::Unavailable), "the put's answer");
    let fault = store.fault().map(|fault| (fault.phase(), fault.code()));
    assert_eq!(fault, Some((Phase::Put, SQLITE_AUTH)), "the put's fault");
    let seen = std::mem::take(&mut *seen.lock().expect("the reads"));
    let denied = seen.iter().filter(|denied| **denied).count();
    let reads = (seen.first().copied(), seen.last().copied(), denied);
    assert_eq!(
        reads,
        (Some(false), Some(true), 1),
        "the kept update's read, then the denied one"
    );
    drop(store);
    case.remove();
}
