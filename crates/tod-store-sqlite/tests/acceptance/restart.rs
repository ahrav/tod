//! `restart_cost_bounded`: two stores with equal current state, store A after N commits of history and store B
//! after 10 N, open and answer `get` and the four indexed reads with equal results and equal counts of engine
//! operations, within a slack of 64.

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
    EventKind, EventStatus, Key, ScopeId, Serves, SourceId, Task, TaskId, Timestamp, Trigger, Wait,
    WaitState,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::harness::{self, Draws};

const CASE: &str = "restart_cost_bounded";
/// N: the commits of store A's history. Store B takes 9 N more.
const HISTORY: usize = 200;
/// Each history commit holds this many records: handled events and settled waits.
const HISTORY_RECORDS: usize = 30;
const SLACK: u64 = 64;
/// One scan of the event kind costs at least this many operations more on B than on A.
const CONTROL: u64 = 640;
const AT: u64 = 1_700_000_000_000;

struct Fixture {
    draws: Draws,
    count: u128,
    scope: ScopeId,
    compartment: CompartmentId,
    source: SourceId,
    correlation: CorrelationId,
    task: Task,
}

impl Fixture {
    fn draw(&mut self) -> u128 {
        self.count += 1;
        (u128::from(self.draws.next()) << 16) | self.count
    }

    fn at() -> Timestamp {
        Timestamp::from_millis(AT)
    }

    /// Ids carry a time one millisecond past the last id's, as a store's history does, so each commit
    /// appends to the end of the table and of each index.
    fn minted(&self) -> Timestamp {
        Timestamp::from_millis(AT + u64::try_from(self.count).expect("a small count"))
    }

    fn event(&mut self, status: EventStatus, offset: u64) -> Event {
        let draw = self.draw();
        let id = EventId::mint(self.minted(), draw).expect("an id time inside the id range");
        let key = DeliveryKey::new(&format!("delivery-{:08}", self.count)).expect("a valid key");
        let delivery = DeliveryId::new(self.source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&self.count.to_le_bytes());
        let created = Timestamp::from_millis(AT + offset);
        let mut event = Event::new(
            id,
            delivery,
            kind,
            hash,
            self.scope,
            self.compartment,
            created,
        );
        event.status = status;
        event.correlation_id = Some(self.correlation);
        event
    }

    fn wait(&mut self, state: WaitState) -> Wait {
        let id =
            CorrelationId::mint(Self::at(), self.draw()).expect("an id time inside the id range");
        let deadline = Timestamp::from_millis(AT + 3_600_000);
        let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (task, scope, compartment) = (self.task.id, self.scope, self.compartment);
        let mut wait = Wait::new(
            id,
            task,
            trigger,
            deadline,
            cancel,
            scope,
            compartment,
            Self::at(),
        );
        wait.state = state;
        wait
    }

    /// One history commit: handled events and settled waits of the current state's source, correlation id and
    /// task.
    fn history(&mut self) -> Transaction {
        let mut transaction = Transaction::new();
        for n in 0..HISTORY_RECORDS {
            let record = if n % 3 == 2 {
                Record::Wait(self.wait(WaitState::Completed))
            } else {
                Record::Event(self.event(EventStatus::Handled, n as u64))
            };
            transaction = transaction.put(record, Expect::Absent);
        }
        transaction
    }
}

fn stepped() -> HostClock {
    let next = Arc::new(AtomicU64::new(AT + 1_000_000));
    Arc::new(move || Timestamp::from_millis(next.fetch_add(1, Ordering::Relaxed)))
}

fn commit_history(dir: &Path, fixture: &mut Fixture, commits: usize) {
    let store = SqliteStore::open(dir, stepped()).expect("open the store");
    for _ in 0..commits {
        store
            .commit(fixture.history())
            .expect("a history commit lands");
    }
}

/// Copies a closed store's file into a new owner-only directory.
fn copy_store(from: &Path, to: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(to)
        .expect("make the copy's directory");
    fs::set_permissions(to, Permissions::from_mode(0o700)).expect("set 0700");
    let bytes = fs::read(from.join(FILE_NAME)).expect("read the closed store file");
    let names: Vec<_> = fs::read_dir(from)
        .expect("list the store")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(names, [FILE_NAME], "a closed store holds its file alone");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to.join(FILE_NAME))
        .expect("create the copy");
    std::io::Write::write_all(&mut file, &bytes).expect("write the copy");
    file.sync_all().expect("sync the copy");
}

/// What one store answers, with the engine operations each answer cost: the open, `get` and the four indexed
/// reads.
#[derive(Debug)]
struct Costed {
    answers: (
        Option<Versioned>,
        Option<Versioned>,
        String,
        Vec<Versioned>,
        Vec<Versioned>,
    ),
    costs: [u64; 6],
    scan: u64,
}

fn measure(dir: &Path, fixture: &Fixture, current: &Event) -> Costed {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("the case's connection");
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let count = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    let mut costs = [0; 6];
    let mut cost = |index: usize| costs[index] = operations.swap(0, Ordering::Relaxed);
    let store = SqliteStore::from_connection(connection, stepped()).expect("open the store");
    cost(0);
    let task = store.get(&Key::Task(fixture.task.id)).expect("get answers");
    cost(1);
    let delivery = store
        .event_by_delivery(&current.delivery_id)
        .expect("the delivery read answers");
    cost(2);
    let summary = store
        .pending_event_summary(&fixture.source)
        .expect("the summary answers");
    cost(3);
    let limit = PageLimit::MAX;
    let events = store
        .pending_events_by_correlation(fixture.correlation, None, limit)
        .expect("the correlation read answers");
    cost(4);
    let waits = store
        .open_waits_of_task(fixture.task.id, None, limit)
        .expect("the open waits answer");
    cost(5);
    drop(cost);
    let scanned = store
        .scan(RecordKind::Event)
        .expect("the control scan answers");
    assert!(!scanned.is_empty(), "the control scan reads the events");
    let scan = operations.swap(0, Ordering::Relaxed);
    Costed {
        answers: (task, delivery, format!("{summary:?}"), events, waits),
        costs,
        scan,
    }
}

pub fn case() {
    let seed = harness::seed();
    let mut draws = Draws(seed);
    let scope = ScopeId::mint(Fixture::at(), u128::from(draws.next()))
        .expect("an id time inside the id range");
    let compartment = CompartmentId::of(scope);
    let task_id = TaskId::mint(Fixture::at(), u128::from(draws.next()))
        .expect("an id time inside the id range");
    let task = Task::new(task_id, Serves::Goal, scope, compartment, Fixture::at());
    let correlation = CorrelationId::mint(Fixture::at(), u128::from(draws.next()))
        .expect("an id time inside the id range");
    let source =
        SourceId::new(&format!("source-{}", draws.next() % 1_000)).expect("a valid source");
    let mut fixture = Fixture {
        draws,
        count: 0,
        scope,
        compartment,
        source,
        correlation,
        task: task.clone(),
    };
    let current: Vec<Event> = (0..3)
        .map(|n| fixture.event(EventStatus::Pending, 500 - n))
        .collect();
    let open: Vec<Wait> = (0..3).map(|_| fixture.wait(WaitState::Open)).collect();
    let mut state = Transaction::new().put(Record::Task(task), Expect::Absent);
    for record in current
        .iter()
        .cloned()
        .map(Record::Event)
        .chain(open.into_iter().map(Record::Wait))
    {
        state = state.put(record, Expect::Absent);
    }
    let case = harness::case_dir(CASE, seed);
    let (a, b) = (case.join("a"), case.join("b"));
    drop(SqliteStore::create(&a, stepped()).expect("create store A"));
    SqliteStore::open(&a, stepped())
        .expect("open store A")
        .commit(state)
        .expect("the current state lands");
    commit_history(&a, &mut fixture, HISTORY);
    copy_store(&a, &b);
    commit_history(&b, &mut fixture, 9 * HISTORY);
    let (short, long) = (
        measure(&a, &fixture, &current[1]),
        measure(&b, &fixture, &current[1]),
    );
    assert_eq!(short.answers, long.answers, "both stores answer alike");
    assert_eq!(
        short.answers.3.len(),
        3,
        "the correlation read finds the pending events alone"
    );
    for (index, (a, b)) in short.costs.iter().zip(long.costs).enumerate() {
        assert!(
            *a > 0 && b > 0,
            "read {index} costs engine operations: {a}, {b}"
        );
        assert!(
            a.abs_diff(b) <= SLACK,
            "read {index} costs alike after ten times the history: {a}, {b}"
        );
    }
    assert!(
        long.scan >= short.scan + CONTROL,
        "a scan grows with history: {} against {}",
        long.scan,
        short.scan
    );
    fs::remove_dir_all(&case).expect("remove the case directory");
}
