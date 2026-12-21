//! Cases of a lease that another worker took, and of a renewal that gets no answer.
//!
//! The worker's cases run the kernel's `Worker` over an in-memory store behind `Counted`, whose refusal gives a
//! commit that carries a fence no answer. The verbs' cases lay another worker's claim inside one verb, behind
//! the verb's read of the task row or ahead of the adapter call that leaves the host, and read which adapter
//! calls started while the task row held the other worker's token.

use std::sync::{Arc, Mutex, PoisonError};

use retrieval_wire::cases::{ANA, BEN};
use retrieval_wire::gate::counted::Counted;
use retrieval_wire::gate::kernel::{at, tracker};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Hands, Lay, Set, hands, set};
use retrieval_wire::taps::{DELIVER, HELD, MODEL_CALL, PROVISION, SUBMIT, Tap, Tapped};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::ports::sandbox::{COMMAND_V1, Presence, ResourceHandle, Sandbox};
use tod_core::records::{
    Authority, Budget, CorrelationId, Cost, EffectKind, InstructionVersion, Key as RowKey,
    ModelVersion, OperationId, OperationState, Receipt, RunId, Scope, ScopeId, SourceCursor,
    SourceId, Task, TaskId, Timestamp, WaitState,
};
use tod_core::run::RunReply;
use tod_core::trace::TraceLabel;
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy, ToolRequest,
};
use tod_kernel::{
    DenialKind, EndCause, Kernel, KernelError, PassKind, RunLimits, Worker, WorkerPass,
};

const LAY: Lay = Lay {
    kept: 1,
    home: true,
    down: false,
    ruled: true,
    fresh: false,
    pause_micros: 0,
};

fn ports() -> Ports {
    Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    }
}

fn no_answer_under_a_fence(put: &Transaction) -> Option<CommitError> {
    let fence = |guard: &Guard| matches!(guard, Guard::Fence(..));
    let fenced = put.guards().iter().any(fence);
    fenced.then_some(CommitError::Unavailable)
}

struct Hangs;

impl ScriptedPeer for Hangs {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        PeerMove::Hang
    }
}

/// The kernel's worker with a started run of ANA's task over `counted`, and a second kernel on a handle of its
/// own.
struct Crew {
    made: Set,
    counted: Arc<Counted>,
    worker: Worker,
    peer: Kernel,
    task: TaskId,
}

impl Crew {
    fn row(&self) -> Task {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        backed.world().task_row(ANA).0
    }

    fn advance(&self, millis: u64) -> Timestamp {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        world.shelf.advance(millis);
        world.observer.now().expect("the store's clock reads")
    }

    /// One pass of the worker, and the answer of each commit the pass sent through `counted`.
    fn pass(&mut self) -> (WorkerPass, Vec<&'static str>) {
        let before = self.counted.hooks().commits.len();
        let pass = self.worker.pass();
        let sent = self.counted.hooks().commits[before..].to_vec();
        let name = |answer: &Result<(), CommitError>| match answer {
            Ok(()) => "Ok",
            Err(CommitError::Conflict(_)) => "Conflict",
            Err(CommitError::Fenced(_)) => "Fenced",
            Err(CommitError::Unavailable) => "Unavailable",
            Err(_) => "another error",
        };
        (pass, sent.iter().map(name).collect())
    }
}

fn crew() -> Crew {
    let made = set(LAY, &Store::Memory, &ports());
    let Hands { peer, task, .. } = hands(&made.gate);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let (counted, worker) = {
        let world = backed.world();
        peer.cancel_task(world.tasks[BEN])
            .expect("the second task is cancelled");
        world.shelf.advance(LEASE_TERM_MS + 1_000);
        let feed = SourceId::new("taken").expect("a valid source");
        let (scope, home) = (world.scopes[ANA], world.home(ANA));
        let cursor = SourceCursor::new(feed.clone(), 10_000, scope, home, at());
        world.put(Record::SourceCursor(cursor));
        let counted = Arc::new(Counted::over(world.shelf.open(), Arc::default()));
        let store: Arc<dyn RecordStore> = counted.clone();
        let mut wired = world.shelf.ports_over(store);
        wired.entropy = Arc::new(InMemoryEntropy::new(1));
        let runner = InMemoryRunner::default();
        runner.on_submit(Box::new(|_| -> Box<dyn ScriptedPeer> { Box::new(Hangs) }));
        let runner: Arc<dyn Runner> = Arc::new(runner);
        let page = PageLimit::new(64).expect("a page of 64 rows");
        let limits = RunLimits::new(200, 600_000, page);
        let worker = Worker::new(wired, runner, vec![feed], limits).expect("a worker");
        (counted, worker)
    };
    let mut crew = Crew {
        made,
        counted,
        worker,
        peer,
        task,
    };
    let started = (0..64).any(|_| matches!(crew.worker.pass().did, PassKind::Started));
    assert!(started, "the worker's run of the task starts");
    crew
}

/// The store gives the fence commit of a renewal no answer, and the row that the renewal read held another
/// worker's token. The kernel's fenced read answers `Unavailable`, which the worker takes as no answer.
#[test]
fn a_fence_commit_with_no_answer_behind_a_row_read_as_taken_leaves_the_run_standing() {
    let mut crew = crew();
    let own = crew.row().fencing_token.get();
    crew.advance(LEASE_TERM_MS + 1);
    let taken = crew.peer.claim(crew.task);
    let taken = taken.expect("another worker claims past the term");
    assert_eq!(taken.token.get(), own + 1);
    crew.counted.hooks().refusing = Some(Box::new(no_answer_under_a_fence));
    let (pass, sent) = crew.pass();
    assert!(pass.renewed, "the pass asks a renewal");
    assert_eq!(sent, ["Unavailable"], "one commit, of the fence alone");
    assert!(
        !matches!(pass.did, PassKind::Ended(_)),
        "a fence commit with no answer ends no run"
    );
    assert_eq!(crew.row().fencing_token, taken.token);
    crew.counted.hooks().refusing = None;
    let (pass, sent) = crew.pass();
    assert_eq!((pass.renewed, sent), (true, vec!["Fenced"]));
    assert!(
        matches!(pass.did, PassKind::Ended(EndCause::LeaseLost)),
        "the store's answer to the fence ends the run"
    );
}

/// The same commit through the verb: `renew` under the lease that another worker took.
#[test]
fn renew_answers_unavailable_where_its_fence_commit_gets_no_answer_behind_a_taken_row() {
    let made = set(LAY, &Store::Memory, &ports());
    let Hands {
        peer, lease, task, ..
    } = hands(&made.gate);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    world.shelf.advance(LEASE_TERM_MS + 1);
    let taken = peer
        .claim(task)
        .expect("another worker claims past the term");
    assert!(taken.token.get() > lease.token.get());
    world.store.hooks().refusing = Some(Box::new(no_answer_under_a_fence));
    let before = world.store.hooks().commits.len();
    let renewed = world.kernel.renew(&lease);
    let sent = world.store.hooks().commits[before..].to_vec();
    assert_eq!(sent, [Err(CommitError::Unavailable)]);
    assert_eq!(renewed, Err(KernelError::Unavailable));
}

/// The store gives a renewal no answer while its clock passes the lease's term, and no worker claims. The run
/// stands, and the next renewal under the same token keeps the lease.
#[test]
fn a_renewal_with_no_answer_past_the_term_leaves_the_run_standing_and_a_later_renewal_keeps_the_lease()
 {
    let mut crew = crew();
    let held = crew.row();
    let term = held
        .lease_expires_at
        .expect("the worker's lease has a term");
    crew.counted.hooks().refusing = Some(Box::new(no_answer_under_a_fence));
    let now = crew.advance(LEASE_TERM_MS + 1);
    assert!(now > term, "the store's clock reads past the term");
    let (pass, sent) = crew.pass();
    assert!(pass.renewed, "the pass asks a renewal");
    assert_eq!(sent, ["Unavailable"], "the renewal's commit gets no answer");
    assert!(
        !matches!(pass.did, PassKind::Ended(_)),
        "a renewal with no answer past the term ends no run"
    );
    let stands = crew.row();
    assert_eq!(stands.fencing_token, held.fencing_token);
    assert_eq!(stands.lease_expires_at, Some(term));
    crew.counted.hooks().refusing = None;
    let (pass, sent) = crew.pass();
    assert_eq!((pass.renewed, sent), (true, vec!["Ok"]));
    assert!(
        !matches!(pass.did, PassKind::Ended(_)),
        "the run goes on behind the granted renewal"
    );
    let kept = crew.row();
    assert_eq!(kept.fencing_token, held.fencing_token);
    assert!(
        kept.lease_expires_at.is_some_and(|expiry| expiry > now),
        "the later renewal under the same token keeps the lease"
    );
}

type Laid = Mutex<Option<(&'static str, Box<dyn FnMut() + Send>)>>;

/// `Seen` keeps each tapped adapter call with the token state of the task row at the call's start. The act in
/// `ahead_of` runs once, ahead of the first call of its port; the act in `behind_of` runs once, behind the
/// return of the first call of its port.
struct Seen {
    observer: Arc<dyn RecordStore>,
    task: TaskId,
    own: u64,
    calls: Mutex<Vec<(&'static str, &'static str)>>,
    ahead_of: Laid,
    behind_of: Laid,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run_laid(laid: &Laid, port: &'static str) {
    let taken = locked(laid).take_if(|laid| laid.0 == port);
    if let Some((_, mut act)) = taken {
        act();
    }
}

impl Tap for Seen {
    fn ahead(&self, port: &'static str) {
        run_laid(&self.ahead_of, port);
        let row = self.observer.get(&RowKey::Task(self.task));
        let state = match row.ok().flatten().map(|row| row.into_record()) {
            Some(Record::Task(task)) if task.fencing_token.get() == self.own => "own",
            _ => "taken",
        };
        locked(&self.calls).push((port, state));
    }

    fn behind(&self, port: &'static str, _: &str) {
        run_laid(&self.behind_of, port);
    }
}

/// A kernel under the set-up's lease of ANA's task, over `counted` and tapped adapters.
struct Verbs {
    made: Set,
    counted: Arc<Counted>,
    kernel: Kernel,
    lease: Lease,
    seen: Arc<Seen>,
}

fn policy() -> ModelPolicy {
    let model = ModelVersion::new("model-1").expect("a model name inside its bound");
    let rules = InstructionVersion::new("rules-1").expect("a rules name inside its bound");
    ModelPolicy::new(model, rules, b"the host's rules".to_vec(), 16)
}

/// `put_scope` stores `change` of the scope row `id` as it stands, or of no row.
fn put_scope(
    store: &Arc<dyn RecordStore>,
    id: ScopeId,
    change: impl FnOnce(Option<Scope>) -> Scope,
) {
    let held = store.get(&RowKey::Scope(id)).expect("the store reads");
    let expect = held
        .as_ref()
        .map_or(Expect::Absent, |row| Expect::Version(row.version()));
    let scope = held.and_then(|row| match row.into_record() {
        Record::Scope(scope) => Some(scope),
        _ => None,
    });
    let put = Transaction::new().put(Record::Scope(change(scope)), expect);
    store.commit(put).expect("the scope row is stored");
}

fn verbs() -> Verbs {
    let made = set(LAY, &Store::Memory, &ports());
    let Hands { lease, task, .. } = hands(&made.gate);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let (counted, kernel, seen) = {
        let world = backed.world();
        put_scope(&world.observer, world.scopes[ANA], |held| {
            let mut scope = held.expect("the task's scope stands");
            scope.budget = Budget::capped_at(Cost::from_billionths(1 << 50));
            scope
        });
        let counted = Arc::new(Counted::over(world.shelf.open(), Arc::default()));
        let store: Arc<dyn RecordStore> = counted.clone();
        let mut wired = world.shelf.ports_over(store);
        let seen = Arc::new(Seen {
            observer: world.shelf.open(),
            task,
            own: lease.token.get(),
            calls: Mutex::default(),
            ahead_of: Mutex::default(),
            behind_of: Mutex::default(),
        });
        let tap = || -> Arc<dyn Tap> { seen.clone() };
        wired.model_access = Arc::new(Tapped(Arc::clone(&wired.model_access), tap()));
        wired.destination = Arc::new(Tapped(Arc::clone(&wired.destination), tap()));
        wired.compute = Arc::new(Tapped(Arc::clone(&wired.compute), tap()));
        wired.sandbox = Arc::new(Tapped(Arc::clone(&wired.sandbox), tap()));
        let kernel = Kernel::new(wired, world.kernel_worker());
        (counted, kernel, seen)
    };
    Verbs {
        made,
        counted,
        kernel,
        lease,
        seen,
    }
}

/// What the next holder's dispatch answered and the receipt its operation row then held.
type Told = Arc<
    Mutex<
        Option<(
            OperationId,
            Result<OperationState, KernelError>,
            Option<Receipt>,
        )>,
    >,
>;

fn report() -> EffectRequest {
    let kind = EffectKind::new("comment").expect("an effect kind inside its bound");
    EffectRequest::new(kind, tracker(), b"a report".to_vec())
}

impl Verbs {
    /// Another worker's claim past the term, as a closure whose first call claims.
    fn taking(&self) -> Box<dyn FnMut() + Send> {
        let Hands {
            peer, task, clock, ..
        } = hands(&self.made.gate);
        let mut first = true;
        Box::new(move || {
            if std::mem::take(&mut first) {
                clock.advance(LEASE_TERM_MS + 1);
                let taken = peer.claim(task);
                taken.expect("another worker claims past the term");
            }
        })
    }

    /// The next holder claims past the term, asks the report's effect and dispatches it.
    fn next_holder(&self) -> (Box<dyn FnMut() + Send>, Told) {
        let Hands {
            peer,
            task,
            clock,
            store,
            ..
        } = hands(&self.made.gate);
        let told = Told::default();
        let kept = Arc::clone(&told);
        let act = move || {
            clock.advance(LEASE_TERM_MS + 1);
            let lease = peer.claim(task);
            let lease = lease.expect("another worker claims past the term");
            let again = peer.request_effect(&lease, report());
            let again = again.expect("the next holder asks the same effect");
            let state = peer.dispatch(&lease, again);
            let row = store.get(&RowKey::Operation(again));
            let receipt = match row.ok().flatten().map(|row| row.into_record()) {
                Some(Record::Operation(operation)) => operation.receipt,
                _ => None,
            };
            *locked(&kept) = Some((again, state, receipt));
        };
        (Box::new(act), told)
    }

    /// The store's scope row takes a pause time.
    fn pausing(&self) -> Box<dyn FnMut() + Send> {
        let Hands { store, .. } = hands(&self.made.gate);
        Box::new(move || {
            let now = store.now().expect("the store's clock reads");
            put_scope(&store, ScopeId::STORE, |held| {
                let mut row = held.unwrap_or_else(|| Scope::store(now));
                row.paused_at = Some(now);
                row
            });
        })
    }

    /// The scope of ANA's task loses its publish grant and keeps its read of its home.
    fn revoking(&self) -> Box<dyn FnMut() + Send> {
        let Hands { store, .. } = hands(&self.made.gate);
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let (scope, home) = {
            let world = backed.world();
            (world.scopes[ANA], world.home(ANA))
        };
        Box::new(move || {
            put_scope(&store, scope, |held| {
                let mut row = held.expect("the task's scope stands");
                row.authority = Authority::empty().with_read(home);
                row
            });
        })
    }

    fn take_behind_the_next_read_of_the_task_row(&self) {
        let key = RowKey::Task(self.lease.task);
        self.counted.hooks().after_get = Some((key, self.taking()));
    }

    fn lay_ahead_of(&self, port: &'static str, act: Box<dyn FnMut() + Send>) {
        *locked(&self.seen.ahead_of) = Some((port, act));
    }

    fn lay_behind(&self, port: &'static str, act: Box<dyn FnMut() + Send>) {
        *locked(&self.seen.behind_of) = Some((port, act));
    }

    fn take_ahead_of(&self, port: &'static str) {
        self.lay_ahead_of(port, self.taking());
    }

    fn calls(&self) -> Vec<(&'static str, &'static str)> {
        locked(&self.seen.calls).clone()
    }

    fn task(&self) -> Task {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        backed.world().task_row(ANA).0
    }

    /// The writes that the destination holds for the tracker, and the `deliver` calls it received.
    fn tracker_holds(&self) -> (usize, usize) {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        let sink = world.shelf.memory().destination();
        (sink.writes(&tracker()).len(), sink.sends(&tracker()).len())
    }

    /// The settled spend and the count of holds of ANA's scope.
    fn spend(&self) -> (u64, usize) {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        let row = world.observer.get(&RowKey::Spend(world.scopes[ANA]));
        match row.expect("the store reads").map(|row| row.into_record()) {
            Some(Record::Spend(spend)) => (spend.settled.billionths(), spend.holds.len()),
            _ => (0, 0),
        }
    }

    fn records(&self, kind: RecordKind) -> Vec<Record> {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let rows = backed.world().observer.scan(kind);
        let rows = rows.expect("the store scans");
        rows.into_iter().map(|row| row.into_record()).collect()
    }

    /// Each operation's state and whether it holds a receipt.
    fn operations(&self) -> Vec<(OperationState, bool)> {
        let state = |row: Record| match row {
            Record::Operation(operation) => Some((operation.state, operation.receipt.is_some())),
            _ => None,
        };
        let rows = self.records(RecordKind::Operation);
        rows.into_iter().filter_map(state).collect()
    }

    fn waits(&self) -> Vec<WaitState> {
        let state = |row: Record| match row {
            Record::Wait(wait) => Some(wait.state),
            _ => None,
        };
        let rows = self.records(RecordKind::Wait);
        rows.into_iter().filter_map(state).collect()
    }

    fn entries(&self) -> usize {
        self.records(RecordKind::TraceEntry).len()
    }

    fn intent(&self) -> OperationId {
        let stored = self.kernel.request_effect(&self.lease, report());
        stored.expect("the intent is stored under the lease")
    }

    fn intent_of(&self, kind: &str) -> OperationId {
        let kind = EffectKind::new(kind).expect("an effect kind inside its bound");
        let effect = EffectRequest::new(kind, tracker(), b"a note".to_vec());
        let stored = self.kernel.request_effect(&self.lease, effect);
        stored.expect("the intent is stored under the lease")
    }

    /// Each operation's state and its receipt.
    fn stored_receipts(&self) -> Vec<(OperationState, Option<Receipt>)> {
        let state = |row: Record| match row {
            Record::Operation(operation) => Some((operation.state, operation.receipt)),
            _ => None,
        };
        let rows = self.records(RecordKind::Operation);
        rows.into_iter().filter_map(state).collect()
    }

    fn run(&self) -> RunId {
        let run = RunId::mint(at(), 0x901).expect("the start lies inside the id range");
        let stored = self.kernel.begin_run(&self.lease, run, &[]);
        stored.expect("the run's checkpoint is stored");
        run
    }

    fn model(&self, run: RunId) -> Result<tod_core::verbs::ModelOutcome, KernelError> {
        let limit = Cost::from_billionths(u64::MAX);
        let ask = b"Answer in one line.\n";
        self.kernel
            .model_call(&self.lease, run, &policy(), ask, limit)
    }

    fn tool(&self) -> Result<tod_core::records::CorrelationId, KernelError> {
        let request = ToolRequest::new(vec![COMMAND_V1, 7]);
        self.kernel.run_tool(&self.lease, request)
    }
}

#[test]
fn a_taking_behind_model_calls_read_of_the_task_row_sends_nothing_and_holds_nothing() {
    let verbs = verbs();
    let run = verbs.run();
    let entries = verbs.entries();
    verbs.take_behind_the_next_read_of_the_task_row();
    assert_eq!(verbs.model(run), Err(KernelError::LeaseLost));
    assert!(verbs.calls().is_empty(), "no adapter call starts");
    assert_eq!((verbs.spend(), verbs.entries()), ((0, 0), entries));
}

#[test]
fn a_taking_behind_dispatchs_read_of_the_task_row_lets_no_delivery_out() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.take_behind_the_next_read_of_the_task_row();
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Err(KernelError::LeaseLost)
    );
    assert!(verbs.calls().is_empty(), "no adapter call starts");
    assert_eq!(verbs.operations(), [(OperationState::Intended, false)]);
}

#[test]
fn a_taking_behind_run_tools_read_of_the_task_row_lets_a_provision_out_and_no_job() {
    let verbs = verbs();
    verbs.take_behind_the_next_read_of_the_task_row();
    assert_eq!(verbs.tool(), Err(KernelError::LeaseLost));
    assert_eq!(verbs.calls(), [(HELD, "taken"), (PROVISION, "taken")]);
    assert!(verbs.waits().is_empty(), "no wait is stored");
    assert!(!verbs.task().exposed, "the task row takes no fact");
}

/// The three cases below lay the claim ahead of the adapter call, behind the verb's last fenced commit. The
/// kernel makes no lease check between that commit and the call.
#[test]
fn a_taking_ahead_of_the_model_call_lets_the_call_out_settles_its_bill_and_releases_no_answer() {
    let verbs = verbs();
    let run = verbs.run();
    let entries = verbs.entries();
    verbs.take_ahead_of(MODEL_CALL);
    assert_eq!(verbs.model(run), Err(KernelError::LeaseLost));
    assert_eq!(verbs.calls(), [(MODEL_CALL, "taken")]);
    let (settled, holds) = verbs.spend();
    assert!(
        settled > 0 && holds == 0,
        "the bill is settled and no hold stays: {settled}, {holds}"
    );
    assert_eq!(
        verbs.entries(),
        entries + 3,
        "the input, the request and the output are stored"
    );
}

#[test]
fn a_taking_ahead_of_the_delivery_lets_the_delivery_out_and_stores_its_receipt() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.take_ahead_of(DELIVER);
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(verbs.calls(), [(DELIVER, "taken")]);
    assert_eq!(verbs.operations(), [(OperationState::Confirmed, true)]);
}

#[test]
fn a_taking_ahead_of_the_submit_lets_the_job_out_behind_the_stored_wait() {
    let verbs = verbs();
    verbs.take_ahead_of(SUBMIT);
    assert!(verbs.tool().is_ok(), "the verb answers the call's id");
    assert_eq!(
        verbs.calls(),
        [(HELD, "own"), (PROVISION, "own"), (SUBMIT, "taken")]
    );
    assert_eq!(verbs.waits(), [WaitState::Open]);
    assert!(verbs.task().exposed, "the call's commit stored exposed");
}

/// The next holder claims, asks the same effect and dispatches it, all ahead of the old holder's delivery. The
/// destination keeps one write for the operation's id: the old holder's delivery returns that write's receipt,
/// and the stored receipt stays the next holder's.
#[test]
fn a_delivery_behind_the_next_holders_own_delivery_of_the_operation_leaves_one_write() {
    let verbs = verbs();
    let id = verbs.intent();
    let (next, told) = verbs.next_holder();
    verbs.lay_ahead_of(DELIVER, next);
    let state = verbs.kernel.dispatch(&verbs.lease, id);
    let told = locked(&told).take();
    let (again, next_state, receipt) = told.expect("the next holder's dispatch ran");
    assert_eq!((again, next_state), (id, Ok(OperationState::Confirmed)));
    assert!(receipt.is_some(), "the next holder stored its receipt");
    assert_eq!(state, Ok(OperationState::Confirmed));
    assert_eq!(verbs.calls(), [(DELIVER, "taken")]);
    assert_eq!(
        verbs.stored_receipts(),
        [(OperationState::Confirmed, receipt)]
    );
    assert_eq!(
        verbs.tracker_holds(),
        (1, 2),
        "two deliver calls, one held write"
    );
}

/// The old holder's delivery has landed at the destination and its outcome is not stored yet. The next holder
/// claims and dispatches: its lookup finds the write, it sends nothing, and it stores the receipt. The old
/// holder's outcome commit then meets a confirmed row.
#[test]
fn the_next_holders_dispatch_behind_a_landed_delivery_finds_the_write_and_sends_nothing() {
    let verbs = verbs();
    let id = verbs.intent();
    let (next, told) = verbs.next_holder();
    verbs.lay_behind(DELIVER, next);
    let state = verbs.kernel.dispatch(&verbs.lease, id);
    let told = locked(&told).take();
    let (again, next_state, receipt) = told.expect("the next holder's dispatch ran");
    assert_eq!((again, next_state), (id, Ok(OperationState::Confirmed)));
    assert_eq!(state, Ok(OperationState::Confirmed));
    assert_eq!(verbs.calls(), [(DELIVER, "own")]);
    assert_eq!(
        verbs.stored_receipts(),
        [(OperationState::Confirmed, receipt)]
    );
    assert_eq!(
        verbs.tracker_holds(),
        (1, 1),
        "one deliver call, one held write"
    );
}

/// A pause of the store laid between the mark's commit and the delivery. The delivery leaves and its outcome
/// is stored; the next send of the task is denied.
#[test]
fn a_pause_laid_between_the_mark_and_the_delivery_lets_that_delivery_out_and_denies_the_next() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.lay_ahead_of(DELIVER, verbs.pausing());
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(verbs.calls(), [(DELIVER, "own")]);
    assert_eq!(verbs.tracker_holds(), (1, 1));
    let next = verbs.intent_of("note");
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, next),
        Err(KernelError::Denied(DenialKind::Publish))
    );
    assert_eq!(
        verbs.tracker_holds(),
        (1, 1),
        "the denied send leaves nothing"
    );
    let states: Vec<_> = verbs.operations().into_iter().collect();
    assert!(states.contains(&(OperationState::Confirmed, true)));
    assert!(states.contains(&(OperationState::Intended, false)));
}

/// The task's scope loses its publish grant between the mark's commit and the delivery. The delivery leaves
/// and its outcome is stored; the next send of the task is denied.
#[test]
fn a_grant_revoked_between_the_mark_and_the_delivery_lets_that_delivery_out_and_denies_the_next() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.lay_ahead_of(DELIVER, verbs.revoking());
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(verbs.calls(), [(DELIVER, "own")]);
    assert_eq!(verbs.tracker_holds(), (1, 1));
    let next = verbs.intent_of("note");
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, next),
        Err(KernelError::Denied(DenialKind::Publish))
    );
    assert_eq!(
        verbs.tracker_holds(),
        (1, 1),
        "the denied send leaves nothing"
    );
}

fn no_answer_for_an_outcome(put: &Transaction) -> Option<CommitError> {
    let settled = |put: &tod_core::ports::record_store::Put| match put.record() {
        Record::Operation(operation) => !matches!(
            operation.state,
            OperationState::Intended | OperationState::Dispatched
        ),
        _ => false,
    };
    let outcome = put.puts().iter().any(settled);
    outcome.then_some(CommitError::Unavailable)
}

/// The store gives the outcome's commit no answer behind a delivery that the destination took, under a lease
/// that another worker took ahead of the delivery. The operation stays `Dispatched` with no receipt. The next
/// holder's `reconcile_task` finds the write and stores its receipt, and no second delivery is sent.
#[test]
fn an_outcome_commit_with_no_answer_leaves_a_dispatched_row_that_the_next_holder_reconciles() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.counted.hooks().refusing = Some(Box::new(no_answer_for_an_outcome));
    verbs.take_ahead_of(DELIVER);
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Err(KernelError::Unavailable)
    );
    assert_eq!(verbs.calls(), [(DELIVER, "taken")]);
    assert_eq!(
        verbs.stored_receipts(),
        [(OperationState::Dispatched, None)],
        "no row holds the delivery's outcome"
    );
    assert_eq!(verbs.tracker_holds(), (1, 1));
    let Hands { peer, task, .. } = hands(&verbs.made.gate);
    let reconciled = peer.reconcile_task(task);
    reconciled.expect("the next holder reconciles the task's operations");
    let stored = verbs.stored_receipts();
    assert!(
        matches!(stored.as_slice(), [(OperationState::Confirmed, Some(_))]),
        "the reconcile stored the held write's receipt"
    );
    assert_eq!(verbs.tracker_holds(), (1, 1), "the reconcile sends nothing");
}

impl Verbs {
    /// The live instances of the in-memory compute backend.
    fn instances(&self) -> usize {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        world.shelf.memory().compute().live().len()
    }
}

/// The old holder's provision left under the taken lease. The next holder's first tool call reads that instance
/// through `Compute::held` and runs its job on it, so the backend holds one instance for the task.
#[test]
fn the_next_holders_tool_call_runs_on_the_instance_that_the_old_holder_provisioned_behind_the_taking()
 {
    let verbs = verbs();
    verbs.take_behind_the_next_read_of_the_task_row();
    assert_eq!(verbs.tool(), Err(KernelError::LeaseLost));
    assert_eq!(verbs.instances(), 1, "the old holder's provision stands");
    let Hands { peer, task, .. } = hands(&verbs.made.gate);
    let row = verbs.task();
    let expiry = row.lease_expires_at;
    let expiry = expiry.expect("the next holder's lease has a term");
    let lease = Lease::new(task, row.fencing_token, expiry);
    let call = peer.run_tool(&lease, ToolRequest::new(vec![COMMAND_V1, 7]));
    assert!(call.is_ok(), "the next holder's call is stored: {call:?}");
    assert_eq!(verbs.instances(), 1, "the next holder provisions nothing");
    assert_eq!(verbs.waits(), [WaitState::Open]);
}

impl Verbs {
    fn passing_the_term(&self) -> Box<dyn FnMut() + Send> {
        let Hands { clock, .. } = hands(&self.made.gate);
        let mut first = true;
        Box::new(move || {
            if std::mem::take(&mut first) {
                clock.advance(LEASE_TERM_MS + 1);
            }
        })
    }

    fn lay_behind_the_commit_of(
        &self,
        puts: fn(&Record) -> bool,
        mut act: Box<dyn FnMut() + Send>,
    ) {
        let mut first = true;
        let hook = move |committed: &Transaction| {
            let found = committed.puts().iter().any(|put| puts(put.record()));
            if found && std::mem::take(&mut first) {
                act();
            }
        };
        self.counted.hooks().after_commit = Some(Box::new(hook));
    }

    fn job(&self, job: CorrelationId) -> Presence {
        let backed = self.made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        world
            .shelf
            .memory()
            .sandbox()
            .probe(ResourceHandle::Job(job))
    }

    fn renews(&self) -> bool {
        self.kernel.renew(&self.lease).is_ok()
    }
}

fn dispatched(record: &Record) -> bool {
    matches!(record, Record::Operation(operation) if operation.state == OperationState::Dispatched)
}

fn request_entry(record: &Record) -> bool {
    matches!(record, Record::TraceEntry(entry) if entry.kind == TraceLabel::Request.kind())
}

fn open_wait(record: &Record) -> bool {
    matches!(record, Record::Wait(wait) if wait.state == WaitState::Open)
}

/// The lease term expires after the verb's last fenced commit. While the task row retains the holder's token,
/// the adapter call proceeds and the holder can renew the lease.
#[test]
fn a_delivery_past_the_term_under_a_lease_that_no_worker_took_goes_out() {
    let verbs = verbs();
    let id = verbs.intent();
    verbs.lay_behind_the_commit_of(dispatched, verbs.passing_the_term());
    assert_eq!(
        verbs.kernel.dispatch(&verbs.lease, id),
        Ok(OperationState::Confirmed)
    );
    assert_eq!(verbs.calls(), [(DELIVER, "own")]);
    assert_eq!(verbs.operations(), [(OperationState::Confirmed, true)]);
    assert!(verbs.renews(), "a later renewal keeps the lease");
}

#[test]
fn a_model_call_past_the_term_under_a_lease_that_no_worker_took_goes_out_and_is_answered() {
    let verbs = verbs();
    let run = verbs.run();
    verbs.lay_behind_the_commit_of(request_entry, verbs.passing_the_term());
    let answer = verbs.model(run);
    assert!(
        matches!(answer, Ok(ModelOutcome::Answered { .. })),
        "the answer is handed on: {answer:?}"
    );
    assert_eq!(verbs.calls(), [(MODEL_CALL, "own")]);
    let (settled, holds) = verbs.spend();
    assert!(settled > 0 && holds == 0, "the bill is settled");
    assert!(verbs.renews(), "a later renewal keeps the lease");
}

#[test]
fn a_submit_past_the_term_under_a_lease_that_no_worker_took_goes_out() {
    let verbs = verbs();
    verbs.lay_behind_the_commit_of(open_wait, verbs.passing_the_term());
    assert!(verbs.tool().is_ok(), "the verb answers the call's id");
    assert_eq!(
        verbs.calls(),
        [(HELD, "own"), (PROVISION, "own"), (SUBMIT, "own")]
    );
    assert_eq!(verbs.waits(), [WaitState::Open]);
    assert!(verbs.renews(), "a later renewal keeps the lease");
}

/// The next holder claims the task after the old holder's `provision` returns, reads that instance through
/// `Compute::held` and submits its own job on it. The store then refuses the old holder's commit under the
/// fence, and the instance stays live with the next holder's job.
#[test]
fn the_old_holders_refused_commit_leaves_the_instance_that_the_next_holder_submitted_on() {
    let verbs = verbs();
    let Hands {
        peer, task, clock, ..
    } = hands(&verbs.made.gate);
    let made = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&made);
    let next = move || {
        clock.advance(LEASE_TERM_MS + 1);
        let lease = peer.claim(task);
        let lease = lease.expect("another worker claims past the term");
        let call = peer.run_tool(&lease, ToolRequest::new(vec![COMMAND_V1, 9]));
        *locked(&kept) = Some(call);
    };
    verbs.lay_behind(PROVISION, Box::new(next));
    assert_eq!(verbs.tool(), Err(KernelError::LeaseLost));
    let call = locked(&made).take();
    let call = call.expect("the next holder made its call");
    let call = call.expect("the next holder's call is stored");
    assert_eq!(verbs.calls(), [(HELD, "own"), (PROVISION, "own")]);
    assert_eq!(verbs.instances(), 1, "one instance stands for the task");
    assert_eq!(verbs.waits(), [WaitState::Open]);
    assert_eq!(verbs.job(call), Presence::Live);
}

/// The claim lands immediately before `Compute::held`, after every earlier read and commit of `run_tool`.
#[test]
fn a_taking_ahead_of_compute_held_lets_the_provision_out_and_no_job() {
    let verbs = verbs();
    verbs.take_ahead_of(HELD);
    assert_eq!(verbs.tool(), Err(KernelError::LeaseLost));
    assert_eq!(verbs.calls(), [(HELD, "taken"), (PROVISION, "taken")]);
    assert!(verbs.waits().is_empty(), "no wait is stored");
    assert_eq!(verbs.instances(), 1, "the provision stands");
}
