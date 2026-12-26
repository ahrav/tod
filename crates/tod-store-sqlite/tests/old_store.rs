mod level_1;
mod scratch;

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Cause, ContentHash, Cost, DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus, Key,
    PayloadRef, RunId, Timestamp, TraceEntry, TraceId, TraceKind, decode,
};
use tod_store_sqlite::{ErrorClass, FILE_NAME, OpenError, SqliteStore};

use level_1::Fixture;
use scratch::Scratch;

fn case(name: &str) -> Scratch {
    Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name)
}

fn fresh(fixture: &Fixture) -> (Event, TraceEntry) {
    let at = Timestamp::from_millis(level_1::CREATED_AT);
    let source = fixture.event.delivery_id.source().clone();
    let key = DeliveryKey::new("run-8").expect("a delivery key");
    let event = Event::new(
        EventId::mint(at, 1).expect("an event id"),
        DeliveryId::new(source, key),
        EventKind::new("build.passed").expect("an event kind"),
        ContentHash::of(b"a new event"),
        fixture.event.scope,
        fixture.event.compartment,
        at,
    );
    let entry = TraceEntry::new(
        TraceId::mint(at, 2).expect("a trace id"),
        fixture.task.id,
        RunId::mint(at, 3).expect("a run id"),
        TraceKind::new("request").expect("a trace kind"),
        PayloadRef::Stored(ContentHash::of(b"a new entry")),
        Cost::from_billionths(5),
        fixture.entry.scope,
        fixture.entry.compartment,
        at,
    );
    (event, entry)
}

fn body(connection: &Connection, key: &Key) -> Vec<u8> {
    connection
        .query_row(
            "SELECT body FROM record WHERE kind = ?1 AND key = ?2",
            (key.kind().code(), key.to_bytes()),
            |row| row.get(0),
        )
        .expect("read a body cell")
}

fn in_key_order(mut rows: Vec<Versioned>) -> Vec<Versioned> {
    rows.sort_by_key(|row| row.record().key().to_bytes());
    rows
}

fn scans(store: &SqliteStore) -> [Vec<Versioned>; 2] {
    [RecordKind::Event, RecordKind::TraceEntry].map(|kind| store.scan(kind).expect("a scan"))
}

fn closed_files(dir: &Path) -> (Vec<OsString>, Vec<u8>) {
    let mut names: Vec<OsString> = fs::read_dir(dir)
        .expect("list the store directory")
        .map(|entry| entry.expect("read an entry").file_name())
        .collect();
    names.sort();
    let main = fs::read(dir.join(FILE_NAME)).expect("read the main file");
    (names, main)
}

fn data_version(connection: &Connection) -> i64 {
    connection
        .query_row("PRAGMA data_version", [], |row| row.get(0))
        .expect("read the data version")
}

#[test]
fn an_old_store_opens_raised_reads_filled_and_takes_level_2_rows() {
    let mut case = case("old-store-reads");
    let dir = case.store("store");
    let fixture = level_1::build(&dir);
    let peer = Connection::open(dir.join(FILE_NAME)).expect("open a peer");
    let cells = level_1::cells(&peer);
    let [id, layout, level, mark] = level_1::meta(&peer);
    assert_eq!(level, 1, "the fixture's meta row stands at level 1");
    assert_eq!(
        fixture.entry.cause,
        Cause::Legacy,
        "a level 1 entry reads as legacy"
    );

    let store = SqliteStore::open(&dir, level_1::clock()).expect("the old store opens");
    assert_eq!(
        level_1::meta(&peer),
        [id, layout, 3, mark],
        "the peer reads level 3 before any commit"
    );
    let rows = fixture.records().map(|record| Versioned::new(record, 1));
    for row in &rows {
        let (key, kind) = (row.record().key(), row.record().kind());
        let got = store.get(&key).expect("a get");
        assert_eq!(got.as_ref(), Some(row), "get of {key:?}");
        assert_eq!(
            store.scan(kind).expect("a scan"),
            std::slice::from_ref(row),
            "{kind:?}"
        );
    }
    let delivered = store.event_by_delivery(&fixture.event.delivery_id);
    assert_eq!(delivered.expect("a delivery read").as_ref(), Some(&rows[0]));
    assert_eq!(
        level_1::cells(&peer),
        cells,
        "the open and the reads keep every cell"
    );

    let (event, entry) = fresh(&fixture);
    assert!(
        event.id < fixture.event.id && entry.id < fixture.entry.id,
        "each new key sorts before the old key of its kind"
    );
    let fenced = Transaction::new()
        .fence(fixture.task.id, fixture.task.fencing_token)
        .put(Record::TraceEntry(entry.clone()), Expect::Absent);
    store
        .commit(fenced)
        .expect("a commit fenced on the level 1 task lands");
    let handled = Event {
        status: EventStatus::Handled,
        ..fixture.event.clone()
    };
    let mixed = Transaction::new()
        .put(Record::Event(event.clone()), Expect::Absent)
        .put(Record::Event(handled.clone()), Expect::Version(1));
    store
        .commit(mixed)
        .expect("a new event and the handled old one land");
    let events = in_key_order(vec![
        Versioned::new(Record::Event(handled.clone()), 2),
        Versioned::new(Record::Event(event.clone()), 1),
    ]);
    let entries = in_key_order(vec![
        Versioned::new(Record::TraceEntry(fixture.entry.clone()), 1),
        Versioned::new(Record::TraceEntry(entry.clone()), 1),
    ]);
    let expected = [events, entries];
    assert_eq!(scans(&store), expected, "old and new rows in key order");
    drop(store);
    let again = SqliteStore::open(&dir, level_1::clock()).expect("the store opens again");
    assert_eq!(scans(&again), expected, "the same rows after a reopen");
    drop(again);

    let old_entry = body(&peer, &Key::TraceEntry(fixture.entry.id));
    assert_eq!(
        old_entry, fixture.entry_body,
        "the untouched entry keeps its body"
    );
    for (key, tag) in [
        (Key::Task(fixture.task.id), 1),
        (Key::TraceEntry(entry.id), 2),
        (Key::Event(event.id), 2),
    ] {
        assert_eq!(body(&peer, &key)[0], tag, "the first body byte of {key:?}");
    }
    let put_again = body(&peer, &Key::Event(fixture.event.id));
    assert_eq!(put_again[0], 2, "the handled event is written at level 2");
    assert_eq!(
        decode(RecordKind::Event, &put_again),
        Ok(Record::Event(handled)),
        "the event put again keeps its level 1 fields"
    );
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the peer");
    case.remove();
}

#[test]
fn a_level_1_entry_put_again_is_written_at_level_2_with_its_legacy_cause() {
    let mut case = case("old-store-entry-put-again");
    let dir = case.store("store");
    let fixture = level_1::build(&dir);
    let store = SqliteStore::open(&dir, level_1::clock()).expect("the old store opens");
    let key = Key::TraceEntry(fixture.entry.id);
    let read = store.get(&key).expect("a get");
    let old = Versioned::new(Record::TraceEntry(fixture.entry.clone()), 1);
    assert_eq!(read.as_ref(), Some(&old), "the level 1 entry reads filled");
    assert_eq!(fixture.entry.cause, Cause::Legacy);
    let ahead = Connection::open(dir.join(FILE_NAME)).expect("open a peer ahead of the put");
    assert_eq!(
        body(&ahead, &key),
        level_1::hex(level_1::TRACE_ENTRY_FULL),
        "ahead of the put the raised store holds the entry's level 1 bytes"
    );
    ahead
        .close()
        .map_err(|(_, error)| error)
        .expect("close the peer ahead of the put");
    store
        .commit(Transaction::new().put(old.record().clone(), Expect::Version(1)))
        .expect("the entry read from a level 1 body lands again");
    let again = Versioned::new(old.record().clone(), 2);
    assert_eq!(store.get(&key).expect("a get").as_ref(), Some(&again));
    drop(store);
    let peer = Connection::open(dir.join(FILE_NAME)).expect("open a peer");
    let put_again = body(&peer, &key);
    assert_eq!(put_again[0], 2, "the entry put again is written at level 2");
    assert_eq!(
        put_again.len(),
        fixture.entry_body.len() + 7,
        "the level 2 body holds the fill's seven bytes"
    );
    assert_eq!(
        decode(RecordKind::TraceEntry, &put_again).as_ref(),
        Ok(again.record()),
        "the entry put again keeps its level 1 fields and its legacy cause"
    );
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the peer");
    case.remove();
}

#[test]
fn an_old_store_under_a_held_write_lock_fails_busy_and_stays_at_level_1() {
    let mut case = case("old-store-held-lock");
    let dir = case.store("store");
    level_1::build(&dir);
    let path = dir.join(FILE_NAME);
    let writer = Connection::open(&path).expect("open a writer");
    let before = (level_1::meta(&writer), level_1::cells(&writer));
    assert_eq!(before.0[2], 1, "the fixture's meta row stands at level 1");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let connection = Connection::open(&path).expect("open");
    connection
        .busy_timeout(Duration::from_millis(1))
        .expect("set a short timeout");
    let refused = SqliteStore::from_connection(connection, level_1::clock())
        .expect_err("the raise needs the write lock a peer holds");
    assert!(
        matches!(
            refused,
            OpenError::Failed {
                step: "run the pending layout steps",
                class: ErrorClass::Busy,
                ..
            }
        ),
        "{refused:?}"
    );
    writer
        .execute_batch("ROLLBACK")
        .expect("release the write lock");
    assert_eq!(
        (level_1::meta(&writer), level_1::cells(&writer)),
        before,
        "the refused open writes nothing"
    );
    drop(
        SqliteStore::open(&dir, level_1::clock())
            .expect("the old store opens once the lock is free"),
    );
    let [id, layout, _, mark] = before.0;
    assert_eq!(
        (level_1::meta(&writer), level_1::cells(&writer)),
        ([id, layout, 3, mark], before.1),
        "the later open raises the store and keeps every cell"
    );
    writer
        .close()
        .map_err(|(_, error)| error)
        .expect("close the writer");
    case.remove();
}

#[test]
fn a_repeated_open_of_a_raised_store_changes_no_byte() {
    let mut case = case("old-store-reopen");
    let dir = case.store("store");
    level_1::build(&dir);
    drop(SqliteStore::open(&dir, level_1::clock()).expect("the open that raises"));
    let baseline = closed_files(&dir);
    assert_eq!(
        baseline.0,
        [FILE_NAME],
        "the closed store holds its main file alone"
    );
    let peer = Connection::open(dir.join(FILE_NAME)).expect("open a peer");
    assert_eq!(level_1::form_level(&peer), 3, "the baseline stands raised");
    let version = data_version(&peer);
    for _ in 0..2 {
        let store = SqliteStore::open(&dir, level_1::clock()).expect("open the raised store");
        store.now().expect("read the clock");
        assert_eq!(store.scan(RecordKind::Event).expect("a scan").len(), 1);
        drop(store);
    }
    assert_eq!(data_version(&peer), version, "no open commits a write");
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the peer");
    assert_eq!(
        closed_files(&dir),
        baseline,
        "the names and the main file's bytes"
    );
    case.remove();
}

/// `SPEND_FULL` matches the `Spend` entry with two holds of `LEVEL_1_GOLDENS` in
/// `crates/tod-core/src/records/form/tests.rs`.
const SPEND_FULL: &str = "\
    010902436f7272656c6174696f6e203030303805d804436f7272656c6174696f6e203030313807d90453636f706520696420\
    30303030303031436f6d706172746d656e742030303033c80101";

#[test]
fn a_store_at_level_2_opens_raised_and_its_level_1_spend_row_takes_a_call() {
    let mut case = case("old-store-spend");
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, level_1::clock()).expect("create the store"));
    let peer = Connection::open(dir.join(FILE_NAME)).expect("open a peer");
    let old = level_1::hex(SPEND_FULL);
    let key = decode(RecordKind::Spend, &old)
        .expect("the level 1 golden decodes")
        .key();
    peer.execute(
        "INSERT INTO record (kind, key, version, body) VALUES (?1, ?2, 1, ?3)",
        (key.kind().code(), key.to_bytes(), &old),
    )
    .expect("plant the level 1 row");
    peer.execute_batch("UPDATE meta SET form_level = 2")
        .expect("lower the store to level 2");

    let store = SqliteStore::open(&dir, level_1::clock()).expect("the level 2 store opens");
    assert_eq!(level_1::form_level(&peer), 3, "the open raises the store");
    assert_eq!(body(&peer, &key), old, "the open keeps the body");
    let row = store.get(&key).expect("a get").expect("the spend row");
    let Record::Spend(mut spend) = row.into_record() else {
        panic!("a spend row stands under a spend key");
    };
    let held: Vec<_> = spend
        .holds
        .iter()
        .map(|hold| (hold.amount.billionths(), hold.call))
        .collect();
    assert_eq!(held, [(5, None), (7, None)]);

    let run = RunId::mint(Timestamp::from_millis(level_1::CREATED_AT), 3).expect("a run id");
    spend.holds[1].call = Some((run, 300));
    let spend = Record::Spend(spend);
    let put = Transaction::new().put(spend.clone(), Expect::Version(1));
    store.commit(put).expect("the row with a call lands");
    drop(store);
    assert_eq!(body(&peer, &key)[0], 3, "the put writes level 3");
    let store = SqliteStore::open(&dir, level_1::clock()).expect("the raised store opens");
    let read = store.get(&key).expect("a get");
    assert_eq!(read, Some(Versioned::new(spend, 2)));
    drop(store);
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the peer");
    case.remove();
}
