use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::destination::Destination;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, InMemoryRecordStore, PageLimit, Record, RecordStore, Transaction,
    Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CancelRule, CompartmentId, CorrelationId, EffectKind, EventId, EventStatus, FencingToken,
    GoalVersion, Key, OperationId, OperationState, Scope, ScopeId, Serves, SourceCursor, SourceId,
    Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::verbs::{
    DueWait, EffectRequest, LEASE_TERM_MS, Lease, SettleOutcome, Settlement, Step, StepEnd,
    WakeContext, Work,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

use support::*;

/// Each worker shares the rig's records and destination log but has an independent clock.
struct Worker {
    kernel: Kernel,
    store: Arc<NoScan>,
    destination: Arc<Scripted>,
}

impl Worker {
    fn new(rig: &Rig, clock: u64) -> Self {
        let store = NoScan::over(rig.worker_store());
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(clock)));
        let destination = rig.destination.sharing("worker", vec![]);
        let mut ports: Ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.clock = clock;
        ports.destination = destination.clone();
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        Self {
            kernel,
            store,
            destination,
        }
    }

    fn records(&self) -> &InMemoryRecordStore {
        self.store.records()
    }
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn limit(rows: usize) -> PageLimit {
    PageLimit::new(rows).unwrap()
}

#[track_caller]
fn store_at(rig: &Rig, millis: u64) {
    rig.observer().set(at(millis));
    assert_eq!(
        rig.observer().now(),
        Ok(at(millis)),
        "the store's clock only rises"
    );
}

fn store_now(rig: &Rig) -> u64 {
    rig.observer().now().unwrap().as_millis()
}

fn skewed(stream: &mut Stream) -> u64 {
    let skew = stream.between(1, 5 * LEASE_TERM_MS);
    if stream.chance() {
        START + skew
    } else {
        START - skew
    }
}

fn seeded(stream: &mut Stream) -> u128 {
    u128::from(stream.draw()) | 1 << 64
}

fn fixture_task(rig: &Rig, scope: ScopeId, parent: Option<TaskId>) -> TaskId {
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let created = rig.observer().now().unwrap();
    let mut task = Task::new(id, Serves::Goal, scope, compartment, created);
    task.parent_task = parent;
    rig.put(Record::Task(task));
    id
}

#[track_caller]
fn quiet<T>(rig: &Rig, caller: &InMemoryRecordStore, call: impl FnOnce() -> T) -> T {
    let (before, commits) = (snapshot(rig.observer()), caller.commits());
    let answer = call();
    assert_eq!(
        snapshot(rig.observer()),
        before,
        "the call changes no record"
    );
    assert_eq!(caller.commits(), commits, "the call counts no commit");
    answer
}

/// `open` and `pending` each list ids in ascending key order.
struct Rows {
    open: [CorrelationId; 2],
    completed: CorrelationId,
    timed: CorrelationId,
    pending: [EventId; 2],
}

/// Registration order for the `Open` waits is the reverse of key order, and the later pending event sorts
/// first.
fn task_rows(
    rig: &Rig,
    worker: &Worker,
    earlier: &Worker,
    lease: &Lease,
    stream: &mut Stream,
) -> Rows {
    let label = format!("{:?}", lease.task);
    let draw = |stream: &mut Stream| CorrelationId::mint(rig.at(), seeded(stream)).unwrap();
    let mut ids = [(); 4].map(|()| draw(stream));
    ids.sort();
    let [timed, low, completed, high] = ids;
    let far = store_now(rig) + 100 * LEASE_TERM_MS;
    let early = rig.take_in(arrival(&format!("{label}-early")).with_correlation_id(completed));
    let registered = worker.kernel.register_wait(lease, wait_on(completed, far));
    assert_eq!(registered, Ok(WaitState::Completed));
    assert_eq!(rig.event_status(early), EventStatus::Handled);
    let deadline = store_now(rig) + stream.between(1, 10);
    assert_eq!(
        worker.kernel.register_wait(lease, wait_on(timed, deadline)),
        Ok(WaitState::Open)
    );
    for correlation in [high, low] {
        assert_eq!(
            worker
                .kernel
                .register_wait(lease, wait_on(correlation, far)),
            Ok(WaitState::Open)
        );
    }
    store_at(rig, deadline);
    let timeout = worker.kernel.settle_wait(timed, Settlement::Timeout);
    assert_eq!(timeout, Ok(SettleOutcome::Settled));
    let first = rig.take_in(arrival(&format!("{label}-first")).with_task(lease.task));
    rig.ports.intake().push(
        &rig.source,
        arrival(&format!("{label}-second")).with_task(lease.task),
    );
    let second = earlier.kernel.intake(&rig.source, 8).unwrap().stored[0];
    assert!(second < first, "the later event sorts first");
    Rows {
        open: [low, high],
        completed,
        timed,
        pending: [second, first],
    }
}

fn scope_of(rig: &Rig, scope: ScopeId) -> Scope {
    match rig.row(&Key::Scope(scope)).into_record() {
        Record::Scope(scope) => scope,
        other => panic!("{other:?} under a scope key"),
    }
}

const CANCEL: &str = "acceptance::p3::cancel_reaches_task_tree";

/// `rows` records the subtree under `root` as stored before the cancel. `waits` pairs wait ids with their task
/// ids.
struct Tree {
    rig: Rig,
    root: TaskId,
    done: TaskId,
    unswept: CorrelationId,
    waits: Vec<(CorrelationId, TaskId)>,
    settled: CorrelationId,
    opened: Vec<Wait>,
    rows: Vec<(Task, u64)>,
}

fn kept(tree: &Tree) -> Vec<Versioned> {
    let live = tree
        .rows
        .iter()
        .filter(|(task, _)| !matches!(task.state, TaskState::Done | TaskState::Cancelled))
        .map(|(task, _)| Key::Task(task.id));
    let opened = tree
        .opened
        .iter()
        .map(|wait| Key::Wait(wait.correlation_id));
    let writable: BTreeSet<Key> = live.chain(opened).collect();
    let of_a_cancel = |record: &Record| match record {
        Record::TraceEntry(entry) => {
            entry.kind.as_str() == "cancel" && writable.contains(&Key::Task(entry.task))
        }
        _ => false,
    };
    snapshot(tree.rig.observer())
        .into_iter()
        .filter(|row| !writable.contains(&row.record().key()) && !of_a_cancel(row.record()))
        .collect()
}

/// Each task of the tree has one `cancel` entry where it stands `Cancelled`, and none where it does not. The entry
/// stands at version 1 under the id that the cancel of its task derives.
#[track_caller]
fn cancels_traced(tree: &Tree, run: &str) {
    for (stored, _) in &tree.rows {
        let ended = tree.rig.task(stored.id).0.state == TaskState::Cancelled;
        let rows = snapshot(tree.rig.observer()).into_iter();
        let found = rows.filter_map(|row| match row.record() {
            Record::TraceEntry(entry)
                if entry.task == stored.id && entry.kind.as_str() == "cancel" =>
            {
                Some((entry.id, entry.inputs.clone(), row.version()))
            }
            _ => None,
        });
        let own = derived("cancel", stored.id, &[]);
        let want = vec![(own, vec![Key::Task(stored.id)], 1); usize::from(ended)];
        let found: Vec<_> = found.collect();
        assert_eq!(found, want, "{run}: the cancel entries of {:?}", stored.id);
    }
}

#[derive(Clone, Copy)]
enum Life {
    Pending,
    Running,
    Parked,
}

const LIVES: [Life; 3] = [Life::Pending, Life::Running, Life::Parked];

fn live(
    rig: &Rig,
    holder: &Worker,
    task: TaskId,
    life: Life,
    waits: &mut Vec<(CorrelationId, TaskId)>,
) {
    let then = match life {
        Life::Pending => return,
        Life::Running => StepEnd::Continue,
        Life::Parked => StepEnd::Park,
    };
    let lease = holder.kernel.claim(task).unwrap();
    let correlation = rig.correlation();
    let far = store_now(rig) + 100 * LEASE_TERM_MS;
    let step = Step::new(vec![], vec![wait_on(correlation, far)], vec![], then);
    assert_eq!(holder.kernel.commit_step(&lease, step), Ok(()));
    waits.push((correlation, task));
}

fn pick(stream: &mut Stream, nodes: &[(TaskId, usize)], deepest: usize) -> (TaskId, usize) {
    let parents: Vec<(TaskId, usize)> = nodes
        .iter()
        .copied()
        .filter(|&(_, depth)| depth <= deepest)
        .collect();
    parents[stream.index(parents.len())]
}

fn grow(rig: &Rig, nodes: &mut Vec<(TaskId, usize)>, (parent, depth): (TaskId, usize)) -> TaskId {
    let id = fixture_task(rig, rig.scope, Some(parent));
    nodes.push((id, depth + 1));
    id
}

fn branch(
    rig: &Rig,
    stream: &mut Stream,
    nodes: &mut Vec<(TaskId, usize)>,
    deepest: usize,
) -> TaskId {
    let parent = pick(stream, nodes, deepest);
    grow(rig, nodes, parent)
}

fn tree_of(seed: u64) -> Tree {
    let mut stream = Stream::new(seed, CANCEL);
    let (rig, _) = Rig::over(NoScan::over);
    let holder = Worker::new(&rig, skewed(&mut stream));
    let root = fixture_task(&rig, rig.scope, None);
    let mut nodes = vec![(root, 0)];
    let mut extras = Vec::new();
    for _ in 0..stream.index(3) {
        extras.push(branch(&rig, &mut stream, &mut nodes, 2));
    }
    let (done_parent, done_depth) = pick(&mut stream, &nodes, 1);
    let done = grow(&rig, &mut nodes, (done_parent, done_depth));
    let done_child = grow(&rig, &mut nodes, (done, done_depth + 1));
    let (cancelled_parent, cancelled_depth) = pick(&mut stream, &nodes, 1);
    let cancelled = grow(&rig, &mut nodes, (cancelled_parent, cancelled_depth));
    let orphaned = [(); 2].map(|()| grow(&rig, &mut nodes, (cancelled, cancelled_depth + 1)));
    let [dispatched, settling] = [(); 2].map(|()| branch(&rig, &mut stream, &mut nodes, 2));
    for _ in 0..stream.index(3) {
        extras.push(branch(&rig, &mut stream, &mut nodes, 2));
    }

    let mut waits = Vec::new();
    live(&rig, &holder, root, Life::Running, &mut waits);
    let finishing = holder.kernel.claim(done).unwrap();
    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
    assert_eq!(holder.kernel.commit_step(&finishing, finish), Ok(()));
    assert_eq!(rig.task(done).0.state, TaskState::Done);
    let unswept = rig.correlation();
    let open = Wait::new(
        unswept,
        done,
        Trigger::CompletionEvent,
        at(store_now(&rig) + 100 * LEASE_TERM_MS),
        CancelRule::WithTask,
        rig.scope,
        CompartmentId::of(rig.scope),
        rig.at(),
    );
    rig.put(Record::Wait(open));
    assert_eq!(rig.wait(unswept).state, WaitState::Open);
    live(
        &rig,
        &holder,
        done_child,
        LIVES[stream.index(3)],
        &mut waits,
    );
    let mut lives = [Life::Pending, Life::Parked];
    stream.shuffle(&mut lives);
    for (node, life) in orphaned.into_iter().zip(lives) {
        live(&rig, &holder, node, life, &mut waits);
    }
    for &extra in &extras {
        live(&rig, &holder, extra, LIVES[stream.index(3)], &mut waits);
    }

    let far = store_now(&rig) + 100 * LEASE_TERM_MS;
    let lease = holder.kernel.claim(cancelled).unwrap();
    let open = rig.correlation();
    assert_eq!(
        holder.kernel.register_wait(&lease, wait_on(open, far)),
        Ok(WaitState::Open)
    );
    waits.push((open, cancelled));
    let killed = Worker::new(&rig, START);
    killed.records().kill_after(1);
    assert_eq!(
        killed.kernel.cancel_task(cancelled),
        Err(KernelError::Unavailable)
    );
    assert!(
        killed.records().killed(),
        "the cancel stops after its first commit"
    );
    assert_eq!(rig.task(cancelled).0.state, TaskState::Cancelled);
    assert_eq!(rig.wait(open).state, WaitState::Open);

    let lease = holder.kernel.claim(dispatched).unwrap();
    let kind = EffectKind::new("comment").unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let id = OperationId::derive(compartment, dispatched, Serves::Goal, &kind, &tracker());
    let effect = EffectRequest::new(kind, tracker(), b"held".to_vec());
    assert_eq!(holder.kernel.request_effect(&lease, effect), Ok(id));
    let sender = Worker::new(&rig, START);
    sender.records().kill_after(1);
    assert_eq!(
        sender.kernel.dispatch(&lease, id),
        Err(KernelError::Unavailable)
    );
    assert!(sender.records().killed(), "the send's outcome commit stops");
    let operation = rig.operation(id);
    assert_eq!(operation.state, OperationState::Dispatched);
    assert!(
        rig.ports
            .destination()
            .lookup(&operation)
            .unwrap()
            .is_some(),
        "the write is held"
    );

    let lease = holder.kernel.claim(settling).unwrap();
    let settled = rig.correlation();
    let deadline = store_now(&rig) + stream.between(1, 10);
    assert_eq!(
        holder
            .kernel
            .register_wait(&lease, wait_on(settled, deadline)),
        Ok(WaitState::Open)
    );
    let open = rig.correlation();
    assert_eq!(
        holder.kernel.register_wait(&lease, wait_on(open, far)),
        Ok(WaitState::Open)
    );
    waits.extend([(settled, settling), (open, settling)]);
    store_at(&rig, deadline);
    let timeout = holder.kernel.settle_wait(settled, Settlement::Timeout);
    assert_eq!(timeout, Ok(SettleOutcome::Settled));

    let other = fixture_task(&rig, rig.scope, None);
    fixture_task(&rig, rig.scope, Some(other));
    let lease = holder.kernel.claim(other).unwrap();
    let theirs = rig.correlation();
    assert_eq!(
        holder.kernel.register_wait(&lease, wait_on(theirs, far)),
        Ok(WaitState::Open)
    );
    let kind = EffectKind::new("theirs").unwrap();
    let intent = OperationId::derive(compartment, other, Serves::Goal, &kind, &tracker());
    let effect = EffectRequest::new(kind, tracker(), vec![]);
    assert_eq!(holder.kernel.request_effect(&lease, effect), Ok(intent));
    assert_eq!(
        rig.operation(intent).task,
        other,
        "the bystander's operation"
    );
    let opened = waits
        .iter()
        .filter(|&&(correlation, _)| correlation != settled)
        .map(|&(correlation, _)| rig.wait(correlation))
        .collect();
    let rows = nodes.iter().map(|&(id, _)| rig.task(id)).collect();
    Tree {
        rows,
        rig,
        root,
        done,
        unswept,
        waits,
        settled,
        opened,
    }
}

#[track_caller]
fn ended(tree: &Tree, before: &[Versioned], run: &str) {
    for (stored, _) in &tree.rows {
        if matches!(stored.state, TaskState::Done | TaskState::Cancelled) {
            continue;
        }
        let id = stored.id;
        let want = Task {
            state: TaskState::Cancelled,
            fencing_token: stored.fencing_token.successor().unwrap(),
            ..stored.clone()
        };
        assert_eq!(tree.rig.task(id).0, want, "{run}: {id:?} cancelled once");
    }
    let done = tree.rows.iter().find(|(task, _)| task.id == tree.done);
    assert_eq!(
        done.map(|(task, _)| task.state),
        Some(TaskState::Done),
        "{run}"
    );
    for opened in &tree.opened {
        let want = Wait {
            state: WaitState::Cancelled,
            ..opened.clone()
        };
        let owner = opened.task;
        assert_eq!(
            tree.rig.wait(opened.correlation_id),
            want,
            "{run}: the wait of {owner:?}"
        );
    }
    assert_eq!(
        tree.rig.wait(tree.settled).state,
        WaitState::TimedOut,
        "{run}: the settled wait"
    );
    assert_eq!(
        tree.rig.wait(tree.unswept).state,
        WaitState::Open,
        "{run}: the wait of the Done node"
    );
    assert_eq!(
        kept(tree),
        before,
        "{run}: every row the cancel may not write stands"
    );
    cancels_traced(tree, run);
}

#[track_caller]
fn prefix(tree: &Tree, run: &str) {
    let state = |id| tree.rig.task(id).0.state;
    let parent = |id: TaskId| {
        let row = tree.rows.iter().find(|(task, _)| task.id == id);
        row.and_then(|(task, _)| task.parent_task)
    };
    for (stored, _) in &tree.rows {
        let id = stored.id;
        if stored.state == TaskState::Cancelled || state(id) != TaskState::Cancelled {
            continue;
        }
        let mut at = id;
        while at != tree.root {
            let Some(up) = parent(at) else { break };
            assert!(
                matches!(state(up), TaskState::Cancelled | TaskState::Done),
                "{run}: {id:?} is cancelled after its ancestor {up:?}"
            );
            at = up;
        }
    }
    for &(correlation, owner) in &tree.waits {
        if tree.rig.wait(correlation).state == WaitState::Cancelled {
            assert_eq!(
                state(owner),
                TaskState::Cancelled,
                "{run}: the wait of {owner:?} is cancelled after its task"
            );
        }
    }
    cancels_traced(tree, run);
}

/// How the other wait of a parker settles while the parker runs.
#[derive(Clone, Copy, Debug)]
enum Settles {
    ByTimeout,
    ByCompletion,
}

impl Settles {
    fn stores(self) -> WaitState {
        match self {
            Self::ByTimeout => WaitState::TimedOut,
            Self::ByCompletion => WaitState::Completed,
        }
    }
}

/// The selected commit updates the parker's task row after settlement and before `park`.
#[derive(Clone, Copy, Debug)]
enum Between {
    Claim,
    Renewal,
    Fact,
}

#[derive(Clone, Copy, Debug)]
enum Holds {
    StoredWait,
    Intent,
}

/// A parker that the rig's kernel leased over the hooked store, with two `Open` waits: the witness, minted
/// first so that it stays the first open wait in key order, and the other wait, whose settlement moves the
/// task's key alone. The witness's deadline stands one term past the lease's expiry, and the other wait's
/// stands `offset` past the claim.
struct Parker {
    rig: Rig,
    hooked: Arc<Hooked>,
    lease: Lease,
    witness: CorrelationId,
    other: CorrelationId,
    claimed: u64,
    offset: u64,
}

impl Parker {
    fn new(offset: u64) -> Self {
        Self::leasing(offset, |rig| rig.leased_task("parker"))
    }

    /// The parker leases a task whose fact starts with `exposed` set to false.
    fn apart(offset: u64) -> Self {
        Self::leasing(offset, |rig| rig.leased_apart().0)
    }

    fn leasing(offset: u64, lease: impl FnOnce(&Rig) -> Lease) -> Self {
        let (rig, hooked) = Rig::over(Hooked::over);
        let lease = lease(&rig);
        let claimed = store_now(&rig);
        let (witness, other) = (rig.correlation(), rig.correlation());
        let expiry = lease.expires_at.as_millis();
        for (correlation, deadline) in
            [(witness, expiry + LEASE_TERM_MS), (other, claimed + offset)]
        {
            let registered = rig
                .kernel
                .register_wait(&lease, wait_on(correlation, deadline));
            assert_eq!(
                registered,
                Ok(WaitState::Open),
                "the parker's waits start Open"
            );
        }
        Self {
            rig,
            hooked,
            lease,
            witness,
            other,
            claimed,
            offset,
        }
    }

    /// The offer that settles the other wait: a timeout, with the store's clock moved to its deadline, or a
    /// completion taken in for it.
    fn offer(&self, settles: Settles) -> Settlement {
        match settles {
            Settles::ByTimeout => {
                store_at(&self.rig, self.claimed + self.offset);
                Settlement::Timeout
            }
            Settles::ByCompletion => {
                let completion = arrival("completion").with_correlation_id(self.other);
                Settlement::Completion(self.rig.take_in(completion))
            }
        }
    }

    fn task(&self) -> Task {
        self.rig.task(self.lease.task).0
    }

    /// The stored task's state and bit.
    fn state(&self) -> (TaskState, bool) {
        let task = self.task();
        (task.state, task.woken)
    }

    fn other_wait(&self) -> (Wait, u64) {
        let version = self.rig.row(&Key::Wait(self.other)).version();
        (self.rig.wait(self.other), version)
    }

    /// Settlement sets the other wait's state to `settles.stores()`, preserves its other fields, and increments
    /// its version by one. When `offer` is `Settlement::Completion(id)`, event `id` ends in
    /// `EventStatus::Handled` with `task` set to `Some(self.lease.task)`.
    #[track_caller]
    fn other_settled(&self, open: &(Wait, u64), settles: Settles, offer: Settlement, run: &str) {
        let settled = Wait {
            state: settles.stores(),
            ..open.0.clone()
        };
        let what = "the settlement stores its own wait settled, one version up";
        assert_eq!(self.other_wait(), (settled, open.1 + 1), "{run}: {what}");
        if let Settlement::Completion(id) = offer {
            let event = self.rig.event(id);
            let handled = (EventStatus::Handled, Some(self.lease.task));
            let what = "the settling completion ends Handled and bound to the parker";
            assert_eq!((event.status, event.task), handled, "{run}: {what}");
        }
    }

    /// `woken` completes the other wait while the parker runs and returns the resulting task row and its
    /// version.
    #[track_caller]
    fn woken(&self, run: &str) -> (Task, u64) {
        let open = self.other_wait();
        let offer = self.offer(Settles::ByCompletion);
        let settled = self.rig.kernel.settle_wait(self.other, offer);
        assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}: the settlement");
        self.other_settled(&open, Settles::ByCompletion, offer, run);
        let row = self.rig.task(self.lease.task);
        assert!(row.0.woken, "{run}: the settlement set the bit");
        row
    }

    /// `parks_pending` checks that `park` sets `state` to `Pending`, clears `woken`, stores `grants_since_step` as
    /// 0, as every committed step does, and preserves every other task field.
    #[track_caller]
    fn parks_pending(&self, kernel: &Kernel, lease: &Lease, park: Step, run: &str) {
        let before = self.task();
        let parked = kernel.commit_step(lease, park);
        assert_eq!(parked, Ok(()), "{run}: the park");
        let woke = Task {
            state: TaskState::Pending,
            woken: false,
            grants_since_step: 0,
            ..before
        };
        assert_eq!(self.task(), woke, "{run}: the parked task");
    }

    /// Hands each transaction that commits through the hooked store from now on to the returned log.
    fn committed(&self) -> Arc<Mutex<Vec<Transaction>>> {
        let committed = Arc::new(Mutex::new(Vec::new()));
        let record = committed.clone();
        (self.hooked).record_commits(move |transaction| locked(&record).push(transaction.clone()));
        committed
    }
}

fn bare_park() -> Step {
    Step::new(vec![], vec![], vec![], StepEnd::Park)
}

/// The keys each transaction of `committed` puts, in order.
fn put_keys(committed: &Mutex<Vec<Transaction>>) -> Vec<Vec<Key>> {
    let keys = |transaction: &Transaction| transaction.puts().iter().map(|put| put.key()).collect();
    locked(committed).iter().map(keys).collect()
}

mod acceptance {
    mod p3 {
        use super::super::*;

        const RENEWAL: &str = "acceptance::p3::renewal_keeps_token_and_moves_expiry";

        #[test]
        fn renewal_keeps_token_and_moves_expiry() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, RENEWAL);
            let run = format!("{RENEWAL} at TOD_SEED={seed}");
            let (rig, _) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let holder = Worker::new(&rig, skewed(&mut stream));
            let rival = Worker::new(&rig, skewed(&mut stream));
            let refused = |worker: &Worker, want: KernelError, lease: &Lease| {
                let call = || worker.kernel.renew(lease);
                assert_refused(observer, worker.records(), &rig.destination, want, call);
            };

            let task = fixture_task(&rig, rig.scope, None);
            let claimed_at = START + stream.between(0, 50);
            store_at(&rig, claimed_at);
            let lease = holder.kernel.claim(task).unwrap();
            assert_eq!(lease.expires_at, at(claimed_at + LEASE_TERM_MS), "{run}");
            let (before, version) = rig.task(task);
            let renewed_at = claimed_at + stream.between(1, LEASE_TERM_MS - 1);
            store_at(&rig, renewed_at);
            let commits = holder.records().commits();
            let renewed = holder.kernel.renew(&lease);
            let moved = at(renewed_at + LEASE_TERM_MS);
            assert_eq!(renewed, Ok(Lease::new(task, lease.token, moved)), "{run}");
            assert_eq!(holder.records().commits(), commits + 1, "{run}");
            let (after, after_version) = rig.task(task);
            let want = Task {
                lease_expires_at: Some(moved),
                ..before
            };
            assert_eq!(after, want, "{run}: the row differs in its expiry alone");
            assert!(after_version > version, "{run}");

            let past_first = claimed_at + LEASE_TERM_MS + 1;
            store_at(
                &rig,
                past_first + stream.between(0, renewed_at - claimed_at - 1),
            );
            let claim = || rival.kernel.claim(task);
            let held = KernelError::LeaseHeld;
            assert_refused(observer, rival.records(), &rig.destination, held, claim);
            let step = Step::new(vec![], vec![], vec![], StepEnd::Continue);
            assert_eq!(holder.kernel.commit_step(&lease, step), Ok(()), "{run}");

            let commits = holder.records().commits();
            let twice = (holder.kernel.renew(&lease), holder.kernel.renew(&lease));
            let same = Lease::new(task, lease.token, at(store_now(&rig) + LEASE_TERM_MS));
            assert_eq!(twice, (Ok(same.clone()), Ok(same.clone())), "{run}");
            assert_eq!(holder.records().commits(), commits + 2, "{run}");

            store_at(
                &rig,
                same.expires_at.as_millis() + 1 + stream.between(0, LEASE_TERM_MS),
            );
            let late = Lease::new(task, lease.token, at(store_now(&rig) + LEASE_TERM_MS));
            assert_eq!(
                holder.kernel.renew(&lease),
                Ok(late.clone()),
                "{run}: past the expiry"
            );
            let stored = rig.task(task).0.lease_expires_at;
            assert_eq!(
                stored,
                Some(late.expires_at),
                "{run}: the row moved past the expiry"
            );

            store_at(
                &rig,
                late.expires_at.as_millis() + 1 + stream.between(0, LEASE_TERM_MS),
            );
            let taken = rival.kernel.claim(task).unwrap();
            assert!(taken.token > lease.token, "{run}");
            refused(&holder, KernelError::LeaseLost, &lease);
            let taker = rig.task(task).0.lease_holder;
            let current = Lease::new(task, taken.token, at(store_now(&rig) + LEASE_TERM_MS));
            assert_eq!(holder.kernel.renew(&taken), Ok(current.clone()), "{run}");
            assert_eq!(
                rig.task(task).0.lease_holder,
                taker,
                "{run}: the holder stays"
            );
            assert_eq!(rival.kernel.renew(&taken), Ok(current), "{run}");
            assert_eq!(rig.kernel.cancel_task(task), Ok(()), "{run}");
            refused(&rival, KernelError::TaskCancelled, &taken);
            refused(&holder, KernelError::TaskCancelled, &lease);
            let stored = rig.task(task).0.fencing_token;
            let after = Lease::new(task, stored, at(store_now(&rig)));
            refused(&holder, KernelError::TaskCancelled, &after);

            let parked = fixture_task(&rig, rig.scope, None);
            let stale = holder.kernel.claim(parked).unwrap();
            let current = holder.kernel.claim(parked).unwrap();
            assert!(current.token > stale.token, "{run}");
            let correlation = rig.correlation();
            let deadline = store_now(&rig) + stream.between(1, 1_000);
            let park = Step::new(
                vec![],
                vec![wait_on(correlation, deadline)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(holder.kernel.commit_step(&current, park), Ok(()), "{run}");
            refused(&holder, KernelError::LeaseLost, &stale);
            refused(&holder, KernelError::IllegalTransition, &current);
            store_at(&rig, deadline);
            let woken = rival.kernel.settle_wait(correlation, Settlement::Timeout);
            assert_eq!(woken, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.task(parked).0.state, TaskState::Pending, "{run}");
            refused(&holder, KernelError::IllegalTransition, &current);
            let again = holder.kernel.claim(parked).unwrap();
            let moved = Lease::new(parked, again.token, at(store_now(&rig) + LEASE_TERM_MS));
            assert_eq!(
                holder.kernel.renew(&again),
                Ok(moved),
                "{run}: claimed again"
            );

            let done = fixture_task(&rig, rig.scope, None);
            let finishing = holder.kernel.claim(done).unwrap();
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(
                holder.kernel.commit_step(&finishing, finish),
                Ok(()),
                "{run}"
            );
            refused(&holder, KernelError::IllegalTransition, &finishing);

            let fresh = fixture_task(&rig, rig.scope, None);
            let ungranted = Lease::new(fresh, FencingToken::INITIAL, at(store_now(&rig)));
            let unequal = Lease::new(
                fresh,
                FencingToken::INITIAL.successor().unwrap(),
                at(store_now(&rig)),
            );
            refused(&holder, KernelError::LeaseLost, &unequal);
            refused(&holder, KernelError::NotLeased, &ungranted);
            let granted = holder.kernel.claim(fresh).unwrap();
            let moved = Lease::new(fresh, granted.token, at(store_now(&rig) + LEASE_TERM_MS));
            assert_eq!(
                holder.kernel.renew(&granted),
                Ok(moved),
                "{run}: a granted lease"
            );

            let hooked = Hooked::over(rig.worker_store());
            let scripted = rig.destination.sharing("hooked", vec![]);
            let renewer = kernel_of(&rig, hooked.clone(), scripted.clone());
            let raced = fixture_task(&rig, rig.scope, None);
            let raced_lease = renewer.claim(raced).unwrap();
            let handoff = Handoff::new();
            let (hand, watch) = (handoff.clone(), rig.worker_store());
            let claimant = Worker::new(&rig, skewed(&mut stream));
            let past = raced_lease.expires_at.as_millis() + 1;
            hooked.before_commit(move || {
                watch.set(at(past));
                let taken = claimant.kernel.claim(raced).unwrap();
                assert_eq!(taken.expires_at, at(past + LEASE_TERM_MS));
                hand.hand(&watch);
            });
            let lost = KernelError::LeaseLost;
            let call = || renewer.renew(&raced_lease);
            assert_refused_after_hook(observer, hooked.records(), &scripted, &handoff, lost, call);
            assert_eq!(
                hooked.ran().before_commit,
                1,
                "{run}: the claim ran inside the renewal"
            );
            let (stored, _) = rig.task(raced);
            let token = raced_lease.token.successor().unwrap();
            let claimed = (stored.fencing_token, stored.lease_expires_at);
            assert_eq!(
                claimed,
                (token, Some(at(past + LEASE_TERM_MS))),
                "{run}: the claim's row"
            );

            let recorder = Arc::new(Mutex::new(Vec::new()));
            let sink = recorder.clone();
            hooked.record_commits(move |transaction| locked(&sink).push(transaction.clone()));
            let watched = fixture_task(&rig, rig.scope, None);
            let watched_lease = renewer.claim(watched).unwrap();
            let (_, read) = rig.task(watched);
            locked(&recorder).clear();
            assert!(renewer.renew(&watched_lease).is_ok(), "{run}");
            let applied = locked(&recorder).clone();
            assert_eq!(applied.len(), 1, "{run}: one renewal commit");
            assert_eq!(
                applied[0].guards(),
                [Guard::Fence(watched, watched_lease.token)],
                "{run}: the renewal's one guard is its fence"
            );
            let puts: Vec<(Key, Expect)> = applied[0]
                .puts()
                .iter()
                .map(|put| (put.key(), put.expect()))
                .collect();
            assert_eq!(
                puts,
                vec![(Key::Task(watched), Expect::Version(read))],
                "{run}: the task's put under the version read"
            );

            let cancelling = fixture_task(&rig, rig.scope, None);
            let cancelling_lease = renewer.claim(cancelling).unwrap();
            let handoff = Handoff::new();
            let (hand, watch) = (handoff.clone(), rig.worker_store());
            let canceller = Worker::new(&rig, skewed(&mut stream));
            hooked.before_commit(move || {
                assert_eq!(canceller.kernel.cancel_task(cancelling), Ok(()));
                hand.hand(&watch);
            });
            let cancelled = KernelError::TaskCancelled;
            let call = || renewer.renew(&cancelling_lease);
            assert_refused_after_hook(
                observer,
                hooked.records(),
                &scripted,
                &handoff,
                cancelled,
                call,
            );
            assert_eq!(
                hooked.ran().before_commit,
                2,
                "{run}: the cancel ran inside the renewal"
            );

            let parking = fixture_task(&rig, rig.scope, None);
            let parking_lease = renewer.claim(parking).unwrap();
            let handoff = Handoff::new();
            let (hand, watch) = (handoff.clone(), rig.worker_store());
            let peer = Worker::new(&rig, skewed(&mut stream));
            let (alarm, deadline) = (rig.correlation(), store_now(&rig) + 1_000);
            let same = parking_lease.clone();
            hooked.before_commit(move || {
                let park = Step::new(
                    vec![],
                    vec![wait_on(alarm, deadline)],
                    vec![],
                    StepEnd::Park,
                );
                assert_eq!(peer.kernel.commit_step(&same, park), Ok(()));
                hand.hand(&watch);
            });
            let illegal = KernelError::IllegalTransition;
            let call = || renewer.renew(&parking_lease);
            assert_refused_after_hook(
                observer,
                hooked.records(),
                &scripted,
                &handoff,
                illegal,
                call,
            );
            assert_eq!(
                hooked.ran().before_commit,
                3,
                "{run}: the park ran inside the renewal"
            );
            assert_eq!(rig.task(parking).0.state, TaskState::Waiting, "{run}");

            let stepping = fixture_task(&rig, rig.scope, None);
            let stepping_lease = renewer.claim(stepping).unwrap();
            let beside = rig.correlation();
            let later = store_now(&rig) + 1 + stream.between(0, 1_000);
            let stepped = Arc::new(Mutex::new(None));
            let (seen, watch) = (stepped.clone(), rig.worker_store());
            let peer = Worker::new(&rig, skewed(&mut stream));
            let same = stepping_lease.clone();
            hooked.before_commit(move || {
                let wait = wait_on(beside, later + 100 * LEASE_TERM_MS);
                let step = Step::new(vec![], vec![wait], vec![], StepEnd::Continue);
                assert_eq!(peer.kernel.commit_step(&same, step), Ok(()));
                *locked(&seen) = watch
                    .get(&Key::Task(stepping))
                    .unwrap()
                    .map(|row| row.version());
                watch.set(at(later));
            });
            locked(&recorder).clear();
            let moved = Lease::new(stepping, stepping_lease.token, at(later + LEASE_TERM_MS));
            assert_eq!(
                renewer.renew(&stepping_lease),
                Ok(moved.clone()),
                "{run}: the renewal plans again after a step under its lease"
            );
            assert_eq!(
                hooked.ran().before_commit,
                4,
                "{run}: the step ran inside the renewal"
            );
            let (row, _) = rig.task(stepping);
            let kept = (row.state, row.lease_expires_at);
            assert_eq!(kept, (TaskState::Running, Some(moved.expires_at)), "{run}");
            assert_eq!(
                rig.wait(beside).state,
                WaitState::Open,
                "{run}: the step's wait"
            );
            let version = locked(&stepped).expect("the step stored the task");
            let applied = locked(&recorder).clone();
            let puts: Vec<Vec<Expect>> = applied
                .iter()
                .map(|transaction| transaction.puts().iter().map(|put| put.expect()).collect())
                .collect();
            assert_eq!(
                puts,
                vec![vec![Expect::Version(version)]],
                "{run}: one renewal under the step's version"
            );

            let inverse = fixture_task(&rig, rig.scope, None);
            let inverse_lease = renewer.claim(inverse).unwrap();
            let later = store_now(&rig) + 1 + stream.between(0, 1_000);
            let renewal = Arc::new(Mutex::new(None));
            let (answer, watch) = (renewal.clone(), rig.worker_store());
            let peer = Worker::new(&rig, skewed(&mut stream));
            let same = inverse_lease.clone();
            hooked.before_commit(move || {
                watch.set(at(later));
                *locked(&answer) = Some(peer.kernel.renew(&same));
            });
            let parked_wait = rig.correlation();
            let wait = wait_on(parked_wait, later + 100 * LEASE_TERM_MS);
            let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            assert_eq!(renewer.commit_step(&inverse_lease, park), Ok(()), "{run}");
            assert_eq!(
                hooked.ran().before_commit,
                5,
                "{run}: the renewal ran inside the park"
            );
            let renewed = Lease::new(inverse, inverse_lease.token, at(later + LEASE_TERM_MS));
            let answered = locked(&renewal).clone();
            assert_eq!(answered, Some(Ok(renewed.clone())), "{run}");
            let (row, _) = rig.task(inverse);
            assert_eq!(
                (row.state, row.fencing_token, row.lease_expires_at),
                (
                    TaskState::Waiting,
                    inverse_lease.token,
                    Some(renewed.expires_at)
                ),
                "{run}: the park keeps the renewed expiry"
            );
            let stored = rig.wait(parked_wait);
            assert_eq!(
                (stored.task, stored.state),
                (inverse, WaitState::Open),
                "{run}"
            );

            let ahead = FencingToken::INITIAL.successor().unwrap();
            for (answer, cancels) in [
                (KernelError::Contended, false),
                (KernelError::TaskCancelled, true),
            ] {
                let probed = fixture_task(&rig, rig.scope, None);
                let early = Lease::new(probed, ahead, at(store_now(&rig)));
                let handoff = Handoff::new();
                let (hand, watch) = (handoff.clone(), rig.worker_store());
                let peer = Worker::new(&rig, skewed(&mut stream));
                hooked.before_commit(move || {
                    if cancels {
                        assert_eq!(peer.kernel.cancel_task(probed), Ok(()));
                    } else {
                        assert_eq!(
                            peer.kernel.claim(probed).map(|lease| lease.token),
                            Ok(ahead)
                        );
                    }
                    hand.hand(&watch);
                });
                let ran = hooked.ran().before_commit;
                let call = || renewer.renew(&early);
                assert_refused_after_hook(
                    observer,
                    hooked.records(),
                    &scripted,
                    &handoff,
                    answer,
                    call,
                );
                assert_eq!(
                    hooked.ran().before_commit,
                    ran + 1,
                    "{run}: the peer installed the token inside the probe"
                );
            }
        }

        const EXPIRED: &str = "acceptance::p3::expired_lease_found_by_store_clock";

        #[test]
        fn expired_lease_found_by_store_clock() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EXPIRED);
            let run = format!("{EXPIRED} at TOD_SEED={seed}");
            let (rig, _) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let holder = Worker::new(&rig, skewed(&mut stream));
            let early = Worker::new(&rig, START - stream.between(1, 5 * LEASE_TERM_MS));
            let poller = Worker::new(
                &rig,
                START + stream.between(3 * LEASE_TERM_MS, 9 * LEASE_TERM_MS),
            );

            let members = 2 + stream.index(10);
            let mut unclaimed: Vec<(Timestamp, TaskId)> = Vec::new();
            let mut pair = [seeded(&mut stream), seeded(&mut stream)];
            pair.sort_unstable();
            for n in 0..members {
                let step = if n == 1 { 1 } else { stream.between(0, 2) };
                store_at(&rig, store_now(&rig) + step);
                let created = rig.observer().now().unwrap();
                let draw = match n {
                    0 => pair[1],
                    1 => pair[0],
                    _ => seeded(&mut stream),
                };
                let id = TaskId::mint(rig.at(), draw).unwrap();
                let task = Task::new(
                    id,
                    Serves::Goal,
                    rig.scope,
                    CompartmentId::of(rig.scope),
                    created,
                );
                rig.put(Record::Task(task));
                unclaimed.push((created, id));
            }
            unclaimed.sort();
            assert!(
                unclaimed[0].1 > unclaimed[1].1,
                "{run}: an older task holds the greater id"
            );
            let unclaimed: Vec<TaskId> = unclaimed.into_iter().map(|(_, id)| id).collect();

            let claimed_at = store_now(&rig) + 1 + stream.between(0, 5);
            store_at(&rig, claimed_at);
            let [listed, renewed, waiting, woken] =
                [(); 4].map(|()| fixture_task(&rig, rig.scope, None));
            let leases =
                [listed, renewed, waiting, woken].map(|task| holder.kernel.claim(task).unwrap());
            let expiry = claimed_at + LEASE_TERM_MS;
            assert!(
                leases.iter().all(|lease| lease.expires_at == at(expiry)),
                "{run}"
            );
            let far = expiry + 100 * LEASE_TERM_MS;
            let park = Step::new(
                vec![],
                vec![wait_on(rig.correlation(), far)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(holder.kernel.commit_step(&leases[2], park), Ok(()), "{run}");
            let beside = Step::new(
                vec![],
                vec![wait_on(rig.correlation(), far)],
                vec![],
                StepEnd::Continue,
            );
            assert_eq!(
                holder.kernel.commit_step(&leases[0], beside),
                Ok(()),
                "{run}"
            );
            let alarm = rig.correlation();
            let wake_at = claimed_at + stream.between(1, LEASE_TERM_MS - 1);
            let park = Step::new(vec![], vec![wait_on(alarm, wake_at)], vec![], StepEnd::Park);
            assert_eq!(holder.kernel.commit_step(&leases[3], park), Ok(()), "{run}");
            let renewed_at = claimed_at + stream.between(1, LEASE_TERM_MS - 1);
            store_at(&rig, renewed_at);
            let moved = holder
                .kernel
                .renew(&leases[1])
                .unwrap()
                .expires_at
                .as_millis();
            assert_eq!(moved, renewed_at + LEASE_TERM_MS, "{run}");
            store_at(&rig, wake_at.max(renewed_at));
            let settled = holder.kernel.settle_wait(alarm, Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(
                rig.task(woken).0.state,
                TaskState::Pending,
                "{run}: woken inside the term"
            );

            let poll = |worker: &Worker, rows: usize| {
                let work = quiet(&rig, worker.records(), || {
                    worker.kernel.next_work(limit(rows))
                });
                work.unwrap()
            };
            let polls = |rows: usize| (poll(&early, rows), poll(&poller, rows));
            let only = |claimable: Vec<TaskId>| Work {
                claimable,
                due: vec![],
            };
            for millis in [expiry - 1, expiry] {
                store_at(&rig, millis);
                let want = only(unclaimed.clone());
                assert_eq!(
                    polls(64),
                    (want.clone(), want),
                    "{run}: unlisted at {millis}"
                );
            }
            let claim = || poller.kernel.claim(listed);
            let held = KernelError::LeaseHeld;
            assert_refused(observer, poller.records(), &rig.destination, held, claim);

            store_at(&rig, expiry + 1);
            let mut order = unclaimed.clone();
            let mut expired = [listed, woken];
            expired.sort();
            order.extend(expired);
            let want = only(order.clone());
            let returned = polls(64);
            assert_eq!(
                returned,
                (want.clone(), want),
                "{run}: listed past the expiry"
            );
            let rows = 1 + stream.index(order.len() - 1);
            let bounded = only(order[..rows].to_vec());
            assert_eq!(
                polls(rows),
                (bounded.clone(), bounded),
                "{run}: the first {rows}"
            );
            for &id in &returned.1.claimable {
                assert!(
                    poller.kernel.claim(id).is_ok(),
                    "{run}: the listed {id:?} is granted"
                );
            }

            store_at(&rig, moved);
            assert_eq!(
                polls(64),
                (only(vec![]), only(vec![])),
                "{run}: at the renewed expiry"
            );
            store_at(&rig, moved + 1);
            let want = only(vec![renewed]);
            let returned = polls(64);
            assert_eq!(
                returned,
                (want.clone(), want),
                "{run}: past the renewed expiry"
            );
            let token = leases[1].token.successor().unwrap();
            let taken = Lease::new(renewed, token, at(moved + 1 + LEASE_TERM_MS));
            for &id in &returned.1.claimable {
                assert_eq!(
                    poller.kernel.claim(id),
                    Ok(taken.clone()),
                    "{run}: the polling worker takes the renewed {id:?}"
                );
            }
        }

        const DUE: &str = "acceptance::p3::due_wait_times_out_once";

        #[test]
        fn due_wait_times_out_once() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, DUE);
            let run = format!("{DUE} at TOD_SEED={seed}");
            let (rig, _) = Rig::over(NoScan::over);
            let holder = Worker::new(&rig, skewed(&mut stream));
            let ahead = Worker::new(
                &rig,
                START + stream.between(LEASE_TERM_MS, 9 * LEASE_TERM_MS),
            );
            let behind = Worker::new(&rig, START - stream.between(1, 9 * LEASE_TERM_MS));
            let poll_at = |worker: &Worker, rows: usize| {
                let work = quiet(&rig, worker.records(), || {
                    worker.kernel.next_work(limit(rows))
                });
                work.unwrap().due
            };
            let poll = |worker: &Worker| poll_at(worker, 64);
            let task = fixture_task(&rig, rig.scope, None);
            let bystander = fixture_task(&rig, rig.scope, None);
            let lease = holder.kernel.claim(task).unwrap();

            let first = rig.correlation();
            let deadline = store_now(&rig) + stream.between(1, 100);
            let registered = holder
                .kernel
                .register_wait(&lease, wait_on(first, deadline));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            store_at(&rig, deadline - 1);
            assert_eq!(
                poll(&ahead),
                vec![],
                "{run}: a millisecond before the deadline"
            );
            store_at(&rig, deadline);
            let timeout = vec![DueWait {
                correlation_id: first,
                offer: Settlement::Timeout,
            }];
            let listed = (poll(&ahead), poll(&behind));
            assert_eq!(listed, (timeout.clone(), timeout), "{run}");
            let due = &listed.0[0];
            let offered = ahead.kernel.settle_wait(due.correlation_id, due.offer);
            assert_eq!(
                offered,
                Ok(SettleOutcome::Settled),
                "{run}: the first offer"
            );
            assert_eq!(
                rig.wait(first).state,
                WaitState::TimedOut,
                "{run}: the first offer stored the timeout"
            );
            let repeated = quiet(&rig, behind.records(), || {
                behind.kernel.settle_wait(first, Settlement::Timeout)
            });
            assert_eq!(
                repeated,
                Ok(SettleOutcome::AlreadySettled(WaitState::TimedOut)),
                "{run}: the timeout settles once"
            );

            let next = rig.correlation();
            let deadline = store_now(&rig) + 1;
            let registered = holder.kernel.register_wait(&lease, wait_on(next, deadline));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let hooked = Hooked::over(rig.worker_store());
            let sharing = rig.destination.sharing("hooked poller", vec![]);
            let sampled = kernel_of(&rig, hooked.clone(), sharing);
            let watch = rig.worker_store();
            hooked.before_read(move || watch.set(at(deadline)));
            let reads = hooked.clock_reads();
            let work = quiet(&rig, hooked.records(), || sampled.next_work(limit(64)));
            let reads = hooked.clock_reads() - reads;
            assert_eq!(
                hooked.ran().before_read,
                1,
                "{run}: the clock moved inside the poll"
            );
            assert_eq!(reads, 1, "{run}: the poll reads the store's clock once");
            assert_eq!(
                work,
                Ok(Work {
                    claimable: vec![bystander],
                    due: vec![],
                }),
                "{run}: one reading of now serves both lists"
            );
            let work = quiet(&rig, hooked.records(), || sampled.next_work(limit(1)));
            let both = Work {
                claimable: vec![bystander],
                due: vec![DueWait {
                    correlation_id: next,
                    offer: Settlement::Timeout,
                }],
            };
            assert_eq!(work, Ok(both), "{run}: each list takes the limit");
            let work = work.unwrap();
            let due = &work.due[0];
            let timeout = ahead.kernel.settle_wait(due.correlation_id, due.offer);
            assert_eq!(timeout, Ok(SettleOutcome::Settled), "{run}");

            let second = rig.correlation();
            let deadline = store_now(&rig) + stream.between(1, 100);
            let registered = holder
                .kernel
                .register_wait(&lease, wait_on(second, deadline));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let near = arrival("near")
                .with_correlation_id(second)
                .with_task(bystander);
            rig.ports.intake().push(&rig.source, near);
            let near = behind.kernel.intake(&rig.source, 8).unwrap().stored[0];
            let completion = rig.take_in(arrival("completion").with_correlation_id(second));
            assert!(
                near < completion,
                "{run}: the bystander's event sorts first"
            );
            store_at(&rig, deadline);
            let offer = vec![DueWait {
                correlation_id: second,
                offer: Settlement::Completion(completion),
            }];
            let listed = (poll(&ahead), poll(&behind));
            assert_eq!(listed, (offer.clone(), offer.clone()), "{run}");
            assert_eq!(
                poll_at(&behind, 1),
                offer,
                "{run}: one page of events at any limit"
            );
            let due = &listed.0[0];
            let offered = ahead.kernel.settle_wait(due.correlation_id, due.offer);
            assert_eq!(offered, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.wait(second).state, WaitState::Completed, "{run}");
            let outcome = |id| (rig.event_status(id), rig.event(id).task);
            assert_eq!(
                outcome(completion),
                (EventStatus::Handled, Some(task)),
                "{run}"
            );
            assert_eq!(
                outcome(near),
                (EventStatus::Pending, Some(bystander)),
                "{run}"
            );

            let hidden = rig.correlation();
            let deadline = store_now(&rig) + stream.between(1, 100);
            let registered = holder
                .kernel
                .register_wait(&lease, wait_on(hidden, deadline));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let page = PageLimit::MAX.get();
            let passed_over = |n: usize| {
                let ahead_of_it = arrival(&format!("passed-over-{n}"))
                    .with_correlation_id(hidden)
                    .with_task(bystander);
                rig.ports.intake().push(&rig.source, ahead_of_it);
            };
            (1..page).for_each(passed_over);
            let stored = behind.kernel.intake(&rig.source, page).unwrap().stored;
            assert_eq!(stored.len(), page - 1, "{run}");
            let eligible = rig.take_in(arrival("eligible").with_correlation_id(hidden));
            assert!(
                stored.iter().all(|&id| id < eligible),
                "{run}: the eligible event sorts last"
            );
            store_at(&rig, deadline);
            let offer = vec![DueWait {
                correlation_id: hidden,
                offer: Settlement::Completion(eligible),
            }];
            assert_eq!(
                poll(&ahead),
                offer,
                "{run}: the last event of one page is found"
            );
            passed_over(page);
            let stored = behind.kernel.intake(&rig.source, page).unwrap().stored;
            assert!(
                matches!(stored[..], [id] if id < eligible),
                "{run}: a full page stands ahead of the eligible event"
            );
            let timeout = vec![DueWait {
                correlation_id: hidden,
                offer: Settlement::Timeout,
            }];
            let listed = (poll(&ahead), poll_at(&behind, 1));
            assert_eq!(
                listed,
                (timeout.clone(), timeout),
                "{run}: the matching read stops after one page"
            );
            let due = &listed.0[0];
            let offered = ahead.kernel.settle_wait(due.correlation_id, due.offer);
            assert_eq!(offered, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.wait(hidden).state, WaitState::TimedOut, "{run}");
            assert_eq!(
                outcome(eligible),
                (EventStatus::Pending, None),
                "{run}: the timeout leaves the eligible event pending"
            );

            let parked = fixture_task(&rig, rig.scope, None);
            let parked_lease = holder.kernel.claim(parked).unwrap();
            let base = store_now(&rig) + 1;
            let mut due: Vec<(Timestamp, CorrelationId)> = Vec::new();
            let on_parked = 1 + stream.index(8);
            for n in 0..65 {
                let correlation = CorrelationId::mint(rig.at(), seeded(&mut stream)).unwrap();
                let deadline = base + stream.between(0, 40);
                let owner_lease = if n < on_parked { &parked_lease } else { &lease };
                let registered = holder
                    .kernel
                    .register_wait(owner_lease, wait_on(correlation, deadline));
                assert_eq!(registered, Ok(WaitState::Open), "{run}");
                due.push((at(deadline), correlation));
            }
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            assert_eq!(
                holder.kernel.commit_step(&parked_lease, park),
                Ok(()),
                "{run}"
            );
            due.sort();
            store_at(&rig, base + 40);
            let listed = poll(&behind);
            let want: Vec<DueWait> = due[..64]
                .iter()
                .map(|&(_, correlation_id)| DueWait {
                    correlation_id,
                    offer: Settlement::Timeout,
                })
                .collect();
            assert_eq!(listed, want, "{run}: 64 of 65 in deadline and id order");
            let rows = 1 + stream.index(63);
            assert_eq!(
                poll_at(&ahead, rows),
                want[..rows],
                "{run}: the first {rows}"
            );
            let running = listed
                .iter()
                .any(|offer| rig.wait(offer.correlation_id).task == task);
            assert!(running, "{run}: a wait of a running task is listed");
            assert_eq!(rig.task(task).0.state, TaskState::Running, "{run}");
        }

        const WAKE: &str = "acceptance::p3::wake_context_projects_task_record";

        #[test]
        fn wake_context_projects_task_record() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, WAKE);
            let run = format!("{WAKE} at TOD_SEED={seed}");
            let (rig, _) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let holder = Worker::new(&rig, START);
            let earlier = Worker::new(&rig, START - stream.between(1, 5 * LEASE_TERM_MS));
            let later = Worker::new(&rig, START + stream.between(1, 5 * LEASE_TERM_MS));
            let child = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            rig.put(Record::Scope(rig.scope_record(
                child,
                Some(rig.scope),
                &[rig.scope],
            )));
            let revised = GoalVersion::new(2 + stream.between(0, 5)).unwrap();
            let child_scope = Scope {
                goal_version: revised,
                ..scope_of(&rig, child)
            };
            rig.put(Record::Scope(child_scope));
            let task = fixture_task(&rig, child, None);
            let bystander = fixture_task(&rig, child, None);
            let lease = holder.kernel.claim(task).unwrap();
            let theirs = holder.kernel.claim(bystander).unwrap();

            let compartment = CompartmentId::of(rig.scope);
            let mut effects: Vec<(OperationId, EffectKind)> = (0..6)
                .map(|n| {
                    let kind = EffectKind::new(&format!("effect-{n}-{}", stream.draw())).unwrap();
                    (
                        OperationId::derive(compartment, task, Serves::Goal, &kind, &tracker()),
                        kind,
                    )
                })
                .collect();
            effects.sort_by_key(|(id, _)| *id);
            let mut roles = [
                OperationState::Confirmed,
                OperationState::Confirmed,
                OperationState::Unknown,
                OperationState::Dispatched,
                OperationState::Intended,
                OperationState::Failed,
            ];
            stream.shuffle(&mut roles);
            for ((id, kind), role) in effects.iter().zip(roles).rev() {
                let effect = EffectRequest::new(kind.clone(), tracker(), b"body".to_vec());
                assert_eq!(
                    holder.kernel.request_effect(&lease, effect),
                    Ok(*id),
                    "{run}"
                );
                let failure = match role {
                    OperationState::Intended => continue,
                    OperationState::Unknown => Some(PortErrorKind::OutcomeUnknown),
                    OperationState::Dispatched => Some(PortErrorKind::Unavailable),
                    OperationState::Failed => Some(PortErrorKind::Refused),
                    OperationState::Confirmed => None,
                };
                if let Some(kind) = failure {
                    holder.destination.fail_next(kind);
                }
                let faults = holder.destination.faults_ran();
                let sent = holder.kernel.dispatch(&lease, *id);
                let want = if role == OperationState::Dispatched {
                    Err(KernelError::Unavailable)
                } else {
                    Ok(role)
                };
                assert_eq!(sent, want, "{run}: {id:?}");
                assert_eq!(
                    holder.destination.faults_ran() - faults,
                    usize::from(failure.is_some()),
                    "{run}: the queued fault of {id:?} fired"
                );
                assert_eq!(rig.operation(*id).state, role, "{run}: {id:?}");
            }
            let of = |state| {
                let ids = effects
                    .iter()
                    .zip(roles)
                    .filter(move |&(_, role)| role == state);
                ids.map(|((id, _), _)| *id)
            };
            let [low, high] = of(OperationState::Confirmed).collect::<Vec<_>>()[..] else {
                panic!("two confirmed operations")
            };
            let one = |state| of(state).next().unwrap();
            let operations = [
                one(OperationState::Unknown),
                one(OperationState::Dispatched),
                one(OperationState::Intended),
                one(OperationState::Failed),
                low,
                high,
            ];
            let rows = task_rows(&rig, &holder, &earlier, &lease, &mut stream);
            task_rows(&rig, &holder, &earlier, &theirs, &mut stream);
            let kind = EffectKind::new("other").unwrap();
            let other =
                OperationId::derive(compartment, bystander, Serves::Goal, &kind, &tracker());
            let effect = EffectRequest::new(kind, tracker(), vec![]);
            assert_eq!(
                holder.kernel.request_effect(&theirs, effect),
                Ok(other),
                "{run}"
            );
            assert_eq!(rig.operation(other).task, bystander, "{run}");

            let foreign = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let unreadable = CompartmentId::of(foreign);
            let elsewhere = SourceId::new("elsewhere").unwrap();
            let cursor = SourceCursor::new(
                elsewhere.clone(),
                STALE_AFTER_MS,
                foreign,
                unreadable,
                rig.at(),
            );
            rig.put(Record::SourceCursor(cursor));
            rig.ports
                .intake()
                .push(&elsewhere, arrival("foreign").with_task(task));
            let [unread] = earlier.kernel.intake(&elsewhere, 8).unwrap().stored[..] else {
                panic!("{run}: one stored event of the foreign source")
            };
            let event = rig.event(unread);
            assert_eq!(
                (event.compartment, event.task, event.status),
                (unreadable, Some(task), EventStatus::Pending),
                "{run}: bound to the task in a compartment of its own"
            );
            for scope in [child, rig.scope] {
                assert!(
                    !scope_of(&rig, scope).authority.can_read(unreadable),
                    "{run}: {scope:?} grants no read of the foreign compartment"
                );
            }
            let mut pending = rows.pending.to_vec();
            pending.push(unread);
            pending.sort();

            let expect = |waits: [CorrelationId; 4]| {
                WakeContext::new(
                    rig.task(task).0,
                    vec![
                        scope_of(&rig, child).goal_version,
                        scope_of(&rig, rig.scope).goal_version,
                    ],
                    operations.iter().map(|&id| rig.operation(id)).collect(),
                    waits.iter().map(|&id| rig.wait(id)).collect(),
                    pending.clone(),
                )
            };
            let judge = |served: &WakeContext, waits: [CorrelationId; 4], what: &str| {
                assert_eq!(*served, expect(waits), "{run}: {what}");
                let task_row = rig.task(task).0;
                assert_eq!(served.task, task_row, "{run}: {what}: the task row");
                let versions = [child, rig.scope].map(|scope| scope_of(&rig, scope).goal_version);
                assert_eq!(
                    served.goal_versions, versions,
                    "{run}: {what}: the chain's goal versions"
                );
                let held: Vec<_> = operations.iter().map(|&id| rig.operation(id)).collect();
                assert_eq!(
                    served.operations, held,
                    "{run}: {what}: the operations in state and id order"
                );
                let registered: Vec<_> = waits.iter().map(|&id| rig.wait(id)).collect();
                assert_eq!(
                    served.waits, registered,
                    "{run}: {what}: the waits in state and id order"
                );
                assert_eq!(
                    served.pending_events, pending,
                    "{run}: {what}: every bound pending id in key order"
                );
            };
            let [open_low, open_high] = rows.open;
            let parked_order = [open_low, open_high, rows.timed, rows.completed];
            let wake = |worker: &Worker| {
                quiet(&rig, worker.records(), || worker.kernel.wake_context(task)).unwrap()
            };
            let first = wake(&earlier);
            judge(&first, parked_order, "the projection");
            assert_eq!(wake(&later), first, "{run}: equal across worker clocks");

            store_at(&rig, store_now(&rig) + stream.between(1, LEASE_TERM_MS - 1));
            let renewed = holder.kernel.renew(&lease).unwrap();
            let second = wake(&later);
            judge(&second, parked_order, "the value after a commit");
            assert_ne!(second, first, "{run}: the renewal moved the task row");

            store_at(
                &rig,
                renewed.expires_at.as_millis() + 1 + stream.between(0, LEASE_TERM_MS),
            );
            let taken = later.kernel.claim(task).unwrap();
            assert!(taken.token > renewed.token, "{run}");
            let third = wake(&earlier);
            judge(&third, parked_order, "the value after a takeover");
            let mut back = third.clone();
            back.task.state = second.task.state;
            back.task.lease_holder = second.task.lease_holder;
            back.task.lease_expires_at = second.task.lease_expires_at;
            back.task.fencing_token = second.task.fencing_token;
            assert_eq!(
                back.task.grants_since_step,
                second.task.grants_since_step + 1,
                "{run}: the takeover's grant raises the count by one"
            );
            back.task.grants_since_step = second.task.grants_since_step;
            assert_eq!(
                back, second,
                "{run}: only the state, lease fields and the count differ"
            );

            let mut chain = [(child, Some(rig.scope)), (rig.scope, None)];
            stream.shuffle(&mut chain);
            let denied = KernelError::Denied(DenialKind::Read);
            let mut shown = third.goal_versions.clone();
            for (narrowed, parent) in chain {
                let stored = scope_of(&rig, narrowed);
                let raised = stored.goal_version.successor().unwrap();
                let dropped = Scope {
                    authority: rig.scope_record(narrowed, parent, &[]).authority,
                    goal_version: raised,
                    ..stored.clone()
                };
                rig.put(Record::Scope(dropped));
                let call = || later.kernel.wake_context(task);
                assert_refused(
                    observer,
                    later.records(),
                    &rig.destination,
                    denied.clone(),
                    call,
                );
                let restored = Scope {
                    goal_version: raised.successor().unwrap(),
                    ..stored
                };
                rig.put(Record::Scope(restored));
                let served = wake(&later);
                let what = format!("served after the commit that restores {narrowed:?}");
                judge(&served, parked_order, &what);
                assert_ne!(
                    served.goal_versions, shown,
                    "{run}: the restored goal version shows"
                );
                shown = served.goal_versions;
            }

            let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let call = || later.kernel.wake_context(absent);
            assert_refused(
                observer,
                later.records(),
                &rig.destination,
                denied.clone(),
                call,
            );
            let orphan = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let missing = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            rig.put(Record::Scope(rig.scope_record(
                orphan,
                Some(missing),
                &[rig.scope],
            )));
            let unresolved = fixture_task(&rig, orphan, None);
            let call = || later.kernel.wake_context(unresolved);
            assert_refused(observer, later.records(), &rig.destination, denied, call);

            let (child_row, root_row) = (scope_of(&rig, child), scope_of(&rig, rig.scope));
            let root_shut = Scope {
                authority: rig.scope_record(rig.scope, None, &[]).authority,
                ..root_row.clone()
            };
            rig.put(Record::Scope(root_shut));
            let version = |scope| rig.row(&Key::Scope(scope)).version();
            let (child_version, root_version) = (version(child), version(rig.scope));
            let child_shut = Scope {
                authority: rig.scope_record(child, Some(rig.scope), &[]).authority,
                ..child_row.clone()
            };
            let swap = Transaction::new()
                .put(Record::Scope(child_shut), Expect::Version(child_version))
                .put(Record::Scope(root_row), Expect::Version(root_version));
            let hooked = Hooked::over(rig.worker_store());
            let sharing = rig.destination.sharing("hooked waker", vec![]);
            let waker = kernel_of(&rig, hooked.clone(), sharing.clone());
            let handoff = Handoff::new();
            let (hand, watch) = (handoff.clone(), rig.worker_store());
            hooked.after_get(Key::Scope(child), move || {
                assert_eq!(watch.commit(swap), Ok(()));
                hand.hand(&watch);
            });
            let contended = KernelError::Contended;
            let call = || waker.wake_context(task);
            assert_refused_after_hook(
                observer,
                hooked.records(),
                &sharing,
                &handoff,
                contended,
                call,
            );
            assert_eq!(
                hooked.ran().after_get,
                1,
                "{run}: the grant moved between the two loads"
            );
            let denied = KernelError::Denied(DenialKind::Read);
            let call = || waker.wake_context(task);
            assert_refused(observer, hooked.records(), &sharing, denied, call);
            rig.put(Record::Scope(child_row));
            let served = quiet(&rig, hooked.records(), || waker.wake_context(task));
            let what = "served once both scopes grant";
            judge(&served.expect(what), parked_order, what);

            for moved in [rig.scope, child] {
                let stored = scope_of(&rig, moved);
                let revised = Scope {
                    goal_version: stored.goal_version.successor().unwrap(),
                    ..stored
                };
                let handoff = Handoff::new();
                let (hand, watch) = (handoff.clone(), rig.worker_store());
                let revise = peer_put(&rig, Record::Scope(revised));
                hooked.before_read(move || {
                    revise();
                    hand.hand(&watch);
                });
                let ran = hooked.ran().before_read;
                let contended = KernelError::Contended;
                let call = || waker.wake_context(task);
                assert_refused_after_hook(
                    observer,
                    hooked.records(),
                    &sharing,
                    &handoff,
                    contended,
                    call,
                );
                assert_eq!(
                    hooked.ran().before_read,
                    ran + 1,
                    "{run}: {moved:?} moved after both scope loads"
                );
                let served = quiet(&rig, hooked.records(), || waker.wake_context(task));
                let what = format!("served with the revised goal version of {moved:?}");
                judge(&served.expect(&what), parked_order, &what);
            }

            for key in [Key::Task(task), Key::Scope(child), Key::Scope(rig.scope)] {
                let stored = rig.row(&key);
                let handoff = Handoff::new();
                let (hand, watch) = (handoff.clone(), rig.worker_store());
                let bump = peer_put(&rig, stored.record().clone());
                hooked.after_read(move || {
                    bump();
                    hand.hand(&watch);
                });
                hooked.after_read(|| ());
                hooked.after_read(|| ());
                let ran = hooked.ran().after_read;
                let contended = KernelError::Contended;
                let call = || waker.wake_context(task);
                assert_refused_after_hook(
                    observer,
                    hooked.records(),
                    &sharing,
                    &handoff,
                    contended,
                    call,
                );
                assert_eq!(
                    hooked.ran().after_read,
                    ran + 3,
                    "{run}: {key:?} moved after the third indexed read"
                );
                assert_eq!(
                    rig.row(&key),
                    Versioned::new(stored.record().clone(), stored.version() + 1),
                    "{run}: the peer raised the version of {key:?} and kept its record"
                );
                let served = quiet(&rig, hooked.records(), || waker.wake_context(task));
                let what = format!("served after the version of {key:?} rose");
                judge(&served.expect(&what), parked_order, &what);
            }

            assert_eq!(rig.kernel.cancel_task(task), Ok(()), "{run}");
            let cancelled = wake(&earlier);
            let settled_order = [rows.timed, open_low, rows.completed, open_high];
            judge(&cancelled, settled_order, "the value after the cancel");
            let states: Vec<WaitState> = cancelled.waits.iter().map(|wait| wait.state).collect();
            let want = [
                WaitState::TimedOut,
                WaitState::Cancelled,
                WaitState::Completed,
                WaitState::Cancelled,
            ];
            assert_eq!(states, want, "{run}");
            let parked_states: Vec<WaitState> = first.waits.iter().map(|wait| wait.state).collect();
            let want = [
                WaitState::Open,
                WaitState::Open,
                WaitState::TimedOut,
                WaitState::Completed,
            ];
            assert_eq!(parked_states, want, "{run}");

            let page = PageLimit::MAX.get();
            let wide = fixture_task(&rig, child, None);
            let wide_lease = holder.kernel.claim(wide).unwrap();
            let mut wide_operations: Vec<OperationId> = (0..=page)
                .map(|n| {
                    let kind = EffectKind::new(&format!("wide-{n}-{}", stream.draw())).unwrap();
                    let id =
                        OperationId::derive(compartment, wide, Serves::Goal, &kind, &tracker());
                    let effect = EffectRequest::new(kind, tracker(), vec![]);
                    let requested = holder.kernel.request_effect(&wide_lease, effect);
                    assert_eq!(requested, Ok(id), "{run}: the wide operation {n}");
                    id
                })
                .collect();
            wide_operations.sort();
            let far = store_now(&rig) + 100 * LEASE_TERM_MS;
            let mut wide_waits: Vec<CorrelationId> = (0..=page)
                .map(|_| {
                    let correlation = CorrelationId::mint(rig.at(), seeded(&mut stream)).unwrap();
                    let registered = holder
                        .kernel
                        .register_wait(&wide_lease, wait_on(correlation, far));
                    assert_eq!(registered, Ok(WaitState::Open), "{run}");
                    correlation
                })
                .collect();
            wide_waits.sort();
            for n in 0..=page {
                let bound = arrival(&format!("wide-{n}")).with_task(wide);
                rig.ports.intake().push(&rig.source, bound);
            }
            let mut wide_pending = earlier.kernel.intake(&rig.source, page).unwrap().stored;
            wide_pending.extend(earlier.kernel.intake(&rig.source, page).unwrap().stored);
            assert_eq!(wide_pending.len(), page + 1, "{run}: one page and one more");
            wide_pending.sort();
            let served = quiet(&rig, later.records(), || later.kernel.wake_context(wide));
            let served = served.expect("the wide task's context");
            let held: Vec<_> = wide_operations
                .iter()
                .map(|&id| rig.operation(id))
                .collect();
            assert_eq!(
                served.operations,
                held,
                "{run}: {} operations in id order",
                page + 1
            );
            let registered: Vec<_> = wide_waits.iter().map(|&id| rig.wait(id)).collect();
            assert_eq!(
                served.waits,
                registered,
                "{run}: {} waits in id order",
                page + 1
            );
            assert_eq!(
                served.pending_events,
                wide_pending,
                "{run}: {} pending ids in key order",
                page + 1
            );
            let versions = [child, rig.scope].map(|scope| scope_of(&rig, scope).goal_version);
            assert_eq!(served.task, rig.task(wide).0, "{run}: the wide task row");
            assert_eq!(
                served.goal_versions, versions,
                "{run}: the wide task's chain of goal versions"
            );
            let built = WakeContext::new(
                rig.task(wide).0,
                versions.to_vec(),
                held,
                registered,
                wide_pending,
            );
            assert_eq!(served, built, "{run}: the wide projection");
        }

        #[test]
        fn cancel_reaches_task_tree() {
            let seed = tod_seed();
            let run = format!("{CANCEL} at TOD_SEED={seed}");
            let probe = tree_of(seed);
            let canceller = Worker::new(&probe.rig, START);
            let observer = probe.rig.observer();
            let illegal = KernelError::IllegalTransition;
            let call = || canceller.kernel.cancel_task(probe.done);
            assert_refused(
                observer,
                canceller.records(),
                &probe.rig.destination,
                illegal,
                call,
            );
            let before = kept(&probe);
            assert_eq!(
                canceller.kernel.cancel_task(probe.root),
                Ok(()),
                "{run}: the live root"
            );
            ended(&probe, &before, &run);
            let commits = canceller.records().commits();
            for kill in 0..commits {
                let tree = tree_of(seed);
                let before = kept(&tree);
                let killed = Worker::new(&tree.rig, START);
                killed.records().kill_after(kill);
                let first = killed.kernel.cancel_task(tree.root);
                assert_eq!(
                    first,
                    Err(KernelError::Unavailable),
                    "{run}: killed after {kill}"
                );
                assert!(
                    killed.records().killed(),
                    "{run}: the kill after {kill} fired"
                );
                prefix(&tree, &format!("{run}, killed after {kill}"));
                let again = Worker::new(&tree.rig, START);
                let repeated = again.kernel.cancel_task(tree.root);
                assert_eq!(repeated, Ok(()), "{run}: the repeat after {kill}");
                ended(&tree, &before, &format!("{run}, killed after {kill}"));
            }

            let (rig, _) = Rig::over(NoScan::over);
            let holder = Worker::new(&rig, START);
            let root = fixture_task(&rig, rig.scope, None);
            let racing = fixture_task(&rig, rig.scope, Some(root));
            let grandchild = fixture_task(&rig, rig.scope, Some(racing));
            let deepest = fixture_task(&rig, rig.scope, Some(grandchild));
            let wide: Vec<TaskId> = (0..PageLimit::MAX.get())
                .map(|_| fixture_task(&rig, rig.scope, Some(root)))
                .collect();
            let racing_lease = holder.kernel.claim(racing).unwrap();
            let root_lease = holder.kernel.claim(root).unwrap();
            let (raced, spared) = (rig.correlation(), rig.correlation());
            let due_at = store_now(&rig) + 1;
            for (correlation, deadline) in [(raced, due_at), (spared, due_at + 100 * LEASE_TERM_MS)]
            {
                let wait = wait_on(correlation, deadline);
                let registered = holder.kernel.register_wait(&root_lease, wait);
                assert_eq!(registered, Ok(WaitState::Open), "{run}");
            }
            let hooked = Hooked::over(rig.worker_store());
            let walker = kernel_of(
                &rig,
                hooked.clone(),
                rig.destination.sharing("walker", vec![]),
            );
            let finished = Arc::new(Mutex::new(None));
            let (witness, watch) = (finished.clone(), rig.worker_store());
            let finisher = Worker::new(&rig, START);
            hooked.after_get(Key::Task(racing), move || {
                let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
                assert_eq!(finisher.kernel.commit_step(&racing_lease, finish), Ok(()));
                *locked(&witness) = watch.get(&Key::Task(racing)).unwrap();
            });
            let settled_row = Arc::new(Mutex::new(None));
            let (kept_row, watch) = (settled_row.clone(), rig.worker_store());
            let settler = Worker::new(&rig, START);
            hooked.before_commit(move || {
                watch.set(at(due_at));
                let timeout = settler.kernel.settle_wait(raced, Settlement::Timeout);
                assert_eq!(timeout, Ok(SettleOutcome::Settled));
                *locked(&kept_row) = watch.get(&Key::Wait(raced)).unwrap();
            });
            let late = TaskId::mint(at(START - 1), rig.draw()).unwrap();
            assert!(
                wide.iter().all(|&id| late < id),
                "{run}: the late child sorts inside the first page"
            );
            let created = rig.observer().now().unwrap();
            let compartment = CompartmentId::of(rig.scope);
            let mut late_task = Task::new(late, Serves::Goal, rig.scope, compartment, created);
            late_task.parent_task = Some(root);
            hooked.before_commit(peer_put(&rig, Record::Task(late_task)));
            assert_eq!(walker.cancel_task(root), Ok(()), "{run}: the hooked walk");
            let ran = hooked.ran();
            assert_eq!(
                (ran.after_get, ran.before_commit),
                (1, 2),
                "{run}: the finish, the late child and the settlement landed inside the walk"
            );
            let settled = locked(&settled_row).clone();
            let settled = settled.expect("the settlement stored the wait");
            assert_eq!(
                rig.row(&Key::Wait(raced)),
                settled,
                "{run}: the settled wait keeps the settlement's row"
            );
            assert_eq!(rig.wait(spared).state, WaitState::Cancelled, "{run}");
            let row = locked(&finished).clone();
            let row = row.expect("the finish stored the racing child");
            assert_eq!(
                rig.row(&Key::Task(racing)),
                row,
                "{run}: the finished child keeps the finish's row"
            );
            assert_eq!(rig.task(racing).0.state, TaskState::Done, "{run}");
            for id in wide.iter().chain([&grandchild, &deepest, &late, &root]) {
                assert_eq!(
                    rig.task(*id).0.state,
                    TaskState::Cancelled,
                    "{run}: {id:?} under the hooked walk's root"
                );
            }
        }

        const BEHIND_FINISH: &str = "acceptance::p3::a_registration_behind_a_finish_leaves_no_done_task_beside_an_open_wait";

        /// R12 and WT-1: a peer's `register_wait` under the finish's lease runs inside a hook behind the
        /// finish's read of the task's open waits. The registration puts the task's row, so the finish's
        /// commit conflicts on the task's key and its next plan reads the open waits again. Where the
        /// registration stores its wait `Open`, the finish is refused `IllegalTransition` and the task stays
        /// `Running`; where a pending completion stores the wait `Completed`, the finish commits `Done`.
        /// In both inputs the hook sees the task record from the lease check at `version + 1`.
        #[test]
        fn a_registration_behind_a_finish_leaves_no_done_task_beside_an_open_wait() {
            let seed = tod_seed();
            let deadline = START + Stream::new(seed, BEHIND_FINISH).between(1, LEASE_TERM_MS);
            // The input, then the registration's stored wait, the finish's answer, its commit attempts behind
            // a conflict on the task's key, and the task's state.
            let inputs = [
                (
                    false,
                    WaitState::Open,
                    Err(KernelError::IllegalTransition),
                    vec![],
                    TaskState::Running,
                ),
                (
                    true,
                    WaitState::Completed,
                    Ok(()),
                    vec![Ok(())],
                    TaskState::Done,
                ),
            ];
            for (pending, stored, answer_of_finish, after, state) in inputs {
                let run =
                    format!("{BEHIND_FINISH} at TOD_SEED={seed}, pending completion {pending}");
                let (rig, hooked) = Rig::over(Hooked::over);
                let lease = rig.leased_task("finisher");
                let correlation = rig.correlation();
                if pending {
                    rig.take_in(arrival("completion").with_correlation_id(correlation));
                }
                let (peer, held, label) = (rig.other_worker(), lease.clone(), run.clone());
                let (as_read, version) = rig.task(lease.task);
                let watch = rig.worker_store();
                hooked.after_read(move || {
                    let registered = peer.register_wait(&held, wait_on(correlation, deadline));
                    assert_eq!(registered, Ok(stored), "{label}: the registration's answer");
                    let row = watch.get(&Key::Task(held.task));
                    assert_eq!(
                        row,
                        Ok(Some(Versioned::new(Record::Task(as_read), version + 1))),
                        "{label}: the registration put the task's row as its lease check read it"
                    );
                });
                let (from, reads) = (hooked.commit_attempts().len(), hooked.wait_limits().len());
                let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
                let finished = rig.kernel.commit_step(&lease, finish);
                assert_eq!(
                    hooked.ran().after_read,
                    1,
                    "{run}: the registration ran behind the finish's read of the open waits"
                );
                let conflict = Err(CommitError::Conflict(Key::Task(lease.task)));
                let attempts: Vec<_> = [conflict].into_iter().chain(after).collect();
                assert_eq!(finished, answer_of_finish, "{run}: the finish's answer");
                assert_eq!(
                    hooked.commit_attempts()[from..],
                    attempts[..],
                    "{run}: the finish's commit attempts"
                );
                assert_eq!(
                    hooked.wait_limits().len(),
                    reads + 2,
                    "{run}: the finish read the task's open waits a second time"
                );
                assert_eq!(rig.task(lease.task).0.state, state, "{run}: the task");
                assert_eq!(rig.wait(correlation).state, stored, "{run}: the wait");
            }
        }

        const RENEWED: &str =
            "acceptance::p3::a_renewal_inside_a_registration_commit_stands_in_its_task_row";

        /// R12 and WT-1: a renewal lands inside the registration's commit. The registration's put of the task
        /// row conflicts on the task's key, its next plan reads the renewal's row, and its commit puts that row
        /// as read, so the stored task is the renewal's row one version above the renewal's.
        #[test]
        fn a_renewal_inside_a_registration_commit_stands_in_its_task_row() {
            let seed = tod_seed();
            let run = format!("{RENEWED} at TOD_SEED={seed}");
            let later = START + Stream::new(seed, RENEWED).between(1, LEASE_TERM_MS);
            let (rig, hooked) = Rig::over(Hooked::over);
            let lease = rig.leased_task("renewed");
            store_at(&rig, later);
            let renewed = Arc::new(Mutex::new(None));
            let (kept, peer, held) = (renewed.clone(), rig.other_worker(), lease.clone());
            let observer = rig.worker_store();
            hooked.before_commit(move || {
                let renewal = peer.renew(&held);
                let row = observer.get(&Key::Task(held.task)).unwrap();
                *locked(&kept) = Some((renewal, row.expect("the renewed task's row")));
            });
            let from = hooked.commit_attempts().len();
            let correlation = rig.correlation();
            let registered = rig
                .kernel
                .register_wait(&lease, wait_on(correlation, later + 1));
            assert_eq!(registered, Ok(WaitState::Open), "{run}: the registration");
            assert_eq!(hooked.ran().before_commit, 1, "{run}: the renewal ran");
            let conflict = Err(CommitError::Conflict(Key::Task(lease.task)));
            assert_eq!(
                hooked.commit_attempts()[from..],
                [conflict, Ok(())],
                "{run}: the registration plans again behind the renewal"
            );
            let (renewal, row) = locked(&renewed).take().expect("the hook kept the renewal");
            let moved = Lease::new(lease.task, lease.token, at(later + LEASE_TERM_MS));
            assert_eq!(renewal, Ok(moved), "{run}: the renewal");
            let (stored, version) = rig.task(lease.task);
            assert_eq!(
                (Record::Task(stored), version),
                (row.record().clone(), row.version() + 1),
                "{run}: the registration puts the renewal's row under the next version"
            );
            assert_eq!(rig.wait(correlation).state, WaitState::Open, "{run}");
        }

        const SETTLED_FIRST: &str = "acceptance::p3::a_park_behind_a_settlement_stores_pending";

        /// R13 and WT-2: the other wait of the running parker settles by a timeout or a completion, in one
        /// commit that puts the event, where there is one, the wait and the task as loaded with its bit set,
        /// one version up. The unnamed park behind it is one commit with one put of the task, which stores the
        /// row as read but `Pending` with the bit clear and the count of grants at 0. Behind the timeout's park,
        /// `next_work` lists nothing at the stored expiry and the task one millisecond past it. Behind the
        /// completion's park, the kernel that made the first claim claims the task again before the expiry, and
        /// the unnamed park under that claim meets a clear bit and stores `Waiting`.
        #[test]
        fn a_park_behind_a_settlement_stores_pending() {
            let seed = tod_seed();
            let offset = Stream::new(seed, SETTLED_FIRST).between(1, LEASE_TERM_MS / 2);
            for settles in [Settles::ByTimeout, Settles::ByCompletion] {
                let run = format!("{SETTLED_FIRST} at TOD_SEED={seed}, {settles:?}");
                let fx = Parker::new(offset);
                let (rig, lease) = (&fx.rig, &fx.lease);
                let open = fx.other_wait();
                let offer = fx.offer(settles);
                let committed = fx.committed();
                let from = fx.hooked.commit_attempts().len();
                let (loaded, version) = rig.task(lease.task);
                let settled = rig.kernel.settle_wait(fx.other, offer);
                assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}: the settlement");
                fx.other_settled(&open, settles, offer, &run);
                let (before, set_at) = rig.task(lease.task);
                let set = Task {
                    woken: true,
                    ..loaded
                };
                let what = "the settlement puts the loaded row with the bit set";
                assert_eq!((&before, set_at), (&set, version + 1), "{run}: {what}");
                let park = rig.kernel.commit_step(lease, bare_park());
                assert_eq!(park, Ok(()), "{run}: the park");
                let woke = Task {
                    state: TaskState::Pending,
                    woken: false,
                    grants_since_step: 0,
                    ..before
                };
                assert_eq!(fx.task(), woke, "{run}: the parked task");
                assert_eq!(
                    fx.hooked.commit_attempts()[from..],
                    [Ok(()), Ok(())],
                    "{run}: one commit for the settlement and one for the park"
                );
                let wait = Key::Wait(fx.other);
                let first = match offer {
                    Settlement::Completion(id) => Key::Event(id),
                    Settlement::Timeout => {
                        let entry = rig.entry(lease.task, "timeout", std::slice::from_ref(&wait));
                        Key::TraceEntry(entry.id)
                    }
                };
                let task = Key::Task(lease.task);
                let settling = vec![first, wait, task.clone()];
                assert_eq!(
                    put_keys(&committed),
                    vec![settling, vec![task]],
                    "{run}: the puts of the settlement and of the park"
                );
                assert_eq!(rig.wait(fx.witness).state, WaitState::Open, "{run}");
                let expiry = lease.expires_at.as_millis();
                match settles {
                    Settles::ByTimeout => {
                        store_at(rig, expiry);
                        let work = rig.kernel.next_work(limit(64));
                        let at_expiry = "at the stored expiry";
                        assert_eq!(work, Ok(Work::new(vec![], vec![])), "{run}: {at_expiry}");
                        store_at(rig, expiry + 1);
                        let work = rig.kernel.next_work(limit(64));
                        let listed = Work::new(vec![lease.task], vec![]);
                        assert_eq!(work, Ok(listed), "{run}: one millisecond past the expiry");
                    }
                    Settles::ByCompletion => {
                        assert!(store_now(rig) < expiry, "{run}: inside the lease's term");
                        let again = rig.kernel.claim(lease.task);
                        let again = again.unwrap_or_else(|error| panic!("{run}: {error:?}"));
                        assert!(
                            again.token > lease.token,
                            "{run}: the claim raises the token"
                        );
                        let park = rig.kernel.commit_step(&again, bare_park());
                        assert_eq!(park, Ok(()), "{run}: the park under the second claim");
                        let state = (TaskState::Waiting, false);
                        assert_eq!(fx.state(), state, "{run}: the second park");
                    }
                }
            }
        }

        const SETTLED_INSIDE: &str =
            "acceptance::p3::a_settlement_inside_a_park_commit_plans_the_park_again";

        /// R14 and WT-3: a peer settles the other wait inside a hook before the park's first commit attempt,
        /// with the bit clear at the park's read. The settlement puts the task row with the bit set, so the
        /// park's attempt conflicts on the task's key, the only key that moved; its next plan reads the bit
        /// and stores the settlement's row `Pending` with the bit clear and the count of grants at 0.
        #[test]
        fn a_settlement_inside_a_park_commit_plans_the_park_again() {
            let seed = tod_seed();
            let offset = Stream::new(seed, SETTLED_INSIDE).between(1, LEASE_TERM_MS / 2);
            for settles in [Settles::ByTimeout, Settles::ByCompletion] {
                let run = format!("{SETTLED_INSIDE} at TOD_SEED={seed}, {settles:?}");
                let fx = Parker::new(offset);
                let open = fx.other_wait();
                let offer = fx.offer(settles);
                assert!(
                    !fx.task().woken,
                    "{run}: the bit is clear at the park's read"
                );
                let settled_row = Arc::new(Mutex::new(None));
                let (row, observer) = (settled_row.clone(), fx.rig.worker_store());
                let (peer, other, task) = (fx.rig.other_worker(), fx.other, fx.lease.task);
                fx.hooked.before_commit(move || {
                    let settled = peer.settle_wait(other, offer);
                    assert_eq!(settled, Ok(SettleOutcome::Settled), "the settlement");
                    *locked(&row) = observer.get(&Key::Task(task)).unwrap();
                });
                let from = fx.hooked.commit_attempts().len();
                let park = fx.rig.kernel.commit_step(&fx.lease, bare_park());
                assert_eq!(park, Ok(()), "{run}: the park");
                assert_eq!(
                    fx.hooked.ran().before_commit,
                    1,
                    "{run}: the settlement ran"
                );
                let conflict = Err(CommitError::Conflict(Key::Task(task)));
                assert_eq!(
                    fx.hooked.commit_attempts()[from..],
                    [conflict, Ok(())],
                    "{run}: the park plans again behind the settlement"
                );
                let row = locked(&settled_row).take().map(Versioned::into_record);
                let Some(Record::Task(settled)) = row else {
                    panic!("{run}: the hook read the settled task's row");
                };
                assert!(settled.woken, "{run}: the settlement set the bit");
                let woke = Task {
                    state: TaskState::Pending,
                    woken: false,
                    grants_since_step: 0,
                    ..settled
                };
                assert_eq!(fx.task(), woke, "{run}: the parked task");
                fx.other_settled(&open, settles, offer, &run);
                assert_eq!(fx.rig.wait(fx.witness).state, WaitState::Open, "{run}");
            }
        }

        const WITNESS_INSIDE: &str = "acceptance::p3::a_settlement_of_the_witness_inside_a_woken_park_commit_refuses_the_park";

        /// The park reads `woken` as true before a peer settles its witness in `before_commit`. The settlement
        /// conflicts with the park's attempt and triggers its refusal.
        #[test]
        fn a_settlement_of_the_witness_inside_a_woken_park_commit_refuses_the_park() {
            let seed = tod_seed();
            let run = format!("{WITNESS_INSIDE} at TOD_SEED={seed}");
            let offset = Stream::new(seed, WITNESS_INSIDE).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let offer = fx.offer(Settles::ByCompletion);
            let settled = fx.rig.kernel.settle_wait(fx.other, offer);
            assert_eq!(
                settled,
                Ok(SettleOutcome::Settled),
                "{run}: the first settlement"
            );
            let before = fx.rig.task(fx.lease.task);
            assert!(before.0.woken, "{run}: the bit is set at the park's read");
            let completion = arrival("witness").with_correlation_id(fx.witness);
            let offer = Settlement::Completion(fx.rig.take_in(completion));
            let (peer, witness) = (fx.rig.other_worker(), fx.witness);
            fx.hooked.before_commit(move || {
                let settled = peer.settle_wait(witness, offer);
                assert_eq!(
                    settled,
                    Ok(SettleOutcome::Settled),
                    "the witness's settlement"
                );
            });
            let from = fx.hooked.commit_attempts().len();
            let park = fx.rig.kernel.commit_step(&fx.lease, bare_park());
            assert_eq!(park, Err(KernelError::IllegalTransition), "{run}: the park");
            assert_eq!(
                fx.hooked.ran().before_commit,
                1,
                "{run}: the settlement ran"
            );
            assert_eq!(
                fx.hooked.commit_attempts()[from..],
                [Err(CommitError::Conflict(Key::Wait(witness)))],
                "{run}: the woken park's one attempt conflicts on its witness, whose settlement checks the task"
            );
            assert_eq!(
                fx.rig.task(fx.lease.task),
                before,
                "{run}: the task row and version"
            );
            assert_eq!(fx.rig.wait(witness).state, WaitState::Completed, "{run}");
        }

        const NAMED: &str =
            "acceptance::p3::a_park_naming_only_its_new_wait_behind_a_settlement_stores_pending";

        /// R13 and WT-2 for a park that names the wait it registers alone: a wait of the running parker settles
        /// by a timeout or a completion, and then the step registers a new wait and parks naming it. The park
        /// stores the row as read but `Pending` with the bit clear and the count of grants at 0, and the new wait
        /// is `Open`.
        #[test]
        fn a_park_naming_only_its_new_wait_behind_a_settlement_stores_pending() {
            let seed = tod_seed();
            let offset = Stream::new(seed, NAMED).between(1, LEASE_TERM_MS / 2);
            for settles in [Settles::ByTimeout, Settles::ByCompletion] {
                let run = format!("{NAMED} at TOD_SEED={seed}, {settles:?}");
                let fx = Parker::new(offset);
                let open = fx.other_wait();
                let offer = fx.offer(settles);
                let settled = fx.rig.kernel.settle_wait(fx.other, offer);
                assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}: the settlement");
                fx.other_settled(&open, settles, offer, &run);
                let before = fx.task();
                let named = fx.rig.correlation();
                let waits = vec![wait_on(named, fx.claimed + LEASE_TERM_MS)];
                let park = Step::new(vec![], waits, vec![], StepEnd::Park);
                assert_eq!(fx.rig.kernel.commit_step(&fx.lease, park), Ok(()), "{run}");
                let state = fx.rig.wait(named).state;
                assert_eq!(state, WaitState::Open, "{run}: the named wait");
                let woke = Task {
                    state: TaskState::Pending,
                    woken: false,
                    grants_since_step: 0,
                    ..before
                };
                assert_eq!(fx.task(), woke, "{run}: the parked task");
            }
        }

        const UNLISTED: &str =
            "acceptance::p3::a_continuing_step_beside_an_unlisted_completion_sets_the_bit";

        /// R13 and WT-2 (row C16): a continuing step whose new wait is born `Completed` beside the completion it
        /// lists leaves the bit clear. The next continuing step stores one new wait `Completed` beside a
        /// completion it does not list and another `Open`, in one commit whose task put carries the bit set,
        /// since its answer does not tell the run that a wait was born settled. A continuing step behind it
        /// carries the bit, and the unnamed park behind that stores the task `Pending` with the bit clear.
        #[test]
        fn a_continuing_step_beside_an_unlisted_completion_sets_the_bit() {
            let seed = tod_seed();
            let run = format!("{UNLISTED} at TOD_SEED={seed}");
            let offset = Stream::new(seed, UNLISTED).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let deadline = fx.claimed + offset;
            let step = |waits: &[CorrelationId], handled: Vec<EventId>| {
                let waits = waits.iter().map(|&wait| wait_on(wait, deadline)).collect();
                let step = Step::new(handled, waits, vec![], StepEnd::Continue);
                fx.rig.kernel.commit_step(&fx.lease, step)
            };
            let listed = fx.rig.correlation();
            let listed_completion = fx
                .rig
                .take_in(arrival("listed").with_correlation_id(listed));
            assert_eq!(step(&[listed], vec![listed_completion]), Ok(()), "{run}");
            assert_eq!(fx.rig.wait(listed).state, WaitState::Completed, "{run}");
            let clear = (TaskState::Running, false);
            assert_eq!(
                fx.state(),
                clear,
                "{run}: a listed completion leaves the bit"
            );
            let (born, open) = (fx.rig.correlation(), fx.rig.correlation());
            let completion = fx.rig.take_in(arrival("born").with_correlation_id(born));
            let committed = fx.committed();
            // The first step handled `listed_completion` and bound it to the task.
            assert_eq!(
                step(&[born, open], vec![listed_completion]),
                Ok(()),
                "{run}"
            );
            let states = (fx.rig.wait(born).state, fx.rig.wait(open).state);
            assert_eq!(states, (WaitState::Completed, WaitState::Open), "{run}");
            assert_eq!(
                fx.rig.event_status(completion),
                EventStatus::Handled,
                "{run}"
            );
            let mut events = vec![listed_completion, completion];
            events.sort();
            let keys: Vec<Key> = [Key::Wait(born), Key::Wait(open)]
                .into_iter()
                .chain(events.into_iter().map(Key::Event))
                .chain([Key::Task(fx.lease.task)])
                .collect();
            let what = "the step's one commit and its puts";
            assert_eq!(put_keys(&committed), vec![keys], "{run}: {what}");
            let set = (TaskState::Running, true);
            assert_eq!(fx.state(), set, "{run}: the step's task put sets the bit");
            let later = fx.rig.correlation();
            assert_eq!(step(&[later], vec![]), Ok(()), "{run}");
            assert_eq!(fx.state(), set, "{run}: a continuing step carries the bit");
            assert_eq!(
                fx.rig.kernel.commit_step(&fx.lease, bare_park()),
                Ok(()),
                "{run}"
            );
            let parked = (TaskState::Pending, false);
            assert_eq!(fx.state(), parked, "{run}: the parked task");
        }

        const KEPT: &str =
            "acceptance::p3::a_settlement_beside_a_set_bit_or_a_pending_task_leaves_the_task_row";

        /// R13's set rule, in two rows that return by name: a settlement of a running task whose bit is set, and
        /// a settlement of a `Pending` task's wait, each commit the event and the wait alone and leave the task
        /// row and its version as stored. The holder's claim behind them and its park beside the witness meet a
        /// clear bit, and the park stores `Waiting`.
        /// A completion offered to a settled wait after either the claim or the park ends `Handled` in a commit
        /// of the event alone.
        #[test]
        fn a_settlement_beside_a_set_bit_or_a_pending_task_leaves_the_task_row() {
            let seed = tod_seed();
            let run = format!("{KEPT} at TOD_SEED={seed}");
            let offset = Stream::new(seed, KEPT).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let (second, third) = (fx.rig.correlation(), fx.rig.correlation());
            for correlation in [second, third] {
                let request = wait_on(correlation, fx.claimed + LEASE_TERM_MS);
                let registered = fx.rig.kernel.register_wait(&fx.lease, request);
                assert_eq!(registered, Ok(WaitState::Open), "{run}");
            }
            let settle = |correlation: CorrelationId, version: u64| {
                let arrival = arrival(&format!("completion-{correlation:?}"));
                let event = fx.rig.take_in(arrival.with_correlation_id(correlation));
                let committed = fx.committed();
                let offer = Settlement::Completion(event);
                let settled = fx.rig.kernel.settle_wait(correlation, offer);
                assert_eq!(
                    settled,
                    Ok(SettleOutcome::Settled),
                    "{run}: {correlation:?}"
                );
                let guards = locked(&committed)
                    .iter()
                    .map(|t| t.guards().to_vec())
                    .collect();
                let check = Guard::Check(Key::Task(fx.lease.task), Expect::Version(version));
                let alone = vec![vec![Key::Event(event), Key::Wait(correlation)]];
                ((put_keys(&committed), guards), (alone, vec![vec![check]]))
            };
            let late = |correlation: CorrelationId, label: &str| {
                let event = fx
                    .rig
                    .take_in(arrival(label).with_correlation_id(correlation));
                let committed = fx.committed();
                let offer = Settlement::Completion(event);
                let settled = fx.rig.kernel.settle_wait(correlation, offer);
                let already = SettleOutcome::AlreadySettled(WaitState::Completed);
                assert_eq!(settled, Ok(already), "{run}: {label}");
                let stored = fx.rig.event(event);
                let handled = (EventStatus::Handled, Some(fx.lease.task));
                assert_eq!((stored.status, stored.task), handled, "{run}: {label}");
                assert_eq!(
                    put_keys(&committed),
                    vec![vec![Key::Event(event)]],
                    "{run}: {label}"
                );
            };
            let offer = fx.offer(Settles::ByCompletion);
            let settled = fx.rig.kernel.settle_wait(fx.other, offer);
            assert_eq!(
                settled,
                Ok(SettleOutcome::Settled),
                "{run}: the first settlement"
            );
            let set = fx.rig.task(fx.lease.task);
            assert!(set.0.woken, "{run}: the first settlement set the bit");
            let (puts, alone) = settle(second, set.1);
            assert_eq!(
                puts, alone,
                "{run}: the second settlement checks the task row"
            );
            assert_eq!(
                fx.rig.task(fx.lease.task),
                set,
                "{run}: the task row and version"
            );
            let park = fx.rig.kernel.commit_step(&fx.lease, bare_park());
            assert_eq!(park, Ok(()), "{run}: the park");
            let woke = fx.rig.task(fx.lease.task);
            let state = (woke.0.state, woke.0.woken);
            assert_eq!(state, (TaskState::Pending, false), "{run}: the park");
            let (puts, alone) = settle(third, woke.1);
            assert_eq!(
                puts, alone,
                "{run}: the Pending task's settlement checks the task row"
            );
            assert_eq!(
                fx.rig.task(fx.lease.task),
                woke,
                "{run}: the task row and version"
            );
            let again = fx.rig.kernel.claim(fx.lease.task);
            let again = again.unwrap_or_else(|error| panic!("{run}: {error:?}"));
            let claimed = fx.rig.task(fx.lease.task);
            let running = (claimed.0.state, claimed.0.woken);
            assert_eq!(running, (TaskState::Running, false), "{run}: the claim");
            late(fx.other, "late-beside-running");
            assert_eq!(
                fx.rig.task(fx.lease.task),
                claimed,
                "{run}: a late completion leaves the running task's row and bit"
            );
            let park = fx.rig.kernel.commit_step(&again, bare_park());
            assert_eq!(park, Ok(()), "{run}: the park under the second claim");
            let waiting = fx.rig.task(fx.lease.task);
            let parked = (waiting.0.state, waiting.0.woken);
            assert_eq!(
                parked,
                (TaskState::Waiting, false),
                "{run}: the park beside the witness"
            );
            late(second, "late-beside-waiting");
            assert_eq!(
                fx.rig.task(fx.lease.task),
                waiting,
                "{run}: a late completion leaves the waiting task's row"
            );
        }

        const PARKED_INSIDE: &str =
            "acceptance::p3::a_park_and_a_claim_inside_a_settlement_of_a_woken_task_wake_it";

        /// R13's check of a woken task: a settlement reads the running task with its bit set and checks the
        /// task's version. Inside its commit the holder parks, which stores the task `Pending` and clears the
        /// bit, claims it again and parks again, which stores `Waiting`. The settlement's attempt conflicts on
        /// the task's key, and its next plan reads the task `Waiting` and puts it `Pending`, so the settlement
        /// wakes the second park.
        #[test]
        fn a_park_and_a_claim_inside_a_settlement_of_a_woken_task_wake_it() {
            for new_wait in [false, true] {
                parks_inside_a_settlement(new_wait);
            }
        }

        fn parks_inside_a_settlement(new_wait: bool) {
            let seed = tod_seed();
            let run = format!("{PARKED_INSIDE} at TOD_SEED={seed}, a new wait: {new_wait}");
            let offset = Stream::new(seed, PARKED_INSIDE).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let offer = fx.offer(Settles::ByCompletion);
            let settled = fx.rig.kernel.settle_wait(fx.other, offer);
            assert_eq!(
                settled,
                Ok(SettleOutcome::Settled),
                "{run}: the first settlement"
            );
            assert!(fx.task().woken, "{run}: the first settlement set the bit");
            let before = fx.rig.task(fx.lease.task);
            let late = if new_wait {
                let late = fx.rig.correlation();
                let request = wait_on(late, fx.claimed + LEASE_TERM_MS);
                let registered = fx.rig.kernel.register_wait(&fx.lease, request);
                assert_eq!(registered, Ok(WaitState::Open), "{run}");
                late
            } else {
                fx.witness
            };
            // Registration writes the task row, so the test reads the row after that write.
            let set = fx.rig.task(fx.lease.task);
            let carried = (before.0, before.1 + u64::from(new_wait));
            assert_eq!(set, carried, "{run}: the registration puts the row it read");
            let completion = fx.rig.take_in(arrival("late").with_correlation_id(late));
            let offer = Settlement::Completion(completion);
            let (ports, _) = fx.rig.worker_ports();
            let holder = fx.task().lease_holder.expect("the parker's holder");
            let (holder, lease) = (Kernel::new(ports, holder), fx.lease.clone());
            let settling = Hooked::over(fx.rig.worker_store());
            let settler = kernel_on(&fx.rig, settling.clone());
            let stored = Arc::new(Mutex::new(Vec::new()));
            let (rows, observer) = (stored.clone(), fx.rig.worker_store());
            let witness = fx.witness;
            settling.before_commit(move || {
                let keep = |claim: Option<Lease>| {
                    let row = observer.get(&Key::Task(lease.task)).unwrap();
                    locked(&rows).push((row.expect("the task's row"), claim));
                };
                assert_eq!(holder.commit_step(&lease, bare_park()), Ok(()), "the park");
                keep(None);
                let again = holder.claim(lease.task).expect("the holder's claim");
                keep(Some(again.clone()));
                assert_eq!(
                    holder.commit_step(&again, bare_park()),
                    Ok(()),
                    "the next park"
                );
                keep(None);
                let row = observer
                    .get(&Key::Wait(witness))
                    .unwrap()
                    .expect("the park's witness");
                assert!(
                    matches!(row.record(), Record::Wait(wait) if wait.state == WaitState::Open),
                    "a new wait: {new_wait}: the witness is open before the settlement retries"
                );
            });
            let committed = Arc::new(Mutex::new(Vec::new()));
            let record = committed.clone();
            settling.record_commits(move |applied| locked(&record).push(applied.clone()));
            let settled = settler.settle_wait(late, offer);
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}: the settlement");
            assert_eq!(settling.ran().before_commit, 1, "{run}: the parks ran");
            let conflict = Err(CommitError::Conflict(Key::Task(fx.lease.task)));
            assert_eq!(
                settling.commit_attempts(),
                [conflict, Ok(())],
                "{run}: the settlement plans again behind the parks"
            );
            let woke = (TaskState::Pending, false);
            assert_eq!(
                fx.state(),
                woke,
                "{run}: the settlement woke the second park"
            );
            let rows = locked(&stored).clone();
            let [(parked, None), (claimed, Some(again)), (waiting, None)] = &rows[..] else {
                panic!("{run}: the hook read the task's row behind each of its three calls");
            };
            let (task, at) = (Key::Task(fx.lease.task), set.1);
            let first_park = Task {
                state: TaskState::Pending,
                woken: false,
                grants_since_step: 0,
                ..set.0
            };
            let running = Task {
                state: TaskState::Running,
                fencing_token: again.token,
                lease_expires_at: Some(again.expires_at),
                grants_since_step: 1,
                ..first_park.clone()
            };
            let second_park = Task {
                state: TaskState::Waiting,
                grants_since_step: 0,
                ..running.clone()
            };
            let stored_as = |row: &Versioned, want: &Task, step: u64, what: &str| {
                let want = Versioned::new(Record::Task(want.clone()), at + step);
                assert_eq!(*row, want, "{run}: {what}");
            };
            stored_as(parked, &first_park, 1, "the woken park stores Pending");
            stored_as(claimed, &running, 2, "the holder's claim stores Running");
            let what = "the park beside a clear bit stores Waiting";
            stored_as(waiting, &second_park, 3, what);
            let puts = |applied: &Transaction| -> Vec<(Record, Expect)> {
                let own = applied.puts().iter().filter(|put| put.key() == task);
                let own = own.map(|put| (put.record().clone(), put.expect()));
                own.collect()
            };
            let keys = vec![Key::Event(completion), Key::Wait(late), task.clone()];
            assert_eq!(
                put_keys(&committed),
                vec![keys],
                "{run}: the settlement's one applied commit puts the event, the wait and the task"
            );
            let task_puts: Vec<_> = locked(&committed).iter().map(puts).collect();
            let woken_again = Task {
                state: TaskState::Pending,
                ..second_park
            };
            let waking = (Record::Task(woken_again.clone()), Expect::Version(at + 3));
            assert_eq!(
                task_puts,
                vec![vec![waking]],
                "{run}: the settlement puts the Waiting row Pending under that row's version"
            );
            assert_eq!(
                fx.rig.task(fx.lease.task),
                (woken_again, at + 4),
                "{run}: the stored task is the second park's row, woken once"
            );
        }

        const CARRIED: &str =
            "acceptance::p3::a_commit_between_a_settlement_and_a_park_carries_the_bit";

        /// After a settlement sets `woken`, a claim, a renewal, or a `read` fact commit writes the task row
        /// and preserves `woken`. The next park leaves the task `Pending`.
        /// A registration whose pending completion stores the new wait as `Completed` increments the task row's
        /// version by one and preserves the task record, including `woken`.
        #[test]
        fn a_commit_between_a_settlement_and_a_park_carries_the_bit() {
            let seed = tod_seed();
            let offset = Stream::new(seed, CARRIED).between(1, LEASE_TERM_MS / 2);
            for between in [Between::Claim, Between::Renewal, Between::Fact] {
                let run = format!("{CARRIED} at TOD_SEED={seed}, {between:?}");
                let fx = match between {
                    Between::Fact => Parker::apart(offset),
                    _ => Parker::new(offset),
                };
                let rig = &fx.rig;
                let (set, version) = fx.woken(&run);
                let mut lease = fx.lease.clone();
                let want = match between {
                    Between::Claim => {
                        store_at(rig, fx.claimed + offset);
                        let again = rig.kernel.claim(lease.task);
                        lease = again.unwrap_or_else(|error| panic!("{run}: {error:?}"));
                        Task {
                            fencing_token: lease.token,
                            lease_expires_at: Some(lease.expires_at),
                            grants_since_step: set.grants_since_step + 1,
                            ..set
                        }
                    }
                    Between::Renewal => {
                        store_at(rig, fx.claimed + offset);
                        let renewed = rig.kernel.renew(&lease);
                        lease = renewed.unwrap_or_else(|error| panic!("{run}: {error:?}"));
                        Task {
                            lease_expires_at: Some(lease.expires_at),
                            ..set
                        }
                    }
                    Between::Fact => {
                        assert!(!set.exposed, "{run}: the fact is unset before the read");
                        let event = rig.take_in(arrival("read"));
                        let served = rig.kernel.read(lease.task, &Key::Event(event));
                        assert!(served.is_ok(), "{run}: {served:?}");
                        Task {
                            exposed: true,
                            ..set
                        }
                    }
                };
                assert_eq!(
                    rig.task(lease.task),
                    (want, version + 1),
                    "{run}: R13, the commit puts the task row once and carries the bit"
                );
                fx.parks_pending(&rig.kernel, &lease, bare_park(), &run);
            }
            let run = format!("{CARRIED} at TOD_SEED={seed}, Registration");
            let fx = Parker::new(offset);
            let (set, version) = fx.woken(&run);
            let (correlation, far) = (fx.rig.correlation(), fx.claimed + LEASE_TERM_MS);
            let completion = arrival("registered").with_correlation_id(correlation);
            fx.rig.take_in(completion);
            let request = wait_on(correlation, far);
            let stored = fx.rig.kernel.register_wait(&fx.lease, request);
            assert_eq!(stored, Ok(WaitState::Completed), "{run}: the registration");
            let row = fx.rig.task(fx.lease.task);
            assert_eq!(row, (set, version + 1), "{run}: the row kept its bit");
        }

        const HELD: &str = "acceptance::p3::a_woken_park_stores_pending_whatever_its_step_holds";

        #[test]
        fn a_woken_park_stores_pending_whatever_its_step_holds() {
            let seed = tod_seed();
            let offset = Stream::new(seed, HELD).between(1, LEASE_TERM_MS / 2);
            for holds in [Holds::StoredWait, Holds::Intent] {
                let run = format!("{HELD} at TOD_SEED={seed}, {holds:?}: row C12");
                let fx = Parker::new(offset);
                let rig = &fx.rig;
                fx.woken(&run);
                let kind = EffectKind::new("comment").unwrap();
                let (waits, effects) = match holds {
                    Holds::StoredWait => {
                        let stored = wait_on(fx.witness, fx.claimed + LEASE_TERM_MS);
                        (vec![stored], vec![])
                    }
                    Holds::Intent => {
                        let intent = EffectRequest::new(kind.clone(), tracker(), vec![]);
                        (vec![], vec![intent])
                    }
                };
                let park = Step::new(vec![], waits, effects, StepEnd::Park);
                let committed = fx.committed();
                fx.parks_pending(&rig.kernel, &fx.lease, park, &run);
                assert_eq!(rig.wait(fx.witness).state, WaitState::Open, "{run}");
                let parker = fx.task();
                let (home, serves) = (parker.compartment, parker.serves);
                let id = OperationId::derive(home, parker.id, serves, &kind, &tracker());
                let (operation, task) = (Key::Operation(id), Key::Task(parker.id));
                let stored = rig.observer().get(&operation).unwrap();
                let stored = stored.map(|row| match row.into_record() {
                    Record::Operation(intent) => (intent.task, intent.state, intent.destination),
                    other => panic!("{run}: {other:?} under an operation key"),
                });
                let (intent, puts) = match holds {
                    Holds::StoredWait => (None, vec![task]),
                    Holds::Intent => {
                        let intended = (parker.id, OperationState::Intended, tracker());
                        (Some(intended), vec![operation, task])
                    }
                };
                assert_eq!(stored, intent, "{run}: the woken park stores its intent");
                assert_eq!(
                    put_keys(&committed),
                    vec![puts],
                    "{run}: the woken park's one commit puts each effect it holds, then the task"
                );
            }
        }

        const REFUSED_WOKEN: &str = "acceptance::p3::a_set_bit_turns_no_refused_park_into_ok";

        /// With `woken` set, a park that lists an unbound event answers `WrongTask`, and a park whose new wait
        /// starts `Completed` beside an unlisted completion answers `IllegalTransition`; each refusal writes
        /// nothing. The second park commits once it lists the completion, and stores the task `Pending`.
        #[test]
        fn a_set_bit_turns_no_refused_park_into_ok() {
            let seed = tod_seed();
            let run = format!("{REFUSED_WOKEN} at TOD_SEED={seed}");
            let offset = Stream::new(seed, REFUSED_WOKEN).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let rig = &fx.rig;
            fx.woken(&run);
            let refused = |want: KernelError, park: Step| {
                let call = || rig.kernel.commit_step(&fx.lease, park);
                let (observer, caller) = (rig.observer(), fx.hooked.records());
                assert_refused(observer, caller, &rig.destination, want, call);
            };
            let unbound = rig.take_in(arrival("unbound"));
            let park = Step::new(vec![unbound], vec![], vec![], StepEnd::Park);
            refused(KernelError::WrongTask, park);
            let born = rig.correlation();
            let completion = rig.take_in(arrival("born").with_correlation_id(born));
            let park = |handled| {
                let waits = vec![wait_on(born, fx.claimed + LEASE_TERM_MS)];
                Step::new(handled, waits, vec![], StepEnd::Park)
            };
            refused(KernelError::IllegalTransition, park(vec![]));
            fx.parks_pending(&rig.kernel, &fx.lease, park(vec![completion]), &run);
            assert_eq!(rig.wait(born).state, WaitState::Completed, "{run}");
        }

        const BORN_ALONE: &str = "acceptance::p3::a_wait_born_completed_unlisted_sets_the_bit_in_a_continuing_step_alone";

        #[test]
        fn a_wait_born_completed_unlisted_sets_the_bit_in_a_continuing_step_alone() {
            let seed = tod_seed();
            let run = format!("{BORN_ALONE} at TOD_SEED={seed}");
            let offset = Stream::new(seed, BORN_ALONE).between(1, LEASE_TERM_MS / 2);
            let born = |rig: &Rig, then: StepEnd| {
                let correlation = rig.correlation();
                rig.take_in(arrival("born").with_correlation_id(correlation));
                let waits = vec![wait_on(correlation, START + LEASE_TERM_MS)];
                (correlation, Step::new(vec![], waits, vec![], then))
            };
            let fx = Parker::new(offset);
            let (rig, lease) = (&fx.rig, &fx.lease);
            let (before, version) = rig.task(lease.task);
            let (alone, step) = born(rig, StepEnd::Continue);
            let stepped = rig.kernel.commit_step(lease, step);
            assert_eq!(stepped, Ok(()), "{run}: the continuing step");
            assert_eq!(rig.wait(alone).state, WaitState::Completed, "{run}");
            let set = Task {
                woken: true,
                grants_since_step: 0,
                ..before
            };
            let what = "row C16, the step's one task put sets the bit";
            assert_eq!(rig.task(lease.task), (set, version + 1), "{run}: {what}");
            fx.parks_pending(&rig.kernel, lease, bare_park(), &run);

            let (rig, _) = Rig::over(NoScan::over);
            let lease = rig.leased_task("finisher");
            let (before, version) = rig.task(lease.task);
            let (alone, step) = born(&rig, StepEnd::Finish);
            let finished = rig.kernel.commit_step(&lease, step);
            assert_eq!(finished, Ok(()), "{run}: the finish beside a clear bit");
            assert_eq!(rig.wait(alone).state, WaitState::Completed, "{run}");
            let done = Task {
                state: TaskState::Done,
                grants_since_step: 0,
                ..before
            };
            let what = "a finish that stores a wait Completed unlisted sets no bit";
            assert_eq!(rig.task(lease.task), (done, version + 1), "{run}: {what}");

            let fx = Parker::new(offset);
            let (rig, lease) = (&fx.rig, &fx.lease);
            let (set, version) = fx.woken(&run);
            let completion = rig.take_in(arrival("witness").with_correlation_id(fx.witness));
            let settled = rig
                .kernel
                .settle_wait(fx.witness, Settlement::Completion(completion));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}: the witness");
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            let finished = rig.kernel.commit_step(lease, finish);
            assert_eq!(finished, Ok(()), "{run}: the finish beside a set bit");
            let done = Task {
                state: TaskState::Done,
                grants_since_step: 0,
                ..set
            };
            let what = "a finish carries the bit";
            assert_eq!(rig.task(lease.task), (done, version + 1), "{run}: {what}");
        }

        const LOOKED: &str =
            "acceptance::p3::a_continuing_step_whose_look_settles_its_new_wait_sets_the_bit";

        #[test]
        fn a_continuing_step_whose_look_settles_its_new_wait_sets_the_bit() {
            let seed = tod_seed();
            let run = format!("{LOOKED} at TOD_SEED={seed}");
            let offset = Stream::new(seed, LOOKED).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let (rig, lease) = (&fx.rig, &fx.lease);
            let looked = rig.correlation();
            let completion = arrival("looked").with_correlation_id(looked);
            rig.ports.intake().push(&rig.source, completion);
            let (taker, source) = (rig.other_worker(), rig.source.clone());
            let taken = Arc::new(Mutex::new(Vec::new()));
            let kept = taken.clone();
            fx.hooked.before_commit(move || {
                let stored = taker.intake(&source, 8).map(|outcome| outcome.stored);
                let stored = stored.expect("the hook's intake");
                assert_eq!(stored.len(), 1, "the hook takes the completion in");
                locked(&kept).extend(stored);
            });
            let (before, version) = rig.task(lease.task);
            let waits = vec![wait_on(looked, fx.claimed + LEASE_TERM_MS)];
            let step = Step::new(vec![], waits, vec![], StepEnd::Continue);
            let committed = fx.committed();
            let from = fx.hooked.commit_attempts().len();
            assert_eq!(
                rig.kernel.commit_step(lease, step),
                Ok(()),
                "{run}: the step"
            );
            let ran = fx.hooked.ran().before_commit;
            assert_eq!(ran, 1, "{run}: the completion arrived inside the step");
            let state = rig.wait(looked).state;
            assert_eq!(
                state,
                WaitState::Completed,
                "{run}: the look settled the wait"
            );
            let set = Task {
                woken: true,
                grants_since_step: 0,
                ..before
            };
            let what = "R13, the step's commit puts the task row as read with the count at 0, and its look's sets the bit";
            assert_eq!(
                rig.task(lease.task),
                (set.clone(), version + 2),
                "{run}: {what}"
            );
            let [completion] = locked(&taken)[..] else {
                panic!("{run}: the hook stored one completion");
            };
            let task = Key::Task(lease.task);
            assert_eq!(
                fx.hooked.commit_attempts()[from..],
                [Ok(()), Ok(())],
                "{run}: one commit for the step and one for its look"
            );
            let settling = vec![Key::Event(completion), Key::Wait(looked), task.clone()];
            assert_eq!(
                put_keys(&committed),
                vec![vec![Key::Wait(looked), task.clone()], settling],
                "{run}: the look's one commit puts the event, the wait and the task together"
            );
            let look = locked(&committed)[1].clone();
            assert_eq!(
                look.guards(),
                [Guard::Fence(lease.task, lease.token)],
                "{run}: the look's commit runs under the step's fence alone"
            );
            let own = look.puts().iter().find(|put| put.key() == task);
            assert_eq!(
                own.map(|put| (put.record(), put.expect())),
                Some((&Record::Task(set), Expect::Version(version + 1))),
                "{run}: the commit that settles the wait puts the step's task row with the bit set"
            );
            fx.parks_pending(&rig.kernel, lease, bare_park(), &run);
        }

        const TAKEN_OVER: &str =
            "acceptance::p3::a_settlement_beside_an_expired_lease_wakes_the_successors_park";

        #[test]
        fn a_settlement_beside_an_expired_lease_wakes_the_successors_park() {
            let seed = tod_seed();
            let run = format!("{TAKEN_OVER} at TOD_SEED={seed}");
            let offset = Stream::new(seed, TAKEN_OVER).between(1, LEASE_TERM_MS / 2);
            let fx = Parker::new(offset);
            let rig = &fx.rig;
            store_at(rig, fx.lease.expires_at.as_millis() + offset);
            let (_, version) = fx.woken(&run);
            let successor = rig.other_worker();
            let taken = successor.claim(fx.lease.task);
            let taken = taken.unwrap_or_else(|error| panic!("{run}: {error:?}"));
            assert!(
                taken.token > fx.lease.token,
                "{run}: the takeover raises the token"
            );
            let (claimed, claimed_at) = rig.task(fx.lease.task);
            assert_eq!(
                (claimed.state, claimed.woken, claimed_at),
                (TaskState::Running, true, version + 1),
                "{run}: R13, the takeover carries the bit"
            );
            fx.parks_pending(&successor, &taken, bare_park(), &run);
        }
    }
}
