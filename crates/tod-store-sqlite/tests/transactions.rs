//! Each case installs its hooks on the caller's connection before `from_connection` and arms them after
//! adoption.

mod scratch;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, Record, RecordKind, RecordStore,
    Transaction,
};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
    EventKind, Key, NoteId, SchemaVersion, ScopeId, Serves, SourceCursor, SourceId, Subject,
    SubjectId, SubjectKind, Task, TaskId, Timestamp, Trigger, Wait,
};
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, Phase, SqliteStore};

use crate::scratch::Scratch;

/// The busy timeout of a handle that `open` builds.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

fn clock() -> HostClock {
    Arc::new(tod_store_sqlite::system_clock)
}

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn put(record: Record) -> Transaction {
    Transaction::new().put(record, Expect::Absent)
}

fn fault_of(store: &SqliteStore) -> Option<(Phase, ErrorClass, i32)> {
    store
        .fault()
        .map(|fault| (fault.phase(), fault.class(), fault.code()))
}

/// The cases that `fresh` started and `remove` has yet to end, each under the store directory `fresh` returned.
static CASES: Mutex<Vec<(PathBuf, Scratch)>> = Mutex::new(Vec::new());

fn cases() -> std::sync::MutexGuard<'static, Vec<(PathBuf, Scratch)>> {
    CASES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn fresh(name: &str) -> PathBuf {
    let mut case = Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        &format!("transactions-{name}"),
    );
    let dir = case.store("store");
    cases().push((dir.clone(), case));
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store
        .commit(put(subject(1)))
        .expect("the held record lands");
    dir
}

/// Ends the case that `fresh` started for `store`: its teardown unlinks the store's files by name and removes
/// `store` and the case's directory, each empty.
fn remove(store: &Path) {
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

/// The hooks a case arms after adoption: which transaction statement the authorizer answers, with what, and
/// a count of the statements the connection prepares while counting is on.
#[derive(Default)]
struct Hooks {
    target: AtomicU8,
    deny: AtomicBool,
    counting: AtomicBool,
    prepared: AtomicUsize,
    refuse_commit: AtomicBool,
    interrupt: AtomicBool,
    deny_mark: AtomicBool,
}

const BEGIN: u8 = 1;
const COMMIT: u8 = 2;
const ROLLBACK: u8 = 3;

fn adopt(dir: &Path, clock: HostClock) -> (SqliteStore, Arc<Hooks>) {
    let hooks = Arc::new(Hooks::default());
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("the case's connection");
    let seen = Arc::clone(&hooks);
    let authorizer = move |context: AuthContext<'_>| {
        if seen.counting.load(Ordering::SeqCst) {
            seen.prepared.fetch_add(1, Ordering::SeqCst);
        }
        let marks = matches!(
            context.action,
            AuthAction::Update {
                table_name: "meta",
                ..
            }
        );
        if marks && seen.deny_mark.load(Ordering::SeqCst) {
            return Authorization::Deny;
        }
        let target = match context.action {
            AuthAction::Transaction { operation } => match operation {
                TransactionOperation::Begin => BEGIN,
                TransactionOperation::Rollback => ROLLBACK,
                _ => COMMIT,
            },
            _ => 0,
        };
        let armed = seen.target.load(Ordering::SeqCst);
        if armed == 0 || armed != target {
            Authorization::Allow
        } else if seen.deny.load(Ordering::SeqCst) {
            Authorization::Deny
        } else {
            Authorization::Ignore
        }
    };
    connection
        .authorizer(Some(authorizer))
        .expect("install the authorizer");
    let refuse = Arc::clone(&hooks);
    connection
        .commit_hook(Some(move || refuse.refuse_commit.load(Ordering::SeqCst)))
        .expect("install the commit hook");
    let interrupt = Arc::clone(&hooks);
    connection
        .progress_handler(1, Some(move || interrupt.interrupt.load(Ordering::SeqCst)))
        .expect("install the progress handler");
    let store = SqliteStore::from_connection(connection, clock).expect("adopt the connection");
    (store, hooks)
}

/// A peer commits within its busy timeout and finds `absent` missing, before any further call on the failed
/// handle, so no transaction of that handle holds the write lock or a staged put.
fn peer_commits(dir: &Path, absent: &Record, fresh: Record, rule: &str) {
    let peer = SqliteStore::open(dir, clock()).expect("a peer");
    let started = Instant::now();
    assert_eq!(
        peer.commit(put(fresh)),
        Ok(()),
        "{rule}: the write lock is free"
    );
    assert!(
        started.elapsed() < BUSY_TIMEOUT,
        "{rule}: within the busy timeout"
    );
    assert_eq!(
        peer.get(&absent.key()),
        Ok(None),
        "{rule}: no staged put is visible"
    );
}

/// An ignored `BEGIN` or `COMMIT` returns no error and leaves the autocommit state as it was. The commit
/// returns `Unavailable`, quarantines the handle with class `Other` and code 0 at that phase, and leaves no
/// transaction open and no put visible to a peer.
#[test]
fn a_transaction_statement_that_changes_no_state_quarantines() {
    for (target, phase, conflicting) in
        [(BEGIN, Phase::Begin, true), (COMMIT, Phase::Commit, false)]
    {
        let dir = fresh("ignored-boundary");
        let (store, hooks) = adopt(&dir, clock());
        hooks.target.store(target, Ordering::SeqCst);
        let mut transaction = put(subject(2));
        if conflicting {
            transaction = transaction.put(subject(1), Expect::Absent);
        }
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Unavailable),
            "{phase}"
        );
        peer_commits(&dir, &subject(2), subject(3), &format!("{phase}"));
        assert_eq!(fault_of(&store), Some((phase, ErrorClass::Other, 0)));
        drop(store);
        remove(&dir);
    }
}

/// A `ROLLBACK` that an authorizer ignores or denies leaves the transaction open after a refused put. The
/// handle closes its connection in the failing call, so a peer commits within its busy timeout and sees no
/// staged put; every later read, `now` and commit on the handle refuses, each read by name, and its fault
/// names the rollback, the first error.
#[test]
fn a_rollback_that_leaves_the_transaction_open_retires_the_connection() {
    for (deny, code) in [(false, 0), (true, 23)] {
        let dir = fresh("open-after-rollback");
        let (store, hooks) = adopt(&dir, clock());
        let connection = Connection::open(dir.join(FILE_NAME)).expect("the peer's connection");
        connection
            .busy_timeout(Duration::ZERO)
            .expect("no busy timeout");
        let peer = SqliteStore::from_connection(connection, clock()).expect("a peer");
        hooks.deny.store(deny, Ordering::SeqCst);
        hooks.target.store(ROLLBACK, Ordering::SeqCst);
        let transaction = put(subject(2)).put(subject(1), Expect::Absent);
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Unavailable),
            "deny {deny}"
        );
        assert_eq!(
            peer.commit(put(subject(5))),
            Ok(()),
            "deny {deny}: the failing call freed the write lock"
        );
        drop(peer);
        peer_commits(&dir, &subject(2), subject(3), &format!("deny {deny}"));
        let read = store
            .get(&subject(1).key())
            .expect_err("a retired handle reads nothing");
        assert_eq!(read.kind(), PortErrorKind::Unavailable);
        assert!(read.detail().contains("closed its connection"), "{read:?}");
        let clock = store.now().expect_err("a retired handle reads no clock");
        assert!(
            clock.detail().contains("closed its connection"),
            "{clock:?}"
        );
        let refusals = retired_reads(&store);
        for refusal in refusals {
            let refusal = refusal.expect_err("a retired handle reads nothing");
            assert_eq!(refusal.kind(), PortErrorKind::Unavailable);
            assert!(
                refusal.detail().contains("closed its connection"),
                "{refusal:?}"
            );
        }
        assert_eq!(store.commit(put(subject(4))), Err(CommitError::Unavailable));
        assert_eq!(
            fault_of(&store),
            Some((Phase::Rollback, ErrorClass::Other, code)),
            "the first error stays the fault"
        );
        drop(store);
        remove(&dir);
    }
}

/// An engine error inside the transaction, the clock mark's update that the authorizer denies (code 23), stands
/// before the `ROLLBACK`. Where the `ROLLBACK` succeeds the handle is quarantined and still reads. Where the
/// `ROLLBACK` is ignored or denied and leaves the transaction open, the handle closes its connection, a peer
/// commits, and the fault stays the first error, the clock mark's, with the rollback's error dropped.
#[test]
fn a_failed_rollback_after_an_engine_error_keeps_the_first_fault() {
    for (target, deny) in [(0, false), (ROLLBACK, false), (ROLLBACK, true)] {
        let rule = format!("rollback target {target}, deny {deny}");
        let dir = fresh("fault-then-rollback");
        let (store, hooks) = adopt(&dir, clock());
        hooks.deny_mark.store(true, Ordering::SeqCst);
        hooks.deny.store(deny, Ordering::SeqCst);
        hooks.target.store(target, Ordering::SeqCst);
        assert_eq!(
            store.commit(put(subject(2))),
            Err(CommitError::Unavailable),
            "{rule}"
        );
        hooks.deny_mark.store(false, Ordering::SeqCst);
        peer_commits(&dir, &subject(2), subject(3), &rule);
        assert_eq!(
            fault_of(&store),
            Some((Phase::ClockMark, ErrorClass::Other, 23)),
            "{rule}: the first error stays the fault"
        );
        let read = store.get(&subject(3).key());
        if target == 0 {
            assert_eq!(
                read.map(|row| row.is_some()),
                Ok(true),
                "{rule}: the quarantined handle reads the peer's commit"
            );
        } else {
            let read = read.expect_err("a retired handle reads nothing");
            assert!(read.detail().contains("closed its connection"), "{read:?}");
        }
        assert_eq!(store.commit(put(subject(4))), Err(CommitError::Unavailable));
        assert_eq!(
            fault_of(&store),
            Some((Phase::ClockMark, ErrorClass::Other, 23)),
            "{rule}: a later commit leaves the fault"
        );
        drop(store);
        remove(&dir);
    }
}

/// `scan` and the four indexed reads, each with its result reduced to whether it answered.
fn retired_reads(store: &SqliteStore) -> [Result<(), PortError>; 5] {
    let at = Timestamp::from_millis(1_700_000_000_000);
    let source = SourceId::new("source").expect("a valid source");
    let delivery = DeliveryId::new(
        source.clone(),
        DeliveryKey::new("key").expect("a valid key"),
    );
    let correlation = CorrelationId::mint(at, 1).expect("an id time inside the id range");
    let task = TaskId::mint(at, 1).expect("an id time inside the id range");
    let page = PageLimit::new(8).expect("a page limit inside the bound");
    [
        store.scan(RecordKind::Subject).map(drop),
        store.event_by_delivery(&delivery).map(drop),
        store.pending_event_summary(&source).map(drop),
        store
            .pending_events_by_correlation(correlation, None, page)
            .map(drop),
        store.open_waits_of_task(task, None, page).map(drop),
    ]
}

/// SQLite calls the authorizer while it prepares a statement, so a count of 0 shows that a commit ran no
/// statement: an invalid one, one whose put `encode` refuses, one past the engine's clock integer, one on a
/// quarantined handle, and `fault()`. A read on the same handle counts, which shows the count sees the
/// connection. A read that meets damage later keeps the first fault.
#[test]
fn a_refused_commit_runs_no_statement_and_the_first_fault_stays() {
    let dir = fresh("no-statement");
    let (store, hooks) = adopt(&dir, clock());
    let counted = |run: &dyn Fn()| {
        hooks.prepared.store(0, Ordering::SeqCst);
        hooks.counting.store(true, Ordering::SeqCst);
        run();
        hooks.counting.store(false, Ordering::SeqCst);
        hooks.prepared.load(Ordering::SeqCst)
    };
    let Record::Subject(mut later) = subject(2) else {
        unreachable!("a subject")
    };
    later.schema_version = SchemaVersion::INITIAL
        .successor()
        .expect("a later schema version");
    let refused = [
        put(subject(2)).put(subject(2), Expect::Absent),
        put(Record::Subject(later)),
    ];
    for transaction in refused {
        let ran =
            counted(&|| assert_eq!(store.commit(transaction.clone()), Err(CommitError::Invalid)));
        assert_eq!(ran, 0, "an invalid commit prepares nothing");
    }
    let read = counted(&|| assert!(store.get(&subject(1).key()).is_ok_and(|row| row.is_some())));
    assert!(read > 0, "a read on the same handle prepares a statement");
    hooks.refuse_commit.store(true, Ordering::SeqCst);
    assert_eq!(store.commit(put(subject(2))), Err(CommitError::Unavailable));
    hooks.refuse_commit.store(false, Ordering::SeqCst);
    let first = Some((Phase::Commit, ErrorClass::Other, 531));
    let ran = counted(&|| {
        for draw in 3..6 {
            assert_eq!(
                store.commit(put(subject(draw))),
                Err(CommitError::Unavailable)
            );
            assert_eq!(fault_of(&store), first);
        }
    });
    assert_eq!(ran, 0, "a quarantined handle prepares nothing");
    let read = counted(&|| assert!(store.get(&subject(1).key()).is_ok()));
    assert!(read > 0, "the quarantined handle still reads");
    Connection::open(dir.join(FILE_NAME))
        .and_then(|peer| peer.execute_batch("UPDATE record SET body = x'00ff'"))
        .expect("damage the body");
    assert!(store.get(&subject(1).key()).is_err(), "the damaged body");
    assert_eq!(fault_of(&store), first, "the first fault stays");
    drop(store);

    let (ahead, hooks) = adopt(&dir, Arc::new(|| Timestamp::from_millis(u64::MAX)));
    assert_eq!(ahead.now(), Ok(Timestamp::from_millis(u64::MAX)));
    hooks.counting.store(true, Ordering::SeqCst);
    assert_eq!(ahead.commit(put(subject(7))), Err(CommitError::Unavailable));
    hooks.counting.store(false, Ordering::SeqCst);
    assert_eq!(
        hooks.prepared.load(Ordering::SeqCst),
        0,
        "a reading past the engine integer begins nothing"
    );
    assert_eq!(ahead.fault(), None);
    drop(ahead);
    remove(&dir);
}

/// An interrupted read returns `Unavailable` and leaves the handle usable.
#[test]
fn an_interrupted_read_leaves_the_handle_usable() {
    let dir = fresh("interrupted");
    let (store, hooks) = adopt(&dir, clock());
    hooks.interrupt.store(true, Ordering::SeqCst);
    let read = store
        .get(&subject(1).key())
        .expect_err("an interrupted read");
    hooks.interrupt.store(false, Ordering::SeqCst);
    assert_eq!(read.kind(), PortErrorKind::Unavailable);
    assert_eq!(
        read.detail(),
        "read failed: other error, code 9",
        "the detail names the step, the class and the engine's code, with no message text"
    );
    assert_eq!(store.fault(), None, "an interrupt quarantines nothing");
    assert_eq!(store.commit(put(subject(2))), Ok(()), "the handle commits");
    drop(store);
    remove(&dir);
}

#[test]
fn a_newer_body_is_refused_only_if_its_key_decodes() {
    let dir = fresh("newer-body-key");
    let peer = Connection::open(dir.join(FILE_NAME)).expect("open the fixture");
    let mut body = tod_core::records::encode(&subject(1)).expect("encode the fixture");
    assert_eq!(body[0], 1);
    body[0] = 2;
    assert_eq!(peer.execute("UPDATE record SET body = ?1", [body]), Ok(1));
    let (store, _) = adopt(&dir, clock());
    let scan = || {
        store
            .scan(RecordKind::Subject)
            .expect_err("a newer body")
            .kind()
    };
    assert_eq!(scan(), PortErrorKind::Refused);
    assert_eq!(store.fault(), None);

    assert_eq!(peer.execute("UPDATE record SET key = x'01'", []), Ok(1));
    assert_eq!(scan(), PortErrorKind::Unavailable);
    assert_eq!(
        fault_of(&store).map(|(phase, class, _)| (phase, class)),
        Some((Phase::Read, ErrorClass::Corrupt))
    );
    drop((peer, store));
    remove(&dir);
}

/// A cursor row whose stored key is zero-length answers the first page of `Source`, and the page behind a cursor of
/// an earlier kind, as damage: `Unavailable` with the handle quarantined, the reply `scan` gives the same row.
#[test]
fn an_empty_cursor_key_reads_as_damage() {
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let source = SourceId::new("feed").expect("a valid source name");
    let cursor = SourceCursor::new(source, 60_000, scope, CompartmentId::of(scope), at);
    let earlier = Key::Scope(scope);
    assert!(
        earlier.kind() < RecordKind::SourceCursor,
        "a cursor of an earlier kind"
    );
    for after in [None, Some(&earlier)] {
        let dir = fresh("empty-cursor-key");
        let (store, _) = adopt(&dir, clock());
        assert_eq!(
            store.commit(put(Record::SourceCursor(cursor.clone()))),
            Ok(())
        );
        let page = store.records_with(&IndexEntry::Source, after, PageLimit::MAX);
        assert_eq!(page.map(|rows| rows.len()), Ok(1), "the stored cursor");
        drop(store);
        let code = RecordKind::SourceCursor.code();
        Connection::open(dir.join(FILE_NAME))
            .and_then(|peer| {
                peer.execute_batch(&format!("UPDATE record SET key = x'' WHERE kind = {code}"))
            })
            .expect("empty the cursor's key");
        let (store, _) = adopt(&dir, clock());
        let read = store
            .records_with(&IndexEntry::Source, after, PageLimit::MAX)
            .expect_err("a zero-length key is damage");
        assert_eq!(read.kind(), PortErrorKind::Unavailable);
        assert!(store.fault().is_some(), "the damage quarantines the handle");
        let (scanned, _) = adopt(&dir, clock());
        let scan = scanned.scan(RecordKind::SourceCursor);
        assert_eq!(
            scan.map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        drop((store, scanned));
        remove(&dir);
    }
}

/// A due row whose stored key is zero-length answers each due read that reaches its time as damage: the first
/// page, where its time cell is zero-length too, the page behind a cursor of an earlier kind at its time, and the
/// page behind a cursor of a later kind at the millisecond before it. Each read is `Unavailable` with the handle
/// quarantined at a read, the reply `scan` gives the same row.
#[test]
fn an_empty_due_key_reads_as_damage() {
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let compartment = CompartmentId::of(scope);
    let task = Task::new(
        TaskId::mint(at, 2).expect("an id time inside the id range"),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    let correlation = CorrelationId::mint(at, 3).expect("an id time inside the id range");
    let deadline = Timestamp::from_millis(1_700_000_060_000);
    let wait = Wait::new(
        correlation,
        task.id,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
        scope,
        compartment,
        at,
    );
    let rows = [
        (
            DueIndex::ClaimableFrom,
            "claimable_from",
            Record::Task(task.clone()),
        ),
        (
            DueIndex::OpenWaitDeadline,
            "open_wait_deadline",
            Record::Wait(wait),
        ),
    ];
    for (index, column, record) in rows {
        let kind = index.kind();
        let due = index.time_of(&record).expect("the row is due at a time");
        let before = Timestamp::from_millis(due.as_millis() - 1);
        let (earlier, later) = (
            Key::Scope(scope),
            Key::Note(NoteId::mint(at, 4).expect("an id time inside the id range")),
        );
        assert!(earlier.kind() < kind && kind < later.kind(), "{kind:?}");
        let starts = [
            (None, format!("key = x'', {column} = x''")),
            (Some((due, earlier)), "key = x''".to_owned()),
            (Some((before, later)), "key = x''".to_owned()),
        ];
        for (after, edit) in starts {
            let dir = fresh("empty-due-key");
            let (store, _) = adopt(&dir, clock());
            assert_eq!(store.commit(put(record.clone())), Ok(()));
            let read =
                |store: &SqliteStore| store.records_due(index, due, after.as_ref(), PageLimit::MAX);
            let page = read(&store).map(|rows| rows.len());
            assert_eq!(page, Ok(1), "{kind:?} after {after:?}: the stored row");
            drop(store);
            let code = kind.code();
            Connection::open(dir.join(FILE_NAME))
                .and_then(|peer| {
                    peer.execute_batch(&format!("UPDATE record SET {edit} WHERE kind = {code}"))
                })
                .expect("empty the row's key");
            let (store, _) = adopt(&dir, clock());
            let damaged = read(&store)
                .map(|rows| rows.len())
                .map_err(|error| error.kind());
            assert_eq!(
                damaged,
                Err(PortErrorKind::Unavailable),
                "{kind:?} after {after:?}: a zero-length key is damage"
            );
            assert_eq!(
                fault_of(&store).map(|(phase, class, _)| (phase, class)),
                Some((Phase::Read, ErrorClass::Corrupt)),
                "{kind:?} after {after:?}: the damage quarantines the handle"
            );
            let (scanned, _) = adopt(&dir, clock());
            let scan = scanned.scan(kind).map_err(|error| error.kind());
            assert_eq!(scan, Err(PortErrorKind::Unavailable), "{kind:?}: scan");
            drop((store, scanned));
            remove(&dir);
        }
    }
}

/// A row whose stored key is zero-length answers each other paged read as damage on its first page, and the
/// column read of `records_with` also behind a cursor of an earlier kind: the pending events of a correlation, the
/// open waits of a task, and the waits of a task by their column. Each read finds the row before the edit, and
/// each damaged read starts on a handle with no fault and ends `Unavailable` with the handle quarantined at a read.
#[test]
fn an_empty_key_reads_as_damage_in_every_paged_read() {
    let at = Timestamp::from_millis(1_700_000_000_000);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id time inside the id range");
    let correlation = CorrelationId::mint(at, 3).expect("an id time inside the id range");
    let source = SourceId::new("feed").expect("a valid source name");
    let delivery = DeliveryId::new(source, DeliveryKey::new("one").expect("a valid key"));
    let mut event = Event::new(
        EventId::mint(at, 4).expect("an id time inside the id range"),
        delivery,
        EventKind::new("build").expect("a valid label"),
        ContentHash::of(b"one"),
        scope,
        compartment,
        at,
    );
    event.correlation_id = Some(correlation);
    let wait = Wait::new(
        CorrelationId::mint(at, 5).expect("an id time inside the id range"),
        task,
        Trigger::CompletionEvent,
        at,
        CancelRule::WithTask,
        scope,
        compartment,
        at,
    );
    let earlier = Key::Scope(scope);
    type Read<'a> = Box<dyn Fn(&SqliteStore) -> Result<usize, PortErrorKind> + 'a>;
    let count =
        |rows: Result<Vec<_>, PortError>| rows.map(|rows| rows.len()).map_err(|error| error.kind());
    let reads: [(&str, Record, Read<'_>); 4] = [
        (
            "the pending events of a correlation",
            Record::Event(event),
            Box::new(move |store| {
                count(store.pending_events_by_correlation(correlation, None, PageLimit::MAX))
            }),
        ),
        (
            "the open waits of a task",
            Record::Wait(wait.clone()),
            Box::new(move |store| count(store.open_waits_of_task(task, None, PageLimit::MAX))),
        ),
        (
            "the waits of a task by their column",
            Record::Wait(wait.clone()),
            Box::new(move |store| {
                count(store.records_with(&IndexEntry::WaitTask(task), None, PageLimit::MAX))
            }),
        ),
        (
            "the waits of a task by their column behind a cursor of an earlier kind",
            Record::Wait(wait),
            Box::new(|store| {
                let after = Some(&earlier);
                count(store.records_with(&IndexEntry::WaitTask(task), after, PageLimit::MAX))
            }),
        ),
    ];
    for (name, record, read) in reads {
        let dir = fresh("empty-key");
        let (store, _) = adopt(&dir, clock());
        assert_eq!(store.commit(put(record.clone())), Ok(()));
        assert_eq!(read(&store), Ok(1), "{name}: the stored row");
        drop(store);
        let code = record.key().kind().code();
        Connection::open(dir.join(FILE_NAME))
            .and_then(|peer| {
                peer.execute_batch(&format!("UPDATE record SET key = x'' WHERE kind = {code}"))
            })
            .expect("empty the row's key");
        let (store, _) = adopt(&dir, clock());
        assert_eq!(store.fault(), None, "{name}: a fresh handle");
        assert_eq!(
            read(&store),
            Err(PortErrorKind::Unavailable),
            "{name}: a zero-length key is damage"
        );
        assert_eq!(
            fault_of(&store).map(|(phase, class, _)| (phase, class)),
            Some((Phase::Read, ErrorClass::Corrupt)),
            "{name}: the damage quarantines the handle"
        );
        drop(store);
        remove(&dir);
    }
}

/// A handle with a busy timeout of 500 ms. A second connection holds the write lock from before each commit
/// and releases it after the stated time.
///
/// With 0 further starts and a hold of 1,000 ms, the commit returns `Unavailable` with `fault()` none and the
/// record stays absent. With 1 further start and a hold of 700 ms, the commit applies in its second start.
/// With 1 further start and a hold of 2,000 ms, the commit returns `Unavailable` after both starts, at least
/// 1,000 ms, with `fault()` none and the record absent, and the same transaction applies once the lock is
/// free.
#[test]
fn a_busy_start_is_asked_again_for_the_rounds_set() {
    let dir = fresh("again");
    let open = |rounds: u32| {
        let connection = Connection::open(dir.join(FILE_NAME)).expect("the case's connection");
        connection
            .busy_timeout(Duration::from_millis(500))
            .expect("a busy timeout of 500 ms");
        let adopted = SqliteStore::from_connection(connection, clock()).expect("adopt");
        adopted.asking_again(rounds)
    };
    let hold = |millis: u64| {
        let blocker = Connection::open(dir.join(FILE_NAME)).expect("the blocker's connection");
        blocker
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(millis));
            blocker
                .execute_batch("ROLLBACK")
                .expect("release the write lock");
        })
    };
    let once = open(0);
    let held = hold(1_000);
    assert_eq!(
        once.commit(put(subject(2))),
        Err(CommitError::Unavailable),
        "one start under a hold"
    );
    assert_eq!(once.fault(), None, "a busy start quarantines nothing");
    held.join().expect("the blocker ends");
    assert_eq!(once.get(&subject(2).key()), Ok(None), "nothing was put");
    drop(once);

    let twice = open(1);
    let held = hold(700);
    assert_eq!(
        twice.commit(put(subject(2))),
        Ok(()),
        "the second start finds the lock free"
    );
    held.join().expect("the blocker ends");
    let stored = twice.get(&subject(2).key()).expect("a read");
    assert_eq!(
        stored.map(|row| row.version()),
        Some(1),
        "the put landed once"
    );

    let held = hold(2_000);
    let started = Instant::now();
    assert_eq!(
        twice.commit(put(subject(3))),
        Err(CommitError::Unavailable),
        "both starts under a hold"
    );
    assert!(
        started.elapsed() >= Duration::from_millis(1_000),
        "two starts of 500 ms each: {:?}",
        started.elapsed()
    );
    assert_eq!(twice.fault(), None, "two busy starts quarantine nothing");
    held.join().expect("the blocker ends");
    assert_eq!(twice.get(&subject(3).key()), Ok(None), "nothing was put");
    assert_eq!(
        twice.commit(put(subject(3))),
        Ok(()),
        "the same transaction applies once the lock is free"
    );
    drop(twice);
    remove(&dir);
}
