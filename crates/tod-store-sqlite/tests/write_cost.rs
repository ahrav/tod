//! Counts engine steps of commits on two stores with equal current state: store A after `HISTORY` history
//! commits, store B after ten times as many. Each commit's counts differ by at most `SLACK` between the
//! stores. Scanning either events or tasks takes over `SLACK` additional steps on store B, so a commit
//! statement that walks either kind fails the bound.
//!
//! Measured keys sort behind the history's keys of their kind, so a key-order walk that stops at its first
//! match still crosses the history.

mod scratch;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tod_core::ports::record_store::{
    CommitError, Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
    Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus,
    FencingToken, Key, ScopeId, Serves, SourceId, Task, TaskId, TaskState, Timestamp,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;
/// Base time for measured record IDs.
const LATE: u64 = AT + 1_000_000_000;
/// Store A's history commits.
const HISTORY: usize = 10;
/// Events per history commit; each commit also holds half as many tasks.
const EVENTS: usize = 40;
const SLACK: u64 = 64;

fn fixed(millis: u64) -> HostClock {
    Arc::new(move || Timestamp::from_millis(millis))
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

/// Counts the connection's progress callbacks at period 1: about one per virtual-machine step.
fn count_operations(connection: &mut Connection) -> Arc<AtomicU64> {
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let count = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    operations
}

struct Mint {
    count: u64,
    scope: ScopeId,
    source: SourceId,
}

impl Mint {
    fn new() -> Self {
        let scope = ScopeId::mint(at(AT), 1).expect("an id time inside the id range");
        let source = SourceId::new("source-a").expect("a valid source");
        Self {
            count: 1,
            scope,
            source,
        }
    }

    fn next(&mut self, base: u64) -> (Timestamp, u128) {
        self.count += 1;
        (at(base + self.count), u128::from(self.count))
    }

    fn task(&mut self, base: u64) -> Task {
        let (time, draw) = self.next(base);
        let id = TaskId::mint(time, draw).expect("an id time inside the id range");
        let compartment = CompartmentId::of(self.scope);
        Task::new(id, Serves::Goal, self.scope, compartment, at(AT))
    }

    fn event(&mut self, base: u64, status: EventStatus) -> Event {
        let (time, draw) = self.next(base);
        let id = EventId::mint(time, draw).expect("an id time inside the id range");
        let key = DeliveryKey::new(&format!("delivery-{draw}")).expect("a valid key");
        let delivery = DeliveryId::new(self.source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&draw.to_le_bytes());
        let compartment = CompartmentId::of(self.scope);
        let mut event = Event::new(id, delivery, kind, hash, self.scope, compartment, at(AT));
        event.status = status;
        event
    }
}

/// `state` seeds two tasks and three events; `commits` uses `fresh` for inserts and `absent` for missing-key
/// cases.
struct Current {
    fenced: Task,
    claimed: Task,
    updated: Event,
    checked: Event,
    held: Event,
    fresh: [Event; 2],
    absent: (Key, TaskId),
}

impl Current {
    fn new(mint: &mut Mint) -> Self {
        let mut event = || mint.event(LATE, EventStatus::Pending);
        let (updated, checked, held) = (event(), event(), event());
        let (fresh, absent) = ([event(), event()], Key::Event(event().id));
        Self {
            fenced: mint.task(LATE),
            claimed: mint.task(LATE),
            updated,
            checked,
            held,
            fresh,
            absent: (absent, mint.task(LATE).id),
        }
    }

    fn state(&self) -> Transaction {
        let tasks = [&self.fenced, &self.claimed].map(|task| Record::Task(task.clone()));
        let events = [&self.updated, &self.checked, &self.held];
        let events = events.map(|event| Record::Event(event.clone()));
        tasks
            .into_iter()
            .chain(events)
            .fold(Transaction::new(), |transaction, record| {
                transaction.put(record, Expect::Absent)
            })
    }

    /// The measured commits in order: seven that land, then six refusals.
    fn commits(&self) -> Vec<(&'static str, Transaction)> {
        let put = |record: Record, expect| Transaction::new().put(record, expect);
        let mut handled = self.updated.clone();
        handled.status = EventStatus::Handled;
        let mut done = self.claimed.clone();
        done.state = TaskState::Done;
        let token = FencingToken::INITIAL;
        let other = token.successor().expect("a token past the first");
        let (checked, held) = (Key::Event(self.checked.id), Key::Event(self.held.id));
        let step = Transaction::new()
            .fence(self.fenced.id, token)
            .check(checked.clone(), Expect::Version(1))
            .put(Record::Event(self.fresh[1].clone()), Expect::Absent)
            .put(Record::Event(self.updated.clone()), Expect::Version(2));
        let check = |key: &Key, expect| Transaction::new().check(key.clone(), expect);
        let fence = |task, token| Transaction::new().fence(task, token);
        vec![
            (
                "insert",
                put(Record::Event(self.fresh[0].clone()), Expect::Absent),
            ),
            (
                "update of an event",
                put(Record::Event(handled), Expect::Version(1)),
            ),
            (
                "update of a task",
                put(Record::Task(done), Expect::Version(1)),
            ),
            ("check of a held key", check(&checked, Expect::Version(1))),
            (
                "check of an absent key",
                check(&self.absent.0, Expect::Absent),
            ),
            ("fence", fence(self.fenced.id, token)),
            ("fence, check, insert and update", step),
            (
                "insert on a held key",
                put(Record::Event(self.held.clone()), Expect::Absent),
            ),
            (
                "update under a stale version",
                put(Record::Event(self.held.clone()), Expect::Version(7)),
            ),
            (
                "check under a stale version",
                check(&checked, Expect::Version(9)),
            ),
            (
                "check of a held key as absent",
                check(&held, Expect::Absent),
            ),
            ("fence under another token", fence(self.fenced.id, other)),
            ("fence of an absent task", fence(self.absent.1, token)),
        ]
    }

    fn keys(&self) -> Vec<Key> {
        let tasks = [self.fenced.id, self.claimed.id, self.absent.1].map(Key::Task);
        let events = [&self.updated, &self.checked, &self.held]
            .into_iter()
            .chain(&self.fresh);
        let mut keys: Vec<Key> = events.map(|event| Key::Event(event.id)).collect();
        keys.extend(tasks);
        keys.push(self.absent.0.clone());
        keys
    }
}

fn history(mint: &mut Mint) -> Transaction {
    let mut transaction = Transaction::new();
    for n in 0..EVENTS {
        let status = if n % 2 == 0 {
            EventStatus::Pending
        } else {
            EventStatus::Handled
        };
        transaction = transaction.put(Record::Event(mint.event(AT, status)), Expect::Absent);
        if n % 2 == 0 {
            transaction = transaction.put(Record::Task(mint.task(AT)), Expect::Absent);
        }
    }
    transaction
}

struct Measured {
    answers: Vec<Result<(), CommitError>>,
    rows: Vec<Option<Versioned>>,
    costs: Vec<u64>,
    scans: [u64; 2],
}

fn answers(store: &dyn RecordStore, current: &Current, mut after_each: impl FnMut()) -> Measured {
    let mut answers = Vec::new();
    for (_, transaction) in current.commits() {
        answers.push(store.commit(transaction));
        after_each();
    }
    let keys = current.keys();
    let rows = keys.iter().map(|key| store.get(key));
    let rows = rows.collect::<Result<_, _>>().expect("get answers");
    Measured {
        answers,
        rows,
        costs: Vec::new(),
        scans: [0; 2],
    }
}

fn measure(dir: &Path, current: &Current) -> Measured {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store file");
    let operations = count_operations(&mut connection);
    let store = SqliteStore::from_connection(connection, fixed(AT)).expect("open the store");
    operations.store(0, Ordering::Relaxed);
    let mut costs = Vec::new();
    let mut measured = answers(&store, current, || {
        costs.push(operations.swap(0, Ordering::Relaxed));
    });
    operations.store(0, Ordering::Relaxed);
    measured.costs = costs;
    measured.scans = [RecordKind::Event, RecordKind::Task].map(|kind| {
        let scanned = store.scan(kind).expect("the control scan answers");
        assert!(scanned.len() > 2, "the control scan reads the history");
        operations.swap(0, Ordering::Relaxed)
    });
    measured
}

#[test]
fn a_commit_costs_alike_after_ten_times_the_rows() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "write-cost");
    let (a, b) = (case.store("a"), case.store("b"));
    let mut mint = Mint::new();
    let current = Current::new(&mut mint);
    let memory = InMemoryRecordStore::new();
    memory
        .commit(current.state())
        .expect("the current state lands");
    for (dir, commits) in [(&a, HISTORY), (&b, 10 * HISTORY)] {
        let store = SqliteStore::create(dir, fixed(AT)).expect("create");
        store
            .commit(current.state())
            .expect("the current state lands");
        for _ in 0..commits {
            store
                .commit(history(&mut mint))
                .expect("a history commit lands");
        }
    }
    let (short, long) = (measure(&a, &current), measure(&b, &current));
    let expected = answers(&memory, &current, || {});
    let names: Vec<&str> = current.commits().iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), 13, "seven commits and six refusals");
    let landed = expected.answers.iter().filter(|answer| answer.is_ok());
    assert_eq!(landed.count(), 7, "the first seven commits land");
    assert!(
        expected.answers[7..].iter().all(Result::is_err),
        "the last six commits are refused"
    );
    for (store, measured) in [("A", &short), ("B", &long)] {
        assert_eq!(
            measured.answers, expected.answers,
            "store {store} answers each commit as the in-memory store"
        );
        assert_eq!(
            measured.rows, expected.rows,
            "store {store} holds the rows the in-memory store holds"
        );
        assert_eq!(
            measured.costs.len(),
            names.len(),
            "store {store} costs each commit"
        );
    }
    let mut grown = Vec::new();
    for (name, (a, b)) in names.iter().zip(short.costs.iter().zip(&long.costs)) {
        println!("write_cost: {name}: {a} steps on A, {b} on B");
        assert!(*a > 0 && *b > 0, "{name} costs engine steps: {a}, {b}");
        if a.abs_diff(*b) > SLACK {
            grown.push(format!("{name}: {a}, {b}"));
        }
    }
    assert!(
        grown.is_empty(),
        "each commit costs alike after ten times the rows: {grown:?}"
    );
    for (kind, (a, b)) in ["events", "tasks"]
        .iter()
        .zip(short.scans.iter().zip(long.scans))
    {
        println!("write_cost: scan of the {kind}: {a} steps on A, {b} on B");
        assert!(
            b > a + SLACK,
            "a scan of the {kind} grows past the slack with the rows: {b} against {a}"
        );
    }
    case.remove();
}
