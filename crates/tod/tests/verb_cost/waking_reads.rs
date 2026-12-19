//! The case counts the rows that the record store returns during a worker's waking pass, for one task that
//! settles a wait and confirms an operation at every wake.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, EffectKind, EventId, Key,
    OperationState, RunId, SourceId, TaskId, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, SettleOutcome, Settlement, Step, StepEnd};
use tod_kernel::{EndCause, Kernel, PassKind, RunLimits, Worker};
use tod_store_sqlite::HostClock;

use super::scratch::Scratch;
use super::{
    Cost3, LATE, Meter, PAGE, SLACK, at, counted, fill, scope_id, source, tracker, wait_at,
};

/// For page reads, `open` counts `Open` waits and `Intended`, `Dispatched` or `Unknown` operations, `waits`
/// counts settled waits, `operations` counts `Confirmed` and `Failed` operations, and `other` counts every
/// other row. `point` counts the rows that `get` and `event_by_delivery` found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Split {
    open: u64,
    waits: u64,
    operations: u64,
    other: u64,
    point: u64,
}

#[derive(Clone, Default)]
struct Tally {
    open: Arc<AtomicU64>,
    waits: Arc<AtomicU64>,
    operations: Arc<AtomicU64>,
    other: Arc<AtomicU64>,
    point: Arc<AtomicU64>,
}

impl Tally {
    /// `take` resets each counter after reading it.
    fn take(&self) -> Split {
        let read = |count: &AtomicU64| count.swap(0, Ordering::Relaxed);
        Split {
            open: read(&self.open),
            waits: read(&self.waits),
            operations: read(&self.operations),
            other: read(&self.other),
            point: read(&self.point),
        }
    }
}

struct Sorted {
    inner: Arc<dyn RecordStore>,
    tally: Tally,
}

type Row = Result<Option<Versioned>, PortError>;
type Page = Result<Vec<Versioned>, PortError>;

impl Sorted {
    fn one(&self, row: Row) -> Row {
        let found = row.as_ref().is_ok_and(Option::is_some);
        self.tally
            .point
            .fetch_add(u64::from(found), Ordering::Relaxed);
        row
    }

    fn page(&self, rows: Page) -> Page {
        for row in rows.iter().flatten() {
            let count = match row.record() {
                Record::Wait(wait) if wait.state == WaitState::Open => &self.tally.open,
                Record::Wait(_) => &self.tally.waits,
                Record::Operation(operation) => match operation.state {
                    OperationState::Confirmed | OperationState::Failed => &self.tally.operations,
                    OperationState::Intended
                    | OperationState::Dispatched
                    | OperationState::Unknown => &self.tally.open,
                },
                _ => &self.tally.other,
            };
            count.fetch_add(1, Ordering::Relaxed);
        }
        rows
    }
}

impl RecordStore for Sorted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }
    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }
    fn get(&self, key: &Key) -> Row {
        self.one(self.inner.get(key))
    }
    fn scan(&self, kind: RecordKind) -> Page {
        self.page(self.inner.scan(kind))
    }
    fn event_by_delivery(&self, delivery: &DeliveryId) -> Row {
        self.one(self.inner.event_by_delivery(delivery))
    }
    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Page {
        let rows = self
            .inner
            .pending_events_by_correlation(correlation, after, limit);
        self.page(rows)
    }
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.inner.open_waits_of_task(task, after, limit))
    }
    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
        self.page(self.inner.records_with(entry, after, limit))
    }
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.inner.records_due(index, through, after, limit))
    }
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
    }
}

const LIFE: usize = 257;
const NEXT_WAKE_MS: u64 = LEASE_TERM_MS + 2_000;
const FAR_MS: u64 = 1 << 40;
const NEWEST: usize = 8;

struct Turns {
    now: Arc<AtomicU64>,
    wake: Arc<AtomicU64>,
    stage: u8,
}

impl ScriptedPeer for Turns {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let stage = self.stage;
        self.stage += 1;
        let wake = self.wake.load(Ordering::Relaxed);
        match stage {
            0 => {
                let kind = EffectKind::new(&format!("send-{wake}")).expect("a valid label");
                let effect = EffectRequest::new(kind, tracker(), b"payload".to_vec());
                PeerMove::Ask(RunRequest::RequestEffect(effect))
            }
            1 => {
                let confirmed =
                    matches!(reply, Some(RunReply::Effect(_, OperationState::Confirmed)));
                assert!(confirmed, "wake {wake}: the effect's reply is {reply:?}");
                let deadline = self.now.load(Ordering::Relaxed) + 1_000;
                let wait = wait_at(1_000 + u128::from(wake), deadline);
                let park = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
                PeerMove::Ask(RunRequest::CommitStep(park))
            }
            _ => PeerMove::Exit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    cost: Cost3,
    split: Split,
}

const NOTHING: Seen = Seen {
    cost: Cost3 {
        calls: 0,
        rows: 0,
        steps: 0,
        bytes: 0,
        others: 0,
    },
    split: Split {
        open: 0,
        waits: 0,
        operations: 0,
        other: 0,
        point: 0,
    },
};

impl Seen {
    fn and(&self, more: &Self, times: u64) -> Self {
        let (a, b) = (&self.cost, &more.cost);
        let (c, d) = (&self.split, &more.split);
        Self {
            cost: Cost3 {
                calls: a.calls + times * b.calls,
                rows: a.rows + times * b.rows,
                steps: a.steps + times * b.steps,
                bytes: a.bytes + times * b.bytes,
                others: a.others + times * b.others,
            },
            split: Split {
                open: c.open + times * d.open,
                waits: c.waits + times * d.waits,
                operations: c.operations + times * d.operations,
                other: c.other + times * d.other,
                point: c.point + times * d.point,
            },
        }
    }

    fn line(&self) -> String {
        let (cost, split) = (&self.cost, &self.split);
        format!(
            "store calls {}, rows {}, steps {}, blob bytes put {}; rows by class: open {}, settled waits {}, ended operations {}, other {}, by key {}",
            cost.calls,
            cost.rows,
            cost.steps,
            cost.bytes,
            split.open,
            split.waits,
            split.operations,
            split.other,
            split.point
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct Wake {
    seek: Seen,
    start: Seen,
    run: Seen,
}

fn wake(worker: &mut Worker, meter: &Meter, tally: &Tally, nth: usize) -> Wake {
    let mut seen = Wake {
        seek: NOTHING,
        start: NOTHING,
        run: NOTHING,
    };
    for _ in 0..8 {
        let pass = worker.pass();
        let cost = Seen {
            cost: meter.take(),
            split: tally.take(),
        };
        match pass.did {
            PassKind::Claimed => seen.seek = seen.seek.and(&cost, 1),
            PassKind::Started => seen.start = seen.start.and(&cost, 1),
            PassKind::Relayed(_) => seen.run = seen.run.and(&cost, 1),
            PassKind::Ended(EndCause::Parked) => {
                seen.run = seen.run.and(&cost, 1);
                return seen;
            }
            other => panic!("wake {nth}: a pass answers {other:?}"),
        }
    }
    panic!("wake {nth} does not park within 8 passes");
}

fn life(case: &mut Scratch, name: &str, wakes: usize) -> Vec<Wake> {
    let dir = case.store(name);
    let now = Arc::new(AtomicU64::new(LATE));
    let reading = Arc::clone(&now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, other] = fill(&dir, &clock, &family, None, 0);
    let (meter, _store, ports) = counted(&dir, &clock, &family);
    let tally = Tally::default();
    let sorted = Sorted {
        inner: Arc::clone(&ports.record_store),
        tally: tally.clone(),
    };
    let ports = Ports {
        record_store: Arc::new(sorted),
        ..ports
    };
    let id = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
    let kernel = Kernel::new(ports.clone(), id);
    kernel.cancel_task(other).expect("cancel_task");

    let lease = kernel.claim(task).expect("claim");
    let context = kernel.wake_context(task).expect("wake_context");
    let far = wait_at(500, LATE + FAR_MS);
    let kind = EffectKind::new("unsent").expect("a valid label");
    let unsent = EffectRequest::new(kind, tracker(), b"unsent".to_vec());
    let events = context.pending_events;
    let onward = Step::new(events, vec![far], vec![unsent], StepEnd::Continue);
    kernel.commit_step(&lease, onward).expect("the first step");
    now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed);

    let nth = Arc::new(AtomicU64::new(0));
    let runner = Arc::new(InMemoryRunner::default());
    let (time, count) = (Arc::clone(&now), Arc::clone(&nth));
    runner.on_submit(Box::new(move |_| {
        Box::new(Turns {
            now: Arc::clone(&time),
            wake: Arc::clone(&count),
            stage: 0,
        })
    }));
    let limits = RunLimits::new(8, 60_000, PAGE);
    let mut worker = Worker::new(ports, runner, vec![source("own")], limits).expect("a worker");
    meter.take();
    tally.take();
    let mut seen = Vec::with_capacity(wakes);
    for n in 0..wakes {
        nth.store(n as u64, Ordering::Relaxed);
        seen.push(wake(&mut worker, &meter, &tally, n));
        now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed);
    }
    let context = kernel.wake_context(task).expect("wake_context");
    let settled = |state: WaitState| state != WaitState::Open;
    let waits = context.waits.iter().filter(|wait| settled(wait.state));
    let confirmed = |state: OperationState| state == OperationState::Confirmed;
    let operations = context.operations.iter().filter(|row| confirmed(row.state));
    assert_eq!(
        (waits.count(), operations.count()),
        (wakes - 1, wakes),
        "each wake confirms an operation and each wake but the last settles a wait"
    );
    assert_eq!(
        (context.waits.len(), context.operations.len()),
        (wakes + 1, wakes + 1),
        "one wait and one operation stay open, and the last park's wait is open"
    );
    drop(worker);
    seen
}

fn sum(wakes: &[Wake], part: impl Fn(&Wake) -> Seen) -> Seen {
    wakes
        .iter()
        .fold(NOTHING, |whole, wake| whole.and(&part(wake), 1))
}

#[test]
fn a_waking_pass_reads_each_settled_wait_twice_and_each_ended_operation_three_times() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost-reads");
    let wakes = life(&mut case, "reads", LIFE);
    let shown = [0, 1, NEWEST, 64, 128, 256, LIFE - 1];
    for (n, wake) in wakes.iter().enumerate() {
        if shown.contains(&n) {
            println!("waking_reads: wake {n}: seeking pass: {}", wake.seek.line());
            println!("waking_reads: wake {n}: waking pass: {}", wake.start.line());
            println!(
                "waking_reads: wake {n}: the run's two requests: {}",
                wake.run.line()
            );
        }
    }
    let whole = [
        ("seeking passes", sum(&wakes, |wake| wake.seek)),
        ("waking passes", sum(&wakes, |wake| wake.start)),
        ("runs of two requests", sum(&wakes, |wake| wake.run)),
    ];
    for (name, cost) in whole {
        println!("waking_reads: {LIFE} wakes: {name}: {}", cost.line());
    }
    for n in [0, NEWEST] {
        let flat = NOTHING.and(&wakes[n].start, LIFE as u64);
        println!(
            "waking_reads: {LIFE} waking passes at the cost of wake {n}: {}",
            flat.line()
        );
    }
    let (start, first) = (wakes[0], wakes[1]);
    for (n, wake) in wakes.iter().enumerate() {
        let settled = n as u64;
        let split = wake.start.split;
        assert_eq!(split.waits, 2 * settled, "wake {n}: the settled waits");
        assert_eq!(split.operations, 3 * settled, "wake {n}: the operations");
        assert_eq!(
            split.open, start.start.split.open,
            "wake {n}: the open rows"
        );
        let cost = wake.start.cost;
        let rows = start.start.cost.rows + 5 * settled;
        assert_eq!(cost.rows, rows, "wake {n}: the rows of the waking pass");
        let pages = 5 * ((settled + 1) / PAGE.get() as u64);
        let calls = start.start.cost.calls + pages;
        assert_eq!(cost.calls, calls, "wake {n}: the calls of the waking pass");
        let rest = [wake.seek.split, wake.run.split];
        let none = rest.iter().all(|split| split.waits + split.operations == 0);
        assert!(none, "wake {n}: the other passes read no settled row");
        let alike = |a: Cost3, b: Cost3| {
            (a.calls, a.rows) == (b.calls, b.rows) && a.steps.abs_diff(b.steps) <= SLACK
        };
        let run = alike(wake.run.cost, start.run.cost);
        assert!(run, "wake {n}: the run's requests cost {:?}", wake.run.cost);
        let seek = n == 0 || alike(wake.seek.cost, first.seek.cost);
        assert!(
            seek,
            "wake {n}: the seeking pass costs {:?}",
            wake.seek.cost
        );
    }
    let (eighth, last) = (wakes[NEWEST].start.cost, wakes[LIFE - 1].start.cost);
    assert!(
        last.steps > eighth.steps + SLACK,
        "the last waking pass takes more steps than the pass with {NEWEST} settled rows of a kind"
    );
    case.remove();
}

struct Stepped {
    inner: Arc<dyn RecordStore>,
    pages: AtomicU64,
    behind: AtomicU64,
    hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Stepped {
    fn arm(&self, behind: u64, hook: impl FnOnce() + Send + 'static) {
        self.pages.store(0, Ordering::Relaxed);
        self.behind.store(behind, Ordering::Relaxed);
        *self.hook.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    fn page(&self, rows: Page) -> Page {
        let read = self.pages.fetch_add(1, Ordering::Relaxed) + 1;
        if read == self.behind.load(Ordering::Relaxed) {
            let hook = self
                .hook
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(hook) = hook {
                hook();
            }
        }
        rows
    }
}

impl RecordStore for Stepped {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }
    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }
    fn get(&self, key: &Key) -> Row {
        self.inner.get(key)
    }
    fn scan(&self, kind: RecordKind) -> Page {
        self.inner.scan(kind)
    }
    fn event_by_delivery(&self, delivery: &DeliveryId) -> Row {
        self.inner.event_by_delivery(delivery)
    }
    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Page {
        let rows = self
            .inner
            .pending_events_by_correlation(correlation, after, limit);
        self.page(rows)
    }
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.inner.open_waits_of_task(task, after, limit))
    }
    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
        self.page(self.inner.records_with(entry, after, limit))
    }
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Page {
        self.page(self.inner.records_due(index, through, after, limit))
    }
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
    }
}

struct Kept {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
}

impl BlobStore for Kept {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let mut puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
        puts.push(bytes.to_vec());
        self.inner.put(compartment, bytes)
    }
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

fn hex(id: CorrelationId) -> String {
    let digits = id.to_bytes().map(|byte| format!("{byte:02x}"));
    digits.concat()
}

fn due_wait(task: TaskId, draw: u128, deadline: u64) -> (CorrelationId, Record) {
    let id = CorrelationId::mint(at(LATE), draw).expect("an id time inside the id range");
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let scope = scope_id();
    let home = CompartmentId::of(scope);
    let wait = Wait::new(id, task, trigger, at(deadline), rule, scope, home, at(LATE));
    (id, Record::Wait(wait))
}

struct Leaves;

impl ScriptedPeer for Leaves {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        PeerMove::Exit
    }
}

const READS: u64 = 10;

fn settled_inside(case: &mut Scratch, behind: u64) -> (Vec<String>, Vec<String>) {
    let dir = case.store(&format!("inside-{behind}"));
    let now = Arc::new(AtomicU64::new(LATE));
    let reading = Arc::clone(&now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, other] = fill(&dir, &clock, &family, None, 0);
    let (_meter, _store, plain) = counted(&dir, &clock, &family);
    let stepped = Arc::new(Stepped {
        inner: Arc::clone(&plain.record_store),
        pages: AtomicU64::new(0),
        behind: AtomicU64::new(0),
        hook: Mutex::new(None),
    });
    let kept = Arc::new(Kept {
        inner: Arc::clone(&plain.blob_store),
        puts: Mutex::new(Vec::new()),
    });
    let ports = Ports {
        record_store: stepped.clone(),
        blob_store: kept.clone(),
        ..plain.clone()
    };
    let mint = |draw| WorkerId::mint(at(LATE), draw).expect("an id time inside the id range");
    let kernel = Kernel::new(plain.clone(), mint(2));
    kernel.cancel_task(other).expect("cancel_task");
    let lease = kernel.claim(task).expect("claim");
    let context = kernel.wake_context(task).expect("wake_context");
    let events = context.pending_events;
    let far = wait_at(500, LATE + FAR_MS);
    let onward = Step::new(events, vec![far], Vec::new(), StepEnd::Continue);
    kernel.commit_step(&lease, onward).expect("the first step");
    now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed);

    let runner = Arc::new(InMemoryRunner::default());
    runner.on_submit(Box::new(|_| Box::new(Leaves)));
    let limits = RunLimits::new(8, 60_000, PAGE);
    let mut worker = Worker::new(ports, runner, vec![source("own")], limits).expect("a worker");
    assert_eq!(worker.pass().did, PassKind::Claimed, "the worker claims");
    let due = now.load(Ordering::Relaxed);
    let (first, one) = due_wait(task, 2_001, due);
    let (second, two) = due_wait(task, 2_002, due);
    let waits = Transaction::new()
        .put(one, Expect::Absent)
        .put(two, Expect::Absent);
    plain.record_store.commit(waits).expect("two waits land");
    let settled = kernel.settle_wait(first, Settlement::Timeout);
    assert_eq!(settled, Ok(SettleOutcome::Settled), "the first wait");
    let settling = Kernel::new(plain, mint(3));
    stepped.arm(behind, move || {
        let timed_out = settling.settle_wait(second, Settlement::Timeout);
        assert_eq!(timed_out, Ok(SettleOutcome::Settled), "the second wait");
    });
    let did = worker.pass().did;
    assert_eq!(did, PassKind::Started, "behind read {behind}");
    let puts = kept.puts.lock().unwrap_or_else(PoisonError::into_inner);
    let bytes = puts.last().cloned().expect("the pass stores a checkpoint");
    let text = String::from_utf8(bytes).expect("a checkpoint of lines");
    let named = hex(second);
    let of_wait = text.lines().filter(|line| line.contains(&named));
    let ids = text.lines().filter_map(|line| line.split(' ').nth(1));
    (
        of_wait.map(str::to_owned).collect(),
        ids.map(str::to_owned).collect(),
    )
}

#[test]
fn a_wait_settled_inside_a_waking_pass_stands_in_its_checkpoint_once() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost-inside");
    let mut states = Vec::new();
    for behind in 1..=READS {
        let (lines, ids) = settled_inside(&mut case, behind);
        println!(
            "waking_reads: a second wait settled behind indexed read {behind} of the waking pass: {} lines in the checkpoint, of that wait: {lines:?}",
            ids.len()
        );
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "behind read {behind}: {ids:?}");
        let [line] = &lines[..] else {
            panic!("behind read {behind}: the wait's lines are {lines:?}");
        };
        states.push(line.rsplit(' ').next().unwrap_or_default().to_owned());
    }
    let both = ["TimedOut", "Open"].map(|state| states.iter().any(|seen| seen == state));
    assert_eq!(both, [true, true], "the states by read: {states:?}");
    case.remove();
}

const CALLS: [&str; 5] = [
    "claim",
    "reconcile_task",
    "wake_context",
    "jobs",
    "begin_run",
];

#[test]
fn each_waking_call_is_handed_the_settled_rows_of_its_kind() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost-calls");
    let dir = case.store("calls");
    let now = Arc::new(AtomicU64::new(LATE));
    let reading = Arc::clone(&now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, _] = fill(&dir, &clock, &family, None, 0);
    let (meter, _store, ports) = counted(&dir, &clock, &family);
    let tally = Tally::default();
    let sorted = Sorted {
        inner: Arc::clone(&ports.record_store),
        tally: tally.clone(),
    };
    let ports = Ports {
        record_store: Arc::new(sorted),
        ..ports
    };
    let id = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
    let kernel = Kernel::new(ports, id);
    meter.take();
    tally.take();
    let seen = || Seen {
        cost: meter.take(),
        split: tally.take(),
    };

    let mut wakes: Vec<[Seen; 5]> = Vec::with_capacity(LIFE);
    for wake in 0..LIFE {
        let lease = kernel.claim(task).expect("claim");
        let claimed = seen();
        kernel.reconcile_task(task).expect("reconcile_task");
        let reconciled = seen();
        let context = kernel.wake_context(task).expect("wake_context");
        let read = seen();
        let jobs = kernel.jobs(task).expect("jobs");
        assert!(jobs.is_empty(), "wake {wake}: no wait of the task is a job");
        let listed = seen();
        let draw = 1_000 + wake as u128;
        let run = RunId::mint(at(LATE), draw).expect("an id time inside the id range");
        kernel.begin_run(&lease, run, &[]).expect("begin_run");
        wakes.push([claimed, reconciled, read, listed, seen()]);

        if wake == 0 {
            let far = wait_at(500, LATE + FAR_MS);
            let kept = kernel.register_wait(&lease, far);
            assert_eq!(kept, Ok(WaitState::Open), "the wait that stays open");
            let kind = EffectKind::new("unsent").expect("a valid label");
            let unsent = EffectRequest::new(kind, tracker(), b"unsent".to_vec());
            kernel
                .request_effect(&lease, unsent)
                .expect("the effect that stays unsent");
        }
        let kind = EffectKind::new(&format!("send-{wake}")).expect("a valid label");
        let effect = EffectRequest::new(kind, tracker(), b"payload".to_vec());
        let operation = kernel
            .request_effect(&lease, effect)
            .expect("request_effect");
        let sent = kernel.dispatch(&lease, operation);
        assert_eq!(sent, Ok(OperationState::Confirmed), "wake {wake}");
        let wait = wait_at(draw, now.load(Ordering::Relaxed) + 1_000);
        let timer = wait.correlation_id;
        let events = context.pending_events;
        let park = Step::new(events, vec![wait], Vec::new(), StepEnd::Park);
        kernel.commit_step(&lease, park).expect("the parking step");
        now.fetch_add(2_000, Ordering::Relaxed);
        let settled = kernel.settle_wait(timer, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled), "wake {wake}");
        seen();
    }

    for (wake, calls) in wakes.iter().enumerate() {
        if [0, 1, 128, 256].contains(&wake) {
            for (name, call) in CALLS.iter().zip(calls) {
                println!(
                    "waking_reads: by hand: wake {wake}: {name}: {}",
                    call.line()
                );
            }
        }
        let settled = wake as u64;
        let rows = |call: usize| (calls[call].split.waits, calls[call].split.operations);
        assert_eq!(rows(0), (0, 0), "wake {wake}: claim");
        assert_eq!(rows(1), (0, settled), "wake {wake}: reconcile_task");
        assert_eq!(rows(2), (settled, settled), "wake {wake}: wake_context");
        assert_eq!(rows(3), (0, 0), "wake {wake}: jobs");
        assert_eq!(rows(4), (settled, settled), "wake {wake}: begin_run");
    }
    for (nth, name) in CALLS.iter().enumerate() {
        let whole = wakes
            .iter()
            .fold(NOTHING, |whole, calls| whole.and(&calls[nth], 1));
        println!(
            "waking_reads: by hand: {LIFE} wakes: {name}: {}",
            whole.line()
        );
    }
    case.remove();
}
