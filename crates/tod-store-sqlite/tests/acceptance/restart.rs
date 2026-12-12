//! `restart_cost_bounded`: two stores with equal current state, store A after N commits of history and store B
//! after 10 N, run `from_connection` and answer `get`, the four indexed reads, two misses and the reads a verb
//! makes through the eight later entries with equal results and progress callback counts that differ by at most
//! 64. The restart bound applies only to stores measured
//! after a clean close, which removes the write-ahead log. The history grows every kind a later entry reads:
//! each commit holds handled events and settled waits of the current task, and every fifth commit also holds an
//! operation, an owner link, a verified claim, a finished child and a settled wait under a task and a subject
//! of that commit's own.

use std::fs;
use std::path::Path;

use std::sync::atomic::Ordering;

use rusqlite::Connection;
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, Key, Link,
    LinkId, LinkKind, Operation, OperationId, Origin, RunId, ScopeId, Serves, SourceId, Statement,
    SubjectId, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::harness::{self, Draws};

const CASE: &str = "restart_cost_bounded";
/// N: the commits of store A's history. Store B takes 9 N more, 450. By the lead's ruling of 2026-12-10, N is
/// 50: at N = 200 the acceptance binary took about 8 seconds and at N = 100 about 5, against its bound of 5.
const HISTORY: usize = 50;
/// Each history commit holds this many handled events and settled waits of the current state's task.
const HISTORY_RECORDS: usize = 30;
/// One history commit in this many also holds the five records of a `Later` under a task of its own: 10 of
/// store A's commits and 100 of store B's.
const LATER_EVERY: usize = 5;
const SLACK: u64 = 64;
/// One scan of the event kind costs at least this many operations more on B than on A.
const CONTROL: u64 = 640;
/// The kinds a `Later` writes. A scan of each costs more than `SLACK` operations more on B than on A, so a read
/// that walks one of them fails the cost bound.
const LATER_KINDS: [RecordKind; 5] = [
    RecordKind::Task,
    RecordKind::Wait,
    RecordKind::Operation,
    RecordKind::Link,
    RecordKind::Claim,
];
const AT: u64 = 1_700_000_000_000;

struct Fixture {
    draws: Draws,
    count: u128,
    scope: ScopeId,
    compartment: CompartmentId,
    source: SourceId,
    correlation: CorrelationId,
    task: Task,
    /// The delivery id of the measured hit, which one handled event of each history commit reuses, so the hit's
    /// matches grow with history while its least key stays the same.
    shared: Option<DeliveryId>,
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
        self.wait_of(self.task.id, state)
    }

    fn wait_of(&mut self, task: TaskId, state: WaitState) -> Wait {
        let draw = self.draw();
        let id = CorrelationId::mint(self.minted(), draw).expect("an id time inside the id range");
        let deadline = Timestamp::from_millis(AT + 3_600_000);
        let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (scope, compartment) = (self.scope, self.compartment);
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
    /// task. With `later`, the commit also holds the records of a `Later` under a task and a subject of the
    /// commit's own, its child finished, so the child holds no claimable time.
    fn history(&mut self, later: bool) -> Transaction {
        let mut transaction = Transaction::new();
        if later {
            let draw = self.draw();
            let other = TaskId::mint(self.minted(), draw).expect("an id time inside the id range");
            let mut other = Later::under(self, other);
            other.child.state = TaskState::Done;
            for record in other.records() {
                transaction = transaction.put(record, Expect::Absent);
            }
        }
        for n in 0..HISTORY_RECORDS {
            let record = if n % 3 == 2 {
                Record::Wait(self.wait(WaitState::Completed))
            } else {
                let mut event = self.event(EventStatus::Handled, n as u64);
                if let (0, Some(shared)) = (n, &self.shared) {
                    event.delivery_id = shared.clone();
                }
                Record::Event(event)
            };
            transaction = transaction.put(record, Expect::Absent);
        }
        transaction
    }
}

fn stepped() -> HostClock {
    harness::stepped(AT + 1_000_000)
}

fn commit_history(dir: &Path, fixture: &mut Fixture, commits: usize) {
    let store = SqliteStore::open(dir, stepped()).expect("open the store");
    for n in 0..commits {
        store
            .commit(fixture.history(n % LATER_EVERY == 0))
            .expect("a history commit lands");
    }
}

/// Copies a closed store's file into a new owner-only directory.
fn copy_store(from: &Path, to: &Path) {
    let names: Vec<_> = fs::read_dir(from)
        .expect("list the store")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let regular = entry.file_type().expect("an entry's own type").is_file();
            (entry.file_name(), regular)
        })
        .collect();
    assert_eq!(
        names,
        [(FILE_NAME.into(), true)],
        "a closed store holds its file alone"
    );
    harness::owner_dir(to);
    let bytes = fs::read(from.join(FILE_NAME)).expect("read the closed store file");
    harness::owner_file(&to.join(FILE_NAME), &bytes);
}

/// What one store answers, with the engine operations each answer cost: the open, `get`, the four indexed reads,
/// two misses and the nine reads through the later entries.
#[derive(Debug)]
struct Costed {
    answers: (
        Option<Versioned>,
        Option<Versioned>,
        PendingSummary,
        Vec<Versioned>,
        Vec<Versioned>,
    ),
    costs: [u64; 17],
    misses: (Option<Versioned>, Option<Versioned>),
    later: Vec<Vec<Versioned>>,
    scan: u64,
    /// The operations of one scan of each of `LATER_KINDS`, in its order.
    walks: [u64; 5],
}

/// Records that hold the later entries under one task: a child of the task with a settled wait of the child, an
/// operation of the task, and an owner link to a subject with a verified claim of it. The current state holds
/// one `Later` under its task, and every fifth history commit one under a task of its own.
struct Later {
    child: Task,
    settled: Wait,
    operation: Operation,
    link: Link,
    claim: Claim,
}

impl Later {
    fn new(fixture: &mut Fixture) -> Self {
        let task = fixture.task.id;
        Self::under(fixture, task)
    }

    fn under(fixture: &mut Fixture, task: TaskId) -> Self {
        let (scope, compartment) = (fixture.scope, fixture.compartment);
        let mut id = || {
            let draw = fixture.draw();
            (fixture.minted(), draw)
        };
        let (time, draw) = id();
        let child_id = TaskId::mint(time, draw).expect("an id time inside the id range");
        let mut child = Task::new(child_id, Serves::Goal, scope, compartment, Fixture::at());
        child.parent_task = Some(task);
        let effect = EffectKind::new("report").expect("a valid label");
        let destination = DestinationId::new("tracker").expect("a valid label");
        let operation_id =
            OperationId::derive(compartment, task, Serves::Goal, &effect, &destination);
        let hash = ContentHash::of(b"operation");
        let operation = Operation::new(
            operation_id,
            task,
            hash,
            destination,
            scope,
            compartment,
            Fixture::at(),
        );
        let (time, draw) = id();
        let subject = SubjectId::mint(time, draw).expect("an id time inside the id range");
        let (time, draw) = id();
        let (link_id, from) = (LinkId::mint(time, draw), SubjectId::mint(time, draw + 1));
        let link = Link::new(
            link_id.expect("an id time inside the id range"),
            from.expect("an id time inside the id range"),
            subject,
            LinkKind::new("judges").expect("a valid label"),
            Origin::Owner,
            scope,
            compartment,
            Fixture::at(),
        );
        let (time, draw) = id();
        let (claim_id, run) = (ClaimId::mint(time, draw), RunId::mint(time, draw));
        let statement = Statement::new("holds").expect("a valid statement");
        let mut claim = Claim::new(
            claim_id.expect("an id time inside the id range"),
            subject,
            statement,
            run.expect("an id time inside the id range"),
            false,
            scope,
            compartment,
            Fixture::at(),
        );
        claim.state = ClaimState::Verified;
        let settled = fixture.wait_of(child.id, WaitState::Completed);
        Self {
            child,
            settled,
            operation,
            link,
            claim,
        }
    }

    fn records(&self) -> [Record; 5] {
        [
            Record::Task(self.child.clone()),
            Record::Wait(self.settled.clone()),
            Record::Operation(self.operation.clone()),
            Record::Link(self.link.clone()),
            Record::Claim(self.claim.clone()),
        ]
    }
}

/// The reads a verb makes through the later entries of the current state's task and subject, each followed by
/// `cost`. The history's settled waits hold `WaitTask` of the task too, so that read takes its first page of
/// `open` rows, the open waits, whose keys come before every history key. The read of the child's waits runs to
/// the entry's end; the history's waits stand under other tasks and follow the child's wait in key order.
fn later_reads(
    store: &SqliteStore,
    fixture: &Fixture,
    later: &Later,
    open: usize,
    mut cost: impl FnMut(),
) -> Vec<Vec<Versioned>> {
    let (task, subject) = (fixture.task.id, later.link.to);
    let limit = PageLimit::MAX;
    let first = PageLimit::new(open).expect("a page of the open waits");
    let deadline = Timestamp::from_millis(AT + 3_600_000);
    let mut answers = Vec::new();
    for (entry, limit) in [
        (IndexEntry::OperationTask(task), limit),
        (IndexEntry::OwnerLinkTo(subject), limit),
        (IndexEntry::ResultOf(subject), limit),
        (IndexEntry::ChildOf(task), limit),
        (IndexEntry::PendingEventTask(task), limit),
        (IndexEntry::WaitTask(task), first),
        (IndexEntry::WaitTask(later.child.id), limit),
    ] {
        answers.push(
            store
                .records_with(&entry, None, limit)
                .expect("records_with answers"),
        );
        cost();
    }
    for (index, through) in [
        (DueIndex::ClaimableFrom, Fixture::at()),
        (DueIndex::OpenWaitDeadline, deadline),
    ] {
        answers.push(
            store
                .records_due(index, through, None, limit)
                .expect("records_due answers"),
        );
        cost();
    }
    answers
}

/// Misses whose keys sort past every history event and every history delivery, so a walk of the growing kind
/// that stops at the first larger key still crosses the whole history.
fn misses(fixture: &Fixture) -> (Key, DeliveryId) {
    let late = Timestamp::from_millis(AT + 1_000_000_000);
    let event = EventId::mint(late, 1).expect("an id time inside the id range");
    let key = DeliveryKey::new("delivery-99999999-absent").expect("a valid key");
    (
        Key::Event(event),
        DeliveryId::new(fixture.source.clone(), key),
    )
}

fn measure(dir: &Path, fixture: &Fixture, current: &Event, later: &Later, open: usize) -> Costed {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("the case's connection");
    let operations = harness::count_operations(&mut connection);
    let mut costs = [0; 17];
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
    let (absent, unused) = misses(fixture);
    let missed = store.get(&absent).expect("a missed get answers");
    cost(6);
    let unheard = store
        .event_by_delivery(&unused)
        .expect("a missed delivery read answers");
    cost(7);
    let mut next = 8..;
    let later = later_reads(&store, fixture, later, open, || {
        cost(next.next().expect("an unbounded range"));
    });
    drop(cost);
    let scanned = store
        .scan(RecordKind::Event)
        .expect("the control scan answers");
    assert!(!scanned.is_empty(), "the control scan reads the events");
    let scan = operations.swap(0, Ordering::Relaxed);
    let walks = LATER_KINDS.map(|kind| {
        let walked = store.scan(kind).expect("a control scan answers");
        assert!(
            !walked.is_empty(),
            "the control scan reads the {kind:?} kind"
        );
        operations.swap(0, Ordering::Relaxed)
    });
    Costed {
        answers: (task, delivery, summary, events, waits),
        costs,
        misses: (missed, unheard),
        later,
        scan,
        walks,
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
        shared: None,
    };
    let mut current: Vec<Event> = (0..3)
        .map(|n| fixture.event(EventStatus::Pending, 500 - n))
        .collect();
    current[0].task = Some(task.id);
    let open: Vec<Wait> = (0..3).map(|_| fixture.wait(WaitState::Open)).collect();
    let later = Later::new(&mut fixture);
    fixture.shared = Some(current[1].delivery_id.clone());
    let mut state = Transaction::new().put(Record::Task(task.clone()), Expect::Absent);
    for record in current
        .iter()
        .cloned()
        .map(Record::Event)
        .chain(open.iter().cloned().map(Record::Wait))
        .chain(later.records())
    {
        state = state.put(record, Expect::Absent);
    }
    let mut case = harness::case_dir(CASE, seed);
    let (a, b) = (case.store("a"), case.store("b"));
    SqliteStore::create(&a, stepped())
        .expect("create store A")
        .commit(state)
        .expect("the current state lands");
    commit_history(&a, &mut fixture, HISTORY);
    copy_store(&a, &b);
    commit_history(&b, &mut fixture, 9 * HISTORY);
    let (short, long) = (
        measure(&a, &fixture, &current[1], &later, open.len()),
        measure(&b, &fixture, &current[1], &later, open.len()),
    );
    assert_eq!(short.answers, long.answers, "both stores answer alike");
    assert_eq!(
        short.later, long.later,
        "both stores answer the later reads alike"
    );
    let row = |record: Record| Some(Versioned::new(record, 1));
    let rows = |records: Vec<Record>| -> Vec<Versioned> {
        let mut rows: Vec<Versioned> = records
            .into_iter()
            .map(|record| Versioned::new(record, 1))
            .collect();
        rows.sort_by_key(|row| row.record().key());
        rows
    };
    let oldest = current.iter().map(|event| event.created_at).min();
    let waits = rows(open.iter().cloned().map(Record::Wait).collect());
    let later_expected = vec![
        rows(vec![Record::Operation(later.operation.clone())]),
        rows(vec![Record::Link(later.link.clone())]),
        rows(vec![Record::Claim(later.claim.clone())]),
        rows(vec![Record::Task(later.child.clone())]),
        rows(vec![Record::Event(current[0].clone())]),
        waits.clone(),
        rows(vec![Record::Wait(later.settled.clone())]),
        rows(vec![
            Record::Task(task.clone()),
            Record::Task(later.child.clone()),
        ]),
        waits,
    ];
    assert_eq!(
        short.later, later_expected,
        "the later reads answer the current state"
    );
    let expected = (
        row(Record::Task(task)),
        row(Record::Event(current[1].clone())),
        PendingSummary::new(current.len(), oldest).expect("a count with a time"),
        rows(current.iter().cloned().map(Record::Event).collect()),
        rows(open.into_iter().map(Record::Wait).collect()),
    );
    assert_eq!(
        short.answers, expected,
        "the stores answer the current state"
    );
    assert_eq!(
        (short.misses.clone(), long.misses.clone()),
        ((None, None), (None, None)),
        "the misses find no record"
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
    for (kind, (a, b)) in LATER_KINDS.iter().zip(short.walks.iter().zip(long.walks)) {
        assert!(
            b > a + SLACK,
            "a walk of the {kind:?} kind grows past the slack with history: {b} against {a}"
        );
    }
    case.remove();
}
