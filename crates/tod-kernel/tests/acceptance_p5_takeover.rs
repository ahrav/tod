//! A fresh session finishes the interrupted task after a worker's death.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::compute::{Compute, InMemoryCompute, Instance, LiveInstance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::{
    AnswerShape, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRecovery, ModelRequest,
    StopReason,
};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{FailedCall, InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::ports::sandbox::{
    COMMAND_V1, InMemorySandbox, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox,
    Submission, Submitted,
};
use tod_core::records::{
    Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EffectKind,
    EventId, EventStatus, InstructionVersion, Key, ModelVersion, Operation, OperationId,
    OperationState, PayloadRef, Receipt, RunId, Scope, ScopeId, Serves, SourceId, Spend, Statement,
    Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId, encode,
};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunRefusal, RunReply, RunRequest};
use tod_core::trace::{TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{
    CallKind, LEASE_TERM_MS, Lease, ModelPolicy, Question, SANDBOX_TERM_MS, SettleOutcome,
    Settlement, Step as Committed, StepEnd, ToolRequest, call_note_id,
};
use tod_kernel::{
    DenialKind, EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, TakeIn, Worker,
};

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;
#[path = "support/script.rs"]
mod script;
mod support;

use p5_model::Draws;
use script::{Role, Step};
use support::*;

const MARKED: &[u8] = b"a<b>c&lt;&\xff";
/// `MARKED_RESULT` is the tool result of `MARKED` after the header line.
const MARKED_RESULT: &[u8] = b"a&lt;b&gt;c&lt;&\xff\n</tool_result>\n";

/// A run's deadline in store time, longer than every run a case makes.
const LONG: u64 = 600_000;
/// A cap with room for every model call a case makes.
const ROOMY: u64 = 1 << 50;

struct World {
    rig: Rig,
    model: Arc<dyn ModelAccess>,
    sandbox: Option<Arc<dyn Sandbox>>,
    /// The sandbox of each kernel that `second` builds, where set.
    watched: Option<Arc<ProbeHook>>,
    compute: Option<Arc<dyn Compute>>,
    /// Where set, `hand` builds each worker with this row limit as its `RunLimits::page`.
    page: Option<PageLimit>,
    /// `hand` replaces `draws` with the counter of the worker that it builds.
    draws: Mutex<Option<Arc<Draws>>>,
}

/// One worker over a hooked handle of the rig's records, with its own scripted runner and a put log in front
/// of the shared blob store.
struct Hand {
    worker: Worker,
    store: Arc<Hooked>,
    runner: Arc<InMemoryRunner>,
    puts: Arc<PutLog>,
}

impl World {
    fn new() -> Self {
        let rig = Rig::new();
        Self {
            model: rig.ports.model_access().clone(),
            rig,
            sandbox: None,
            watched: None,
            compute: None,
            page: None,
            draws: Mutex::default(),
        }
    }

    fn hand(
        &self,
        turns: u32,
        model: Option<&ModelPolicy>,
        wrap: impl FnOnce(Arc<Hooked>) -> Arc<dyn RecordStore>,
    ) -> Hand {
        let store = Hooked::over(self.rig.worker_store());
        let own = self.rig.ports.worker();
        own.clock().set(self.rig.observer().now().unwrap());
        let mut ports = own.ports();
        ports.model_access = self.model.clone();
        if let Some(sandbox) = &self.sandbox {
            ports.sandbox = sandbox.clone();
        }
        if let Some(compute) = &self.compute {
            ports.compute = compute.clone();
        }
        ports.record_store = wrap(store.clone());
        let puts = Arc::new(PutLog {
            inner: ports.blob_store.clone(),
            puts: Mutex::new(Vec::new()),
            fail_put: Mutex::new(None),
            fail_get: AtomicBool::new(false),
            miss_get: AtomicBool::new(false),
            before_get: Mutex::new(None),
            other_get: Mutex::new(None),
            gets: Mutex::new(Vec::new()),
            withins: Mutex::new(Vec::new()),
        });
        ports.blob_store = puts.clone();
        let draws = Draws::over(ports.entropy.clone());
        ports.entropy = draws.clone();
        *locked(&self.draws) = Some(draws);
        let runner = Arc::new(InMemoryRunner::default());
        let page = PageLimit::new(16).unwrap();
        let page = self.page.unwrap_or(page);
        let limits = RunLimits::new(turns, LONG, page);
        let sources = vec![self.rig.source.clone()];
        let mut worker = Worker::new(ports, runner.clone(), sources, limits).unwrap();
        if let Some(policy) = model {
            worker = worker.with_model(policy.clone(), Cost::from_billionths(0));
        }
        Hand {
            worker,
            store,
            runner,
            puts,
        }
    }

    fn plain(&self, turns: u32) -> Hand {
        self.hand(turns, None, |store| store)
    }

    /// A goal task of the rig's scope, `Pending` and claimable.
    fn task(&self, key: &str) -> TaskId {
        self.rig.new_task(key)
    }

    fn at(&self, millis: u64) {
        self.rig.observer().set(Timestamp::from_millis(millis));
    }

    fn expiry(&self, task: TaskId) -> u64 {
        let expiry = self.rig.task(task).0.lease_expires_at;
        expiry.expect("a leased task").as_millis()
    }

    fn set_cap(&self, cap: u64) {
        let row = self.rig.row(&Key::Scope(self.rig.scope));
        let Record::Scope(mut scope) = row.into_record() else {
            panic!("a scope row under the rig's scope key");
        };
        scope.budget = Budget::capped_at(Cost::from_billionths(cap));
        self.rig.put(Record::Scope(scope));
    }

    fn spend(&self) -> Option<Spend> {
        let row = self
            .rig
            .observer()
            .get(&Key::Spend(self.rig.scope))
            .unwrap()?;
        match row.into_record() {
            Record::Spend(spend) => Some(spend),
            other => panic!("{other:?} under a spend key"),
        }
    }

    fn waits_of(&self, task: TaskId) -> Vec<Wait> {
        let rows = self.rig.observer().scan(RecordKind::Wait).unwrap();
        rows.into_iter()
            .filter_map(|row| match row.into_record() {
                Record::Wait(wait) if wait.task == task => Some(wait),
                _ => None,
            })
            .collect()
    }

    fn second(&self) -> (Kernel, Arc<NoScan>, Arc<PutLog>) {
        let (mut ports, store) = self.rig.worker_ports();
        if let Some(sandbox) = &self.watched {
            ports.sandbox = sandbox.clone();
        }
        ports.destination = self.rig.destination.sharing("worker", vec![]);
        let puts = Arc::new(PutLog {
            inner: ports.blob_store.clone(),
            puts: Mutex::new(Vec::new()),
            fail_put: Mutex::new(None),
            fail_get: AtomicBool::new(false),
            miss_get: AtomicBool::new(false),
            before_get: Mutex::new(None),
            other_get: Mutex::new(None),
            gets: Mutex::new(Vec::new()),
            withins: Mutex::new(Vec::new()),
        });
        ports.blob_store = puts.clone();
        let id = WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap();
        (Kernel::new(ports, id), store, puts)
    }

    fn push(&self, arrival: tod_core::ports::intake::Arrival) {
        self.rig.ports.intake().push(&self.rig.source, arrival);
    }

    fn submitted(&self) -> Vec<Submission> {
        self.rig.ports.sandbox().submitted()
    }

    fn live(&self) -> Vec<(TaskId, LiveInstance)> {
        self.rig.ports.compute().live()
    }

    /// The returned wrapper records each subsequent `self.model.call` result, including errors.
    fn keep_answers(&mut self) -> Arc<Returned> {
        let kept = Arc::new(Returned {
            inner: self.model.clone(),
            answers: Mutex::new(Vec::new()),
        });
        self.model = kept.clone();
        kept
    }
}

struct Returned {
    inner: Arc<dyn ModelAccess>,
    answers: Mutex<Vec<Result<ModelAnswer, ModelError>>>,
}

impl Returned {
    #[track_caller]
    fn one(&self) -> ModelAnswer {
        let answers = locked(&self.answers).clone();
        match &answers[..] {
            [Ok(answer)] => answer.clone(),
            other => panic!("the stand-in returned one answer: {other:?}"),
        }
    }
}

impl ModelAccess for Returned {
    fn submit(
        &self,
        id: CorrelationId,
        request: &[u8],
    ) -> Result<tod_core::ports::model_access::Submitted, PortError> {
        self.inner.submit(id, request)
    }

    fn quote(&self, model: &ModelVersion, len: u64, max: u32) -> Cost {
        self.inner.quote(model, len, max)
    }

    fn call(
        &self,
        id: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let returned = self.inner.call(id, request);
        locked(&self.answers).push(returned.clone());
        returned
    }

    fn forward(
        &self,
        id: CorrelationId,
        request: &tod_core::ports::model_access::ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let returned = self.inner.forward(id, request);
        locked(&self.answers).push(returned.clone());
        returned
    }
}

impl Hand {
    fn did(&mut self) -> PassKind {
        self.worker.pass().did
    }

    fn play(&self, seed: u64, role: impl Fn(usize) -> Role + Send + Sync + 'static) {
        let runs = AtomicUsize::new(0);
        let make = move |_| script::peer(role(runs.fetch_add(1, Ordering::SeqCst)), seed);
        self.runner.on_submit(Box::new(make));
    }

    fn play_with(&self, make: impl Fn(usize) -> Box<dyn ScriptedPeer> + Send + Sync + 'static) {
        let runs = AtomicUsize::new(0);
        let make = move |_| make(runs.fetch_add(1, Ordering::SeqCst));
        self.runner.on_submit(Box::new(make));
    }

    fn start(&mut self) {
        assert_eq!(self.did(), PassKind::Claimed);
        assert_eq!(self.did(), PassKind::Started);
    }

    fn log(&self) -> Vec<RunEvent> {
        let run = *self.runner.runs().last().expect("an accepted run");
        self.runner.log(run)
    }

    fn reply(&self, seq: u64) -> Option<RunReply> {
        self.log().into_iter().find_map(|event| match event {
            RunEvent::Answered(n, reply) if n == seq => Some(reply),
            _ => None,
        })
    }

    fn answered(&self, seq: u64) -> RunReply {
        self.reply(seq)
            .unwrap_or_else(|| panic!("no answer to request {seq}"))
    }

    fn last(&self) -> Option<RunReply> {
        self.log().into_iter().rev().find_map(|event| match event {
            RunEvent::Answered(_, reply) => Some(reply),
            _ => None,
        })
    }

    fn stops(&self) -> usize {
        let log = self.log();
        log.iter()
            .filter(|event| **event == RunEvent::Stopped)
            .count()
    }

    fn commits(&self) -> u64 {
        self.store.records().commits()
    }

    fn puts(&self) -> usize {
        locked(&self.puts.puts).len()
    }
}

#[track_caller]
fn turn(did: PassKind, request: RequestKind) -> tod_kernel::Turn {
    match did {
        PassKind::Relayed(turn) if turn.request == request => turn,
        other => panic!("a pass relays a {request:?} request, got {other:?}"),
    }
}

fn before_nth_commit(store: &Hooked, n: usize, hook: impl FnOnce() + Send + 'static) {
    store.before_commit(hook);
    for _ in 1..n {
        store.before_commit(|| {});
    }
}

fn before_commit_number(hand: &Hand, n: usize, hook: impl FnOnce() + Send + 'static) {
    before_nth_commit(&hand.store, n, hook);
}

const LAID_BY_LOSES_ITS_SETTLE: u64 = 4;

#[track_caller]
fn dies_in_its_call(hand: &mut Hand, kill: u64) {
    if kill == LAID_BY_LOSES_ITS_SETTLE {
        return loses_its_settle(hand);
    }
    let before = hand.commits();
    hand.store.records().kill_after(before + kill - 1);
    turn(hand.did(), RequestKind::ProviderCall);
    assert!(hand.store.records().killed(), "the kill refused a commit");
    assert_eq!(hand.commits(), before + kill - 1);
}

#[track_caller]
fn loses_its_settle(hand: &mut Hand) {
    use tod_core::ports::record_store::Expect;
    let (store, before) = (hand.store.clone(), hand.commits());
    let peer = store.records().worker();
    let (ahead, reader) = (Arc::new(Mutex::new(Vec::new())), store.records().worker());
    let kept = ahead.clone();
    before_commit_number(hand, 3, move || {
        *locked(&kept) = reader.scan(RecordKind::Spend).unwrap();
    });
    store.records().kill_after(before + 3);
    turn(hand.did(), RequestKind::ProviderCall);
    assert_eq!(hand.commits(), before + 3, "the call's end commit applied");
    let ahead = std::mem::take(&mut *locked(&ahead));
    let [row] = &ahead[..] else {
        panic!("one spend row stands ahead of the end commit: {ahead:?}")
    };
    let settled = Expect::Version(row.version() + 1);
    let put = Transaction::new().put(row.clone().into_record(), settled);
    let rule = "the end commit moved the spend row once, and it stands again as it stood";
    assert_eq!(peer.commit(put), Ok(()), "{rule}");
}

/// The store refuses the commits `first` and `first + 1` of `hand`'s next pass, as a store does whose write lock
/// another process holds. The second one is the settle of the call's hold at `charge`, on a row with no other hold.
#[track_caller]
fn refuse_two_commits(hand: &mut Hand, first: usize, charge: u64) {
    let next = hand.store.commit_attempts().len() + first - 1;
    let store = hand.store.clone();
    store.refuse_attempt_after(next, CommitError::Unavailable);
    before_commit_number(hand, first + 1, move || {
        store.refuse_attempt_after(next + 1, CommitError::Unavailable);
    });
    let refused = turn(hand.did(), RequestKind::ProviderCall).refused;
    let unknown = TraceError::Port(PortError::new(PortErrorKind::OutcomeUnknown, ""));
    assert_eq!(refused, Some(KernelError::Trace(unknown)));
    let settle = hand.store.take_refused_transaction().unwrap();
    let [Record::Spend(row)] = settle.puts().iter().map(Put::record).collect::<Vec<_>>()[..] else {
        panic!("one spend row: {settle:?}")
    };
    assert_eq!((row.holds.len(), row.settled.billionths()), (0, charge));
}

/// `share_a_position` leaves the spend row as an earlier build wrote it: `call` runs while the row holds none of its
/// holds and so takes the position that they name, and behind `call` they stand ahead of its own hold.
fn share_a_position(world: &World, call: impl FnOnce()) {
    let mut row = world.spend().expect("a spend row");
    let mut left = std::mem::take(&mut row.holds);
    world.rig.put(Record::Spend(row));
    call();
    let mut row = world.spend().expect("a spend row");
    left.append(&mut row.holds);
    row.holds = left;
    world.rig.put(Record::Spend(row));
}

/// `puts` keeps the bytes of each put that reached the wrapper.
struct PutLog {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
    /// The next `put` of the armed bytes fails, once.
    fail_put: Mutex<Option<&'static [u8]>>,
    fail_get: AtomicBool,
    /// `fail_get` takes precedence and leaves `miss_get` armed. The next `get` or `get_within` that reaches
    /// `miss_get` consumes the flag and answers that the store holds no blob.
    miss_get: AtomicBool,
    /// The next `get` or `get_within` runs the hook once before checking armed answers. `get` records its hash
    /// first.
    before_get: Mutex<Option<Hook>>,
    /// The armed bytes answer the next `get` or `get_within` that reaches them, whatever its hash and bound.
    other_get: Mutex<Option<Vec<u8>>>,
    /// `gets` includes calls that return `Err`.
    gets: Mutex<Vec<ContentHash>>,
    /// `withins` records the hash, bound, and `Bounded` summary for each `get_within` call that returns `Ok`.
    withins: Mutex<Vec<(ContentHash, u64, Bounded)>>,
}

/// `Within` records the returned byte count; `Longer` records the stored length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bounded {
    Absent,
    Within(usize),
    Longer(u64),
}

impl PutLog {
    /// `armed` runs the armed hook and consumes the first armed answer: the failure, the miss as `Some(None)`
    /// or the other bytes. `Ok(None)` tells the caller to read from `inner`.
    fn armed(&self) -> Result<Option<Option<Vec<u8>>>, PortError> {
        let hook = locked(&self.before_get).take();
        if let Some(hook) = hook {
            hook();
        }
        if self.fail_get.swap(false, Ordering::SeqCst) {
            let kind = PortErrorKind::Unavailable;
            return Err(PortError::new(kind, "an armed failure of get"));
        }
        if self.miss_get.swap(false, Ordering::SeqCst) {
            return Ok(Some(None));
        }
        Ok(locked(&self.other_get).take().map(Some))
    }

    fn gets(&self) -> Vec<ContentHash> {
        locked(&self.gets).clone()
    }

    fn withins(&self) -> Vec<(ContentHash, u64, Bounded)> {
        locked(&self.withins).clone()
    }
}

impl BlobStore for PutLog {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push(bytes.to_vec());
        if locked(&self.fail_put)
            .take_if(|armed| *armed == bytes)
            .is_some()
        {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed failure of put",
            ));
        }
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.gets).push(*hash);
        if let Some(armed) = self.armed()? {
            return Ok(armed);
        }
        self.inner.get(compartment, hash)
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        let answer = match self.armed()? {
            Some(None) => BoundedBlob::Absent,
            Some(Some(other)) => BoundedBlob::Within(other),
            None => self.inner.get_within(compartment, hash, bound)?,
        };
        let kept = match &answer {
            BoundedBlob::Absent => Bounded::Absent,
            BoundedBlob::Within(bytes) => Bounded::Within(bytes.len()),
            BoundedBlob::Longer(len) => Bounded::Longer(*len),
        };
        locked(&self.withins).push((*hash, bound, kept));
        Ok(answer)
    }
}

/// The armed hook runs once, before the next `get` of its key reaches the hooked store. `pages` keeps each
/// `records_with` call that the hooked store answered: its entry, its limit and the count of rows it handed out.
struct BeforeGet {
    inner: Arc<Hooked>,
    armed: Mutex<Option<(Key, Hook)>>,
    pages: Mutex<Vec<(IndexEntry, usize, usize)>>,
    gets: Mutex<Vec<Key>>,
    /// `foreign` adds its row, in key order, to each page of its entry that the hooked store answers.
    foreign: Mutex<Option<(IndexEntry, Versioned)>>,
    /// For the armed correlation, `pending_events_by_correlation` increments the search count and returns an
    /// empty page.
    unlisted: Mutex<Option<(CorrelationId, usize)>>,
    /// The armed hook runs once, at the start of the first `records_with` read of its entry.
    before_page: Mutex<Option<(IndexEntry, Hook)>>,
    /// `due_limits` records each `records_due` call's index and row limit in call order.
    due_limits: Mutex<Vec<(DueIndex, usize)>>,
}

impl BeforeGet {
    fn over(inner: Arc<Hooked>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            armed: Mutex::new(None),
            pages: Mutex::new(Vec::new()),
            gets: Mutex::new(Vec::new()),
            foreign: Mutex::new(None),
            unlisted: Mutex::new(None),
            before_page: Mutex::new(None),
            due_limits: Mutex::new(Vec::new()),
        })
    }

    fn arm(&self, key: Key, hook: impl FnOnce() + Send + 'static) {
        *locked(&self.armed) = Some((key, Box::new(hook)));
    }

    /// The pages kept since the last call, in order.
    fn pages(&self) -> Vec<(IndexEntry, usize, usize)> {
        std::mem::take(&mut *locked(&self.pages))
    }

    /// `gets()` drains the recorded `get` keys in insertion order.
    fn gets(&self) -> Vec<Key> {
        std::mem::take(&mut *locked(&self.gets))
    }

    fn due_limits(&self, index: DueIndex) -> Vec<usize> {
        let calls = locked(&self.due_limits);
        let on_index = calls.iter().filter(|(read, _)| *read == index);
        on_index.map(|(_, limit)| *limit).collect()
    }
}

impl RecordStore for BeforeGet {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let hook = locked(&self.armed).take_if(|(named, _)| named == key);
        if let Some((_, hook)) = hook {
            hook();
        }
        locked(&self.gets).push(key.clone());
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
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
    ) -> Result<Vec<Versioned>, PortError> {
        if let Some((_, searches)) = locked(&self.unlisted)
            .as_mut()
            .filter(|(armed, _)| *armed == correlation)
        {
            *searches += 1;
            return Ok(Vec::new());
        }
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let hook = locked(&self.before_page).take_if(|(named, _)| named == entry);
        if let Some((_, hook)) = hook {
            hook();
        }
        let page = self.inner.records_with(entry, after, limit)?;
        let mut page = page;
        if let Some((named, row)) = locked(&self.foreign).clone()
            && named == *entry
        {
            page.push(row);
            page.sort_by_key(|row| row.record().key());
        }
        locked(&self.pages).push((entry.clone(), limit.get(), page.len()));
        Ok(page)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        locked(&self.due_limits).push((index, limit.get()));
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
    }
}

/// A probe of the armed job runs the armed hook once, after the inner sandbox answers and before the wrapper
/// returns that answer.
struct ProbeHook {
    inner: Arc<dyn Sandbox>,
    armed: Mutex<Option<(CorrelationId, Hook)>>,
    probes: Mutex<Vec<(ResourceHandle, Presence)>>,
    /// `sent` records `submit` attempts in mutex acquisition order, including attempts that return an error.
    sent: Mutex<Vec<(Instance, CorrelationId, Vec<u8>)>>,
    /// Where set, `submit` reads in this store that a call's own entry and wait stand at its first submit, and that
    /// each later submit stands behind an entry of its own.
    watched: Mutex<Option<tod_core::ports::record_store::InMemoryRecordStore>>,
}

impl ProbeHook {
    fn over(inner: Arc<dyn Sandbox>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            armed: Mutex::new(None),
            probes: Mutex::new(Vec::new()),
            sent: Mutex::new(Vec::new()),
            watched: Mutex::new(None),
        })
    }

    fn arm(&self, job: CorrelationId, hook: impl FnOnce() + Send + 'static) {
        *locked(&self.armed) = Some((job, Box::new(hook)));
    }

    fn probes(&self) -> Vec<(ResourceHandle, Presence)> {
        locked(&self.probes).clone()
    }

    fn sent(&self) -> Vec<(Instance, CorrelationId, Vec<u8>)> {
        locked(&self.sent).clone()
    }
}

impl Sandbox for ProbeHook {
    fn submit(
        &self,
        sandbox: tod_core::ports::compute::Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        locked(&self.sent).push((sandbox, correlation, command.to_vec()));
        if let Some(store) = &*locked(&self.watched) {
            let wait = store.get(&Key::Wait(correlation)).unwrap();
            let Some(Record::Wait(wait)) = wait.map(Versioned::into_record) else {
                panic!("a submit behind its wait")
            };
            let own = Key::TraceEntry(asked_id("tool", wait.task, correlation));
            assert!(store.get(&own).unwrap().is_some(), "the call's own entry");
            let again = |row: &&Versioned| match row.record() {
                Record::TraceEntry(entry) => {
                    entry.kind.as_str() == "tool-again" && entry.inputs == [Key::Wait(correlation)]
                }
                _ => false,
            };
            let sent = self.sent().into_iter().filter(|sent| sent.1 == correlation);
            let again = snapshot(store).iter().filter(again).count();
            assert_eq!(again + 1, sent.count(), "an entry for each later submit");
        }
        self.inner.submit(sandbox, correlation, command)
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        self.inner.log(job, from, max)
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        self.inner.recovery(kind)
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        let presence = self.inner.probe(handle);
        locked(&self.probes).push((handle, presence));
        let hook = locked(&self.armed).take_if(|(job, _)| ResourceHandle::Job(*job) == handle);
        if let Some((_, hook)) = hook {
            hook();
        }
        presence
    }
}

/// A peer that acts from its wake context alone. It parks while a wait of its task stands `Open`, finishes
/// once one has completed, and otherwise calls its tool and parks on the call's wait.
struct Taker {
    input: ToolRequest,
    pending: Vec<EventId>,
}

impl ScriptedPeer for Taker {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let then = |pending: &[EventId], then| {
            let step = Committed::new(pending.to_vec(), vec![], vec![], then);
            PeerMove::Ask(RunRequest::CommitStep(step))
        };
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                self.pending.clone_from(&context.pending_events);
                let any = |state| context.waits.iter().any(|wait| wait.state == state);
                if any(WaitState::Open) {
                    then(&self.pending, StepEnd::Park)
                } else if any(WaitState::Completed) {
                    then(&self.pending, StepEnd::Finish)
                } else {
                    PeerMove::Ask(RunRequest::RunTool(self.input.clone()))
                }
            }
            Some(RunReply::Correlation(_)) => then(&self.pending, StepEnd::Park),
            Some(_) => PeerMove::Exit,
        }
    }
}

/// A peer that asks its wake context and, refused too large, pages the keys of its task's rows from the start.
/// It then reads the row of each key in the pages' order, asks `then` in order and hangs.
struct Pager {
    keys: Vec<Key>,
    paging: bool,
    read: usize,
    then: Vec<RunRequest>,
    at: usize,
}

impl ScriptedPeer for Pager {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => return PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::Refused(RunRefusal::TooLarge)) => {
                self.paging = true;
                return PeerMove::Ask(RunRequest::RowKeys { after: None });
            }
            Some(RunReply::RowKeys { keys, more }) if self.paging => {
                self.keys.extend(keys.iter().cloned());
                if *more {
                    let after = self.keys.last().cloned();
                    return PeerMove::Ask(RunRequest::RowKeys { after });
                }
                self.paging = false;
            }
            Some(_) => {}
        }
        if let Some(key) = self.keys.get(self.read) {
            self.read += 1;
            return PeerMove::Ask(RunRequest::Read(key.clone()));
        }
        let Some(request) = self.then.get(self.at) else {
            return PeerMove::Hang;
        };
        self.at += 1;
        PeerMove::Ask(request.clone())
    }
}

/// One request of a `Reader`: a fixed request, or a job read of the job its latest `Correlation` reply named.
#[derive(Clone)]
enum Ask {
    Fixed(RunRequest),
    Own { from: u64, max: u32 },
}

/// A peer that asks its requests in order, then hangs.
struct Reader {
    asks: Vec<Ask>,
    own: Option<CorrelationId>,
    at: usize,
}

impl ScriptedPeer for Reader {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(RunReply::Correlation(id)) = reply {
            self.own = Some(*id);
        }
        let Some(ask) = self.asks.get(self.at).cloned() else {
            return PeerMove::Hang;
        };
        self.at += 1;
        PeerMove::Ask(match ask {
            Ask::Fixed(request) => request,
            Ask::Own { from, max } => RunRequest::JobRead {
                job: self.own.expect("a tool call named the run's own job"),
                from,
                max,
            },
        })
    }
}

/// A command of version 1 whose later bytes are drawn.
fn tool_input(draws: &mut Stream) -> ToolRequest {
    let len = draws.between(1, 24);
    let bytes = (0..len).map(|_| draws.draw() as u8);
    ToolRequest::new(std::iter::once(COMMAND_V1).chain(bytes).collect())
}

fn drawn_bytes(draws: &mut Stream, low: u64, high: u64) -> Vec<u8> {
    let len = draws.between(low, high);
    (0..len).map(|_| draws.draw() as u8).collect()
}

fn policy(draws: &mut Stream) -> ModelPolicy {
    let model = ModelVersion::new(&format!("model-{}", draws.between(1, 9))).unwrap();
    let rules = InstructionVersion::new(&format!("rules-{}", draws.between(1, 9))).unwrap();
    let max_output = u32::try_from(draws.between(8, 48)).unwrap();
    let text = format!("the host's rules {}", draws.between(0, 9999)).into_bytes();
    ModelPolicy::new(model, rules, text, max_output)
}

fn finisher() -> Role {
    Role::once(vec![
        Step::Ask(RunRequest::WakeContext),
        Step::Handle(StepEnd::Finish),
    ])
}

fn result_header(job: CorrelationId) -> Vec<u8> {
    let id: String = job
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("<tool_result source=\"job {id}\">\n").into_bytes()
}

/// `tool_result` derives the test's expected rendering from `job` and `stored`.
fn tool_result(job: CorrelationId, stored: &[u8]) -> Vec<u8> {
    let mut text = result_header(job);
    for &byte in stored {
        let escaped: &[u8] = match byte {
            b'<' => b"&lt;",
            b'>' => b"&gt;",
            _ => &[byte],
        };
        text.extend_from_slice(escaped);
    }
    text.extend_from_slice(b"\n</tool_result>\n");
    text
}

/// The reply that a job read with a positive `max` gets for the log bytes `bytes` read up to offset `next`.
fn log_reply(job: CorrelationId, bytes: &[u8], next: u64) -> RunReply {
    RunReply::JobLog {
        bytes: tool_result(job, bytes),
        next,
    }
}

/// Leg (a): a tool wait with no job. The first worker dies after the call's commit, with its submit failed.
fn tool_wait_leg(seed: u64) {
    let mut draws = Stream::new(seed, "fresh_session_finishes_after_a_worker_kill/tool");
    let input = tool_input(&mut draws);
    let world = World::new();
    let task = world.task("killed");
    let mut first = world.plain(64);
    let made = input.clone();
    let taker = move |_| -> Box<dyn ScriptedPeer> {
        Box::new(Taker {
            input: made.clone(),
            pending: vec![],
        })
    };
    first.play_with(taker.clone());
    first.start();
    assert_eq!(turn(first.did(), RequestKind::WakeContext).refused, None);
    let store = first.store.clone();
    let records = store.records();
    records.kill_after(records.commits() + 1);
    world
        .rig
        .ports
        .sandbox()
        .fail_next_submit(PortErrorKind::Unavailable);
    let called = turn(first.did(), RequestKind::RunTool);
    assert!(records.killed(), "the kill refused the cancel's commit");
    assert_eq!(called.refused, Some(KernelError::Unavailable));
    assert_eq!(
        first.answered(2),
        RunReply::Refused(RunRefusal::OutcomeUnknown)
    );
    let waits = world.waits_of(task);
    let [wait] = &waits[..] else {
        panic!("the call's commit stored one wait: {waits:?}");
    };
    let job = wait.correlation_id;
    assert_eq!(
        wait.state,
        WaitState::Open,
        "the dead cancel left the wait open"
    );
    let submitted = world.submitted();
    let answers: Vec<_> = submitted
        .iter()
        .map(|s| (s.correlation, s.answer))
        .collect();
    let unavailable = Err(PortErrorKind::Unavailable);
    assert_eq!(answers, [(job, unavailable)], "one submit, the failed one");

    let (second, handle, _) = world.second();
    world.at(world.expiry(task) + 1);
    let lease = second.claim(task).unwrap();
    let pending = second.wake_context(task).unwrap().pending_events;
    let finish = Committed::new(pending, vec![], vec![], StepEnd::Finish);
    let observer = world.rig.observer();
    let destination = &world.rig.destination;
    assert_refused(
        observer,
        handle.records(),
        destination,
        KernelError::IllegalTransition,
        || second.commit_step(&lease, finish),
    );

    let mut fresh = world.plain(64);
    fresh.play_with(taker);
    world.at(lease.expires_at.as_millis() + 1);
    assert_eq!(fresh.did(), PassKind::Claimed);
    assert_eq!(
        world.submitted(),
        submitted,
        "the seeking pass, its take-in and its claim submit nothing"
    );
    assert_eq!(fresh.did(), PassKind::Started);
    assert_eq!(
        shape(&world.submitted()[submitted.len()..]),
        [(submitted[0].instance, job, Ok(Submitted::New))],
        "the waking pass makes the one repeat"
    );
    let line = format!("job {job} Live\n");
    let checkpoints = payloads(&world, task, TraceLabel::Checkpoint);
    assert!(
        checkpoints
            .iter()
            .any(|text| text.windows(line.len()).any(|at| at == line.as_bytes())),
        "the fresh run's checkpoint holds the job's probe"
    );
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Parked));
    assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
    let submits = world.submitted();
    let [repeat] = &submits[submitted.len()..] else {
        panic!("the waking pass repeats the call once: {submits:?}");
    };
    assert_eq!(
        (repeat.correlation, repeat.answer),
        (job, Ok(Submitted::New)),
        "the repeat keeps the stored id and the sandbox takes it"
    );
    assert_eq!(
        repeat.instance, submitted[0].instance,
        "the call's instance"
    );

    let live = world.live();
    let [(owner, held)] = &live[..] else {
        panic!("the call provisioned one instance: {live:?}");
    };
    assert_eq!(*owner, task);
    world.rig.ports.compute().reap(held.until);
    world.at(held.until.as_millis());
    assert_eq!(
        fresh.did(),
        PassKind::Claimed,
        "the take-in times the wait out"
    );
    assert_eq!(world.rig.wait(job).state, WaitState::TimedOut);
    assert_eq!(fresh.did(), PassKind::Started);
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(turn(fresh.did(), RequestKind::RunTool).refused, None);
    let RunReply::Correlation(again) = fresh.answered(2) else {
        panic!("the call is made again: {:?}", fresh.answered(2));
    };
    assert_ne!(again, job, "a new call takes a new id");
    let renewed = world.live();
    let [(_, next)] = &renewed[..] else {
        panic!("one new instance: {renewed:?}");
    };
    assert_ne!(
        next.instance, held.instance,
        "the new call runs on a new instance"
    );
    let answers: Vec<_> = world
        .submitted()
        .iter()
        .map(|s| (s.correlation, s.answer))
        .collect();
    let new = Ok(Submitted::New);
    assert_eq!(answers, [(job, unavailable), (job, new), (again, new)]);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Parked));

    let kept = world.rig.task(task).0;
    let pages = |hand: &Hand| {
        let reads = hand.store.due_read_indexes();
        let claimable = |index: &&DueIndex| **index == DueIndex::ClaimableFrom;
        reads.iter().filter(claimable).count()
    };
    let (paged, rows) = (pages(&fresh), Arc::new(Mutex::new(Vec::new())));
    let stored = rows.clone();
    fresh.store.record_commits(move |commit| {
        for put in commit.puts() {
            if let Record::Task(row) = put.record() {
                locked(&stored).push(row.clone());
            }
        }
    });
    world.push(world.rig.ports.sandbox().finish(again, b"the job's result"));
    assert_eq!(
        fresh.did(),
        PassKind::Claimed,
        "the parker claims its task under the lease its park kept"
    );
    let rows = locked(&rows).clone();
    let [settled, granted] = &rows[..] else {
        panic!("the settlement and the grant each store the task: {rows:?}");
    };
    let lease = |row: &Task| (row.lease_holder, row.lease_expires_at, row.fencing_token);
    assert_eq!(settled.state, TaskState::Pending);
    assert_eq!(
        lease(settled),
        lease(&kept),
        "the row ahead of the claim holds the park's lease"
    );
    let now = world.rig.observer().now().unwrap();
    let live = kept.lease_expires_at.is_some_and(|expiry| now <= expiry);
    assert!(live, "the claim falls inside the kept term");
    assert_eq!(granted.state, TaskState::Running);
    assert_eq!(granted.lease_holder, kept.lease_holder, "the same holder");
    assert_eq!(
        granted.fencing_token.get(),
        kept.fencing_token.get() + 1,
        "one grant"
    );
    assert_eq!(
        pages(&fresh),
        paged,
        "no page read stands between the settlement and the grant"
    );
    assert_eq!(world.rig.wait(again).state, WaitState::Completed);
    assert_eq!(world.rig.task(task).0.state, TaskState::Running);
    assert_eq!(fresh.did(), PassKind::Started);
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
    assert_eq!(world.submitted().len(), 3, "three submits in all");

    let mut world = world;
    let ordinary = world.task("parked without a tool call");
    let (holder, _, _) = world.second();
    let lease = holder.claim(ordinary).unwrap();
    let wait = world.rig.correlation();
    holder
        .register_wait(&lease, wait_on(wait, now.as_millis() + SANDBOX_TERM_MS))
        .unwrap();
    park(&holder, &lease);
    let note = call_note_id(CallKind::Tool, wait, world.rig.wait(wait).created_at).unwrap();
    let sandbox = ProbeHook::over(world.rig.ports.ports().sandbox);
    world.sandbox = Some(sandbox.clone());
    let mut restarted = world.plain(64);
    restarted.worker.take_in();
    assert_eq!(restarted.store.reads(&Key::Note(note)), 1);
    assert!(
        sandbox.probes().is_empty(),
        "a registered wait has no sandbox job to probe"
    );
}

/// Leg (b): a dead worker's hold. The first worker dies after the reservation of its model call committed. A
/// world built with `measured` unset takes a roomy cap and returns the dead hold and the length of the second
/// worker's prompt, for the world of the same seed that sets its cap from them.
fn dead_hold_leg(seed: u64, measured: Option<(Cost, usize)>) -> (Cost, usize) {
    let mut draws = Stream::new(seed, "fresh_session_finishes_after_a_worker_kill/hold");
    let policy = policy(&mut draws);
    let (killed, later) = (
        drawn_bytes(&mut draws, 1, 40),
        drawn_bytes(&mut draws, 1, 40),
    );
    let (rest, over) = (draws.between(0, 1 << 20), draws.draw());
    let world = World::new();
    let stand_in = world.rig.ports.model_access().clone();
    let cap = measured.map(|(hold, len)| {
        let quote = stand_in.quote(&policy.model, len as u64, policy.max_output);
        hold.billionths() + quote.billionths() + rest
    });
    world.set_cap(cap.unwrap_or(ROOMY));
    let task = world.task("held");
    let mut first = world.hand(64, Some(&policy), |store| store);
    let steps = |bytes: &[u8]| {
        Role::once(vec![
            Step::Ask(RunRequest::WakeContext),
            Step::Ask(RunRequest::ModelCall(bytes.to_vec())),
            Step::Handle(StepEnd::Finish),
        ])
    };
    let role = steps(&killed);
    first.play(seed, move |_| role.clone());
    first.start();
    assert_eq!(turn(first.did(), RequestKind::WakeContext).refused, None);
    let store = first.store.clone();
    let records = store.records();
    records.kill_after(records.commits() + 1);
    let reserved_at = world.rig.observer().now().unwrap();
    let called = turn(first.did(), RequestKind::ModelCall);
    assert!(
        records.killed(),
        "the kill refused the input entry's commit"
    );
    let lost = PortError::new(PortErrorKind::OutcomeUnknown, "");
    let trace = KernelError::Trace(tod_core::trace::TraceError::Port(lost));
    assert_eq!(called.refused, Some(trace), "the trace write's failure");
    assert_eq!(first.answered(2), RunReply::Refused(RunRefusal::Invalid));
    let spend = world.spend().expect("the reservation stored the spend row");
    let holds: Vec<_> = spend
        .holds
        .iter()
        .map(|h| (h.amount, h.reserved_at))
        .collect();
    let [(hold, at)] = holds[..] else {
        panic!("the dead call holds one amount: {holds:?}");
    };
    assert_eq!(at, reserved_at, "the hold keeps its reservation time");
    assert!(stand_in.calls().is_empty(), "the dead call sent nothing");
    if let Some((want, _)) = measured {
        assert_eq!(hold, want, "the twin world's hold");
    }

    let (second, handle, puts) = world.second();
    world.at(world.expiry(task) + 1);
    let lease = second.claim(task).unwrap();
    if let Some(cap) = cap {
        let held = hold.billionths();
        let amount = cap - held + 1 + over % held;
        assert!(
            amount <= cap,
            "the amount fits the cap without the dead hold"
        );
        let before = snapshot(world.rig.observer());
        let commits = handle.records().commits();
        let id = world.rig.correlation();
        let denied = KernelError::Denied(tod_kernel::DenialKind::Budget);
        let refused = second.reserve_spend(&lease, id, Cost::from_billionths(amount));
        assert_eq!(refused, Err(denied), "the dead hold still counts");
        assert_eq!(
            handle.records().commits(),
            commits + 1,
            "the alert's commit"
        );
        let after = snapshot(world.rig.observer());
        let (kept, added): (Vec<_>, Vec<_>) =
            after.into_iter().partition(|row| before.contains(row));
        assert_eq!(kept, before, "every row but the alert's note stands");
        let [note] = &added[..] else {
            panic!("the denial adds one row: {added:?}");
        };
        let Record::Note(note) = note.record() else {
            panic!("the denial adds a note: {note:?}");
        };
        let text = locked(&puts.puts).clone();
        assert_eq!(text.len(), 1, "the denial puts the alert's text alone");
        assert_eq!(
            note.body,
            ContentHash::of(&text[0]),
            "the note holds the text"
        );
    }

    let mut fresh = world.hand(64, Some(&policy), |store| store);
    let role = steps(&later);
    fresh.play(seed, move |_| role.clone());
    world.at(lease.expires_at.as_millis() + 1);
    fresh.start();
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(turn(fresh.did(), RequestKind::ModelCall).refused, None);
    let RunReply::Model(_) = fresh.answered(2) else {
        panic!(
            "the call beside the hold is answered: {:?}",
            fresh.answered(2)
        );
    };
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
    let calls = stand_in.calls();
    let [sent] = &calls[..] else {
        panic!("the fresh session sends once: {calls:?}");
    };
    let len = sent.prompt.len();
    if let Some((_, want)) = measured {
        assert_eq!(len, want, "the twin world's prompt length");
    }
    let spend = world.spend().unwrap();
    let holds: Vec<_> = spend
        .holds
        .iter()
        .map(|h| (h.amount, h.reserved_at))
        .collect();
    assert_eq!(holds, [(hold, reserved_at)], "the dead hold alone stands");
    (hold, len)
}

/// If the `jobs` read fails or the store's kill rejects the `begin_run` commit, the worker ends the wake before
/// starting a run, submitting work, or storing a checkpoint. A fresh worker then finishes the task.
fn failed_wake_leg(seed: u64) {
    let world = World::new();
    let task = world.task("unwoken");
    let mut hand = world.plain(64);
    hand.play(seed, |_| finisher());
    assert_eq!(hand.did(), PassKind::Claimed);
    let entry = IndexEntry::OpenWaitTask(task);
    let fault = PortErrorKind::Unavailable;
    hand.store.fail_read_of(entry.clone(), fault);
    assert_eq!(hand.did(), PassKind::Ended(EndCause::NotStarted));
    assert_eq!(
        hand.store.faults_at(),
        [(entry, fault)],
        "the jobs read failed"
    );
    assert!(
        hand.runner.runs().is_empty(),
        "a failed jobs read submits no run"
    );
    let checkpoints = payloads(&world, task, TraceLabel::Checkpoint);
    assert!(
        checkpoints.is_empty(),
        "a failed jobs read stores no checkpoint"
    );

    world.at(world.expiry(task) + 1);
    assert_eq!(hand.did(), PassKind::Claimed);
    let store = hand.store.clone();
    let records = store.records();
    records.kill_after(records.commits());
    assert_eq!(hand.did(), PassKind::Ended(EndCause::NotStarted));
    assert!(records.killed(), "the kill refused the checkpoint's commit");
    assert!(
        hand.runner.runs().is_empty(),
        "a refused begin_run submits no run"
    );
    let checkpoints = payloads(&world, task, TraceLabel::Checkpoint);
    assert!(
        checkpoints.is_empty(),
        "a refused begin_run stores no checkpoint"
    );

    world.at(world.expiry(task) + 1);
    let mut fresh = world.plain(64);
    fresh.play(seed, |_| finisher());
    fresh.start();
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
}

/// The second leg of the tool loop: a model call whose fault's recovery is stop ends the run.
fn model_stop_leg(seed: u64) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/stop");
    let policy = policy(&mut draws);
    let bytes = drawn_bytes(&mut draws, 1, 40);
    let world = World::new();
    world.set_cap(ROOMY);
    let task = world.task("stopped");
    let mut hand = world.hand(64, Some(&policy), |store| store);
    let asked = Role::once(vec![Step::Ask(RunRequest::ModelCall(bytes))]);
    hand.play(
        seed,
        move |run| if run == 0 { asked.clone() } else { finisher() },
    );
    hand.start();
    let stand_in = world.rig.ports.model_access();
    let fault = ModelError::new(ModelFault::Unauthorized, "an armed fault");
    stand_in.fail_next(fault);
    let lease = world.rig.task(task).0;
    assert_eq!(hand.did(), PassKind::Ended(EndCause::ModelStop));
    assert_eq!(stand_in.calls().len(), 1, "the faulted call was sent");
    assert_eq!(hand.reply(1), None, "the stopped request has no answer");
    assert_eq!(hand.stops(), 1, "one stop");
    let stored = world.rig.task(task).0;
    assert_eq!(stored.state, TaskState::Running, "the task stays running");
    let held = (
        stored.lease_holder,
        stored.fencing_token,
        stored.lease_expires_at,
    );
    let leased = (
        lease.lease_holder,
        lease.fencing_token,
        lease.lease_expires_at,
    );
    assert_eq!(held, leased, "the task stays under its lease");
    world.at(world.expiry(task) + 1);
    hand.start();
    assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(hand.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
}

/// The stand-in's refused answer reaches the runner and then ends the run as `ModelRefused`. With the answer's
/// delivery failed, the run ends as `AnswerFailed`. Either way the task stays under its lease.
fn model_refused_leg(seed: u64, delivery_fails: bool) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/refused");
    let policy = policy(&mut draws);
    let bytes = drawn_bytes(&mut draws, 1, 40);
    let mut world = World::new();
    let returned = world.keep_answers();
    world.set_cap(ROOMY);
    let task = world.task("refused");
    let mut hand = world.hand(64, Some(&policy), |store| store);
    let asked = Role::once(vec![Step::Ask(RunRequest::ModelCall(bytes)), Step::Hang]);
    hand.play(
        seed,
        move |run| if run == 0 { asked.clone() } else { finisher() },
    );
    hand.start();
    let stand_in = world.rig.ports.model_access();
    stand_in.shape_next(AnswerShape {
        stop: Some(StopReason::Refused),
        ..AnswerShape::default()
    });
    if delivery_fails {
        hand.runner
            .fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
    }
    let lease = world.rig.task(task).0;
    let ended = if delivery_fails {
        EndCause::AnswerFailed
    } else {
        EndCause::ModelRefused
    };
    assert_eq!(hand.did(), PassKind::Ended(ended));
    assert_eq!(stand_in.calls().len(), 1, "the refused call was sent once");
    let outputs = payloads(&world, task, TraceLabel::Output);
    assert_eq!(
        outputs.len(),
        1,
        "the refused answer is stored as the turn's output"
    );
    let answer = returned.one();
    assert_eq!(answer.stop, StopReason::Refused, "the shaped answer");
    assert_eq!(
        outputs[0], answer.output,
        "the stored output holds the bytes the stand-in returned"
    );
    if delivery_fails {
        assert_eq!(hand.reply(1), None, "the failed delivery left no answer");
    } else {
        let reply = Some(RunReply::Model(outputs[0].clone()));
        assert_eq!(hand.reply(1), reply, "the runner had the stored output");
        let reply = Some(RunReply::Model(answer.output));
        assert_eq!(
            hand.reply(1),
            reply,
            "the runner had the bytes the stand-in returned"
        );
        let log = hand.log();
        let answered = log
            .iter()
            .position(|e| matches!(e, RunEvent::Answered(1, _)));
        let stopped = log.iter().position(|e| *e == RunEvent::Stopped);
        assert!(answered < stopped, "the answer precedes the stop");
    }
    assert_eq!(hand.stops(), 1, "one stop");
    let stored = world.rig.task(task).0;
    assert_eq!(stored.state, TaskState::Running, "the task stays running");
    assert_eq!(stored.fencing_token, lease.fencing_token, "under its lease");
    assert_eq!(stored.lease_holder, lease.lease_holder, "under its holder");
    world.at(world.expiry(task) + 1);
    hand.start();
    assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(hand.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
}

/// A run whose first 64 model calls end in a fault with no output, each under the transaction's bound of
/// guards, still has its next call sent and answered.
fn lost_outputs_leg(seed: u64) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/lost");
    let policy = policy(&mut draws);
    let faults = 64;
    let bytes = drawn_bytes(&mut draws, 1, 8);
    let world = World::new();
    world.set_cap(ROOMY);
    world.task("lost");
    let mut hand = world.hand(faults + 8, Some(&policy), |store| store);
    let mut steps = vec![Step::Ask(RunRequest::ModelCall(bytes)); faults as usize + 1];
    steps.push(Step::Hang);
    let asked = Role::once(steps);
    hand.play(seed, move |_| asked.clone());
    hand.start();
    let stand_in = world.rig.ports.model_access();
    let backoff = RunReply::Refused(RunRefusal::Recover(ModelRecovery::BackOff));
    for seq in 1..=u64::from(faults) {
        stand_in.fail_next(ModelError::new(ModelFault::Throttled, "an armed fault"));
        assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
        assert_eq!(hand.answered(seq), backoff, "request {seq}");
    }
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    let answer = hand.answered(u64::from(faults) + 1);
    assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
    assert_eq!(
        stand_in.calls().len(),
        faults as usize + 1,
        "every call was sent"
    );
}

fn late_output_leg(seed: u64) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/late");
    let policy = policy(&mut draws);
    let bytes = drawn_bytes(&mut draws, 1, 8);
    let world = World::new();
    world.set_cap(ROOMY);
    let task = world.task("late");
    let mut hand = world.hand(64, Some(&policy), |store| store);
    let mut steps = vec![Step::Ask(RunRequest::ModelCall(bytes)); 3];
    steps.push(Step::Hang);
    let asked = Role::once(steps);
    hand.play(seed, move |_| asked.clone());
    hand.start();
    let stand_in = world.rig.ports.model_access();
    stand_in.fail_next(ModelError::new(ModelFault::Throttled, "an armed fault"));
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    let rows = world.rig.observer().scan(RecordKind::TraceEntry).unwrap();
    let inputs = rows.into_iter().filter_map(|row| match row.into_record() {
        Record::TraceEntry(entry) if entry.kind == TraceLabel::Input.kind() => Some(entry),
        _ => None,
    });
    let inputs: Vec<_> = inputs.filter(|entry| entry.task == task).collect();
    let [input] = &inputs[..] else {
        panic!("the faulted turn stored one input: {inputs:?}");
    };
    let run = input.run;
    assert_eq!(input.id, run_entry_id(run, TraceLabel::Input, 0));
    let mut output = input.clone();
    output.id = run_entry_id(run, TraceLabel::Output, 0);
    output.kind = TraceLabel::Output.kind();
    let mut next = input.clone();
    next.id = run_entry_id(run, TraceLabel::Input, 1);
    let read = Key::TraceEntry(output.id);
    let late = peer_put(&world.rig, Record::TraceEntry(output));
    let following = peer_put(&world.rig, Record::TraceEntry(next));
    hand.store.after_get(read, move || {
        late();
        following();
    });
    let raced = turn(hand.did(), RequestKind::ModelCall).refused;
    let ran = hand.store.ran().after_get;
    assert_eq!(
        ran, 1,
        "both rows landed behind the read of the absent output"
    );
    assert_eq!(raced, Some(KernelError::Contended));
    assert_eq!(hand.answered(2), RunReply::Refused(RunRefusal::Busy));
    let sent = stand_in.calls().len();
    assert_eq!(sent, 1, "the call that met the late output sends nothing");
    let next = turn(hand.did(), RequestKind::ModelCall).refused;
    assert_eq!(next, Some(KernelError::Contended));
    assert_eq!(hand.answered(3), RunReply::Refused(RunRefusal::Busy));
    assert_eq!(stand_in.calls().len(), 1, "the next call sends nothing");
}

/// A model call after the scope's read grant of the task's compartment is revoked sends nothing and is denied,
/// on the same lease, and a call after the grant returns is sent. A call whose grant leaves between its first
/// read of the scope and its send is answered busy, sends nothing and keeps no hold.
fn revoked_read_leg(seed: u64) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/revoked");
    let policy = policy(&mut draws);
    let bytes = drawn_bytes(&mut draws, 1, 16);
    let world = World::new();
    world.set_cap(ROOMY);
    world.task("revoked");
    let mut hand = world.hand(64, Some(&policy), |store| store);
    let mut steps = vec![Step::Ask(RunRequest::ModelCall(bytes)); 4];
    steps.push(Step::Hang);
    let asked = Role::once(steps);
    hand.play(seed, move |_| asked.clone());
    hand.start();
    let stand_in = world.rig.ports.model_access();
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    let granted = |reads: &[ScopeId]| {
        let rig = &world.rig;
        let mut scope = rig.scope_record(rig.scope, None, reads);
        scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
        Record::Scope(scope)
    };
    let grant = |reads: &[ScopeId]| world.rig.put(granted(reads));
    grant(&[]);
    let before = world.spend();
    let denied = turn(hand.did(), RequestKind::ModelCall).refused;
    assert_eq!(denied, Some(KernelError::Denied(DenialKind::Read)));
    assert_eq!(hand.answered(2), RunReply::Refused(RunRefusal::Denied));
    assert_eq!(stand_in.calls().len(), 1, "the denied call sends nothing");
    assert_eq!(world.spend(), before, "the denied call holds nothing");
    grant(&[world.rig.scope]);
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    assert!(matches!(hand.answered(3), RunReply::Model(_)));
    assert_eq!(
        stand_in.calls().len(),
        2,
        "the restored grant sends the call"
    );
    let before = world.spend();
    let revoke = peer_put(&world.rig, granted(&[]));
    hand.store.after_get(Key::Scope(world.rig.scope), revoke);
    let raced = turn(hand.did(), RequestKind::ModelCall).refused;
    let ran = hand.store.ran().after_get;
    assert_eq!(
        ran, 1,
        "the grant left behind the call's first read of the scope"
    );
    assert_eq!(raced, Some(KernelError::Contended));
    assert_eq!(hand.answered(4), RunReply::Refused(RunRefusal::Busy));
    let sent = stand_in.calls().len();
    assert_eq!(
        sent, 2,
        "the call whose grant left before its send sends nothing"
    );
    assert_eq!(world.spend(), before, "the raced call keeps no hold");
}

/// The payloads of the task's stored trace entries of `label`.
fn payloads(world: &World, task: TaskId, label: TraceLabel) -> Vec<Vec<u8>> {
    let rows = world.rig.observer().scan(RecordKind::TraceEntry).unwrap();
    let blobs = world.rig.ports.ports().blob_store;
    rows.into_iter()
        .filter_map(|row| match row.into_record() {
            Record::TraceEntry(entry) if entry.task == task && entry.kind == label.kind() => {
                let PayloadRef::Stored(hash) = entry.payload_ref else {
                    panic!("a trace payload is stored");
                };
                Some(
                    blobs
                        .get(entry.compartment, &hash)
                        .unwrap()
                        .expect("its payload"),
                )
            }
            _ => None,
        })
        .collect()
}

/// Task B's job, with `log` in its log, made through a further worker's kernel under B's lease.
fn foreign_job(world: &World, task: TaskId, input: &ToolRequest, log: &[u8]) -> CorrelationId {
    let (kernel, _, _) = world.second();
    let lease = kernel.claim(task).unwrap();
    let job = kernel.run_tool(&lease, input.clone()).unwrap();
    world.rig.ports.sandbox().append(job, log);
    job
}

/// A task of a new scope whose authority reads its own compartment alone.
fn task_elsewhere(world: &World) -> TaskId {
    let rig = &world.rig;
    let scope = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(rig.scope_record(scope, None, &[scope])));
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), rig.at());
    rig.put(Record::Task(task));
    id
}

/// For one verb, the hook before the verb's lease check moves the clock past the expiry and claims the task
/// under a further worker.
fn takeover_leg(seed: u64, verb: RequestKind) {
    let mut draws = Stream::new(seed, "stale_session_changes_nothing_after_a_takeover");
    let input = tool_input(&mut draws);
    let reads = draws.between(0, 3);
    let appended = drawn_bytes(&mut draws, 1, 16);
    let world = World::new();
    let task = world.task("stale");
    let mut armed = None;
    let mut hand = world.hand(64, None, |store| {
        let wrapped = BeforeGet::over(store);
        armed = Some(wrapped.clone());
        wrapped
    });
    let armed = armed.expect("the worker's store is the wrapper");
    let mut steps = vec![Step::Ask(RunRequest::WakeContext)];
    for _ in 0..reads {
        steps.push(Step::Ask(RunRequest::Read(Key::Task(task))));
    }
    steps.push(Step::Ask(RunRequest::ModelCall(appended)));
    steps.push(match verb {
        RequestKind::RunTool => Step::Ask(RunRequest::RunTool(input)),
        _ => Step::Effect {
            kind: EffectKind::new("stale").unwrap(),
            destination: tracker(),
        },
    });
    let role = Role::once(steps);
    hand.play(seed, move |_| role.clone());
    hand.start();
    assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
    for _ in 0..reads {
        assert_eq!(turn(hand.did(), RequestKind::Read).refused, None);
    }
    let calls = world.rig.ports.model_access().calls().len();
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    let invalid = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(hand.answered(reads + 2), invalid, "a worker with no policy");
    let sent = world.rig.ports.model_access().calls().len();
    assert_eq!(sent, calls, "a worker with no policy calls nothing");
    let (second, _, _) = world.second();
    let (handoff, fired) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
    let (handed, flag, observer) = (handoff.clone(), fired.clone(), world.rig.worker_store());
    let expiry = world.expiry(task);
    armed.arm(Key::Task(task), move || {
        observer.set(Timestamp::from_millis(expiry + 1));
        second
            .claim(task)
            .expect("the further worker claims past the expiry");
        flag.store(true, Ordering::SeqCst);
        *locked(&handed) = Some(snapshot(&observer));
    });
    let (commits, puts) = (hand.commits(), hand.puts());
    let (submitted, live) = (world.submitted(), world.live());
    let sends = world.rig.ports.destination().sends(&tracker());
    let seq = reads + 3;
    let pass = hand.worker.pass();
    assert!(
        !pass.renewed,
        "the hook runs inside the relayed verb, past no renewal"
    );
    assert_eq!(pass.did, PassKind::Ended(EndCause::LeaseLost), "{verb:?}");
    assert!(fired.load(Ordering::SeqCst), "the hook ran inside the verb");
    let handed = locked(&handoff)
        .take()
        .expect("the hook handed its snapshot");
    assert_eq!(
        snapshot(world.rig.observer()),
        handed,
        "{verb:?} writes nothing"
    );
    assert_eq!(hand.commits(), commits, "the stale handle commits nothing");
    assert_eq!(hand.puts(), puts, "the stale session puts no blob");
    assert_eq!(
        world.submitted(),
        submitted,
        "the stale session submits no job"
    );
    assert_eq!(world.live(), live, "the stale session provisions nothing");
    let after = world.rig.ports.destination().sends(&tracker());
    assert_eq!(after, sends, "the stale session sends nothing");
    assert_eq!(hand.reply(seq), None, "the verb has no answer");
    assert_eq!(hand.stops(), 1, "one stop");
}

/// A settled wait of `task` whose stored body is `extra` bytes longer than that of a wait with `extra` 0: the
/// deadline's stored number takes one more byte at each step, from 0 to 7.
fn padded_wait(world: &World, task: &Task, extra: u32) -> Record {
    let deadline = match extra {
        0 => START + LONG,
        more => 1 << (14 + 7 * more),
    };
    let mut wait = Wait::new(
        world.rig.correlation(),
        task.id,
        Trigger::CompletionEvent,
        Timestamp::from_millis(deadline),
        CancelRule::WithTask,
        task.scope,
        task.compartment,
        world.rig.at(),
    );
    wait.state = WaitState::Cancelled;
    Record::Wait(wait)
}

fn stored_len(record: &Record) -> usize {
    encode(record).expect("a row that the store takes").len()
}

/// A confirmed operation of `task` on the tracker, of the effect kind `wide-<n>`.
fn confirmed_operation(world: &World, task: &Task, n: u64) -> Record {
    let kind = EffectKind::new(&format!("wide-{n}")).unwrap();
    let id = OperationId::derive(task.compartment, task.id, task.serves, &kind, &tracker());
    let hash = ContentHash::of(kind.as_str().as_bytes());
    let (scope, home) = (task.scope, task.compartment);
    let mut operation = Operation::new(id, task.id, hash, tracker(), scope, home, world.rig.at());
    operation.state = OperationState::Confirmed;
    Record::Operation(operation)
}

/// A worker of `world` with a cap of `turns` whose store keeps its pages, with that store.
fn paged_hand(world: &World, turns: u32) -> (Hand, Arc<BeforeGet>) {
    let mut kept = None;
    let hand = world.hand(turns, None, |store| {
        let wrapped = BeforeGet::over(store);
        kept = Some(wrapped.clone());
        wrapped
    });
    (hand, kept.expect("the worker's store is the wrapper"))
}

/// A peer that asks `asks` in order, then hangs.
fn reader(asks: Vec<Ask>) -> impl Fn(usize) -> Box<dyn ScriptedPeer> + Send + Sync + 'static {
    move |_| {
        Box::new(Reader {
            asks: asks.clone(),
            own: None,
            at: 0,
        })
    }
}

/// The count of rows that the pages of `entry` among `pages` handed out.
fn handed_out(pages: &[(IndexEntry, usize, usize)], entry: &IndexEntry) -> usize {
    let of_entry = pages.iter().filter(|(named, _, _)| named == entry);
    of_entry.map(|(_, _, rows)| rows).sum()
}

/// The observer scan supplies expected keys independently of `IndexEntry::PendingEventTask(task)`.
fn pending_of(world: &World, task: TaskId) -> Vec<Key> {
    let rows = world.rig.observer().scan(RecordKind::Event).unwrap();
    let pending = rows.into_iter().filter_map(|row| match row.into_record() {
        Record::Event(event)
            if event.task == Some(task) && event.status == EventStatus::Pending =>
        {
            Some(Key::Event(event.id))
        }
        _ => None,
    });
    let mut keys: Vec<Key> = pending.collect();
    keys.sort_unstable();
    keys
}

fn behind(key: &Key) -> Ask {
    Ask::Fixed(RunRequest::RowKeys {
        after: Some(key.clone()),
    })
}

fn one_page(listed: &[Key], from: usize) -> RunReply {
    RunReply::RowKeys {
        keys: listed[from..].to_vec(),
        more: false,
    }
}

fn job_lines(world: &World, task: TaskId) -> Vec<String> {
    let checkpoints = payloads(world, task, TraceLabel::Checkpoint);
    let [checkpoint] = &checkpoints[..] else {
        panic!("the task holds one checkpoint: {}", checkpoints.len());
    };
    let text = std::str::from_utf8(checkpoint).expect("a checkpoint is text");
    let jobs = text.lines().filter(|line| line.starts_with("job "));
    jobs.map(str::to_owned).collect()
}

fn holds(reply: &RunReply, key: &Key) -> bool {
    match reply {
        RunReply::WakeContext(context) => {
            let operations = context.operations.iter().map(|row| Key::Operation(row.id));
            let waits = context.waits.iter();
            let waits = waits.map(|row| Key::Wait(row.correlation_id));
            operations.chain(waits).any(|held| held == *key)
        }
        RunReply::Record(record) => record.key() == *key,
        RunReply::RowKeys { keys, .. } => keys.contains(key),
        _ => false,
    }
}

/// A compute adapter whose first call of `held` answers `Unavailable`. `helds` counts every call of `held`, the
/// failed one included.
struct HeldFails {
    inner: Arc<dyn Compute>,
    helds: AtomicUsize,
    fails_at: usize,
}

impl HeldFails {
    fn over(inner: Arc<dyn Compute>) -> Arc<Self> {
        Self::at(inner, 0)
    }

    /// The call of `held` numbered `fails_at`, counted from 0, answers `Unavailable`.
    fn at(inner: Arc<dyn Compute>, fails_at: usize) -> Arc<Self> {
        Arc::new(Self {
            inner,
            helds: AtomicUsize::new(0),
            fails_at,
        })
    }

    fn helds(&self) -> usize {
        self.helds.load(Ordering::SeqCst)
    }
}

impl Compute for HeldFails {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.inner.provision(owner, until)
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        if self.helds.fetch_add(1, Ordering::SeqCst) == self.fails_at {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed failure of held",
            ));
        }
        self.inner.held(owner)
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.inner.release(instance)
    }
}

/// `restart` models a host restart: subsequent hands of `world` start with empty instance and job state.
fn restart(world: &mut World) -> (Arc<ProbeHook>, Arc<InMemorySandbox>, Arc<InMemoryCompute>) {
    let compute = Arc::new(InMemoryCompute::default());
    let sandbox = Arc::new(InMemorySandbox::new(compute.clone()));
    let probed = ProbeHook::over(sandbox.clone());
    world.compute = Some(compute.clone());
    world.sandbox = Some(probed.clone());
    (probed, sandbox, compute)
}

/// `Stored` identifies the open wait and held instance left when `submit` returns `Unavailable` and the holder
/// dies before cancellation commits. The store's clock stands one millisecond past the dead lease.
struct Stored {
    task: TaskId,
    job: CorrelationId,
    instance: Instance,
    deadline: Timestamp,
}

/// `Some(until)` gives the task a preexisting instance whose initial expiry is `until` milliseconds.
fn dead_call(world: &World, input: &ToolRequest, until: Option<u64>) -> Stored {
    let task = world.task("stored");
    if let Some(until) = until {
        let compute = world.rig.ports.compute();
        let _ = compute
            .provision(task, Timestamp::from_millis(until))
            .unwrap();
    }
    let (holder, store, _) = world.second();
    let lease = holder.claim(task).unwrap();
    let records = store.records();
    records.kill_after(records.commits() + 1);
    let sandbox = world.rig.ports.sandbox();
    sandbox.fail_next_submit(PortErrorKind::Unavailable);
    let called = holder.run_tool(&lease, input.clone());
    assert_eq!(
        called,
        Err(KernelError::Unavailable),
        "the call's submit failed"
    );
    assert!(records.killed(), "the kill refused the cancel's commit");
    let waits = world.waits_of(task);
    let [wait] = &waits[..] else {
        panic!("the call's commit stored one wait: {waits:?}");
    };
    assert_eq!(
        wait.state,
        WaitState::Open,
        "the dead cancel left the wait open"
    );
    let live = world.live();
    let [(owner, held)] = &live[..] else {
        panic!("the task holds one instance: {live:?}");
    };
    assert_eq!((*owner, held.until), (task, wait.deadline));
    world.at(lease.expires_at.as_millis() + 1);
    Stored {
        task,
        job: wait.correlation_id,
        instance: held.instance,
        deadline: wait.deadline,
    }
}

fn park(holder: &Kernel, lease: &Lease) {
    let pending = holder.wake_context(lease.task).unwrap().pending_events;
    let step = Committed::new(pending, vec![], vec![], StepEnd::Park);
    holder.commit_step(lease, step).unwrap();
}

/// The second worker leaves the task in `Waiting` with an `Open` wait. Where `lost` is set, the call's submit
/// returns `PortErrorKind::OutcomeUnknown`.
fn parked_call(
    world: &World,
    key: &str,
    input: &ToolRequest,
    lost: bool,
) -> (TaskId, CorrelationId, Lease) {
    let task = world.task(key);
    let (holder, _, _) = world.second();
    let lease = holder.claim(task).unwrap();
    if lost {
        let sandbox = world.rig.ports.sandbox();
        sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
    }
    let job = holder.run_tool(&lease, input.clone()).unwrap();
    park(&holder, &lease);
    assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
    assert_eq!(world.rig.wait(job).state, WaitState::Open);
    (task, job, lease)
}

fn taker(input: &ToolRequest) -> impl Fn(usize) -> Box<dyn ScriptedPeer> + Send + Sync + 'static {
    let input = input.clone();
    move |_| {
        Box::new(Taker {
            input: input.clone(),
            pending: vec![],
        })
    }
}

fn checkpoint_jobs(world: &World, task: TaskId) -> Vec<Vec<String>> {
    let checkpoints = payloads(world, task, TraceLabel::Checkpoint);
    let lines = |checkpoint: &Vec<u8>| {
        let text = std::str::from_utf8(checkpoint).expect("a checkpoint is text");
        let jobs = text.lines().filter(|line| line.starts_with("job "));
        jobs.map(str::to_owned).collect()
    };
    checkpoints.iter().map(lines).collect()
}

/// `wake_once` starts a fresh worker and returns the submissions from that wake and the job lines from its
/// single new checkpoint. It advances the store clock to `world.expiry(task) + 1`.
fn wake_once(world: &World, task: TaskId) -> (Vec<Submission>, Vec<String>) {
    let (submits, mut checkpoints) = (world.submitted().len(), checkpoint_jobs(world, task));
    let mut hand = world.plain(64);
    hand.play_with(reader(vec![]));
    hand.start();
    world.at(world.expiry(task) + 1);
    let mut added = checkpoint_jobs(world, task);
    for seen in checkpoints.drain(..) {
        let at = added.iter().position(|lines| *lines == seen);
        added.remove(at.expect("an earlier checkpoint stands"));
    }
    let [lines] = &added[..] else {
        panic!("the wake added one checkpoint: {added:?}");
    };
    (world.submitted()[submits..].to_vec(), lines.clone())
}

fn shape(
    submits: &[Submission],
) -> Vec<(Instance, CorrelationId, Result<Submitted, PortErrorKind>)> {
    let each = |submit: &Submission| (submit.instance, submit.correlation, submit.answer);
    submits.iter().map(each).collect()
}

fn applied(hand: &Hand) -> Arc<Mutex<Vec<Transaction>>> {
    let commits = Arc::new(Mutex::new(Vec::new()));
    let kept = commits.clone();
    hand.store
        .record_commits(move |commit| locked(&kept).push(commit.clone()));
    commits
}

fn putting(commits: &Mutex<Vec<Transaction>>, key: &Key) -> Vec<Transaction> {
    let puts = |commit: &&Transaction| commit.puts().iter().any(|put| put.key() == *key);
    locked(commits).iter().filter(puts).cloned().collect()
}

fn filler_waits(world: &World, count: u64) {
    let filler = world.rig.task(world.task("filler")).0;
    for n in 0..count {
        let wait = Wait::new(
            world.rig.correlation(),
            filler.id,
            Trigger::CompletionEvent,
            Timestamp::from_millis(START + LONG + n),
            CancelRule::WithTask,
            filler.scope,
            filler.compartment,
            world.rig.at(),
        );
        world.rig.put(Record::Wait(wait));
    }
}

/// `peer_arrival` returns a hook that stores `arrival` through its own kernel and, where `settle` names a
/// wait, settles that wait with the stored event.
fn peer_arrival(
    world: &World,
    arrival: Arrival,
    settle: Option<CorrelationId>,
) -> impl FnOnce() + Send + 'static {
    let ports = world.rig.ports.worker();
    ports.clock().set(world.rig.observer().now().unwrap());
    let id = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let kernel = Kernel::new(ports.ports(), id);
    let source = world.rig.source.clone();
    move || {
        ports.intake().push(&source, arrival);
        let outcome = kernel.intake(&source, 8).unwrap();
        let [event] = outcome.stored[..] else {
            panic!("the peer stored one event: {:?}", outcome.stored);
        };
        if let Some(wait) = settle {
            let settled = kernel.settle_wait(wait, Settlement::Completion(event));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        }
    }
}

mod lost_twice {
    use super::*;

    fn watched(world: &mut World) -> Arc<ProbeHook> {
        let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
        *locked(&sent.watched) = Some(world.rig.worker_store());
        world.sandbox = Some(sent.clone());
        world.watched = Some(sent.clone());
        sent
    }

    #[test]
    fn a_call_lost_twice_has_an_entry_for_each_submit_one_job_and_one_settlement() {
        let input = tool_input(&mut Stream::new(tod_seed(), "a call lost twice"));
        for road in ["waking pass", "next walk", "second worker"] {
            let mut world = World::new();
            let sent = watched(&mut world);
            let (task, job) = if road == "waking pass" {
                let call = dead_call(&world, &input, None);
                (call.task, call.job)
            } else {
                let (task, job, _) = parked_call(&world, road, &input, true);
                (task, job)
            };
            let (mut first, mut second) = (world.plain(64), world.plain(64));
            let sandbox = world.rig.ports.sandbox();
            sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
            let wait = [Key::Wait(job)];
            for round in 1..=2 {
                match (road, round) {
                    ("waking pass", _) => drop(wake_once(&world, task)),
                    ("second worker", 2) => drop(second.worker.take_in()),
                    _ => drop(first.worker.take_in()),
                }
                if road == "next walk" {
                    world.at(START + LEASE_TERM_MS);
                }
                let again = world.rig.asked(task, "tool-again", &wait);
                assert_eq!(again.len(), round, "{road}: an entry for each submit");
            }
            let mut entries = world.rig.asked(task, "tool", &wait);
            let only = (entries.len(), entries[0].id);
            assert_eq!(only, (1, asked_id("tool", task, job)), "{road}");
            entries.extend(world.rig.asked(task, "tool-again", &wait));
            let command = PayloadRef::Stored(ContentHash::of(&input.input));
            let host = world.rig.entry(task, "bind", &[]).run;
            for entry in &entries {
                assert_eq!((entry.run, &entry.payload_ref), (host, &command), "{road}");
            }
            let submits = world.submitted();
            assert!(submits.iter().all(|submit| submit.correlation == job));
            let taken = submits.iter().filter(|s| s.answer == Ok(Submitted::New));
            assert_eq!((submits.len(), taken.count()), (3, 1), "{road}: one job");
            let sent = sent.sent().into_iter().map(|call| (call.1, call.2));
            let same = vec![(job, input.input.clone()); 3];
            assert_eq!(sent.collect::<Vec<_>>(), same, "{road}: the bytes");
            world.push(sandbox.finish(job, b"done"));
            first.worker.take_in();
            second.worker.take_in();
            assert_eq!(world.rig.wait(job).state, WaitState::Completed, "{road}");
            assert_eq!(
                world.rig.row(&wait[0]).version(),
                2,
                "{road}: one settlement"
            );
        }
        let world = World::new();
        let (holder, _, _) = world.second();
        let lease = holder.claim(world.task("question")).unwrap();
        let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
        holder.begin_run(&lease, run, &[]).unwrap();
        let question = Question::new(Statement::new("which build?").unwrap());
        let asked = holder.ask_person(&lease, question).unwrap();
        let entries = world.rig.asked(lease.task, "question", &[Key::Wait(asked)]);
        let text = PayloadRef::Stored(ContentHash::of(b"which build?"));
        let host = world.rig.entry(lease.task, "bind", &[]).run;
        let id = asked_id("question", lease.task, asked);
        let held = entries.iter().map(|e| (e.id, e.run, e.payload_ref.clone()));
        assert_eq!(held.collect::<Vec<_>>(), [(id, host, text)]);
    }

    #[test]
    fn a_read_of_a_presence_alone_writes_nothing() {
        let input = tool_input(&mut Stream::new(tod_seed(), "a presence alone"));
        let world = World::new();
        world.task("present");
        let mut hand = world.plain(64);
        let call = Ask::Fixed(RunRequest::RunTool(input));
        hand.play_with(reader(vec![call, Ask::Own { from: 0, max: 0 }]));
        hand.start();
        assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
        let before = (snapshot(world.rig.observer()), hand.commits());
        assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
        assert_eq!(hand.answered(2), RunReply::Presence(Presence::Live));
        assert_eq!((snapshot(world.rig.observer()), hand.commits()), before);
    }

    #[test]
    fn a_submit_again_stays_where_its_entry_fails_or_a_judged_row_or_the_limit_moved() {
        let input = tool_input(&mut Stream::new(tod_seed(), "a submit again that stays"));
        let parked = [
            ("refused", 0),
            ("lost", 1),
            ("task", 0),
            ("wait", 0),
            ("scope", 0),
            ("limit", 0),
            ("scope behind", 1),
            ("limit behind", 1),
            ("deep", 0),
            ("woken", 0),
        ];
        let probed = [("note probed", 0), ("wait probed", 0)];
        let waking = probed.into_iter().chain([("scope", 1)]);
        let parked = parked.into_iter().chain(probed).map(|row| (row, false));
        for ((cut, stored), wakes) in parked.chain(waking.map(|row| (row, true))) {
            let mut world = World::new();
            let sent = watched(&mut world);
            let (task, job) = if wakes {
                let call = dead_call(&world, &input, None);
                (call.task, call.job)
            } else {
                let (task, job, _) = parked_call(&world, "parked", &input, true);
                (task, job)
            };
            if cut == "deep" {
                world.rig.deepen(world.rig.scope, 60);
            }
            let mut walker = world.plain(64);
            let (store, clock) = (walker.store.clone(), world.rig.worker_store());
            let wait = world.rig.wait(job);
            let key = match cut {
                "task" => Key::Task(task),
                "wait" | "wait probed" => Key::Wait(job),
                "note probed" => {
                    Key::Note(call_note_id(CallKind::Tool, job, wait.created_at).unwrap())
                }
                _ => Key::Scope(world.rig.scope),
            };
            let limit = wait.deadline;
            let mut row = world.rig.row(&key).into_record();
            if let Record::Note(note) = &mut row {
                note.sources.clear();
            }
            let moved = peer_put(&world.rig, row);
            let mut step: Option<Hook> = Some(match cut {
                "limit" | "limit behind" => Box::new(move || clock.set(limit)),
                "woken" => {
                    let (peer, other) = (world.rig.other_worker(), world.rig.correlation());
                    let (mut due, at) = (wait, Timestamp::from_millis(START + 1));
                    (due.correlation_id, due.deadline) = (other, at);
                    world.rig.put(Record::Wait(due));
                    Box::new(move || {
                        clock.set(at);
                        let settled = peer.settle_wait(other, Settlement::Timeout);
                        assert_eq!(settled, Ok(SettleOutcome::Settled));
                    })
                }
                _ => Box::new(moved),
            });
            sent.arm(job, move || match cut {
                "refused" => {
                    let made = store.commit_attempts().len();
                    store.refuse_attempt_after(made, CommitError::Unavailable);
                }
                "lost" => store.lose_commit_reply_after(0),
                "limit" | "note probed" | "wait probed" | "woken" => step.take().unwrap()(),
                "scope behind" | "limit behind" => store.record_commits(move |_| {
                    step.take().into_iter().for_each(|step| step());
                }),
                _ => store.before_commit(step.take().unwrap()),
            });
            if wakes {
                walker.play_with(reader(vec![]));
                walker.start();
            } else {
                walker.worker.take_in();
            }
            let cut = format!("{cut}, a waking pass {wakes}");
            assert_eq!(sent.sent().len(), 1, "{cut}: no submit behind the first");
            let again = world.rig.asked(task, "tool-again", &[Key::Wait(job)]);
            assert_eq!(again.len(), stored, "{cut}");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "{cut}");
        }
        let world = World::new();
        let call = dead_call(&world, &input, None);
        world.rig.deepen(world.rig.scope, 63);
        let mut fresh = world.plain(64);
        let commits = applied(&fresh);
        fresh.play_with(reader(vec![]));
        fresh.start();
        assert_eq!(world.submitted().len(), 2, "a chain that no commit holds");
        let again = (world.rig).asked(call.task, "tool-again", &[Key::Wait(call.job)]);
        let own = putting(&commits, &Key::TraceEntry(again[0].id));
        let fence = |guard: &Guard| matches!(guard, Guard::Fence(task, _) if *task == call.task);
        assert!(
            own[0].guards().iter().any(fence),
            "the lease of the waking pass"
        );
    }
}

mod dead_holds_plants {
    use super::*;
    use tod_core::verbs::ProviderPolicy;

    type Held = (u64, u64, Option<(RunId, u64)>);

    fn spent(world: &World) -> (u64, Vec<Held>) {
        let spend = world.spend().expect("a spend row");
        let holds = spend.holds.iter().map(|hold| {
            let at = hold.reserved_at.as_millis();
            (hold.amount.billionths(), at, hold.call)
        });
        (spend.settled.billionths(), holds.collect())
    }

    fn quote(body: &[u8]) -> u64 {
        1_000 * body.len() as u64 + 4_000 * 64
    }

    fn price(body: &[u8]) -> u64 {
        1_000 * body.len() as u64 + 4_000 * 32
    }

    fn provider_policy(draws: &mut Stream) -> ProviderPolicy {
        let base = policy(draws);
        ProviderPolicy::new(base.model, base.instructions, 64)
    }

    fn caller(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) -> Hand {
        let mut hand = world.hand(64, None, |store| store);
        let wait_budget = Cost::from_billionths(0);
        hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
        let ask = |body: &Vec<u8>| Step::Ask(RunRequest::ProviderCall(body.clone()));
        let steps: Vec<Step> = bodies.iter().map(ask).collect();
        hand.play(tod_seed(), move |_| Role::once(steps.clone()));
        hand
    }

    fn first_run(world: &World, task: TaskId) -> RunId {
        let mut found = world.rig.trace_entries();
        found.retain(|entry| entry.task == task && entry.kind == TraceLabel::Checkpoint.kind());
        assert_eq!(found.len(), 1, "one checkpoint entry: {found:?}");
        found[0].run
    }

    fn two_dead_holds(
        world: &World,
        policy: &ProviderPolicy,
        bodies: &[Vec<u8>; 2],
    ) -> (TaskId, [Held; 2]) {
        let task = world.task("two dead holds");
        let row = Key::Spend(world.rig.scope);
        let mut first = caller(world, policy, bodies);
        first.start();
        let store = first.store.clone();
        before_commit_number(&first, 2, move || {
            store.fail_get_of(row, PortErrorKind::Unavailable);
        });
        assert_eq!(turn(first.did(), RequestKind::ProviderCall).refused, None);
        assert_eq!(first.store.ran().read_faults, 1, "the first settle's read");
        dies_in_its_call(&mut first, 4);
        let run = first_run(world, task);
        let dead = [0, 1].map(|at| (quote(&bodies[at]), START, Some((run, at as u64))));
        assert_eq!(spent(world), (0, dead.to_vec()));
        world.at(world.expiry(task) + 1);
        (task, dead)
    }

    #[test]
    fn a_pass_s_second_settle_is_refused_where_the_lease_moved_behind_its_first() {
        let name = "a_pass_s_second_settle_is_refused_where_the_lease_moved_behind_its_first";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let (task, dead) = two_dead_holds(&world, &policy, &bodies);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let (peer, _, _) = world.second();
        let observer = world.rig.worker_store();
        let next = Timestamp::from_millis(world.expiry(task) + 1);
        before_commit_number(&second, 3, move || {
            observer.set(next);
            peer.claim(task).unwrap();
        });
        assert_eq!(second.did(), PassKind::Started);
        assert_eq!(second.store.ran().before_commit, 3);
        let attempts = second.store.commit_attempts();
        let fenced = Err(CommitError::Fenced(task));
        assert_eq!(attempts[attempts.len() - 3..], [Ok(()), Ok(()), fenced]);
        let token = world.rig.task(task).0.fencing_token.get();
        assert_eq!(token, 3, "the peer's claim");
        assert_eq!(spent(&world), (price(&bodies[0]), vec![dead[1]]));
    }

    #[test]
    fn a_pass_ends_at_a_settle_whose_reply_was_lost_with_the_next_hold_standing() {
        let name = "a_pass_ends_at_a_settle_whose_reply_was_lost_with_the_next_hold_standing";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let (task, dead) = two_dead_holds(&world, &policy, &bodies);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        second.store.lose_commit_reply_after(1);
        assert_eq!(second.did(), PassKind::Started);
        let attempts = second.store.commit_attempts();
        let lost = Err(CommitError::Unavailable);
        assert_eq!(attempts[attempts.len() - 2..], [Ok(()), lost]);
        assert_eq!(spent(&world), (price(&bodies[0]), vec![dead[1]]));

        world.at(world.expiry(task) + 1);
        let mut third = caller(&world, &policy, &[]);
        third.start();
        let both = price(&bodies[0]) + price(&bodies[1]);
        assert_eq!(spent(&world), (both, vec![]));
    }
}

mod dead_holds {
    use super::*;
    use std::collections::BTreeSet;
    use tod_core::records::{Cause, Hold, TraceEntry, TraceId};
    use tod_core::verbs::ProviderPolicy;

    type Held = (u64, u64, Option<(RunId, u64)>);

    fn provider_policy(draws: &mut Stream) -> ProviderPolicy {
        let base = policy(draws);
        ProviderPolicy::new(base.model, base.instructions, 64)
    }

    fn quote(body: &[u8]) -> u64 {
        1_000 * body.len() as u64 + 4_000 * 64
    }

    fn price(body: &[u8]) -> u64 {
        1_000 * body.len() as u64 + 4_000 * 32
    }

    fn spent(world: &World) -> (u64, Vec<Held>) {
        let spend = world.spend().expect("a spend row");
        let holds = spend.holds.iter().map(|hold| {
            let at = hold.reserved_at.as_millis();
            (hold.amount.billionths(), at, hold.call)
        });
        (spend.settled.billionths(), holds.collect())
    }

    fn entries(world: &World, task: TaskId, label: TraceLabel) -> Vec<TraceEntry> {
        let mut found = world.rig.trace_entries();
        found.retain(|entry| entry.task == task && entry.kind == label.kind());
        found
    }

    #[track_caller]
    fn run_of(world: &World, task: TaskId) -> RunId {
        let found = entries(world, task, TraceLabel::Checkpoint);
        assert_eq!(found.len(), 1, "one checkpoint entry: {found:?}");
        found[0].run
    }

    fn caller(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) -> Hand {
        let mut hand = world.hand(64, None, |store| store);
        let wait_budget = Cost::from_billionths(0);
        hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
        let asks = |body: &Vec<u8>| Step::Ask(RunRequest::ProviderCall(body.clone()));
        let steps: Vec<Step> = bodies.iter().map(asks).collect();
        hand.play(tod_seed(), move |_| Role::once(steps.clone()));
        hand
    }

    fn started(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) -> Hand {
        let mut hand = caller(world, policy, bodies);
        hand.start();
        hand
    }

    fn past_the_lease(world: &World, task: TaskId) {
        world.at(world.expiry(task) + 1);
    }

    #[track_caller]
    fn answers(hand: &mut Hand, seq: u64) {
        assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
        let answer = hand.answered(seq);
        assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
    }

    fn later_claim(world: &World, task: TaskId) -> impl FnOnce() + Send + 'static {
        let (second, _, _) = world.second();
        let observer = world.rig.worker_store();
        let next = Timestamp::from_millis(world.expiry(task) + 1);
        move || {
            observer.set(next);
            second.claim(task).unwrap();
        }
    }

    #[test]
    fn a_hold_s_age_runs_from_its_reservation_on_a_row_made_earlier() {
        let name = "a_hold_s_age_runs_from_its_reservation_on_a_row_made_earlier";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let task = world.task("aged");
        let mut first = started(&world, &policy, &bodies);
        answers(&mut first, 1);
        let reserved_at = START + draws.between(3, 900);
        world.at(reserved_at);
        dies_in_its_call(&mut first, 3);
        let made = world.spend().expect("a spend row").created_at;
        assert_eq!(made.as_millis(), START, "the first call made the row");
        let dead = (
            quote(&bodies[1]),
            reserved_at,
            Some((run_of(&world, task), 1)),
        );
        let standing = (price(&bodies[0]), vec![dead]);
        assert_eq!(spent(&world), standing);

        world.at(START + 60_000);
        let _second = started(&world, &policy, &[]);
        assert_eq!(
            spent(&world),
            standing,
            "the row's age has reached the bound and the hold's is short of it"
        );

        past_the_lease(&world, task);
        let _third = started(&world, &policy, &[]);
        let charged = price(&bodies[0]) + quote(&bodies[1]);
        assert_eq!(spent(&world), (charged, vec![]), "past the bound");
    }

    #[test]
    fn a_hold_reserved_ahead_of_the_store_s_clock_has_no_age() {
        let name = "a_hold_reserved_ahead_of_the_store_s_clock_has_no_age";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let hold = quote(&bodies[0]);
        let world = World::new();
        world.set_cap(hold + draws.between(0, 1 << 20));
        let task = world.task("ahead");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let run = run_of(&world, task);
        assert_eq!(spent(&world), (0, vec![(hold, START, Some((run, 0)))]));

        past_the_lease(&world, task);
        let ahead = world.expiry(task) + 1 + draws.between(1, 900);
        let mut row = world.spend().expect("a spend row");
        row.holds[0].reserved_at = Timestamp::from_millis(ahead);
        world.rig.put(Record::Spend(row));
        // The call wrote its `request` entry behind its reservation, on the same clock.
        let mut request = entries(&world, task, TraceLabel::Request).remove(0);
        request.created_at = Timestamp::from_millis(ahead);
        world.rig.put(Record::TraceEntry(request));
        let standing = (0, vec![(hold, ahead, Some((run, 0)))]);
        let _second = started(&world, &policy, &[]);
        assert_eq!(
            spent(&world),
            standing,
            "the store's clock reads earlier than the reservation"
        );

        assert!(world.expiry(task) < ahead + 60_000, "the lease ended");
        world.at(ahead + 60_000);
        let _third = started(&world, &policy, &[]);
        assert_eq!(spent(&world), (hold, vec![]), "at the bound");
    }

    #[test]
    fn a_dead_call_of_a_pending_task_stands_at_the_call_bound() {
        let name = "a_dead_call_of_a_pending_task_stands_at_the_call_bound";
        let mut draws = Stream::new(tod_seed(), name);
        for kill in [2, 3, 4] {
            let policy = provider_policy(&mut draws);
            let bodies = [drawn_bytes(&mut draws, 1, 400)];
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
            let pending = world.task("pending");
            let mut first = started(&world, &policy, &bodies);
            dies_in_its_call(&mut first, kill);
            let dead = (quote(&bodies[0]), START, Some((run_of(&world, pending), 0)));
            assert_eq!(spent(&world), (0, vec![dead]));

            world.at(START + 40_000);
            let (other, _, _) = world.second();
            let lease = other.claim(pending).unwrap();
            let wait = world.rig.correlation();
            let request = wait_on(wait, START + 60_001);
            other.register_wait(&lease, request).unwrap();
            park(&other, &lease);
            assert_eq!(world.rig.task(pending).0.state, TaskState::Waiting);

            world.at(START + 60_000);
            let starts = world.task("starts");
            let mut hand = caller(&world, &policy, &[]);
            assert_eq!(hand.did(), PassKind::Claimed);
            let token = world.rig.task(starts).0.fencing_token.get();
            assert_eq!(token, 1, "the worker claimed the new task");
            world.at(START + 60_001);
            let timed_out = other.settle_wait(wait, Settlement::Timeout);
            assert_eq!(timed_out, Ok(SettleOutcome::Settled));
            assert_eq!(world.rig.task(pending).0.state, TaskState::Pending);
            assert_eq!(hand.did(), PassKind::Started);
            assert_eq!(
                spent(&world),
                (0, vec![dead]),
                "kill {kill}: the hold of a `Pending` task stands past the bound"
            );

            other.cancel_task(pending).unwrap();
            world.task("starts behind the cancel");
            let _last = started(&world, &policy, &[]);
            let charge = match kill {
                2 => 0,
                3 => quote(&bodies[0]),
                _ => price(&bodies[0]),
            };
            assert_eq!(spent(&world), (charge, vec![]), "kill {kill}: cancelled");
        }
    }

    #[test]
    fn a_dead_call_behind_an_answered_one_that_was_never_sent_is_settled_at_nothing() {
        let name = "a_dead_call_behind_an_answered_one_that_was_never_sent_is_settled_at_nothing";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let task = world.task("second unsent");
        let mut first = started(&world, &policy, &bodies);
        answers(&mut first, 1);
        dies_in_its_call(&mut first, 2);
        let run = run_of(&world, task);
        let dead = (quote(&bodies[1]), START, Some((run, 1)));
        assert_eq!(spent(&world), (price(&bodies[0]), vec![dead]));
        let requests = entries(&world, task, TraceLabel::Request);
        let requests: Vec<_> = requests.iter().map(|entry| entry.id).collect();
        assert_eq!(
            requests,
            [run_entry_id(run, TraceLabel::Request, 0)],
            "the first call's `request` entry alone"
        );

        past_the_lease(&world, task);
        let _second = started(&world, &policy, &[]);
        assert_eq!(
            spent(&world),
            (price(&bodies[0]), vec![]),
            "1 ms past the lease"
        );
    }

    #[test]
    fn a_pass_makes_no_commit_behind_its_first_refused_one() {
        let name = "a_pass_makes_no_commit_behind_its_first_refused_one";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let task = world.task("two dead");
        let row = Key::Spend(world.rig.scope);
        let mut first = started(&world, &policy, &bodies);
        let store = first.store.clone();
        before_commit_number(&first, 2, move || {
            store.fail_get_of(row, PortErrorKind::Unavailable);
        });
        answers(&mut first, 1);
        dies_in_its_call(&mut first, 4);
        let run = run_of(&world, task);
        let dead = [0, 1].map(|at| (quote(&bodies[at]), START, Some((run, at as u64))));
        assert_eq!(spent(&world), (0, dead.to_vec()));

        past_the_lease(&world, task);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        before_commit_number(&second, 2, later_claim(&world, task));
        assert_eq!(second.did(), PassKind::Started);
        assert_eq!(
            second.store.ran().before_commit,
            2,
            "the pass's first commit"
        );
        let attempts = second.store.commit_attempts();
        let refused: Vec<_> = attempts.iter().filter(|attempt| attempt.is_err()).collect();
        assert_eq!(
            refused,
            [&Err(CommitError::Fenced(task))],
            "the pass ends at its first refused commit"
        );
        assert_eq!(spent(&world), (0, dead.to_vec()), "every hold stands");

        past_the_lease(&world, task);
        let _third = started(&world, &policy, &[]);
        let charged = price(&bodies[0]) + price(&bodies[1]);
        assert_eq!(spent(&world), (charged, vec![]), "the next start");
    }

    #[test]
    fn a_pass_behind_a_later_claim_reads_no_spend_row() {
        let name = "a_pass_behind_a_later_claim_reads_no_spend_row";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
        let task = world.task("dead");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 2);
        let standing = spent(&world);
        assert_eq!(standing.1.len(), 1);

        past_the_lease(&world, task);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let mut claim = Some(later_claim(&world, task));
        let checkpoint = TraceLabel::Checkpoint.kind();
        second.store.record_commits(move |tx| {
            let mut puts = tx.puts().iter().map(|put| put.record());
            if puts.any(|put| matches!(put, Record::TraceEntry(entry) if entry.kind == checkpoint))
            {
                claim.take().expect("one run begins")();
            }
        });
        let row = Key::Spend(world.rig.scope);
        let read = second.store.reads(&row);
        assert_eq!(second.did(), PassKind::Started);
        let token = world.rig.task(task).0.fencing_token.get();
        assert_eq!(token, 3, "the later claim behind the run's checkpoint");
        assert_eq!(second.store.reads(&row), read, "the pass's reads");
        assert_eq!(spent(&world), standing, "the hold stands");
    }

    #[test]
    fn a_dead_hold_that_stands_refuses_another_run_of_its_scope() {
        let name = "a_dead_hold_that_stands_refuses_another_run_of_its_scope";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let quotes = bodies.each_ref().map(|body| quote(body));
        let (low, high) = (quotes[0].min(quotes[1]), quotes[0].max(quotes[1]));
        let world = World::new();
        world.set_cap(high + draws.between(0, low - 1));
        let held = world.task("held");
        let mut first = started(&world, &policy, &bodies[..1]);
        dies_in_its_call(&mut first, 2);
        let dead = (quotes[0], START, Some((run_of(&world, held), 0)));
        assert_eq!(spent(&world), (0, vec![dead]));

        world.at(START + 40_000);
        let (other, _, _) = world.second();
        other.claim(held).unwrap();
        world.at(START + 60_000);
        let beside = world.task("beside");
        let mut second = started(&world, &policy, &bodies[1..]);
        let token = world.rig.task(beside).0.fencing_token.get();
        assert_eq!(token, 1, "the worker claimed the other task");
        assert_eq!(spent(&world), (0, vec![dead]), "a `Running` task's hold");
        let refused = turn(second.did(), RequestKind::ProviderCall).refused;
        assert_eq!(refused, Some(KernelError::Denied(DenialKind::Budget)));
        assert_eq!(second.answered(1), RunReply::Refused(RunRefusal::Denied));
        assert_eq!(spent(&world), (0, vec![dead]));
        let stand_in = world.rig.ports.model_access();
        assert!(stand_in.forwards().is_empty(), "nothing was sent");

        other.cancel_task(held).unwrap();
        world.task("behind the cancel");
        let mut third = started(&world, &policy, &bodies[1..]);
        assert_eq!(spent(&world), (0, vec![]), "the cancelled task's hold");
        answers(&mut third, 1);
        assert_eq!(spent(&world), (price(&bodies[1]), vec![]));
    }

    #[test]
    fn a_late_provider_settlement_preserves_a_reused_correlation() {
        let mut draws = Stream::new(
            tod_seed(),
            "a_late_provider_settlement_preserves_a_reused_correlation",
        );
        for commit in [3, 2] {
            let policy = provider_policy(&mut draws);
            let bodies = [drawn_bytes(&mut draws, 1, 400)];
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + 1);
            let task = world.task("old");
            let mut first = started(&world, &policy, &bodies);
            let (peer, _, _) = world.second();
            world.at(START + 5);
            let live = peer.claim(world.task("peer")).unwrap();
            let mut successor = caller(&world, &policy, &[]);
            let store = world.rig.worker_store();
            let at = Timestamp::from_millis(START + 5 + 60_000);
            assert!(world.expiry(task) < at.as_millis(), "the lease ended");
            let scope = world.rig.scope;
            let expected = Arc::new(Mutex::new(None));
            let snapshot = expected.clone();
            before_commit_number(&first, commit, move || {
                let read = || match store
                    .get(&Key::Spend(scope))
                    .unwrap()
                    .unwrap()
                    .into_record()
                {
                    Record::Spend(row) => row,
                    _ => unreachable!(),
                };
                let id = read().holds[0].correlation;
                store.set(at);
                successor.start();
                assert!(read().holds.is_empty());
                peer.reserve_spend(&live, id, Cost::from_billionths(1))
                    .unwrap();
                *locked(&snapshot) = Some(read());
            });
            first.did();
            assert_eq!(first.store.ran().before_commit, commit);
            assert_eq!(world.spend(), *locked(&expected), "commit {commit}");
        }
    }

    #[test]
    fn a_lost_reservation_reply_leaves_a_hold_that_the_next_call_passes_over() {
        let mut draws = Stream::new(
            tod_seed(),
            "a_lost_reservation_reply_leaves_a_hold_that_the_next_call_passes_over",
        );
        let policy = provider_policy(&mut draws);
        let bodies = [
            drawn_bytes(&mut draws, 1, 200),
            drawn_bytes(&mut draws, 329, 500),
        ];
        let world = World::new();
        let held = quote(&bodies[0]);
        let paid = price(&bodies[1]);
        assert!(paid > held);
        world.set_cap(held + quote(&bodies[1]));
        let task = world.task("lost reservation reply");
        let mut first = started(&world, &policy, &bodies);
        let run = run_of(&world, task);
        first.store.lose_commit_reply_after(0);
        let refused = turn(first.did(), RequestKind::ProviderCall).refused;
        assert_eq!(refused, Some(KernelError::Unavailable));
        let dead = vec![(held, START, Some((run, 0)))];
        assert_eq!(spent(&world), (0, dead.clone()));
        let model = world.rig.ports.model_access();
        assert!(model.forwards().is_empty());
        assert_eq!(turn(first.did(), RequestKind::ProviderCall).refused, None);
        let forwarded = model.forwards();
        assert_eq!(forwarded.len(), 1);
        assert_eq!(forwarded[0].body, bodies[1]);
        assert!(model.calls().is_empty());
        assert_eq!(spent(&world), (paid, dead));
        recorded(&world, task, run, &[(1, paid)]);
        past_the_lease(&world, task);
        let _next = started(&world, &policy, &[]);
        assert_eq!(spent(&world), (paid, vec![]));
    }

    /// `calls` holds the position and the cost of each paid call. No other `request` or `output` entry of `task` stands.
    #[track_caller]
    fn recorded(world: &World, task: TaskId, run: RunId, calls: &[(u64, u64)]) {
        for (label, share) in [(TraceLabel::Request, 0), (TraceLabel::Output, 1)] {
            let want = |&(at, cost): &(u64, u64)| (run, run_entry_id(run, label, at), cost * share);
            let read = |entry: &TraceEntry| (entry.run, entry.id, entry.cost.billionths());
            let found: BTreeSet<_> = entries(world, task, label).iter().map(read).collect();
            assert_eq!(found, calls.iter().map(want).collect(), "{label:?}");
        }
    }

    #[track_caller]
    fn sent(world: &World) -> Vec<Vec<u8>> {
        let model = world.rig.ports.model_access();
        assert!(model.calls().is_empty(), "no `call` was sent");
        model.forwards().into_iter().map(|sent| sent.body).collect()
    }

    #[test]
    fn a_call_behind_a_left_hold_takes_the_next_position_and_is_paid_alone() {
        let name = "a_call_behind_a_left_hold_takes_the_next_position_and_is_paid_alone";
        let policy = provider_policy(&mut Stream::new(tod_seed(), name));
        let bodies = [vec![b'a'; 21], vec![b'b'; 474], vec![b'b'; 474]];
        let world = World::new();
        world.set_cap(ROOMY);
        let task = world.task("left hold");
        let mut first = started(&world, &policy, &bodies);
        let run = run_of(&world, task);
        refuse_two_commits(&mut first, 2, 0);
        let left = spent(&world);
        let held = Key::TraceEntry(run_entry_id(run, TraceLabel::Request, 0));
        let reads = first.store.reads(&held);
        world.set_cap(277_000 + 730_000 - 1);
        let refused = turn(first.did(), RequestKind::ProviderCall).refused;
        assert_eq!(refused, Some(KernelError::Denied(DenialKind::Budget)));
        assert_eq!(spent(&world), left, "the left hold counts against the cap");
        recorded(&world, task, run, &[]);
        assert_eq!(sent(&world), [] as [Vec<u8>; 0]);
        world.set_cap(277_000 + 730_000);
        answers(&mut first, 3);
        let answered = spent(&world);
        assert_eq!(sent(&world), [bodies[2].clone()], "the third call alone");
        past_the_lease(&world, task);
        let _next = started(&world, &policy, &[]);
        let hold = vec![(277_000, START, Some((run, 0)))];
        let want = [(0, hold.clone()), (602_000, hold), (602_000, vec![])];
        let rule = "the row behind the refused call, the answered call and the next start";
        assert_eq!([left, answered, spent(&world)], want, "{rule}");
        recorded(&world, task, run, &[(1, 602_000)]);
        assert_eq!(first.store.reads(&held), reads, "a held position's entry");
    }

    #[test]
    fn a_reservation_that_lands_behind_the_next_call_s_walk_keeps_its_position() {
        let name = "a_reservation_that_lands_behind_the_next_call_s_walk_keeps_its_position";
        let policy = provider_policy(&mut Stream::new(tod_seed(), name));
        let bodies = [vec![b'a'; 21], vec![b'b'; 474], vec![b'b'; 474]];
        for (behind_the_plan, cancels) in [(false, false), (true, false), (false, true)] {
            let world = World::new();
            world.set_cap(ROOMY);
            let task = world.task("late reservation");
            let (scope, at) = (world.rig.scope, world.rig.at());
            let mut row = Spend::new(scope, CompartmentId::of(scope), at);
            let id = world.rig.correlation();
            row.holds.push(Hold::new(id, Cost::from_billionths(7), at));
            world.rig.put(Record::Spend(row));
            let mut first = started(&world, &policy, &bodies);
            let (run, store) = (run_of(&world, task), first.store.clone());
            store.refuse_attempt_after(store.commit_attempts().len(), CommitError::Unavailable);
            let refused = turn(first.did(), RequestKind::ProviderCall).refused;
            assert_eq!(refused, Some(KernelError::Unavailable));
            let beside = vec![(7, START, None)];
            assert_eq!(spent(&world), (0, beside.clone()), "nothing has landed");
            let late = store.take_refused_transaction().unwrap();
            let (peer, (canceller, _, _)) = (world.rig.worker_store(), world.second());
            let (hooked, key) = (store.clone(), Key::Task(task));
            let lands = move || {
                assert_eq!(peer.commit(late), Ok(()));
                if cancels {
                    hooked.after_get(key, move || canceller.cancel_task(task).unwrap());
                }
            };
            if behind_the_plan {
                store.before_commit(lands);
            } else {
                store.after_get(Key::Spend(scope), lands);
            }
            let did = first.did();
            let hold = [beside.clone(), vec![(277_000, START, Some((run, 0)))]].concat();
            assert_eq!(spent(&world), (0, hold.clone()), "{behind_the_plan}");
            assert_eq!(sent(&world), [] as [Vec<u8>; 0]);
            if cancels {
                assert_eq!(did, PassKind::Ended(EndCause::Cancelled));
                continue;
            }
            let refused = turn(did, RequestKind::ProviderCall).refused;
            assert_eq!(refused, Some(KernelError::Contended));
            assert_eq!(first.answered(2), RunReply::Refused(RunRefusal::Busy));
            answers(&mut first, 3);
            assert_eq!(spent(&world), (602_000, hold));
            assert_eq!(sent(&world), [bodies[2].clone()], "the call made again");
            recorded(&world, task, run, &[(1, 602_000)]);
            past_the_lease(&world, task);
            let _next = started(&world, &policy, &[]);
            assert_eq!(spent(&world), (602_000, beside));
        }
    }

    #[test]
    fn a_late_request_entry_charges_no_hold_that_was_reserved_behind_it() {
        let name = "a_late_request_entry_charges_no_hold_that_was_reserved_behind_it";
        let policy = provider_policy(&mut Stream::new(tod_seed(), name));
        for (later, sum, faults) in [(1, 228_000, 0), (0, 584_000, 1)] {
            let world = World::new();
            world.set_cap(ROOMY);
            let task = world.task("late request");
            let mut first = started(&world, &policy, &[(); 3].map(|()| vec![b'a'; 100]));
            let (run, store) = (run_of(&world, task), first.store.clone());
            let request = store.commit_attempts().len() + 1;
            store.refuse_attempt_after(request, CommitError::Unavailable);
            turn(first.did(), RequestKind::ProviderCall);
            let late = store.take_refused_transaction().unwrap();
            assert_eq!(spent(&world), (0, vec![]), "the first hold is settled");

            world.at(START + later);
            store.lose_commit_reply_after(0);
            turn(first.did(), RequestKind::ProviderCall);
            answers(&mut first, 3);
            let hold = (356_000, START + later, Some((run, 0)));
            assert_eq!(spent(&world), (228_000, vec![hold]));
            assert_eq!(world.rig.worker_store().commit(late), Ok(()));

            world.at(START + later + 60_000);
            let _next = started(&world, &policy, &[]);
            assert_eq!(spent(&world), (sum, vec![]), "{later} ms later");
            assert_eq!(entries(&world, task, TraceLabel::Fault).len(), faults);
            assert_eq!(sent(&world).len(), 1, "one call is sent, and paid once");
        }
    }

    #[test]
    fn a_task_moved_behind_a_left_hold_gets_no_second_call_at_its_position() {
        let name = "a_task_moved_behind_a_left_hold_gets_no_second_call_at_its_position";
        let policy = provider_policy(&mut Stream::new(tod_seed(), name));
        let world = World::new();
        world.set_cap(ROOMY);
        let task = world.task("moved");
        let mut first = started(&world, &policy, &[vec![b'a'; 21], vec![b'b'; 474]]);
        refuse_two_commits(&mut first, 2, 0);
        let other = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let mut scope = world.rig.scope_record(other, None, &[world.rig.scope]);
        scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
        world.rig.put(Record::Scope(scope));
        let (mut moved, _) = world.rig.task(task);
        moved.scope = other;
        world.rig.put(Record::Task(moved));
        let left = spent(&world);
        let refused = turn(first.did(), RequestKind::ProviderCall).refused;
        assert_eq!(refused, Some(KernelError::Unavailable));
        assert_eq!(spent(&world), left);
        assert_eq!(sent(&world), [] as [Vec<u8>; 0]);
    }

    #[test]
    fn a_host_s_call_passes_over_each_position_that_its_run_s_holds_and_entries_take() {
        use tod_core::verbs::ModelOutcome;
        let name = "a_host_s_call_passes_over_each_position_that_its_run_s_holds_and_entries_take";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let body = drawn_bytes(&mut draws, 1, 400);
        let world = World::new();
        world.set_cap(ROOMY);
        let task = world.task("held positions");
        let (kernel, _, _) = world.second();
        let lease = kernel.claim(task).unwrap();
        let [run, other] = [(); 2].map(|()| RunId::mint(world.rig.at(), world.rig.draw()).unwrap());
        kernel.begin_run(&lease, run, &[]).unwrap();
        let (scope, at) = (world.rig.scope, world.rig.at());
        let mut row = Spend::new(scope, CompartmentId::of(scope), at);
        let mut first = vec![Some((other, 2)), None, Some((run, 1)), Some((run, 0))];
        first.push(Some((run, 5)));
        for (calls, taken) in [(first, [2, 2]), (vec![Some((run, 3))], [2, 4])] {
            row.holds.extend(calls.into_iter().map(|call| Hold {
                call,
                ..Hold::new(world.rig.correlation(), Cost::from_billionths(7), at)
            }));
            world.rig.put(Record::Spend(row));
            let limit = Cost::from_billionths(u64::MAX);
            let answer = kernel.provider_call(&lease, run, &policy, &body, limit);
            let answered = matches!(answer, Ok(ModelOutcome::Answered { .. }));
            assert!(answered, "{answer:?}");
            recorded(&world, task, run, &taken.map(|at| (at, price(&body))));
            row = world.spend().expect("a spend row");
        }
        past_the_lease(&world, task);
        let _next = started(&world, &policy, &[]);
        let beside = [Some((other, 2)), None].map(|call| (7, START, call));
        let paid = (2 * price(&body), beside.to_vec());
        assert_eq!(spent(&world), paid, "the two calls alone");
    }

    #[test]
    fn a_returning_call_settles_its_own_hold_where_a_second_hold_shares_its_id() {
        use tod_core::ports::record_store::Expect;
        use tod_core::records::Hold;
        let name = "a_returning_call_settles_its_own_hold_where_a_second_hold_shares_its_id";
        let mut draws = Stream::new(tod_seed(), name);
        for commit in [2, 3] {
            let policy = provider_policy(&mut draws);
            let bodies = [drawn_bytes(&mut draws, 1, 400)];
            let small = draws.between(1, 900);
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + small);
            world.task("shared id");
            let mut first = started(&world, &policy, &bodies);
            let store = world.rig.worker_store();
            let key = Key::Spend(world.rig.scope);
            before_commit_number(&first, commit, move || {
                let held = store.get(&key).unwrap().expect("a spend row");
                let expect = Expect::Version(held.version());
                let Record::Spend(mut row) = held.into_record() else {
                    unreachable!()
                };
                let (id, at) = (row.holds[0].correlation, row.holds[0].reserved_at);
                row.holds
                    .push(Hold::new(id, Cost::from_billionths(small), at));
                let put = Transaction::new().put(Record::Spend(row), expect);
                assert_eq!(store.commit(put), Ok(()));
            });
            assert_eq!(turn(first.did(), RequestKind::ProviderCall).refused, None);
            assert_eq!(first.store.ran().before_commit, commit);
            let stands = vec![(small, START, None)];
            assert_eq!(spent(&world), (price(&bodies[0]), stands), "{commit}");
        }
    }

    #[test]
    fn a_returning_call_behind_a_second_hold_of_its_id_settles_nothing() {
        use tod_core::ports::record_store::Expect;
        use tod_core::records::Hold;
        use tod_core::verbs::ModelOutcome;
        let name = "a_returning_call_behind_a_second_hold_of_its_id_settles_nothing";
        let mut draws = Stream::new(tod_seed(), name);
        for commit in [2, 3] {
            let policy = provider_policy(&mut draws);
            let body = drawn_bytes(&mut draws, 1, 400);
            let small = draws.between(1, 900);
            let world = World::new();
            world.set_cap(quote(&body) + small);
            let store = Hooked::over(world.rig.worker_store());
            let kernel = kernel_on(&world.rig, store.clone());
            let lease = kernel.claim(world.task("shared id")).unwrap();
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            kernel.begin_run(&lease, run, &[]).unwrap();
            let (peer, key) = (world.rig.worker_store(), Key::Spend(world.rig.scope));
            before_nth_commit(&store, commit, move || {
                let held = peer.get(&key).unwrap().expect("a spend row");
                let expect = Expect::Version(held.version());
                let Record::Spend(mut row) = held.into_record() else {
                    unreachable!()
                };
                let (id, at) = (row.holds[0].correlation, row.holds[0].reserved_at);
                let ahead = Hold::new(id, Cost::from_billionths(small), at);
                row.holds.insert(0, ahead);
                let put = Transaction::new().put(Record::Spend(row), expect);
                assert_eq!(peer.commit(put), Ok(()));
            });
            let limit = Cost::from_billionths(u64::MAX);
            let answer = kernel.provider_call(&lease, run, &policy, &body, limit);
            let Ok(ModelOutcome::Answered { charge, .. }) = answer else {
                panic!("commit {commit}: {answer:?}")
            };
            assert_eq!(charge.billionths(), quote(&body), "commit {commit}");
            let own = (quote(&body), START, Some((run, 0)));
            let both = vec![(small, START, None), own];
            assert_eq!(spent(&world), (0, both), "commit {commit}");
            let output = entries(&world, lease.task, TraceLabel::Output).remove(0);
            assert_eq!(output.cost.billionths(), price(&body), "commit {commit}");
        }
    }

    #[test]
    fn a_live_hold_placed_again_under_a_judged_hold_s_id_stands() {
        let name = "a_live_hold_placed_again_under_a_judged_hold_s_id_stands";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let room = draws.between(1, 900);
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + room);
        let task = world.task("dead");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 4);
        let id = world.spend().expect("a spend row").holds[0].correlation;
        let run = run_of(&world, task);

        past_the_lease(&world, task);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let (peer, _, _) = world.second();
        let lease = peer.claim(world.task("live")).unwrap();
        let scope = world.rig.scope;
        let output = Key::TraceEntry(run_entry_id(run, TraceLabel::Output, 0));
        let nothing = Cost::from_billionths(0);
        second.store.after_get(output, move || {
            peer.settle_spend(scope, id, nothing).unwrap();
            let amount = Cost::from_billionths(room);
            peer.reserve_spend(&lease, id, amount).unwrap();
        });
        let now = world.expiry(task) - 30_000;
        assert_eq!(second.did(), PassKind::Started);
        assert_eq!(spent(&world), (0, vec![(room, now, None)]));
    }

    #[test]
    fn a_dead_hold_whose_id_a_second_hold_shares_stands_alone() {
        use tod_core::records::Hold;
        let name = "a_dead_hold_whose_id_a_second_hold_shares_stands_alone";
        let mut draws = Stream::new(tod_seed(), name);
        for (at, leg) in ["ahead", "behind"].into_iter().enumerate() {
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let task = world.task("shared id");
            let mut first = started(&world, &policy, &bodies[..1]);
            dies_in_its_call(&mut first, 3);
            past_the_lease(&world, task);
            let mut second = started(&world, &policy, &bodies[1..]);
            dies_in_its_call(&mut second, 4);

            let mut row = world.spend().expect("a spend row");
            let small = Cost::from_billionths(draws.between(1, 900));
            let twin = Hold::new(row.holds[0].correlation, small, row.holds[0].reserved_at);
            row.holds.insert(at, twin);
            world.rig.put(Record::Spend(row));
            let (_, planted) = spent(&world);
            assert_eq!((planted.len(), planted[at].2), (3, None), "{leg}");
            for start in ["the next start", "a repeated start"] {
                past_the_lease(&world, task);
                let _hand = started(&world, &policy, &[]);
                let now = world.expiry(task) - 30_000;
                assert!(now >= START + 60_000, "{leg}, {start}: past the bound");
                let standing = (price(&bodies[1]), planted[..2].to_vec());
                assert_eq!(spent(&world), standing, "{leg}, {start}");
            }
        }
    }

    #[test]
    fn a_hold_whose_checkpoint_id_holds_another_entry_stands_alone() {
        let name = "a_hold_whose_checkpoint_id_holds_another_entry_stands_alone";
        let mut draws = Stream::new(tod_seed(), name);
        for leg in ["another run", "another kind"] {
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let held = world.task("held");
            let mut first = started(&world, &policy, &bodies[..1]);
            dies_in_its_call(&mut first, 2);
            let starts = world.task("starts");
            let mut second = started(&world, &policy, &bodies[1..]);
            dies_in_its_call(&mut second, 4);
            let (_, holds) = spent(&world);
            assert_eq!(holds.len(), 2, "{leg}");

            world.at(START + 40_000);
            let (peer, _, _) = world.second();
            peer.claim(held).unwrap();
            let mut planted = entries(&world, held, TraceLabel::Checkpoint).remove(0);
            assert_eq!(planted.run, run_of(&world, held));
            planted.task = starts;
            match leg {
                "another run" => planted.run = run_of(&world, starts),
                _ => planted.kind = TraceLabel::Request.kind(),
            }
            world.rig.put(Record::TraceEntry(planted));
            let _third = started(&world, &policy, &[]);
            let standing = holds[..1].to_vec();
            assert_eq!(spent(&world), (price(&bodies[1]), standing), "{leg}");
        }
    }

    fn two_ended_calls(
        world: &World,
        policy: &ProviderPolicy,
        bodies: &[Vec<u8>; 2],
        kill: u64,
    ) -> [(TaskId, RunId); 2] {
        let calls = [("damaged", kill, &bodies[0]), ("whole", 4, &bodies[1])];
        let owners = calls.map(|(key, kill, body)| {
            let task = world.task(key);
            let mut hand = started(world, policy, std::slice::from_ref(body));
            dies_in_its_call(&mut hand, kill);
            world.rig.kernel.cancel_task(task).unwrap();
            (task, run_of(world, task))
        });
        world.at(START + 60_000);
        world.task("starts");
        owners
    }

    #[test]
    fn a_hold_whose_owner_task_has_no_row_stands_alone() {
        let name = "a_hold_whose_owner_task_has_no_row_stands_alone";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
        let [(owner, run), _] = two_ended_calls(&world, &policy, &bodies, 4);
        let mut hand = caller(&world, &policy, &[]);
        hand.store.answer_absent(Some(Key::Task(owner)));
        hand.start();
        let stands = (quote(&bodies[0]), START, Some((run, 0)));
        assert_eq!(spent(&world), (price(&bodies[1]), vec![stands]));
    }

    #[test]
    fn a_hold_whose_call_s_entry_names_another_task_run_or_kind_stands_alone() {
        let name = "a_hold_whose_call_s_entry_names_another_task_run_or_kind_stands_alone";
        let mut draws = Stream::new(tod_seed(), name);
        for label in [
            TraceLabel::Request,
            TraceLabel::Output,
            TraceLabel::Fault,
            TraceLabel::LateOutput,
        ] {
            for field in ["task", "run", "kind"] {
                let policy = provider_policy(&mut draws);
                let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
                let world = World::new();
                world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
                let [(owner, run), (task, other)] = two_ended_calls(&world, &policy, &bodies, 3);
                let mut planted = entries(&world, owner, TraceLabel::Request).remove(0);
                planted.id = run_entry_id(run, label, 0);
                planted.kind = label.kind();
                match field {
                    "task" => planted.task = task,
                    "run" => planted.run = other,
                    _ => planted.kind = TraceLabel::Input.kind(),
                }
                world.rig.put(Record::TraceEntry(planted));
                let _hand = started(&world, &policy, &[]);
                let stands = (quote(&bodies[0]), START, Some((run, 0)));
                let want = (price(&bodies[1]), vec![stands]);
                assert_eq!(spent(&world), want, "{label:?}, another {field}");
            }
        }
    }

    #[test]
    fn a_late_output_s_end_commit_has_eight_tries_of_its_own() {
        use tod_core::ports::record_store::Expect;

        const MOVES: u64 = 7;
        let name = "a_late_output_s_end_commit_has_eight_tries_of_its_own";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + MOVES);
        let task = world.task("late");
        let mut hand = started(&world, &policy, &bodies);
        let (peer, _, _) = world.second();
        let live = peer.claim(world.task("peer")).unwrap();
        let ids: Vec<_> = (0..MOVES).map(|_| world.rig.correlation()).collect();
        let ids = Mutex::new(ids);
        let step: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let id = locked(&ids).pop().expect("one id a move");
            let held = peer.reserve_spend(&live, id, Cost::from_billionths(1));
            assert_eq!(held, Ok(()), "the peer's hold lands");
        });
        for _ in 0..MOVES {
            let step = step.clone();
            hand.store.before_commit(move || step());
        }
        let mut input = entries(&world, task, TraceLabel::Checkpoint).remove(0);
        let next = run_entry_id(input.run, TraceLabel::Input, 1);
        (input.id, input.kind) = (next, TraceLabel::Input.kind());
        let store = world.rig.worker_store();
        before_commit_number(&hand, 3, move || {
            let put = Transaction::new().put(Record::TraceEntry(input), Expect::Absent);
            assert_eq!(store.commit(put), Ok(()), "the later input lands");
        });
        let tried = hand.store.commit_attempts().len();
        answers(&mut hand, 1);
        let mut attempts = vec![
            Ok(()),
            Ok(()),
            Err(CommitError::Conflict(Key::TraceEntry(next))),
        ];
        let met = Err(CommitError::Conflict(Key::Spend(world.rig.scope)));
        attempts.extend(vec![met; MOVES as usize]);
        attempts.extend([Ok(()), Ok(())]);
        assert_eq!(
            hand.store.commit_attempts()[tried..],
            attempts,
            "the hold, the request, the refused output, the late output's tries and the release guard"
        );
        assert_eq!(entries(&world, task, TraceLabel::Output), []);
        let late = entries(&world, task, TraceLabel::LateOutput);
        let costs: Vec<u64> = late.iter().map(|entry| entry.cost.billionths()).collect();
        assert_eq!(
            costs,
            [price(&bodies[0])],
            "one late output at the answer's cost"
        );
        let peers = vec![(1, START, None); MOVES as usize];
        assert_eq!(
            spent(&world),
            (price(&bodies[0]), peers),
            "the eighth try settles the call's hold at the late output's cost"
        );
    }

    #[test]
    fn a_read_back_end_commit_counts_its_hold_s_amount_under_an_open_wait() {
        let name = "a_read_back_end_commit_counts_its_hold_s_amount_under_an_open_wait";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let budget = quote(&bodies[0]) + quote(&bodies[1]) - 1;
        for lost in [true, false] {
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]));
            world.task("counted");
            let mut hand = world.hand(64, None, |store| store);
            let wait_budget = Cost::from_billionths(budget);
            hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
            let wait = wait_on(world.rig.correlation(), START + LONG);
            let mut steps = vec![Step::Ask(RunRequest::RegisterWait(wait))];
            let asks = |body: &Vec<u8>| Step::Ask(RunRequest::ProviderCall(body.clone()));
            steps.extend(bodies.iter().map(asks));
            hand.play(tod_seed(), move |_| Role::once(steps.clone()));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
            assert_eq!(hand.answered(1), RunReply::Wait(WaitState::Open));
            if lost {
                hand.store.lose_commit_reply_after(2);
            }
            let tried = hand.store.commit_attempts().len();
            answers(&mut hand, 2);
            let end = if lost {
                Err(CommitError::Unavailable)
            } else {
                Ok(())
            };
            assert_eq!(
                hand.store.commit_attempts()[tried..],
                [Ok(()), Ok(()), end, Ok(())],
                "lost {lost}: the hold, the request, the end commit and the release guard"
            );
            let paid = price(&bodies[0]);
            assert_eq!(
                spent(&world),
                (paid, vec![]),
                "lost {lost}: the end commit applied"
            );
            turn(hand.did(), RequestKind::ProviderCall);
            let (answer, model) = (hand.answered(3), world.rig.ports.model_access());
            if lost {
                let quiet = RunReply::Refused(RunRefusal::Quiet);
                assert_eq!(answer, quiet, "the first call counts its hold's amount");
                assert_eq!((model.forwards().len(), spent(&world)), (1, (paid, vec![])));
            } else {
                assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
                let both = paid + price(&bodies[1]);
                assert_eq!((model.forwards().len(), spent(&world)), (2, (both, vec![])));
            }
        }
    }

    #[test]
    fn a_refused_end_entry_whose_settle_finds_no_hold_counts_the_amount_under_an_open_wait() {
        use tod_core::ports::record_store::Expect;
        use tod_core::trace::TraceError;

        let name =
            "a_refused_end_entry_whose_settle_finds_no_hold_counts_the_amount_under_an_open_wait";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let budget = quote(&bodies[0]) + quote(&bodies[1]) - 1;
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]));
        let task = world.task("counted");
        let mut hand = world.hand(64, None, |store| store);
        let wait_budget = Cost::from_billionths(budget);
        hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
        let wait = wait_on(world.rig.correlation(), START + LONG);
        let mut steps = vec![Step::Ask(RunRequest::RegisterWait(wait))];
        let asks = |body: &Vec<u8>| Step::Ask(RunRequest::ProviderCall(body.clone()));
        steps.extend(bodies.iter().map(asks));
        hand.play(tod_seed(), move |_| Role::once(steps.clone()));
        hand.start();
        assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
        assert_eq!(hand.answered(1), RunReply::Wait(WaitState::Open));
        let mut taken = entries(&world, task, TraceLabel::Checkpoint).remove(0);
        let output = run_entry_id(taken.run, TraceLabel::Output, 0);
        (taken.id, taken.kind) = (output, TraceLabel::Output.kind());
        let (peer, _, _) = world.second();
        let (store, reader) = (world.rig.worker_store(), world.rig.worker_store());
        let (scope, paid) = (world.rig.scope, price(&bodies[0]));
        hand.store.before_commit(move || {
            let put = Transaction::new().put(Record::TraceEntry(taken), Expect::Absent);
            assert_eq!(store.commit(put), Ok(()), "the peer's entry lands");
        });
        before_commit_number(&hand, 3, move || {
            let held = reader
                .get(&Key::Spend(scope))
                .unwrap()
                .expect("a spend row");
            let Record::Spend(row) = held.into_record() else {
                unreachable!()
            };
            let charge = Cost::from_billionths(paid);
            let settled = peer.settle_spend(scope, row.holds[0].correlation, charge);
            assert_eq!(settled, Ok(()), "the peer settles the call's hold");
        });
        let tried = hand.store.commit_attempts().len();
        let refused = turn(hand.did(), RequestKind::ProviderCall).refused;
        let port = PortError::new(PortErrorKind::Refused, "");
        assert_eq!(
            refused,
            Some(KernelError::Trace(TraceError::Port(port))),
            "the entry alone meets the peer's entry at its id"
        );
        let met = [Key::Spend(scope), Key::TraceEntry(output)];
        let met = met.map(|key| Err(CommitError::Conflict(key)));
        assert_eq!(
            hand.store.commit_attempts()[tried..],
            [&[Ok(()), Ok(())], &met[..]].concat(),
            "the hold, the request, the end commit's try and the entry alone, and no settle with no hold"
        );
        assert_eq!(spent(&world), (paid, vec![]), "the peer's settle stands");
        turn(hand.did(), RequestKind::ProviderCall);
        let quiet = RunReply::Refused(RunRefusal::Quiet);
        assert_eq!(
            hand.answered(3),
            quiet,
            "the first call counts its hold's amount"
        );
        let forwards = world.rig.ports.model_access().forwards().len();
        assert_eq!((forwards, spent(&world)), (1, (paid, vec![])));
    }

    #[test]
    fn a_late_output_whose_end_commit_s_reply_is_lost_is_read_back() {
        use tod_core::ports::record_store::Expect;

        let name = "a_late_output_whose_end_commit_s_reply_is_lost_is_read_back";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]));
        let task = world.task("late");
        let mut hand = started(&world, &policy, &bodies);
        let mut input = entries(&world, task, TraceLabel::Checkpoint).remove(0);
        let next = run_entry_id(input.run, TraceLabel::Input, 1);
        (input.id, input.kind) = (next, TraceLabel::Input.kind());
        let store = world.rig.worker_store();
        before_commit_number(&hand, 3, move || {
            let put = Transaction::new().put(Record::TraceEntry(input), Expect::Absent);
            assert_eq!(store.commit(put), Ok(()), "the later input lands");
        });
        hand.store.lose_commit_reply_after(2);
        let tried = hand.store.commit_attempts().len();
        answers(&mut hand, 1);
        assert_eq!(
            hand.store.commit_attempts()[tried..],
            [
                Ok(()),
                Ok(()),
                Err(CommitError::Conflict(Key::TraceEntry(next))),
                Err(CommitError::Unavailable),
                Ok(()),
            ],
            "the hold, the request, the refused output, the late output's lost reply and the release guard"
        );
        assert_eq!(entries(&world, task, TraceLabel::Output), []);
        let late = entries(&world, task, TraceLabel::LateOutput);
        let costs: Vec<u64> = late.iter().map(|entry| entry.cost.billionths()).collect();
        assert_eq!(
            costs,
            [price(&bodies[0])],
            "one late output at the answer's cost"
        );
        assert_eq!(
            spent(&world),
            (price(&bodies[0]), vec![]),
            "the charge once and no hold"
        );
        let labels = world.rig.runs_traced(task, &[]).join(" ");
        assert_eq!(labels, "checkpoint input late-output request");
    }

    /// Each stored entry but those of kind `bind` and `checkpoint`, which a new task and a start add.
    fn of_calls(world: &World) -> Vec<TraceEntry> {
        let mut found = world.rig.trace_entries();
        found.retain(|entry| !["bind", "checkpoint"].contains(&entry.kind.as_str()));
        found
    }

    /// Two runs of `task` each leave a hold and a `request` entry with no end entry.
    fn two_unended(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>; 2], task: TaskId) {
        let mut first = started(world, policy, &bodies[..1]);
        dies_in_its_call(&mut first, 3);
        past_the_lease(world, task);
        let mut second = started(world, policy, &bodies[1..]);
        dies_in_its_call(&mut second, 3);
    }

    #[test]
    fn a_call_cut_by_a_kill_leaves_one_fault_entry_in_the_commit_that_settles_it_at_the_bound() {
        use tod_core::ports::record_store::Expect;
        let name = "a_call_cut_by_a_kill_leaves_one_fault_entry_in_the_commit_that_settles_it_at_the_bound";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let hold = quote(&bodies[0]);
        let world = World::new();
        world.set_cap(hold + draws.between(0, 1 << 20));
        let task = world.task("cut");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let request = entries(&world, task, TraceLabel::Request).remove(0);
        let standing = (0, vec![(hold, START, Some((request.run, 0)))]);
        assert_eq!(spent(&world), standing);

        world.at(START + 60_000);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let records = second.store.records();
        records.kill_after(records.commits() + 1);
        assert_eq!(second.did(), PassKind::Started);
        assert!(second.store.records().killed(), "a kill at the settle");
        assert_eq!(spent(&world), standing);
        assert_eq!(of_calls(&world), std::slice::from_ref(&request));

        past_the_lease(&world, task);
        let row = Key::Spend(world.rig.scope);
        let version = world.rig.row(&row).version();
        let mut third = caller(&world, &policy, &[]);
        let minted_at = world.rig.observer().now().unwrap();
        world.at(minted_at.as_millis() + 1);
        let created_at = world.rig.observer().now().unwrap();
        let commits = applied(&third);
        third.start();
        assert_eq!(spent(&world), (hold, vec![]));
        let faults = entries(&world, task, TraceLabel::Fault);
        let [entry] = &faults[..] else {
            panic!("one entry of the dead call: {faults:?}")
        };
        let word = ContentHash::of(b"unknown");
        let expected = TraceEntry {
            id: entry.id,
            kind: TraceLabel::Fault.kind(),
            payload_ref: PayloadRef::Stored(word),
            cost: Cost::from_billionths(hold),
            inputs: vec![Key::TraceEntry(request.id)],
            created_at,
            ..request.clone()
        };
        assert_eq!(*entry, expected);
        let of_the_call = run_entry_id(request.run, TraceLabel::Fault, 0);
        assert_ne!(entry.id, of_the_call, "the entry's id is its own");
        let minted = TraceId::mint(minted_at, 0).expect("an id").to_bytes();
        let own = entry.id.to_bytes();
        assert_eq!(own[..6], minted[..6], "minted from the worker's clock");
        let blobs = world.rig.ports.ports().blob_store;
        let stored = blobs.get(request.compartment, &word);
        assert_eq!(stored, Ok(Some(b"unknown".to_vec())));
        let settles = putting(&commits, &row);
        let [settle] = &settles[..] else {
            panic!("one commit of the spend row: {settles:?}")
        };
        let token = world.rig.task(task).0.fencing_token;
        assert_eq!(settle.guards(), [Guard::Fence(task, token)]);
        let puts = settle.puts().iter().map(|put| (put.key(), put.expect()));
        let own = (Key::TraceEntry(entry.id), Expect::Absent);
        assert_eq!(
            puts.collect::<Vec<_>>(),
            [(row, Expect::Version(version)), own]
        );

        past_the_lease(&world, task);
        let _fourth = started(&world, &policy, &[]);
        assert_eq!(spent(&world), (hold, vec![]));
        let after = of_calls(&world).len();
        assert_eq!(after, 2, "a later start writes no second entry");
    }

    /// `aged` stores `cause` in the one `label` entry of `task` and returns the row's key and the row.
    fn aged(world: &World, task: TaskId, label: TraceLabel, cause: &Cause) -> (Key, Versioned) {
        let mut entry = entries(world, task, label).remove(0);
        entry.cause = cause.clone();
        let key = Key::TraceEntry(entry.id);
        world.rig.put(Record::TraceEntry(entry));
        let row = world.rig.row(&key);
        (key, row)
    }

    #[test]
    fn a_dead_call_of_an_older_build_gains_a_traced_fault_and_keeps_its_request() {
        let name = "a_dead_call_of_an_older_build_gains_a_traced_fault_and_keeps_its_request";
        let mut draws = Stream::new(tod_seed(), name);
        let (none, legacy) = (Cause::Unrecorded, Cause::Legacy);
        for causes in [[&none, &none], [&none, &legacy], [&legacy, &legacy]] {
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]));
            let task = world.task("older");
            let mut first = started(&world, &policy, &bodies[..1]);
            dies_in_its_call(&mut first, 3);
            let (checkpoint, began) = aged(&world, task, TraceLabel::Checkpoint, causes[0]);
            let (request, asked) = aged(&world, task, TraceLabel::Request, causes[1]);

            world.at(START + 60_000);
            let mut second = started(&world, &policy, &bodies[1..]);
            answers(&mut second, 1);
            let stand = [&checkpoint, &request].map(|key| world.rig.row(key));
            assert_eq!(stand, [began, asked], "{causes:?}");
            let fault = entries(&world, task, TraceLabel::Fault).remove(0);
            assert_eq!(fault.inputs, std::slice::from_ref(&request), "{causes:?}");
            let both = world.rig.runs_traced(task, &[checkpoint, request]);
            let new = "checkpoint fault output request";
            assert_eq!(both.join(" "), new, "{causes:?}: both runs' new entries");
        }
    }

    #[test]
    fn the_entry_of_a_run_s_later_call_names_that_call_s_own_request() {
        let name = "the_entry_of_a_run_s_later_call_names_that_call_s_own_request";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]));
        let task = world.task("second cut");
        let mut first = started(&world, &policy, &bodies);
        answers(&mut first, 1);
        dies_in_its_call(&mut first, 3);
        let own = run_entry_id(run_of(&world, task), TraceLabel::Request, 1);
        world.at(START + 60_000);
        let _second = started(&world, &policy, &[]);
        let faults = entries(&world, task, TraceLabel::Fault);
        let inputs: Vec<_> = faults.into_iter().map(|one| one.inputs).collect();
        assert_eq!(inputs, [[Key::TraceEntry(own)]]);
    }

    #[test]
    fn a_call_that_ended_or_was_never_sent_gains_no_entry_at_a_start_behind_the_bound() {
        let name = "a_call_that_ended_or_was_never_sent_gains_no_entry_at_a_start_behind_the_bound";
        let mut draws = Stream::new(tod_seed(), name);
        let legs: [(&str, &[TraceLabel]); 4] = [
            ("answered", &[TraceLabel::Request, TraceLabel::Output]),
            ("never sent", &[]),
            ("ended", &[TraceLabel::Request, TraceLabel::Output]),
            ("cut by a stop", &[TraceLabel::Request, TraceLabel::Fault]),
        ];
        for (leg, labels) in legs {
            let policy = provider_policy(&mut draws);
            let bodies = [drawn_bytes(&mut draws, 1, 400)];
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
            let task = world.task(leg);
            let mut first = started(&world, &policy, &bodies);
            let charge = match leg {
                "answered" => {
                    answers(&mut first, 1);
                    price(&bodies[0])
                }
                "never sent" => {
                    dies_in_its_call(&mut first, 2);
                    0
                }
                "ended" => {
                    dies_in_its_call(&mut first, 4);
                    price(&bodies[0])
                }
                _ => {
                    let cut = ModelError::new(ModelFault::Unknown, "a stop");
                    world.rig.ports.model_access().fail_next(cut);
                    turn(first.did(), RequestKind::ProviderCall);
                    quote(&bodies[0])
                }
            };
            let left = of_calls(&world);
            let run = run_of(&world, task);
            let mut ids: Vec<_> = left.iter().map(|entry| entry.id).collect();
            let own = labels.iter().map(|&label| run_entry_id(run, label, 0));
            let mut own: Vec<_> = own.collect();
            ids.sort_unstable();
            own.sort_unstable();
            assert_eq!(ids, own, "{leg}: the entries of the call alone");
            let costs = left.iter().map(|entry| entry.cost.billionths());
            assert_eq!(costs.sum::<u64>(), charge, "{leg}");
            for fault in entries(&world, task, TraceLabel::Fault) {
                let word = PayloadRef::Stored(ContentHash::of(b"unknown"));
                assert_eq!(fault.payload_ref, word, "{leg}");
            }
            world.at(START + 60_000);
            let _second = started(&world, &policy, &[]);
            assert_eq!(spent(&world), (charge, vec![]), "{leg}");
            assert_eq!(of_calls(&world), left, "{leg}");
        }
    }

    #[test]
    fn a_settle_at_the_bound_that_fails_ends_the_pass_with_each_hold_and_no_entry() {
        let name = "a_settle_at_the_bound_that_fails_ends_the_pass_with_each_hold_and_no_entry";
        let mut draws = Stream::new(tod_seed(), name);
        let mut drawn = Vec::new();
        for leg in ["put", "clock", "fence"] {
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let task = world.task(leg);
            two_unended(&world, &policy, &bodies, task);
            let (standing, left) = (spent(&world), of_calls(&world));
            assert_eq!((standing.1.len(), left.len()), (2, 2), "{leg}");
            let (run, _) = standing.1[0].2.expect("the first dead call");

            world.at(world.expiry(task) + 30_000);
            let mut third = caller(&world, &policy, &[]);
            let store = third.store.clone();
            if leg == "put" {
                *locked(&third.puts.fail_put) = Some(b"unknown");
            }
            assert_eq!(third.did(), PassKind::Claimed);
            if leg == "clock" {
                let last = run_entry_id(run, TraceLabel::LateOutput, 0);
                let clock = third.store.clone();
                store.after_get(Key::TraceEntry(last), move || {
                    clock.fail_next_clock(PortErrorKind::Unavailable);
                });
            } else if leg == "fence" {
                before_commit_number(&third, 2, later_claim(&world, task));
            }
            let tried = store.commit_attempts().len();
            let counter = locked(&world.draws).clone().expect("the third worker's");
            let ahead = counter.drawn();
            assert_eq!(third.did(), PassKind::Started, "{leg}");
            drawn.push(counter.drawn() - ahead);
            assert_eq!(store.ran().clock_faults, usize::from(leg == "clock"));
            let settles = store.commit_attempts()[tried + 1..].to_vec();
            let refused = Err(CommitError::Fenced(task));
            let want = if leg == "fence" {
                vec![refused]
            } else {
                vec![]
            };
            assert_eq!(settles, want, "{leg}: the commits behind the checkpoint's");
            assert_eq!(spent(&world), standing, "{leg}");
            assert_eq!(of_calls(&world), left, "{leg}");

            past_the_lease(&world, task);
            let _fourth = started(&world, &policy, &[]);
            let both = quote(&bodies[0]) + quote(&bodies[1]);
            assert_eq!(spent(&world), (both, vec![]), "{leg}");
            let faults = entries(&world, task, TraceLabel::Fault);
            let mut named: Vec<_> = faults.iter().flat_map(|entry| &entry.inputs).collect();
            named.sort_unstable();
            let mut requests: Vec<_> = left.iter().map(|one| Key::TraceEntry(one.id)).collect();
            requests.sort_unstable();
            assert_eq!(named, requests.iter().collect::<Vec<_>>(), "{leg}");
        }
        let minted = drawn[0] + 1;
        assert_eq!(drawn[1..], [minted; 2], "a refused put draws no id");
    }

    #[test]
    fn a_settle_at_the_bound_whose_reply_was_lost_ends_the_pass_and_is_made_once() {
        let name = "a_settle_at_the_bound_whose_reply_was_lost_ends_the_pass_and_is_made_once";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let costs = bodies.each_ref().map(|body| quote(body));
        let world = World::new();
        world.set_cap(costs[0] + costs[1] + draws.between(0, 1 << 20));
        let task = world.task("lost reply");
        two_unended(&world, &policy, &bodies, task);
        let (_, holds) = spent(&world);
        assert_eq!(holds.len(), 2, "{holds:?}");
        let paid = |at: usize| {
            let (run, position) = holds[at].2.expect("a dead call");
            let request = run_entry_id(run, TraceLabel::Request, position);
            (vec![Key::TraceEntry(request)], costs[at])
        };
        let faults = || {
            let found = entries(&world, task, TraceLabel::Fault).into_iter();
            let found = found.map(|one| (one.inputs, one.cost.billionths()));
            let mut found: Vec<_> = found.collect();
            found.sort_unstable();
            found
        };

        world.at(world.expiry(task) + 30_000);
        let mut third = caller(&world, &policy, &[]);
        assert_eq!(third.did(), PassKind::Claimed);
        let tried = third.store.commit_attempts().len();
        third.store.lose_commit_reply_after(1);
        assert_eq!(third.did(), PassKind::Started);
        let lost = Err(CommitError::Unavailable);
        assert_eq!(third.store.commit_attempts()[tried..], [Ok(()), lost]);
        assert_eq!(spent(&world), (costs[0], vec![holds[1]]));
        assert_eq!(faults(), [paid(0)], "the first settle applied whole");

        past_the_lease(&world, task);
        let _fourth = started(&world, &policy, &[]);
        assert_eq!(spent(&world), (costs[0] + costs[1], vec![]));
        let mut both = [paid(0), paid(1)];
        both.sort_unstable();
        assert_eq!(faults(), both, "one entry for each request");
    }

    #[test]
    fn a_settle_at_the_bound_whose_hold_is_gone_at_the_plan_writes_no_entry() {
        let name = "a_settle_at_the_bound_whose_hold_is_gone_at_the_plan_writes_no_entry";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
        let task = world.task("gone");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        world.at(START + 60_000);
        let id = world.spend().expect("a spend row").holds[0].correlation;
        let charge = draws.between(1, 900);
        let scope = world.rig.scope;
        let (peer, _, _) = world.second();
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        before_commit_number(&second, 2, move || {
            let charge = Cost::from_billionths(charge);
            peer.settle_spend(scope, id, charge).unwrap();
        });
        assert_eq!(second.did(), PassKind::Started);
        let met = Err(CommitError::Conflict(Key::Spend(scope)));
        assert!(second.store.commit_attempts().ends_with(&[Ok(()), met]));
        assert_eq!(spent(&world), (charge, vec![]), "the peer's charge");
        assert_eq!(entries(&world, task, TraceLabel::Fault), []);
    }

    #[test]
    fn a_settle_at_the_bound_replaces_no_record_that_stands_at_its_entry_s_id() {
        use tod_core::ports::entropy::Entropy;
        use tod_core::records::TraceId;

        struct Same(u128);

        impl Entropy for Same {
            fn next_u128(&self) -> u128 {
                self.0
            }
        }

        let name = "a_settle_at_the_bound_replaces_no_record_that_stands_at_its_entry_s_id";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]));
        let task = world.task("one id");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let standing = spent(&world);
        assert_eq!(standing.1.len(), 1);
        let (at, draw) = (Timestamp::from_millis(START + 60_000), world.rig.draw());
        let mut taken = entries(&world, task, TraceLabel::Request).remove(0);
        taken.id = TraceId::mint(at, draw).unwrap();
        let stands = Record::TraceEntry(taken);
        world.rig.put(stands.clone());
        world.at(at.as_millis());
        let mut second = caller(&world, &policy, &[]);
        let own = world.rig.ports.worker();
        own.clock().set(at);
        let mut ports = own.ports();
        ports.record_store = second.store.clone();
        ports.entropy = Arc::new(Same(draw));
        let limits = RunLimits::new(64, LONG, PageLimit::new(16).unwrap());
        let sources = vec![world.rig.source.clone()];
        second.worker = Worker::new(ports, second.runner.clone(), sources, limits).unwrap();
        second.start();
        let met = Err(CommitError::Conflict(stands.key()));
        assert!(second.store.commit_attempts().contains(&met));
        assert_eq!(world.rig.row(&stands.key()).into_record(), stands);
        assert_eq!(spent(&world), standing);
    }

    #[test]
    fn the_entry_of_a_dead_call_names_its_own_task_and_run_where_another_task_s_start_settles_it() {
        let name = "the_entry_of_a_dead_call_names_its_own_task_and_run_where_another_task_s_start_settles_it";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
        let cut = world.task("cut");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let run = run_of(&world, cut);
        world.rig.kernel.cancel_task(cut).unwrap();
        world.at(START + 60_000);
        let starts = world.task("starts");
        let _second = started(&world, &policy, &[]);
        assert_eq!(spent(&world), (quote(&bodies[0]), vec![]));
        let faults = entries(&world, cut, TraceLabel::Fault);
        let seen: Vec<_> = faults.iter().map(|one| (one.run, one.cost)).collect();
        assert_eq!(seen, [(run, Cost::from_billionths(quote(&bodies[0])))]);
        let own = world.rig.runs_traced(cut, &[]);
        assert_eq!(own, ["checkpoint", "fault", "request"]);
        assert_eq!(entries(&world, starts, TraceLabel::Fault), []);
    }

    /// The fault of a request with no cause cites the first entry of the request's task where another task's start
    /// settles the call.
    #[test]
    fn the_fault_of_an_older_request_cites_its_own_task_where_another_task_s_start_settles_it() {
        let name = "the_fault_of_an_older_request_cites_its_own_task_where_another_task_s_start_settles_it";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]));
        let cut = world.task("cut");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let labels = [TraceLabel::Checkpoint, TraceLabel::Request];
        let old = labels.map(|label| aged(&world, cut, label, &Cause::Unrecorded));
        world.rig.kernel.cancel_task(cut).unwrap();
        world.at(START + 60_000);
        world.task("starts");
        let _second = started(&world, &policy, &[]);
        let old = old.map(|(key, row)| {
            assert_eq!(world.rig.row(&key), row);
            key
        });
        assert_eq!(world.rig.runs_traced(cut, &old), ["fault"]);
    }

    #[test]
    fn a_dead_call_whose_request_is_placed_elsewhere_is_charged_with_no_entry() {
        let name = "a_dead_call_whose_request_is_placed_elsewhere_is_charged_with_no_entry";
        let mut draws = Stream::new(tod_seed(), name);
        let legs = [
            ("a request of another scope", [false, true, false]),
            ("a request of another compartment", [false, false, true]),
            ("a task and a request of another scope", [true, true, false]),
            ("a task of another scope", [true, false, false]),
        ];
        for (leg, [task_moves, scope_moves, compartment_moves]) in legs {
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let costs = bodies.each_ref().map(|body| quote(body));
            let world = World::new();
            let rig = &world.rig;
            world.set_cap(costs[0] + costs[1] + draws.between(0, 1 << 20));
            let [mut damaged, whole] = [0, 1].map(|at| {
                let task = world.task(["damaged", "whole"][at]);
                let mut hand = started(&world, &policy, &bodies[at..=at]);
                dies_in_its_call(&mut hand, 3);
                rig.kernel.cancel_task(task).unwrap();
                entries(&world, task, TraceLabel::Request).remove(0)
            });
            let holds = [(costs[0], damaged.run), (costs[1], whole.run)];
            let holds = holds.map(|(cost, run)| (cost, START, Some((run, 0))));
            assert_eq!(spent(&world), (0, holds.to_vec()), "{leg}");

            let other = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(other, Some(rig.scope), &[rig.scope]);
            scope.compartment = damaged.compartment;
            rig.put(Record::Scope(scope));
            if task_moves {
                let (mut owner, _) = rig.task(damaged.task);
                (owner.scope, owner.state) = (other, TaskState::Done);
                rig.put(Record::Task(owner));
            }
            if scope_moves {
                damaged.scope = other;
            }
            if compartment_moves {
                damaged.compartment = CompartmentId::of(other);
            }
            rig.put(Record::TraceEntry(damaged));
            let left = of_calls(&world);

            world.at(START + 60_000);
            world.task("starts");
            let hand = started(&world, &policy, &[]);
            assert_eq!(spent(&world), (costs[0] + costs[1], vec![]), "{leg}");
            let mut gained = of_calls(&world);
            gained.retain(|entry| !left.contains(entry));
            let gained = gained.into_iter();
            let gained = gained.map(|one| (one.scope, one.cost.billionths(), one.inputs));
            let own = (rig.scope, costs[1], vec![Key::TraceEntry(whole.id)]);
            assert_eq!(gained.collect::<Vec<_>>(), [own], "{leg}");
            let mut words = locked(&hand.puts.puts).clone();
            words.retain(|put| put == b"unknown");
            assert_eq!(words.len(), 1, "{leg}: the word of the whole call alone");
            let blobs = rig.ports.ports().blob_store;
            let word = blobs.get(CompartmentId::of(other), &ContentHash::of(b"unknown"));
            assert_eq!(word, Ok(None), "{leg}");
        }
    }

    #[test]
    fn a_settle_at_the_bound_whose_row_moved_is_planned_again_with_one_entry() {
        let name = "a_settle_at_the_bound_whose_row_moved_is_planned_again_with_one_entry";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let amount = draws.between(1, 1 << 20);
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + amount);
        let task = world.task("moved");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        world.at(START + 60_000);
        let (peer, _, _) = world.second();
        let beside = peer.claim(world.task("beside")).unwrap();
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let id = world.rig.correlation();
        before_commit_number(&second, 2, move || {
            let amount = Cost::from_billionths(amount);
            peer.reserve_spend(&beside, id, amount).unwrap();
        });
        assert_eq!(second.did(), PassKind::Started);
        let met = Err(CommitError::Conflict(Key::Spend(world.rig.scope)));
        assert!(second.store.commit_attempts().ends_with(&[met, Ok(())]));
        let peers = vec![(amount, START + 60_000, None)];
        assert_eq!(spent(&world), (quote(&bodies[0]), peers));
        assert_eq!(entries(&world, task, TraceLabel::Fault).len(), 1);
    }

    #[test]
    fn a_hold_that_a_peer_settles_behind_its_judgment_gains_no_entry() {
        let name = "a_hold_that_a_peer_settles_behind_its_judgment_gains_no_entry";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [drawn_bytes(&mut draws, 1, 400)];
        let world = World::new();
        world.set_cap(quote(&bodies[0]));
        let task = world.task("settled by a peer");
        let mut first = started(&world, &policy, &bodies);
        dies_in_its_call(&mut first, 3);
        let id = world.spend().expect("a spend row").holds[0].correlation;
        let last = run_entry_id(run_of(&world, task), TraceLabel::LateOutput, 0);
        world.at(START + 60_000);
        let mut second = caller(&world, &policy, &[]);
        assert_eq!(second.did(), PassKind::Claimed);
        let (peer, _, _) = world.second();
        let (scope, paid) = (world.rig.scope, price(&bodies[0]));
        second.store.after_get(Key::TraceEntry(last), move || {
            let charge = Cost::from_billionths(paid);
            peer.settle_spend(scope, id, charge).unwrap();
        });
        assert_eq!(second.did(), PassKind::Started);
        assert_eq!(spent(&world), (paid, vec![]));
        assert_eq!(entries(&world, task, TraceLabel::Fault), []);
    }

    #[test]
    fn two_dead_holds_of_one_position_each_gain_an_entry_that_names_the_one_request() {
        let name = "two_dead_holds_of_one_position_each_gain_an_entry_that_names_the_one_request";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(quote(&bodies[0]) + quote(&bodies[1]));
        let task = world.task("one position");
        let mut first = started(&world, &policy, &bodies);
        first.store.lose_commit_reply_after(0);
        let refused = turn(first.did(), RequestKind::ProviderCall).refused;
        assert_eq!(refused, Some(KernelError::Unavailable));
        // The stored row is an earlier build's: both calls took one position.
        share_a_position(&world, || dies_in_its_call(&mut first, 3));
        let requests = entries(&world, task, TraceLabel::Request);
        assert_eq!(requests.len(), 1, "{requests:?}");
        world.at(START + 60_000);
        let _second = started(&world, &policy, &[]);
        let costs = bodies.each_ref().map(|body| quote(body));
        assert_eq!(spent(&world), (costs[0] + costs[1], vec![]));
        let mut faults = entries(&world, task, TraceLabel::Fault);
        faults.sort_by_key(|entry| entry.cost.billionths() != costs[0]);
        let seen = faults
            .into_iter()
            .map(|one| (one.cost.billionths(), one.inputs));
        let named = vec![Key::TraceEntry(requests[0].id)];
        let want = costs.map(|cost| (cost, named.clone()));
        assert_eq!(seen.collect::<Vec<_>>(), want);
    }

    #[test]
    fn the_costs_of_a_scope_s_entries_sum_to_its_settled_spend() {
        let name = "the_costs_of_a_scope_s_entries_sum_to_its_settled_spend";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = provider_policy(&mut draws);
        let bodies = [(); 3].map(|()| drawn_bytes(&mut draws, 1, 400));
        let world = World::new();
        world.set_cap(bodies.iter().map(|body| quote(body)).sum());
        world.task("three ends");
        let mut first = started(&world, &policy, &bodies);
        answers(&mut first, 1);
        let cut = ModelError::new(ModelFault::Unknown, "a stop");
        world.rig.ports.model_access().fail_next(cut);
        assert_eq!(turn(first.did(), RequestKind::ProviderCall).refused, None);
        dies_in_its_call(&mut first, 3);
        world.at(START + 60_000);
        let _second = started(&world, &policy, &[]);
        let settled = price(&bodies[0]) + quote(&bodies[1]) + quote(&bodies[2]);
        assert_eq!(spent(&world), (settled, vec![]));
        let entries = world.rig.trace_entries();
        let own = entries.iter().filter(|one| one.scope == world.rig.scope);
        assert_eq!(own.map(|one| one.cost.billionths()).sum::<u64>(), settled);
    }
}

mod renewal_left_due {
    use super::*;
    use tod_core::verbs::{EffectRequest, ProviderPolicy};
    use tod_kernel::TAKE_IN_MS;

    const DUE: u64 = START + LEASE_TERM_MS / 3;

    macro_rules! kinds {
        (held: $($held:ident),+; relayed: $($relayed:ident),+ $(,)?) => {
            const HELD: &[RequestKind] = &[$(RequestKind::$held),+];
            const RELAYED: &[RequestKind] = &[$(RequestKind::$relayed),+];
            const _: fn(&RunRequest) = |request| match request {
                $(RunRequest::$held { .. })|+ | $(RunRequest::$relayed { .. })|+ => {}
            };
        };
    }
    kinds! {
        held: ProviderCall, ModelCall;
        relayed: WakeContext, Read, RequestEffect, RegisterWait, RunTool, AskPerson, JobRead, RowKeys, CommitStep,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Left {
        Refused,
        Conflicted,
        Lost,
    }

    fn at_due(kind: RequestKind, served: bool, turns: u32) -> (World, TaskId, Hand) {
        let mut draws = Stream::new(tod_seed(), "renewal_left_due");
        let policy = policy(&mut draws);
        let body = drawn_bytes(&mut draws, 1, 400);
        let world = World::new();
        world.set_cap(ROOMY);
        let task = world.task("renewing");
        let mut hand = world.hand(turns, Some(&policy), |store| store);
        if (kind == RequestKind::ProviderCall) == served {
            let policy = ProviderPolicy::new(policy.model, policy.instructions, 64);
            hand.worker = hand.worker.with_provider(policy, Cost::from_billionths(0));
        }
        let call = match kind {
            RequestKind::ProviderCall => RunRequest::ProviderCall(body),
            RequestKind::ModelCall => RunRequest::ModelCall(body),
            other => panic!("no held call of the kind {other:?}"),
        };
        let steps = [RunRequest::WakeContext, call].map(Step::Ask).to_vec();
        hand.play(tod_seed(), move |_| Role::once(steps.clone()));
        hand.start();
        world.at(DUE - 1);
        assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
        world.at(DUE);
        (world, task, hand)
    }

    fn refuse_renewal(hand: &Hand) {
        let made = hand.store.commit_attempts().len();
        hand.store
            .refuse_attempt_after(made, CommitError::Unavailable);
    }

    /// `leave_due` configures the next renewal and returns its expected commit results and post-renewal lease expiry.
    fn leave_due(
        world: &World,
        task: TaskId,
        hand: &Hand,
        left: Left,
    ) -> (Vec<Result<(), CommitError>>, u64) {
        let granted = world.expiry(task);
        match left {
            Left::Refused => {
                refuse_renewal(hand);
                (vec![Err(CommitError::Unavailable)], granted)
            }
            Left::Conflicted => {
                for _ in 0..8 {
                    let row = Record::Task(world.rig.task(task).0);
                    hand.store.before_commit(peer_put(&world.rig, row));
                }
                let conflict = Err(CommitError::Conflict(Key::Task(task)));
                (vec![conflict; 8], granted)
            }
            Left::Lost => {
                hand.store.lose_commit_reply_after(0);
                (vec![Err(CommitError::Unavailable)], DUE + LEASE_TERM_MS)
            }
        }
    }

    #[track_caller]
    fn renewing(hand: &mut Hand, refusals: &[Result<(), CommitError>]) -> PassKind {
        let made = hand.store.commit_attempts().len();
        let pass = hand.worker.pass();
        assert!(pass.renewed, "the renewal is due");
        let tried = &hand.store.commit_attempts()[made..];
        assert_eq!(tried, refusals, "the renewal's attempts alone");
        pass.did
    }

    fn calls(world: &World) -> usize {
        let stand_in = world.rig.ports.model_access();
        stand_in.calls().len() + stand_in.forwards().len()
    }

    #[test]
    fn a_call_waits_for_a_pass_whose_renewal_stands() {
        let unavailable = [Err(CommitError::Unavailable)];
        let legs = [
            (Left::Refused, true),
            (Left::Conflicted, true),
            (Left::Lost, true),
            (Left::Refused, false),
        ];
        let legs = legs.into_iter();
        for (kind, (left, served)) in legs.flat_map(|leg| HELD.iter().map(move |kind| (*kind, leg)))
        {
            let leg = format!("{kind:?}, {left:?}, served: {served}");
            let (world, task, mut hand) = at_due(kind, served, 64);
            let (attempts, expiry) = leave_due(&world, task, &hand, left);
            assert_eq!(renewing(&mut hand, &attempts), PassKind::Quiet, "{leg}");
            assert_eq!(world.expiry(task), expiry, "{leg}");
            assert_eq!(hand.log().last(), Some(&RunEvent::Asked(2)), "{leg}");
            assert_eq!(calls(&world), 0, "{leg}");

            let next = DUE + TAKE_IN_MS - 1;
            world.at(next);
            let observer = world.rig.worker_store();
            let due_again = Timestamp::from_millis(next + LEASE_TERM_MS / 3);
            before_commit_number(&hand, 2, move || observer.set(due_again));
            let pass = hand.worker.pass();
            assert!(pass.renewed, "{leg}");
            assert_eq!(turn(pass.did, kind).refused, None, "{leg}");
            assert_eq!(world.expiry(task), next + LEASE_TERM_MS, "{leg}");
            let cursor = world.rig.row(&Key::SourceCursor(world.rig.source.clone()));
            let taken = matches!(cursor.record(), Record::SourceCursor(cursor)
                if cursor.checked_at == Some(Timestamp::from_millis(next)));
            assert!(taken, "the pass that renews takes in: {leg}");
            let invalid = hand.answered(2) == RunReply::Refused(RunRefusal::Invalid);
            assert_eq!((invalid, calls(&world)), (!served, served.into()), "{leg}");
        }

        let (world, _, mut hand) = at_due(RequestKind::ProviderCall, true, 1);
        refuse_renewal(&hand);
        let did = renewing(&mut hand, &unavailable);
        assert_eq!(did, PassKind::Ended(EndCause::TurnCap));
        assert_eq!(calls(&world), 0);

        let (world, _, mut hand) = at_due(RequestKind::ProviderCall, true, 64);
        for at in (DUE..START + LONG).step_by(5_000) {
            world.at(at);
            refuse_renewal(&hand);
            assert_eq!(renewing(&mut hand, &unavailable), PassKind::Quiet, "{at}");
        }
        world.at(START + LONG);
        assert_eq!(hand.did(), PassKind::Ended(EndCause::Deadline));
        assert_eq!((calls(&world), hand.reply(2)), (0, None));
    }

    #[test]
    fn every_other_request_is_relayed_in_the_pass_of_a_refused_renewal() {
        let name = "every_other_request_is_relayed_in_the_pass_of_a_refused_renewal";
        let mut draws = Stream::new(tod_seed(), name);
        for left in [Left::Refused, Left::Lost] {
            let world = World::new();
            let task = world.task("renewing");
            let (wait, job) = (world.rig.correlation(), world.rig.correlation());
            let mut request = |kind| match kind {
                RequestKind::WakeContext => RunRequest::WakeContext,
                RequestKind::Read => RunRequest::Read(Key::Task(task)),
                RequestKind::RequestEffect => {
                    let effect = EffectKind::new("report").unwrap();
                    let effect = EffectRequest::new(effect, tracker(), b"body".to_vec());
                    RunRequest::RequestEffect(effect)
                }
                RequestKind::RegisterWait => RunRequest::RegisterWait(wait_on(wait, START + LONG)),
                RequestKind::RunTool => RunRequest::RunTool(tool_input(&mut draws)),
                RequestKind::AskPerson => {
                    let question = Statement::new("which build?").unwrap();
                    RunRequest::AskPerson(Question::new(question))
                }
                RequestKind::JobRead => {
                    let (from, max) = (0, 1);
                    RunRequest::JobRead { job, from, max }
                }
                RequestKind::RowKeys => RunRequest::RowKeys { after: None },
                RequestKind::CommitStep => {
                    let step = Committed::new(vec![], vec![], vec![], StepEnd::Continue);
                    RunRequest::CommitStep(step)
                }
                RequestKind::ProviderCall | RequestKind::ModelCall => panic!("{kind:?} is held"),
            };
            let steps: Vec<_> = RELAYED
                .iter()
                .map(|kind| Step::Ask(request(*kind)))
                .collect();
            let mut hand = world.plain(64);
            hand.play(tod_seed(), move |_| Role::once(steps.clone()));
            hand.start();
            world.at(DUE);
            for &kind in RELAYED {
                let leg = format!("{kind:?}, {left:?}");
                let (attempts, expiry) = leave_due(&world, task, &hand, left);
                let made = hand.store.commit_attempts().len();
                let pass = hand.worker.pass();
                assert!(pass.renewed, "{leg}");
                turn(pass.did, kind);
                let refusal = &hand.store.commit_attempts()[made];
                assert_eq!(*refusal, attempts[0], "{leg}");
                assert_eq!(world.expiry(task), expiry, "{leg}");
            }
        }
    }

    const UNAVAILABLE: [Result<(), CommitError>; 1] = [Err(CommitError::Unavailable)];

    fn started(hand: &mut Hand, asked: Vec<RunRequest>) {
        hand.play(tod_seed(), move |_| {
            Role::once(asked.iter().cloned().map(Step::Ask).collect())
        });
        hand.start();
        turn(hand.did(), RequestKind::WakeContext);
    }

    #[test]
    fn an_ended_run_ends_in_the_pass_of_a_refused_renewal() {
        let world = World::new();
        world.task("renewing");
        let mut hand = world.plain(64);
        started(&mut hand, vec![RunRequest::WakeContext]);
        world.at(DUE);
        refuse_renewal(&hand);
        let did = renewing(&mut hand, &UNAVAILABLE);
        assert_eq!(did, PassKind::Ended(EndCause::PeerGone));
    }

    #[test]
    fn a_held_call_ends_at_the_deadline_while_the_store_refuses() {
        let (world, _, mut hand) = at_due(RequestKind::ProviderCall, true, 64);
        world.at(START + LONG - 1);
        refuse_renewal(&hand);
        assert_eq!(renewing(&mut hand, &UNAVAILABLE), PassKind::Quiet);
        world.at(START + LONG);
        refuse_renewal(&hand);
        let pass = hand.worker.pass();
        assert_eq!(pass.did, PassKind::Ended(EndCause::Deadline));
        assert!(!pass.renewed, "the deadline is judged ahead of the renewal");
        assert_eq!((calls(&world), hand.stops()), (0, 1));
    }

    #[test]
    fn a_held_call_stores_no_body_and_is_the_run_s_first_request() {
        let (world, _, mut hand) = at_due(RequestKind::ProviderCall, true, 64);
        let puts = hand.puts();
        refuse_renewal(&hand);
        assert_eq!(renewing(&mut hand, &UNAVAILABLE), PassKind::Quiet);
        assert_eq!(hand.puts(), puts, "the held pass stores no body");
        assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
        let rows = world.rig.observer().scan(RecordKind::TraceEntry).unwrap();
        let requests = rows.into_iter().filter_map(|row| match row.into_record() {
            Record::TraceEntry(entry) if entry.kind == TraceLabel::Request.kind() => Some(entry),
            _ => None,
        });
        let requests: Vec<_> = requests.map(|entry| (entry.id, entry.run)).collect();
        let [(id, run)] = requests[..] else {
            panic!("one `request` entry stands: {requests:?}");
        };
        assert_eq!(id, run_entry_id(run, TraceLabel::Request, 0));
    }

    #[test]
    fn a_held_call_leaves_the_run_s_wait_rule_as_it_stood() {
        let name = "a_held_call_leaves_the_run_s_wait_rule_as_it_stood";
        let mut draws = Stream::new(tod_seed(), name);
        let policy = policy(&mut draws);
        let world = World::new();
        world.set_cap(ROOMY);
        world.task("renewing");
        let mut hand = world.plain(64);
        let policy = ProviderPolicy::new(policy.model, policy.instructions, 64);
        hand.worker = hand.worker.with_provider(policy, Cost::from_billionths(0));
        let effect = EffectKind::new("report").unwrap();
        let effect = EffectRequest::new(effect, tracker(), b"body".to_vec());
        let asked = vec![
            RunRequest::WakeContext,
            RunRequest::RegisterWait(wait_on(world.rig.correlation(), START + LONG)),
            RunRequest::ProviderCall(drawn_bytes(&mut draws, 1, 400)),
            RunRequest::RequestEffect(effect),
        ];
        started(&mut hand, asked);
        turn(hand.did(), RequestKind::RegisterWait);
        world.at(DUE);
        refuse_renewal(&hand);
        assert_eq!(renewing(&mut hand, &UNAVAILABLE), PassKind::Quiet);
        turn(hand.did(), RequestKind::ProviderCall);
        let quiet = RunReply::Refused(RunRefusal::Quiet);
        assert_eq!(hand.answered(3), quiet, "no budget under an open wait");
        assert_eq!(calls(&world), 0);
        turn(hand.did(), RequestKind::RequestEffect);
        let effect = hand.answered(4);
        assert!(matches!(effect, RunReply::Effect(..)), "{effect:?}");
    }
}

mod acceptance {
    mod p5 {
        use super::super::*;
        use tod_core::records::TraceEntry;
        use tod_core::verbs::ProviderPolicy;

        fn planned<const N: usize>(draws: &mut Stream, outputs: [u32; N]) -> [ModelPolicy; N] {
            outputs.map(|max_output| {
                let mut planned = policy(draws);
                planned.max_output = max_output;
                planned
            })
        }

        fn model_hand(world: &World, seed: u64, policy: &ModelPolicy) -> (Hand, TaskId) {
            world.set_cap(ROOMY);
            let task = world.task("model-authority");
            let mut hand = world.hand(64, Some(policy), |store| store);
            hand.play(seed, |_| {
                Role::once(vec![Step::Ask(RunRequest::ModelCall(b"turn".to_vec()))])
            });
            hand.start();
            (hand, task)
        }

        fn provider_policy(draws: &mut Stream) -> ProviderPolicy {
            let base = policy(draws);
            ProviderPolicy::new(base.model, base.instructions, 64)
        }

        fn provider_hand(world: &World, policy: &ProviderPolicy, runs: Vec<Vec<Step>>) -> Hand {
            world.set_cap(ROOMY);
            let mut hand = world.hand(64, None, |store| store);
            let wait_budget = Cost::from_billionths(0);
            hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
            hand.play(tod_seed(), move |run| Role::once(runs[run].clone()));
            hand
        }

        fn handoff(world: &World, task: TaskId) -> impl FnOnce() + Send + 'static {
            let (second, _, _) = world.second();
            let observer = world.rig.worker_store();
            let next = Timestamp::from_millis(world.expiry(task) + 1);
            move || {
                observer.set(next);
                second.claim(task).unwrap();
            }
        }

        #[test]
        fn model_authority_takeover_before_send() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_takeover_before_send");
            let policies = planned(&mut draws, [16; 3]);
            for (stage, label) in [None, Some(TraceLabel::Input), Some(TraceLabel::Request)]
                .into_iter()
                .enumerate()
            {
                let mut world = World::new();
                let returned = world.keep_answers();
                let (mut hand, task) = model_hand(&world, seed, &policies[stage]);
                let mut replace = Some(handoff(&world, task));
                hand.store.record_commits(move |tx| {
                    if tx.puts().iter().any(|put| match put.record() {
                        Record::Spend(row) => label.is_none() && !row.holds.is_empty(),
                        Record::TraceEntry(entry) => {
                            label.is_some_and(|label| entry.kind == label.kind())
                        }
                        _ => false,
                    }) {
                        replace.take().unwrap()();
                    }
                });
                assert_eq!(
                    hand.did(),
                    PassKind::Ended(EndCause::LeaseLost),
                    "stage {stage}"
                );
                let sent = usize::from(stage >= 2);
                assert_eq!(
                    world.rig.ports.model_access().calls().len(),
                    sent,
                    "stage {stage}: the request entry's commit admits the one send"
                );
                assert_eq!(hand.reply(1), None);
                assert_eq!(
                    payloads(&world, task, TraceLabel::Input).len(),
                    usize::from(stage >= 1)
                );
                assert_eq!(
                    payloads(&world, task, TraceLabel::Request).len(),
                    usize::from(stage >= 2)
                );
                let answers: Vec<ModelAnswer> = locked(&returned.answers)
                    .iter()
                    .map(|answer| answer.clone().unwrap())
                    .collect();
                let outputs: Vec<_> = answers.iter().map(|answer| answer.output.clone()).collect();
                assert_eq!(outputs.len(), sent);
                assert_eq!(
                    payloads(&world, task, TraceLabel::Output),
                    outputs,
                    "stage {stage}: a sent call's output stands once"
                );
                let cost: u64 = answers.iter().map(|answer| answer.cost.billionths()).sum();
                let spend = world.spend().unwrap();
                assert!(spend.holds.is_empty());
                assert_eq!(spend.settled.billionths(), cost);
            }
        }

        #[test]
        fn model_authority_changes_during_call() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_changes_during_call");
            let policies = planned(&mut draws, [16; 2]);
            for (takeover, policy) in [false, true].into_iter().zip(&policies) {
                let world = World::new();
                let (mut hand, task) = model_hand(&world, seed, policy);
                let change: Hook = if takeover {
                    Box::new(handoff(&world, task))
                } else {
                    let scope = world.rig.scope_record(world.rig.scope, None, &[]);
                    Box::new(peer_put(&world.rig, Record::Scope(scope)))
                };
                let once = Mutex::new(Some(change));
                world
                    .rig
                    .ports
                    .model_access()
                    .on_call(Box::new(move || locked(&once).take().unwrap()()));
                let did = hand.did();
                let calls = world.rig.ports.model_access().calls();
                let [sent] = calls.as_slice() else {
                    panic!("expected one admitted call")
                };
                let outputs = payloads(&world, task, TraceLabel::Output);
                let [out] = outputs.as_slice() else {
                    panic!("expected one durable answer")
                };
                let spend = world.spend().unwrap();
                assert!(spend.holds.is_empty());
                use tod_core::ports::model_access::InMemoryModelAccess as Model;
                assert_eq!(
                    spend.settled.billionths(),
                    sent.prompt.len() as u64 * Model::PRICE_IN
                        + out.len() as u64 * Model::PRICE_OUT
                );
                if takeover {
                    assert_eq!(did, PassKind::Ended(EndCause::LeaseLost));
                    assert_eq!(hand.reply(1), None);
                } else {
                    assert_eq!(
                        turn(did, RequestKind::ModelCall).refused,
                        Some(KernelError::Denied(DenialKind::Read))
                    );
                    assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
                }
            }
        }

        #[test]
        fn model_authority_budget_edit_preserves_reply_grant() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_budget_edit_preserves_reply_grant");
            let [policy] = planned(&mut draws, [16]);
            let mut world = World::new();
            let returned = world.keep_answers();
            let (mut hand, task) = model_hand(&world, seed, &policy);
            let mut scope = world
                .rig
                .scope_record(world.rig.scope, None, &[world.rig.scope]);
            scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY - 1));
            let edit = Mutex::new(Some(peer_put(&world.rig, Record::Scope(scope))));
            world
                .rig
                .ports
                .model_access()
                .on_call(Box::new(move || locked(&edit).take().unwrap()()));
            assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
            assert_eq!(
                hand.answered(1),
                RunReply::Model(payloads(&world, task, TraceLabel::Output).pop().unwrap())
            );
            assert_eq!(
                hand.answered(1),
                RunReply::Model(returned.one().output),
                "the reply carries the bytes the stand-in returned"
            );
        }

        fn one_call_stands(world: &World, task: TaskId, home: CompartmentId, answer: &ModelAnswer) {
            let calls = world.rig.ports.model_access().calls().len();
            assert_eq!(calls, 1, "one call was sent");
            assert_eq!(
                payloads(world, task, TraceLabel::Output),
                std::slice::from_ref(&answer.output),
                "the output stands once"
            );
            let rows = world.rig.observer().scan(RecordKind::TraceEntry).unwrap();
            let placed = rows.into_iter().filter_map(|row| match row.into_record() {
                Record::TraceEntry(entry) if entry.kind == TraceLabel::Output.kind() => {
                    Some((entry.task, entry.scope, entry.compartment))
                }
                _ => None,
            });
            let placed: Vec<_> = placed.collect();
            let rule = "the output stands in the placement that built the prompt";
            assert_eq!(placed, [(task, world.rig.scope, home)], "{rule}");
            let spend = world.spend().unwrap();
            assert!(spend.holds.is_empty(), "the hold is settled");
            assert_eq!(spend.settled, answer.cost, "once, at the answer's cost");
        }

        #[test]
        fn model_authority_placement_moved_during_call_withholds_the_answer() {
            let seed = tod_seed();
            let name = "model_authority_placement_moved_during_call_withholds_the_answer";
            let [policy] = planned(&mut Stream::new(seed, name), [16]);
            let mut world = World::new();
            let returned = world.keep_answers();
            let (mut hand, task) = model_hand(&world, seed, &policy);
            let rig = &world.rig;
            let before = rig.task(task).0;
            let elsewhere = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let apart = CompartmentId::of(elsewhere);
            rig.put(Record::Scope(rig.scope_record(
                elsewhere,
                None,
                &[elsewhere],
            )));
            let store = rig.worker_store();
            let moves = Mutex::new(Some(move || {
                let row = store
                    .get(&Key::Task(task))
                    .unwrap()
                    .expect("the task's row");
                let version = row.version();
                let Record::Task(mut moved) = row.into_record() else {
                    unreachable!("a task under a task key");
                };
                moved.scope = elsewhere;
                moved.compartment = apart;
                let expect = tod_core::ports::record_store::Expect::Version(version);
                let put = Transaction::new().put(Record::Task(moved), expect);
                assert_eq!(store.commit(put), Ok(()), "the move commits");
            }));
            rig.ports
                .model_access()
                .on_call(Box::new(move || locked(&moves).take().unwrap()()));
            let did = turn(hand.did(), RequestKind::ModelCall);
            let after = rig.task(task).0;
            assert_eq!(
                (after.scope, after.compartment),
                (elsewhere, apart),
                "the task moved inside the call"
            );
            let lease = |task: &Task| (task.fencing_token, task.lease_holder, task.state);
            assert_eq!(lease(&after), lease(&before), "under the same lease");
            assert_eq!(did.refused, Some(KernelError::OutcomeUnknown));
            let withheld = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(hand.answered(1), withheld, "no answer byte reaches the run");
            one_call_stands(&world, task, before.compartment, &returned.one());
        }

        #[test]
        fn model_authority_second_release_conflict_is_an_unknown_outcome() {
            let seed = tod_seed();
            let name = "model_authority_second_release_conflict_is_an_unknown_outcome";
            let [policy] = planned(&mut Stream::new(seed, name), [16]);
            let mut world = World::new();
            let returned = world.keep_answers();
            let (mut hand, task) = model_hand(&world, seed, &policy);
            let rig = &world.rig;
            let (id, before) = (rig.scope, rig.task(task).0);
            let edited = |cap: u64| {
                let mut scope = rig.scope_record(id, None, &[id]);
                scope.budget = Budget::capped_at(Cost::from_billionths(cap));
                peer_put(rig, Record::Scope(scope))
            };
            let edits = Mutex::new(Some((edited(ROOMY - 1), edited(ROOMY - 2))));
            let store = Arc::downgrade(&hand.store);
            rig.ports.model_access().on_call(Box::new(move || {
                let (first, second) = locked(&edits).take().unwrap();
                first();
                store.upgrade().unwrap().after_get(Key::Scope(id), second);
            }));
            let did = turn(hand.did(), RequestKind::ModelCall);
            assert_eq!(
                hand.store.ran().after_get,
                1,
                "the second edit landed behind the fresh snapshot's read of the scope"
            );
            assert_eq!(did.refused, Some(KernelError::OutcomeUnknown));
            let withheld = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(
                hand.answered(1),
                withheld,
                "the refusal names no free retry"
            );
            assert_eq!(rig.task(task).0, before, "the task stands under its lease");
            one_call_stands(&world, task, before.compartment, &returned.one());
        }

        #[test]
        fn model_authority_chain_grown_past_the_bound_inside_the_call_is_an_unknown_outcome() {
            use tod_core::ports::record_store::TRANSACTION_BOUND;

            let seed = tod_seed();
            let name =
                "model_authority_chain_grown_past_the_bound_inside_the_call_is_an_unknown_outcome";
            let policies = planned(&mut Stream::new(seed, name), [16; 2]);
            for (extra, policy) in [0, 1].into_iter().zip(&policies) {
                let mut world = World::new();
                let returned = world.keep_answers();
                let (mut hand, task) = model_hand(&world, seed, policy);
                let rig = &world.rig;
                let (id, before) = (rig.scope, rig.task(task).0);
                let (mut edits, mut parent) = (Vec::new(), None);
                for _ in 0..TRANSACTION_BOUND - 3 + extra {
                    let above = ScopeId::mint(rig.at(), rig.draw()).unwrap();
                    let row = rig.scope_record(above, parent, &[id]);
                    edits.push(peer_put(rig, Record::Scope(row)));
                    parent = Some(above);
                }
                let mut leaf = rig.scope_record(id, parent, &[id]);
                leaf.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
                edits.push(peer_put(rig, Record::Scope(leaf)));
                let edits = Mutex::new(Some(edits));
                rig.ports.model_access().on_call(Box::new(move || {
                    for edit in locked(&edits).take().unwrap() {
                        edit();
                    }
                }));
                let did = turn(hand.did(), RequestKind::ModelCall);
                let scopes = TRANSACTION_BOUND - 2 + extra;
                let answer = returned.one();
                let (refused, reply) = if extra == 0 {
                    (None, RunReply::Model(answer.output.clone()))
                } else {
                    let unknown = RunReply::Refused(RunRefusal::OutcomeUnknown);
                    (Some(KernelError::OutcomeUnknown), unknown)
                };
                assert_eq!(
                    did.refused, refused,
                    "a chain grown to {scopes} scopes inside the call, each reading the task's \
                     compartment: the release check of the lease, the task and {scopes} scopes"
                );
                assert_eq!(hand.answered(1), reply, "a chain of {scopes} scopes");
                assert_eq!(rig.task(task).0, before, "the task stands under its lease");
                one_call_stands(&world, task, before.compartment, &answer);
            }
        }

        #[test]
        fn model_conflict_behind_the_input_commit_is_an_unknown_outcome() {
            let seed = tod_seed();
            let name = "model_conflict_behind_the_input_commit_is_an_unknown_outcome";
            let policies = planned(&mut Stream::new(seed, name), [16; 4]);
            let legs = [(false, true), (false, false), (true, true), (true, false)];
            for ((waiting, behind), policy) in legs.into_iter().zip(&policies) {
                let world = World::new();
                world.set_cap(ROOMY);
                let task = world.task("conflict");
                let Hand {
                    worker,
                    store,
                    runner,
                    puts,
                } = world.hand(64, Some(policy), |store| store);
                let worker = worker.with_model(policy.clone(), Cost::from_billionths(ROOMY));
                let mut hand = Hand {
                    worker,
                    store,
                    runner,
                    puts,
                };
                let mut steps = vec![
                    Step::Ask(RunRequest::ModelCall(b"turn".to_vec())),
                    Step::Hang,
                ];
                if waiting {
                    let wait = script::wait_at(seed, 0, Timestamp::from_millis(START + LONG));
                    steps.insert(0, Step::Ask(RunRequest::RegisterWait(wait)));
                }
                let asked = Role::once(steps);
                hand.play(seed, move |_| asked.clone());
                hand.start();
                if waiting {
                    assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
                    assert_eq!(hand.answered(1), RunReply::Wait(WaitState::Open));
                }
                let rig = &world.rig;
                let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
                scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY - 1));
                let mut edit = Some(peer_put(rig, Record::Scope(scope)));
                let fired = Arc::new(AtomicBool::new(false));
                let flag = fired.clone();
                hand.store.record_commits(move |tx| {
                    let lands = tx.puts().iter().any(|put| match put.record() {
                        Record::TraceEntry(entry) => {
                            behind && entry.kind == TraceLabel::Input.kind()
                        }
                        Record::Spend(row) => !behind && !row.holds.is_empty(),
                        _ => false,
                    });
                    if lands && let Some(edit) = edit.take() {
                        edit();
                        flag.store(true, Ordering::SeqCst);
                    }
                });
                let did = turn(hand.did(), RequestKind::ModelCall);
                let leg = format!("under an open wait {waiting}, behind the input commit {behind}");
                assert!(
                    fired.load(Ordering::SeqCst),
                    "{leg}: the scope's row moved inside the call, its grant kept"
                );
                let (refused, reply) = if behind {
                    (KernelError::OutcomeUnknown, RunRefusal::OutcomeUnknown)
                } else {
                    (KernelError::Contended, RunRefusal::Busy)
                };
                assert_eq!(did.refused, Some(refused), "{leg}");
                assert_eq!(
                    hand.answered(1 + u64::from(waiting)),
                    RunReply::Refused(reply),
                    "{leg}: a conflict behind the run's stored input names no free retry"
                );
                assert_eq!(
                    world.rig.ports.model_access().calls().len(),
                    0,
                    "{leg}: nothing is sent"
                );
                assert_eq!(
                    payloads(&world, task, TraceLabel::Input).len(),
                    usize::from(behind),
                    "{leg}: the run's input stands once behind its commit, and ahead of it no input \
                     is stored"
                );
                assert_eq!(
                    payloads(&world, task, TraceLabel::Request).len(),
                    0,
                    "{leg}"
                );
                let spend = world.spend().unwrap();
                assert!(spend.holds.is_empty(), "{leg}: the call's hold is settled");
                assert_eq!(spend.settled.billionths(), 0, "{leg}: at zero");
            }
        }

        #[test]
        fn model_authority_revoked_at_final_observation() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_revoked_at_final_observation");
            let policies = planned(&mut draws, [16; 2]);
            for (outgoing, policy) in [true, false].into_iter().zip(&policies) {
                let world = World::new();
                let (mut hand, task) = model_hand(&world, seed, policy);
                let id = world.rig.scope;
                let scope = world.rig.scope_record(id, None, &[]);
                let mut revoke = Some(peer_put(&world.rig, Record::Scope(scope)));
                let sent_before = Arc::new(Mutex::new(None));
                let (seen, stand_in) =
                    (sent_before.clone(), world.rig.ports.model_access().clone());
                hand.store.record_commits(move |tx| {
                    if tx.puts().iter().any(|p| match p.record() {
                        Record::TraceEntry(entry) => {
                            outgoing && entry.kind == TraceLabel::Request.kind()
                        }
                        Record::Spend(row) => !outgoing && row.holds.is_empty(),
                        _ => false,
                    }) && let Some(edit) = revoke.take()
                    {
                        edit();
                        *locked(&seen) = Some(stand_in.calls().len());
                    }
                });
                let did = turn(hand.did(), RequestKind::ModelCall);
                assert_eq!(
                    *locked(&sent_before),
                    Some(usize::from(!outgoing)),
                    "outgoing {outgoing}: the grant left ahead of the send, or behind the settle"
                );
                let denied = KernelError::Denied(DenialKind::Read);
                assert_eq!(did.refused, Some(denied), "outgoing {outgoing}");
                assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
                assert_eq!(world.rig.ports.model_access().calls().len(), 1);
                assert_eq!(payloads(&world, task, TraceLabel::Output).len(), 1);
                assert!(world.spend().unwrap().holds.is_empty());
            }
        }

        #[test]
        fn model_authority_checks_whole_scope_chain() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_checks_whole_scope_chain");
            let policies = planned(&mut draws, [16; 2]);
            use tod_core::ports::record_store::TRANSACTION_BOUND;

            for (extra, policy) in [0, 1].into_iter().zip(&policies) {
                let world = World::new();
                let (mut hand, _) = model_hand(&world, seed, policy);
                let rig = &world.rig;
                let mut parent = None;
                for _ in 0..TRANSACTION_BOUND - 9 + extra {
                    let id = ScopeId::mint(rig.at(), rig.draw()).unwrap();
                    rig.put(Record::Scope(rig.scope_record(id, parent, &[rig.scope])));
                    parent = Some(id);
                }
                let mut leaf = rig.scope_record(rig.scope, parent, &[rig.scope]);
                leaf.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
                rig.put(Record::Scope(leaf));
                let result = turn(hand.did(), RequestKind::ModelCall);
                assert_eq!(
                    result.refused,
                    (extra == 1).then_some(KernelError::TooLarge)
                );
                assert_eq!(
                    rig.ports.model_access().calls().len(),
                    usize::from(extra == 0)
                );
            }
        }

        #[test]
        fn model_authority_follows_a_parent_scope_alone() {
            let seed = tod_seed();
            let name = "model_authority_follows_a_parent_scope_alone";
            let mut policy = policy(&mut Stream::new(seed, name));
            policy.max_output = 16;
            let mut world = World::new();
            let returned = world.keep_answers();
            let rig = &world.rig;
            let parent = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let granting = || Record::Scope(rig.scope_record(parent, None, &[rig.scope]));
            let revoked = || Record::Scope(rig.scope_record(parent, None, &[]));
            rig.put(granting());
            let mut leaf = rig.scope_record(rig.scope, Some(parent), &[rig.scope]);
            leaf.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
            rig.put(Record::Scope(leaf));
            let task = world.task("parented");
            let mut hand = world.hand(64, Some(&policy), |store| store);
            let mut steps = vec![Step::Ask(RunRequest::ModelCall(b"turn".to_vec())); 4];
            steps.push(Step::Hang);
            hand.play(seed, move |_| Role::once(steps.clone()));
            hand.start();
            let stand_in = rig.ports.model_access();
            let leaf = rig.row(&Key::Scope(rig.scope));
            let held = rig.task(task).0;
            let stands = |leg: &str| {
                assert_eq!(
                    rig.row(&Key::Scope(rig.scope)),
                    leaf,
                    "{leg}: the leaf's row"
                );
                assert_eq!(rig.task(task).0, held, "{leg}: the task under its lease");
            };
            let cost = |answers: &[ModelAnswer]| -> u64 {
                answers.iter().map(|answer| answer.cost.billionths()).sum()
            };
            let answers = || -> Vec<ModelAnswer> {
                let kept = locked(&returned.answers).clone();
                kept.into_iter().map(|answer| answer.unwrap()).collect()
            };

            rig.put(revoked());
            let before = snapshot(rig.observer());
            let (commits, puts) = (hand.commits(), hand.puts());
            let denied = turn(hand.did(), RequestKind::ModelCall);
            assert_eq!(denied.refused, Some(KernelError::Denied(DenialKind::Read)));
            assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
            assert_eq!(
                snapshot(rig.observer()),
                before,
                "a call under a revoked parent reserves nothing and writes no entry"
            );
            assert_eq!(world.spend(), None, "the denied call holds nothing");
            assert_eq!((hand.commits(), hand.puts()), (commits, puts));
            assert!(stand_in.calls().is_empty(), "the denied call sends nothing");
            stands("revoked before the call");

            rig.put(granting());
            assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
            let sent = answers();
            assert_eq!(
                sent.len(),
                1,
                "the restored parent sends the same run's call"
            );
            assert_eq!(hand.answered(2), RunReply::Model(sent[0].output.clone()));
            let settled = world.spend().unwrap().settled;
            assert_eq!(settled.billionths(), cost(&sent));

            let mut revoke = Some(peer_put(rig, revoked()));
            let sent_before = Arc::new(Mutex::new(None));
            let (seen, counted) = (sent_before.clone(), stand_in.clone());
            hand.store.record_commits(move |tx| {
                let request = tx.puts().iter().any(|put| {
                    matches!(put.record(), Record::TraceEntry(entry)
                        if entry.kind == TraceLabel::Request.kind())
                });
                if request && let Some(edit) = revoke.take() {
                    edit();
                    *locked(&seen) = Some(counted.calls().len());
                }
            });
            let requests = payloads(&world, task, TraceLabel::Request).len();
            let raced = turn(hand.did(), RequestKind::ModelCall);
            assert_eq!(
                *locked(&sent_before),
                Some(1),
                "the parent's grant left behind the request entry's commit, ahead of the raced call's send"
            );
            assert_eq!(
                payloads(&world, task, TraceLabel::Request).len(),
                requests + 1,
                "the raced call's request entry stands"
            );
            assert_eq!(raced.refused, Some(KernelError::Denied(DenialKind::Read)));
            assert_eq!(hand.answered(3), RunReply::Refused(RunRefusal::Denied));
            let sent = answers();
            assert_eq!(
                sent.len(),
                2,
                "the request entry's commit admits the one send"
            );
            let spend = world.spend().unwrap();
            assert!(spend.holds.is_empty(), "the raced call keeps no hold");
            assert_eq!(
                spend.settled.billionths(),
                cost(&sent),
                "the raced call is charged once, at its answer's cost"
            );
            stands("revoked behind the request entry's commit");

            rig.put(granting());
            hand.store.record_commits(|_| {});
            let inside = Mutex::new(Some(peer_put(rig, revoked())));
            stand_in.on_call(Box::new(move || {
                if let Some(edit) = locked(&inside).take() {
                    edit();
                }
            }));
            let late = turn(hand.did(), RequestKind::ModelCall);
            assert_eq!(late.refused, Some(KernelError::Denied(DenialKind::Read)));
            assert_eq!(hand.answered(4), RunReply::Refused(RunRefusal::Denied));
            let sent = answers();
            assert_eq!(
                sent.len(),
                3,
                "the call was admitted and sent before the parent left"
            );
            let mut outputs = payloads(&world, task, TraceLabel::Output);
            let mut stored: Vec<_> = sent.iter().map(|answer| answer.output.clone()).collect();
            outputs.sort_unstable();
            stored.sort_unstable();
            assert_eq!(outputs, stored, "the output of each denied reply is stored");
            let spend = world.spend().unwrap();
            assert!(
                spend.holds.is_empty(),
                "the hold of each denied reply is settled"
            );
            assert_eq!(
                spend.settled.billionths(),
                cost(&sent),
                "at the answer's cost"
            );
            stands("revoked inside the call");
        }

        struct FullAnswer(Arc<dyn ModelAccess>);

        impl ModelAccess for FullAnswer {
            fn submit(
                &self,
                id: CorrelationId,
                request: &[u8],
            ) -> Result<tod_core::ports::model_access::Submitted, PortError> {
                self.0.submit(id, request)
            }
            fn quote(&self, model: &ModelVersion, len: u64, max: u32) -> Cost {
                self.0.quote(model, len, max)
            }
            fn call(
                &self,
                id: CorrelationId,
                request: &ModelRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                let mut answer = self.0.call(id, request)?;
                answer.output.resize(request.max_output as usize, 42);
                answer.usage.output = u64::from(request.max_output);
                Ok(answer)
            }
            fn forward(
                &self,
                id: CorrelationId,
                request: &tod_core::ports::model_access::ProviderRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                let mut answer = self.0.forward(id, request)?;
                answer.output.resize(request.max_output as usize, 42);
                answer.usage.output = u64::from(request.max_output);
                Ok(answer)
            }
        }

        #[test]
        fn model_authority_reply_fits_encoded_frame() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "model_authority_reply_fits_encoded_frame");
            let lens = [0, 1].map(|extra| MAX_FRAME_BODY_LEN - 4 + extra);
            let policies = planned(&mut draws, lens.map(|len| len.try_into().unwrap()));
            for (extra, policy) in [0, 1].into_iter().zip(&policies) {
                let mut world = World::new();
                world.model = Arc::new(FullAnswer(world.model.clone()));
                let returned = world.keep_answers();
                let len = lens[extra];
                let (mut hand, task) = model_hand(&world, seed, policy);
                turn(hand.did(), RequestKind::ModelCall);
                let outputs = payloads(&world, task, TraceLabel::Output);
                assert_eq!(outputs[0].len(), len);
                let answer = returned.one();
                assert_eq!(
                    outputs[0], answer.output,
                    "the stored output holds the bytes the wrapper returned"
                );
                assert!(world.spend().unwrap().holds.is_empty());
                if extra == 0 {
                    assert!(
                        matches!(hand.answered(1), RunReply::Model(bytes) if bytes == outputs[0])
                    );
                    assert_eq!(
                        hand.answered(1),
                        RunReply::Model(answer.output),
                        "the reply carries the bytes the wrapper returned"
                    );
                } else {
                    assert!(matches!(
                        hand.answered(1),
                        RunReply::Refused(RunRefusal::Invalid)
                    ));
                }
            }
        }

        /// At the frame limit of `MAX_FRAME_BODY_LEN - 4` output bytes, the runner receives a refused answer as
        /// `Model` and the run ends as `ModelRefused`. One byte past the limit, the runner receives `Invalid`
        /// and the run ends as `AnswerFailed`. At both lengths the model receives one call, the trace preserves
        /// its whole output, the hold settles at the answer's cost, and the task stays `Running` under its lease.
        #[test]
        fn model_refused_answer_past_the_frame_ends_answer_failed() {
            let seed = tod_seed();
            let mut draws = Stream::new(
                seed,
                "model_refused_answer_past_the_frame_ends_answer_failed",
            );
            let lens = [0, 1].map(|extra| MAX_FRAME_BODY_LEN - 4 + extra);
            let policies = planned(&mut draws, lens.map(|len| len.try_into().unwrap()));
            for (extra, policy) in [0, 1].into_iter().zip(&policies) {
                let mut world = World::new();
                world.model = Arc::new(FullAnswer(world.model.clone()));
                let returned = world.keep_answers();
                let len = lens[extra];
                let (mut hand, task) = model_hand(&world, seed, policy);
                let stand_in = world.rig.ports.model_access();
                stand_in.shape_next(AnswerShape {
                    stop: Some(StopReason::Refused),
                    ..AnswerShape::default()
                });
                let lease = world.rig.task(task).0;
                let did = hand.did();
                let answer = returned.one();
                assert_eq!(answer.stop, StopReason::Refused, "the shaped answer");
                assert_eq!(answer.output.len(), len, "the wrapper's output length");
                let (ended, reply) = if extra == 0 {
                    let carried = RunReply::Model(answer.output.clone());
                    (EndCause::ModelRefused, carried)
                } else {
                    let invalid = RunReply::Refused(RunRefusal::Invalid);
                    (EndCause::AnswerFailed, invalid)
                };
                assert_eq!(
                    did,
                    PassKind::Ended(ended),
                    "the end of a run whose refused answer holds {len} bytes"
                );
                assert_eq!(
                    hand.reply(1),
                    Some(reply),
                    "the reply the runner accepted for a refused answer of {len} bytes"
                );
                let log = hand.log();
                let answered = log
                    .iter()
                    .position(|e| matches!(e, RunEvent::Answered(1, _)));
                let stopped = log.iter().position(|e| *e == RunEvent::Stopped);
                assert!(answered < stopped, "the reply precedes the stop");
                assert_eq!(hand.stops(), 1, "one stop");
                assert_eq!(stand_in.calls().len(), 1, "the refused call was sent once");
                let outputs = payloads(&world, task, TraceLabel::Output);
                assert_eq!(
                    outputs,
                    [answer.output],
                    "the stored output holds the bytes the wrapper returned, whole"
                );
                let spend = world.spend().unwrap();
                assert!(spend.holds.is_empty(), "the call's hold is settled");
                assert_eq!(spend.settled, answer.cost, "at the answer's cost");
                let stored = world.rig.task(task).0;
                assert_eq!(stored.state, TaskState::Running, "the task stays running");
                assert_eq!(stored.fencing_token, lease.fencing_token, "under its lease");
                assert_eq!(stored.lease_holder, lease.lease_holder, "under its holder");
            }
        }

        #[test]
        fn wake_context_whose_reply_passes_the_frame_bound_is_too_large() {
            let name = "wake_context_whose_reply_passes_the_frame_bound_is_too_large";
            let mut draws = Stream::new(tod_seed(), name);
            let under = usize::try_from(draws.between(1, 64)).unwrap();
            let effects = draws.between(1, 3);
            let world = World::new();
            let task = world.task("reply");
            let mut hand = world.plain(64);
            let context = Ask::Fixed(RunRequest::WakeContext);
            hand.play_with(reader(vec![context.clone(), context]));
            hand.start();
            let (row, _) = world.rig.task(task);
            let mut sum = stored_len(&Record::Task(row.clone()));
            for n in 0..effects {
                let operation = confirmed_operation(&world, &row, n);
                sum += stored_len(&operation);
                world.rig.put(operation);
            }
            let short = stored_len(&padded_wait(&world, &row, 0));
            for _ in 0..(MAX_FRAME_BODY_LEN - sum) / short - under {
                world.rig.put(padded_wait(&world, &row, 0));
            }
            let stored_sum = || {
                let kinds = [RecordKind::Task, RecordKind::Operation, RecordKind::Wait];
                let rows = kinds.map(|kind| world.rig.observer().scan(kind).unwrap());
                let own = |row: &&Versioned| match row.record() {
                    Record::Task(row) => row.id == task,
                    Record::Operation(row) => row.task == task,
                    Record::Wait(row) => row.task == task,
                    _ => false,
                };
                let rows = rows.iter().flatten().filter(own);
                rows.map(|row| stored_len(row.record())).sum::<usize>()
            };
            let below = MAX_FRAME_BODY_LEN - stored_sum();
            assert!(
                (under * short..(under + 1) * short).contains(&below),
                "the stored sum stands {under} waits under the bound: {below} bytes"
            );

            let mut arrived = Vec::new();
            let mut link_and_fit = |count: usize| {
                while arrived.len() < count {
                    let key = format!("pending-{}", arrived.len());
                    arrived.push(world.rig.take_in(arrival(&key)));
                }
                for (at, id) in arrived.iter().enumerate() {
                    let mut event = world.rig.event(*id);
                    event.task = (at < count).then_some(task);
                    world.rig.put(Record::Event(event));
                }
                let wake = world.rig.kernel.wake_context(task).unwrap();
                let bound = wake.pending_events.len();
                assert_eq!(bound, count + 1, "the goal event and {count} bound events");
                RunReply::WakeContext(wake).fits_one_frame()
            };
            assert!(
                link_and_fit(0),
                "the context with its goal event alone fits"
            );
            let ceiling = MAX_FRAME_BODY_LEN / 16 + 1;
            let mut high = 1;
            while link_and_fit(high) {
                assert!(
                    2 * high <= ceiling,
                    "the search stays within {ceiling} pending events, whose 16-byte ids alone pass one frame"
                );
                high *= 2;
            }
            let mut low = high / 2;
            while high - low > 1 {
                let mid = low + (high - low) / 2;
                if link_and_fit(mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            assert!(
                link_and_fit(low),
                "the store holds the greatest count that fits"
            );
            let verb = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(
                verb.pending_events.len(),
                low + 1,
                "the goal event and {low}"
            );
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            assert!(
                hand.answered(1) == RunReply::WakeContext(verb),
                "the longest context that the function admits is the verb's own"
            );

            assert!(
                !link_and_fit(low + 1),
                "one more pending event passes one frame"
            );
            assert_eq!(
                MAX_FRAME_BODY_LEN - stored_sum(),
                below,
                "the stored sum stands"
            );
            let before = snapshot(world.rig.observer());
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                over.refused, None,
                "the relay refuses behind the verb's answer"
            );
            let answered = hand.answered(2);
            assert!(
                !matches!(answered, RunReply::WakeContext(_)),
                "a reply one pending event past one frame is not replied"
            );
            assert_eq!(answered, RunReply::Refused(RunRefusal::TooLarge));
            assert_eq!(snapshot(world.rig.observer()), before, "the store is equal");
        }

        /// The relay sums the stored bodies of the context's task, operations and waits against the frame
        /// bound. The relay returns a too-large response when the wake context exceeds the frame bound.
        #[test]
        fn wake_context_over_the_frame_bound_is_too_large() {
            let mut draws =
                Stream::new(tod_seed(), "wake_context_over_the_frame_bound_is_too_large");
            let wide = usize::try_from(draws.between(0, 64)).unwrap();
            let effects = draws.between(1, 3);
            let world = World::new();
            let task = world.task("wide");
            let mut hand = world.plain(64);
            let context = Ask::Fixed(RunRequest::WakeContext);
            let read = Ask::Fixed(RunRequest::Read(Key::Task(task)));
            let asks = vec![
                context.clone(),
                context.clone(),
                context.clone(),
                context.clone(),
                context,
                read,
            ];
            hand.play_with(move |_| {
                Box::new(Reader {
                    asks: asks.clone(),
                    own: None,
                    at: 0,
                })
            });
            hand.start();
            let (row, _) = world.rig.task(task);
            let short = stored_len(&padded_wait(&world, &row, 0));
            assert_eq!(stored_len(&padded_wait(&world, &row, 7)), short + 7);
            let mut sum = stored_len(&Record::Task(row.clone()));
            for n in 0..effects {
                let kind = EffectKind::new(&format!("wide-{n}")).unwrap();
                let id = OperationId::derive(row.compartment, task, row.serves, &kind, &tracker());
                let hash = ContentHash::of(kind.as_str().as_bytes());
                let at = world.rig.at();
                let mut operation =
                    Operation::new(id, task, hash, tracker(), row.scope, row.compartment, at);
                operation.state = OperationState::Confirmed;
                let operation = Record::Operation(operation);
                sum += stored_len(&operation);
                world.rig.put(operation);
            }
            assert!(
                sum > stored_len(&Record::Task(row.clone())),
                "the stored operations count in the sum"
            );
            let room = MAX_FRAME_BODY_LEN - sum - wide * (short + 7);
            let (count, mut rest) = (room / short, room % short);
            assert!(rest <= 7 * count, "the padding fills the rest");
            let mut paddings = vec![7; wide];
            for _ in 0..count {
                paddings.push(rest.min(7));
                rest -= rest.min(7);
            }
            let mut last = None;
            for extra in &paddings {
                let wait = padded_wait(&world, &row, u32::try_from(*extra).unwrap());
                sum += stored_len(&wait);
                world.rig.put(wait.clone());
                last = Some((wait, *extra));
            }
            let count = paddings.len();
            assert_eq!(
                sum, MAX_FRAME_BODY_LEN,
                "the stored rows fill the frame bound"
            );
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(replied) = hand.answered(1) else {
                panic!("a context at the bound is replied: {:?}", hand.answered(1));
            };
            assert_eq!(
                replied.waits.len(),
                count,
                "every stored wait is in the context"
            );
            assert_eq!(
                replied.operations.len() as u64,
                effects,
                "every stored operation is in the context"
            );
            let apart = CompartmentId::of(ScopeId::mint(world.rig.at(), 77).unwrap());
            let Record::Operation(mut elsewhere) = confirmed_operation(&world, &row, effects)
            else {
                unreachable!("a confirmed operation is an operation");
            };
            elsewhere.compartment = apart;
            world.rig.put(Record::Operation(elsewhere));
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(
                hand.answered(2),
                hand.answered(1),
                "an operation of the task stored in another compartment behind the run's start takes \
                 no byte of a sum that fills the bound and is no row of the reply"
            );
            let Record::Wait(mut elsewhere) = padded_wait(&world, &row, 0) else {
                unreachable!("a padded wait is a wait");
            };
            elsewhere.compartment = apart;
            world.rig.put(Record::Wait(elsewhere));
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(
                hand.answered(3),
                hand.answered(1),
                "a wait of the task stored in another compartment takes no byte of that sum and is \
                 no row of the reply"
            );
            let Some((Record::Wait(mut longer), 0)) = last else {
                panic!("the last stored wait has the short form: {last:?}");
            };
            let short_form = Record::Wait(longer.clone());
            longer.deadline = Timestamp::from_millis(1 << 21);
            let longer = Record::Wait(longer);
            assert_eq!(stored_len(&longer), stored_len(&short_form) + 1);
            world.rig.put(longer);
            let large = RunReply::Refused(RunRefusal::TooLarge);
            let before = snapshot(world.rig.observer());
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                over.refused, None,
                "the relay refuses behind the verb's answer"
            );
            assert_eq!(hand.answered(4), large, "a context one byte past the bound");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            world.rig.put(padded_wait(&world, &row, 0));
            let before = snapshot(world.rig.observer());
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                over.refused, None,
                "the relay refuses behind the verb's answer"
            );
            assert_eq!(hand.answered(5), large, "a context past the bound");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            assert_eq!(turn(hand.did(), RequestKind::Read).refused, None);
            let served = hand.answered(6);
            assert!(
                matches!(served, RunReply::Record(Record::Task(_))),
                "{served:?}"
            );
        }

        /// Waits that the run registers bring its context past the frame bound. The next context request is
        /// refused too large, and the store hands the relay each row up to the first one over the bound and
        /// no row behind it. A context under the bound is the verb's own, read by the verb's pages.
        #[test]
        fn wake_context_grown_past_the_bound_reads_no_row_behind_the_first_over() {
            let seed = tod_seed();
            let name = "wake_context_grown_past_the_bound_reads_no_row_behind_the_first_over";
            let mut draws = Stream::new(seed, name);
            let effects = draws.between(1, 3);
            let grown = draws.between(3, 6);
            let world = World::new();
            let task = world.task("grown");
            let context = Ask::Fixed(RunRequest::WakeContext);
            let mut asks = vec![context.clone()];
            for place in 0..grown {
                let wait = script::wait_at(seed, place, Timestamp::from_millis(START + LONG));
                asks.push(Ask::Fixed(RunRequest::RegisterWait(wait)));
            }
            asks.extend([context.clone(), context.clone(), context.clone()]);
            let (mut hand, store) = paged_hand(&world, 64);
            hand.play_with(reader(asks));
            assert_eq!(hand.did(), PassKind::Claimed);
            let (row, _) = world.rig.task(task);
            let mut fixed = stored_len(&Record::Task(row.clone()));
            for n in 0..effects {
                let operation = confirmed_operation(&world, &row, n);
                fixed += stored_len(&operation);
                world.rig.put(operation);
            }
            let short = stored_len(&padded_wait(&world, &row, 0));
            let count = (MAX_FRAME_BODY_LEN - fixed) / short - 1;
            for _ in 0..count {
                world.rig.put(padded_wait(&world, &row, 0));
            }
            let sum = fixed + count * short;
            assert!(
                sum + short <= MAX_FRAME_BODY_LEN && sum + 2 * short > MAX_FRAME_BODY_LEN,
                "the wake's context leaves room for one short wait and for no second one"
            );
            assert_eq!(hand.did(), PassKind::Started);
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let whole = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(whole.operations.len() as u64, effects);
            assert_eq!(whole.waits.len(), count, "the fixture's short waits");
            assert_eq!(whole.pending_events.len(), 1, "the task's goal event");
            assert_eq!(
                hand.answered(1),
                RunReply::WakeContext(whole),
                "a context under the bound is the verb's own, row for row"
            );
            for seq in 2..=grown + 1 {
                assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
                assert_eq!(hand.answered(seq), RunReply::Wait(WaitState::Open));
            }
            assert_eq!(
                world.rig.task(task).0,
                row,
                "the task's row stands as the fixture read it"
            );
            let mut sum = fixed;
            let mut waits = world.waits_of(task);
            waits.sort_unstable_by_key(|wait| wait.correlation_id);
            assert_eq!(waits.len() as u64, count as u64 + grown);
            let mut handed = 0;
            for wait in &waits {
                handed += 1;
                sum += stored_len(&Record::Wait(wait.clone()));
                if sum > MAX_FRAME_BODY_LEN {
                    break;
                }
            }
            assert!(
                sum > MAX_FRAME_BODY_LEN,
                "the run's waits bring the rows past the bound"
            );
            assert!(
                handed > grown as usize + 1 && handed < waits.len(),
                "the first row over the bound stands behind the run's waits and before the last wait:                  {handed} of {}",
                waits.len()
            );
            store.pages();
            store.gets();
            let before = snapshot(world.rig.observer());
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                over.refused, None,
                "the relay refuses behind the read's answer"
            );
            let large = RunReply::Refused(RunRefusal::TooLarge);
            assert_eq!(hand.answered(grown + 2), large, "a context past the bound");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            let pages = store.pages();
            let gets = store.gets();
            assert!(
                gets.iter()
                    .all(|key| matches!(key, Key::Task(_) | Key::Scope(_))),
                "the refused read gets the task's row and its scope's alone: {gets:?}"
            );
            assert_eq!(
                handed_out(&pages, &IndexEntry::OperationTask(task)) as u64,
                effects,
                "every operation is handed out, each under the bound"
            );
            assert_eq!(
                handed_out(&pages, &IndexEntry::WaitTask(task)),
                handed,
                "the store hands out the waits up to the first row over the bound and none behind it"
            );
            let read: Vec<_> = pages.iter().map(|(entry, _, _)| entry.clone()).collect();
            assert!(
                read.iter().all(|entry| {
                    [IndexEntry::OperationTask(task), IndexEntry::WaitTask(task)].contains(entry)
                }),
                "the refused read leaves the task's pending event unread: {read:?}"
            );
            let scope = world.rig.scope;
            let same = world.rig.scope_record(scope, None, &[scope]);
            hand.store
                .before_read(peer_put(&world.rig, Record::Scope(same)));
            let moved = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                hand.store.ran().before_read,
                1,
                "the scope's put ran inside the read"
            );
            assert_eq!(
                moved.refused,
                Some(KernelError::Contended),
                "a context past the bound whose scope moved under the read is no answer on its size"
            );
            let busy = RunReply::Refused(RunRefusal::Busy);
            assert_eq!(hand.answered(grown + 3), busy);
            hand.store.repeat_pages();
            let repeated = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(hand.store.ran().repeated, 1, "one page came back again");
            assert_eq!(
                repeated.refused,
                Some(KernelError::Unavailable),
                "a page whose first key stands at or before the last key read ends the read"
            );
            let unknown = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(hand.answered(grown + 4), unknown);

            let world = World::new();
            let task = world.task("small");
            let (placed, _) = world.rig.task(task);
            let Record::Wait(mut apart) = padded_wait(&world, &placed, 0) else {
                unreachable!("a padded wait is a wait");
            };
            let outside = Key::Wait(apart.correlation_id);
            let read = Ask::Fixed(RunRequest::Read(outside.clone()));
            let asks = vec![
                context.clone(),
                context.clone(),
                read,
                context.clone(),
                context,
            ];
            let (mut hand, store) = paged_hand(&world, 64);
            hand.play_with(reader(asks));
            hand.start();
            let (row, _) = world.rig.task(task);
            for n in 0..effects {
                world.rig.put(confirmed_operation(&world, &row, n));
            }
            for _ in 0..grown {
                world.rig.put(padded_wait(&world, &row, 0));
            }
            store.pages();
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let whole = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(hand.answered(1), RunReply::WakeContext(whole));
            let full = PageLimit::MAX.get();
            let (effects, grown) = (effects as usize, grown as usize);
            let verb = vec![
                (IndexEntry::OperationTask(task), full, effects),
                (IndexEntry::WaitTask(task), full, grown),
                (IndexEntry::PendingEventTask(task), full, 1),
            ];
            assert_eq!(
                store.pages(),
                verb,
                "a small context is read by one full-limit page for each part, as the verb reads it"
            );
            let home = apart.compartment;
            apart.compartment = CompartmentId::of(ScopeId::mint(world.rig.at(), 77).unwrap());
            world.rig.put(Record::Wait(apart.clone()));
            let whole = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(
                whole.waits.len(),
                grown + 1,
                "the verb's context holds the wait apart, for begin_run to refuse"
            );
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(
                hand.answered(2),
                hand.answered(1),
                "behind the run's start a wait of the task stored in another compartment is no row \
                 of the run's context: the reply is the one the store gave before it held the wait"
            );
            assert_eq!(
                turn(hand.did(), RequestKind::Read).refused,
                Some(KernelError::Denied(DenialKind::Read)),
                "the read gate denies the wait apart"
            );
            assert_eq!(hand.answered(3), RunReply::Refused(RunRefusal::Denied));
            let scope = world.rig.scope;
            let same = world.rig.scope_record(scope, None, &[scope]);
            hand.store
                .before_read(peer_put(&world.rig, Record::Scope(same)));
            let moved = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                hand.store.ran().before_read,
                1,
                "the scope's put ran inside the read"
            );
            assert_eq!(
                moved.refused,
                Some(KernelError::Contended),
                "a context that leaves the wait apart out, read beside a scope that moved under the \
                 read, is contended"
            );
            assert_eq!(hand.answered(4), RunReply::Refused(RunRefusal::Busy));
            for event in hand.log() {
                assert!(
                    !matches!(&event, RunEvent::Answered(_, reply) if holds(reply, &outside)),
                    "no reply holds the wait apart: {event:?}"
                );
            }
            apart.compartment = home;
            world.rig.put(Record::Wait(apart));
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let whole = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(whole.waits.len(), grown + 1);
            assert_eq!(
                hand.answered(5),
                RunReply::WakeContext(whole),
                "the wait stored in the task's compartment again is a row of the run's context"
            );
        }

        /// The task's operations alone pass the frame bound. The test expects `TooLarge` and operation pages
        /// that end at the first row over the bound.
        #[test]
        fn wake_context_past_the_bound_in_its_operations_reads_no_row_behind_the_first_over() {
            let seed = tod_seed();
            let name =
                "wake_context_past_the_bound_in_its_operations_reads_no_row_behind_the_first_over";
            let mut draws = Stream::new(seed, name);
            let behind = draws.between(130, 260);
            let most = MAX_FRAME_BODY_LEN / 600 + usize::try_from(behind).unwrap() + 2;
            let receipts: Vec<usize> = (0..most)
                .map(|_| usize::try_from(draws.between(600, Receipt::MAX_LEN as u64)).unwrap())
                .collect();
            let world = World::new();
            let task = world.task("wide-operations");
            let context = Ask::Fixed(RunRequest::WakeContext);
            let (mut hand, store) = paged_hand(&world, 64);
            hand.play_with(reader(vec![context.clone(), context]));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let small = hand.answered(1);
            assert!(matches!(small, RunReply::WakeContext(_)), "{small:?}");
            let (row, _) = world.rig.task(task);
            let bound = MAX_FRAME_BODY_LEN - stored_len(&Record::Task(row.clone()));
            let mut rows = Vec::new();
            let (mut sum, mut rest, mut n) = (0, behind, 0);
            while rest > 0 {
                let Record::Operation(mut operation) = confirmed_operation(&world, &row, n) else {
                    unreachable!("a confirmed operation is an operation");
                };
                let len = receipts[usize::try_from(n).unwrap()];
                operation.receipt = Some(Receipt::new(&"r".repeat(len)).unwrap());
                let operation = Record::Operation(operation);
                let len = stored_len(&operation);
                rows.push((operation.key(), len));
                world.rig.put(operation);
                if sum > bound {
                    rest -= 1;
                }
                sum += len;
                n += 1;
            }
            for _ in 0..3 {
                world.rig.put(padded_wait(&world, &row, 0));
            }
            rows.sort_unstable();
            let (mut room, mut handed) = (bound, 0);
            for (_, len) in &rows {
                handed += 1;
                if *len > room {
                    break;
                }
                room -= len;
            }
            assert!(
                handed + 64 < rows.len(),
                "more than a full page of operations stands behind the first one over the bound: \
                 {handed} of {}",
                rows.len()
            );
            store.pages();
            store.gets();
            let before = snapshot(world.rig.observer());
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(
                over.refused, None,
                "the relay refuses behind the read's answer"
            );
            let large = RunReply::Refused(RunRefusal::TooLarge);
            assert_eq!(hand.answered(2), large, "a context past the bound");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            let pages = store.pages();
            let operations = IndexEntry::OperationTask(task);
            assert_eq!(
                handed_out(&pages, &operations),
                handed,
                "the store hands out the operations up to the first row over the bound and none \
                 behind it"
            );
            let read: Vec<_> = pages.iter().map(|(entry, _, _)| entry.clone()).collect();
            assert!(
                read.iter().all(|entry| *entry == operations),
                "the refused read leaves the task's waits and its pending event unread: {read:?}"
            );
            let gets = store.gets();
            assert!(
                gets.iter()
                    .all(|key| matches!(key, Key::Task(_) | Key::Scope(_))),
                "the refused read gets the task's row and its scope's alone: {gets:?}"
            );
            assert!(
                gets.contains(&Key::Task(task)),
                "the wrapper saw the read's own gets: {gets:?}"
            );
        }

        /// A peer whose context was refused too large pages the keys of its task's rows and reads each row.
        /// The pages together list each key of the rows a wake context holds once, in the order of the
        /// context's parts and in key order inside a part. A peer of another task pages its own task's keys
        /// alone, and a page behind a changed or a narrowed scope is refused as a wake context is.
        #[test]
        fn row_keys_page_each_row_of_a_context_past_the_frame_bound() {
            let seed = tod_seed();
            let name = "row_keys_page_each_row_of_a_context_past_the_frame_bound";
            let mut draws = Stream::new(seed, name);
            let effects = draws.between(2, 4);
            let extra = usize::try_from(draws.between(1, 64)).unwrap();
            let arrived = draws.between(2, 4);
            let world = World::new();
            let task = world.task("paged");
            let (mut hand, store) = paged_hand(&world, 1 << 20);
            assert_eq!(hand.did(), PassKind::Claimed);
            let (row, _) = world.rig.task(task);
            let mut sum = stored_len(&Record::Task(row.clone()));
            let mut operations = Vec::new();
            for n in 0..effects {
                let operation = confirmed_operation(&world, &row, n);
                sum += stored_len(&operation);
                operations.push(operation.key());
                world.rig.put(operation);
            }
            let apart = CompartmentId::of(ScopeId::mint(world.rig.at(), 77).unwrap());
            let Record::Operation(mut elsewhere) = confirmed_operation(&world, &row, effects)
            else {
                unreachable!("a confirmed operation is an operation");
            };
            elsewhere.compartment = apart;
            let unlisted = Key::Operation(elsewhere.id);
            let operation_apart = Record::Operation(elsewhere);
            let Record::Wait(mut elsewhere) = padded_wait(&world, &row, 0) else {
                unreachable!("a padded wait is a wait");
            };
            elsewhere.compartment = apart;
            let unread = Key::Wait(elsewhere.correlation_id);
            let wait_apart = Record::Wait(elsewhere);
            let short = stored_len(&padded_wait(&world, &row, 0));
            let count = (MAX_FRAME_BODY_LEN - sum) / short + extra;
            let mut waits = Vec::new();
            for _ in 0..count {
                let wait = padded_wait(&world, &row, 0);
                waits.push(wait.key());
                world.rig.put(wait);
            }
            assert!(
                sum + count * short > MAX_FRAME_BODY_LEN,
                "the rows pass the bound"
            );
            for n in 0..arrived {
                let id = world.rig.take_in(arrival(&format!("arrived-{n}")));
                let mut event = world.rig.event(id);
                event.task = Some(task);
                world.rig.put(Record::Event(event));
            }
            let whole = world.rig.kernel.wake_context(task).unwrap();
            assert_eq!(whole.pending_events.len() as u64, arrived + 1);
            let events = whole.pending_events.iter().copied();
            let events: Vec<Key> = events.map(Key::Event).collect();
            operations.sort_unstable();
            waits.sort_unstable();
            let parts = [
                vec![Key::Task(task)],
                operations.clone(),
                waits.clone(),
                events.clone(),
            ];
            let listed = parts.concat();
            let mut held: Vec<Key> = whole
                .operations
                .iter()
                .map(|operation| Key::Operation(operation.id))
                .collect();
            held.sort_unstable();
            assert_eq!(held, operations, "the listed operations are the context's");
            let mut held: Vec<Key> = whole
                .waits
                .iter()
                .map(|wait| Key::Wait(wait.correlation_id))
                .collect();
            held.sort_unstable();
            assert_eq!(held, waits, "the listed waits are the context's");
            let full = tod_core::run::MAX_ROW_KEYS;
            assert!(listed.len() > 3 * full, "the keys take four pages or more");
            let behind = |at: usize| RunRequest::RowKeys {
                after: Some(listed[at].clone()),
            };
            let other = TaskId::mint(world.rig.at(), 78).unwrap();
            let late = waits.len() - 3;
            let probes = [
                (behind(0), 1),
                (behind(operations.len()), operations.len() + 1),
                (behind(1), 2),
                (behind(operations.len() + late), operations.len() + late + 1),
                (
                    behind(listed.len() - events.len()),
                    listed.len() - events.len() + 1,
                ),
                (behind(listed.len() - 1), listed.len()),
                (behind(listed.len() - 1 - full), listed.len() - full),
                (behind(listed.len() - 2 - full), listed.len() - 1 - full),
                (
                    behind(listed.len() - events.len() - 1 - full),
                    listed.len() - events.len() - full,
                ),
            ];
            let apart_from = operations.iter().filter(|key| **key < unlisted).count() + 1;
            let position = RunRequest::RowKeys {
                after: Some(unlisted.clone()),
            };
            let no_page = [
                Key::Task(other),
                Key::Scope(world.rig.scope),
                Key::Spend(world.rig.scope),
            ];
            let mut then: Vec<RunRequest> = probes.iter().map(|(ask, _)| ask.clone()).collect();
            then.push(position);
            then.extend(
                no_page
                    .iter()
                    .cloned()
                    .map(|key| RunRequest::RowKeys { after: Some(key) }),
            );
            then.extend([RunRequest::WakeContext, RunRequest::RowKeys { after: None }]);
            then.push(RunRequest::RowKeys { after: None });
            then.extend(probes.iter().map(|(ask, _)| ask.clone()));
            then.extend([
                RunRequest::RowKeys {
                    after: Some(unlisted.clone()),
                },
                RunRequest::RowKeys {
                    after: Some(unread.clone()),
                },
                RunRequest::RowKeys { after: None },
                RunRequest::RowKeys { after: None },
                RunRequest::Read(unlisted.clone()),
                RunRequest::Read(unread.clone()),
            ]);
            let asked = then.clone();
            hand.play_with(move |_| {
                Box::new(Pager {
                    keys: Vec::new(),
                    paging: false,
                    read: 0,
                    then: asked.clone(),
                    at: 0,
                })
            });
            assert_eq!(hand.did(), PassKind::Started);
            let over = turn(hand.did(), RequestKind::WakeContext);
            assert_eq!(over.refused, None);
            let (commits, before) = (hand.commits(), snapshot(world.rig.observer()));
            let pages = listed.len().div_ceil(full);
            let pending = IndexEntry::PendingEventTask(task);
            for page in 0..pages {
                store.pages();
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
                let read = store.pages();
                let rows: usize = read.iter().map(|(_, _, rows)| rows).sum();
                let index_page = PageLimit::MAX.get();
                assert!(
                    rows < full + 2 * index_page && read.len() <= full / index_page + 4,
                    "page {page} reads the rows of its keys and less than two index pages more: \
                     {rows} rows in {} reads",
                    read.len()
                );
                assert_eq!(
                    read.iter().any(|(entry, _, _)| *entry == pending),
                    page + 1 == pages,
                    "the last page alone reads the pending events"
                );
            }
            assert_eq!(hand.commits(), commits, "a page commits nothing");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            for key in &listed {
                let read = turn(hand.did(), RequestKind::Read);
                assert_eq!(read.refused, None, "the read of {key:?}");
            }
            for _ in 0..probes.len() + 1 + no_page.len() {
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            }
            let replies: Vec<RunReply> = hand
                .log()
                .into_iter()
                .filter_map(|event| match event {
                    RunEvent::Answered(_, reply) => Some(reply),
                    _ => None,
                })
                .collect();
            let large = RunReply::Refused(RunRefusal::TooLarge);
            assert_eq!(replies[0], large, "a context past the bound");
            let page_of = |from: usize| {
                let keys: Vec<Key> = listed[from..].iter().take(full).cloned().collect();
                let more = listed.len() - from > full;
                RunReply::RowKeys { keys, more }
            };
            for page in 0..pages {
                let reply = &replies[1 + page];
                assert_eq!(*reply, page_of(page * full), "page {page}");
                let RunReply::RowKeys { keys, more } = reply else {
                    unreachable!("the reply is a page of keys");
                };
                assert!(
                    keys.len() <= full && (keys.len() == full || !more),
                    "a page holds at most {full} keys and is full where more follow"
                );
            }
            let reads = &replies[1 + pages..][..listed.len()];
            for (key, reply) in listed.iter().zip(reads) {
                assert!(
                    matches!(reply, RunReply::Record(served) if served.key() == *key),
                    "the read of {key:?} is served its row: {reply:?}"
                );
            }
            let probed = &replies[1 + pages + listed.len()..];
            for ((ask, from), reply) in probes.iter().zip(probed) {
                assert_eq!(*reply, page_of(*from), "the page behind {ask:?}");
            }
            assert_eq!(
                probed[probes.len()],
                page_of(apart_from),
                "a key that no page lists is a position among the operations"
            );
            let invalid = RunReply::Refused(RunRefusal::Invalid);
            for (key, reply) in no_page.iter().zip(&probed[probes.len() + 1..]) {
                assert_eq!(*reply, invalid, "a page behind {key:?}");
            }

            let beside = world.task("beside");
            let none = Ask::Fixed(RunRequest::RowKeys { after: None });
            let context = Ask::Fixed(RunRequest::WakeContext);
            let theirs = |key: &Key| {
                Ask::Fixed(RunRequest::RowKeys {
                    after: Some(key.clone()),
                })
            };
            let asks = vec![
                context.clone(),
                none.clone(),
                theirs(&Key::Task(task)),
                theirs(&waits[0]),
                none.clone(),
                context,
                none,
            ];
            let mut second = world.plain(64);
            second.play_with(reader(asks));
            second.start();
            assert_eq!(world.rig.task(beside).0.state, TaskState::Running);
            assert_eq!(turn(second.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(small) = second.answered(1) else {
                panic!("a small context is replied: {:?}", second.answered(1));
            };
            let [arrival] = small.pending_events[..] else {
                panic!("the second task holds its goal event: {small:?}");
            };
            let own = RunReply::RowKeys {
                keys: vec![Key::Task(beside), Key::Event(arrival)],
                more: false,
            };
            assert_eq!(turn(second.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(second.answered(2), own, "the second task's own keys alone");
            assert_eq!(turn(second.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                second.answered(3),
                invalid,
                "the first task's key is no key of its pages"
            );
            assert_eq!(turn(second.did(), RequestKind::RowKeys).refused, None);
            let events_alone = RunReply::RowKeys {
                keys: vec![Key::Event(arrival)],
                more: false,
            };
            assert_eq!(
                second.answered(4),
                events_alone,
                "behind the first task's wait stand the second task's own keys alone"
            );
            let scope = world.rig.scope;
            let same = world.rig.scope_record(scope, None, &[scope]);
            second
                .store
                .before_read(peer_put(&world.rig, Record::Scope(same)));
            let moved = turn(second.did(), RequestKind::RowKeys);
            assert_eq!(
                second.store.ran().before_read,
                1,
                "the scope's put ran inside the page"
            );
            assert_eq!(
                moved.refused,
                Some(KernelError::Contended),
                "a page whose scope moved under it"
            );
            assert_eq!(second.answered(5), RunReply::Refused(RunRefusal::Busy));
            world
                .rig
                .put(Record::Scope(world.rig.scope_record(scope, None, &[])));
            let denied = RunReply::Refused(RunRefusal::Denied);
            let refused = Some(KernelError::Denied(DenialKind::Read));
            assert_eq!(
                turn(second.did(), RequestKind::WakeContext).refused,
                refused
            );
            assert_eq!(turn(second.did(), RequestKind::RowKeys).refused, refused);
            assert_eq!(
                (second.answered(6), second.answered(7)),
                (denied.clone(), denied.clone())
            );
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, refused);
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, refused);
            assert_eq!(
                hand.last(),
                Some(denied.clone()),
                "the task past the bound is denied its keys behind the narrowed scope"
            );
            let granted = world.rig.scope_record(scope, None, &[scope]);
            world.rig.put(Record::Scope(granted));
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                hand.last(),
                Some(page_of(0)),
                "the first page is served again once the scope reads the task's compartment"
            );
            world.rig.put(operation_apart);
            world.rig.put(wait_apart);
            let mut controls: Vec<RunReply> =
                probes.iter().map(|(_, from)| page_of(*from)).collect();
            controls.extend([
                page_of(apart_from),
                page_of(operations.len() + 1),
                page_of(0),
            ]);
            for (n, control) in controls.iter().enumerate() {
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
                assert_eq!(
                    hand.last().as_ref(),
                    Some(control),
                    "page {n} behind the run's start, with an operation and a wait of the task stored \
                     in another compartment, is the page of the store before it held them"
                );
            }
            let same = world.rig.scope_record(scope, None, &[scope]);
            hand.store
                .before_read(peer_put(&world.rig, Record::Scope(same)));
            let moved = turn(hand.did(), RequestKind::RowKeys);
            assert_eq!(
                hand.store.ran().before_read,
                1,
                "the scope's put ran inside the page"
            );
            assert_eq!(
                moved.refused,
                Some(KernelError::Contended),
                "a first page that leaves the operation and the wait apart out, read beside a scope \
                 that moved under the page, is contended"
            );
            assert_eq!(hand.last(), Some(RunReply::Refused(RunRefusal::Busy)));
            for what in ["operation", "wait"] {
                assert_eq!(
                    turn(hand.did(), RequestKind::Read).refused,
                    refused,
                    "the read gate denies the {what} apart"
                );
                assert_eq!(hand.last(), Some(denied.clone()));
            }
            for event in hand.log() {
                let RunEvent::Answered(seq, reply) = event else {
                    continue;
                };
                assert!(
                    !holds(&reply, &unlisted) && !holds(&reply, &unread),
                    "reply {seq} holds a row of the other compartment"
                );
            }
        }

        /// The test expects `Some(Contended)` when the scope's row moves into the page behind the cursor.
        #[test]
        fn row_keys_behind_a_cursor_run_the_read_check_of_a_first_page() {
            let seed = tod_seed();
            let name = "row_keys_behind_a_cursor_run_the_read_check_of_a_first_page";
            let mut draws = Stream::new(seed, name);
            let pairs = draws.between(3, 6);
            let width = usize::try_from(pairs).unwrap();
            let cursors = [
                0,
                1 + draws.index(width),
                1 + width + draws.index(width),
                1 + 2 * width,
            ];
            let world = World::new();
            let task = world.task("resumed");
            let (row, _) = world.rig.task(task);
            let (mut operations, mut waits) = (Vec::new(), Vec::new());
            for n in 0..pairs {
                let operation = confirmed_operation(&world, &row, n);
                operations.push(operation.key());
                world.rig.put(operation);
                let wait = padded_wait(&world, &row, 0);
                waits.push(wait.key());
                world.rig.put(wait);
            }
            operations.sort_unstable();
            waits.sort_unstable();
            let events = pending_of(&world, task);
            assert_eq!(events.len(), 1, "the task's goal event");
            let parts = [vec![Key::Task(task)], operations, waits, events];
            let listed = parts.concat();
            let mut asks = vec![Ask::Fixed(RunRequest::RowKeys { after: None })];
            for at in cursors {
                asks.extend(std::iter::repeat_n(behind(&listed[at]), 4));
            }
            let mut hand = world.plain(64);
            hand.play_with(reader(asks));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(hand.answered(1), one_page(&listed, 0), "the first page");
            let rig = &world.rig;
            let granting = || Record::Scope(rig.scope_record(rig.scope, None, &[rig.scope]));
            let mut seq = 1;
            for at in cursors {
                let cursor = &listed[at];
                let page = one_page(&listed, at + 1);
                seq += 1;
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
                assert_eq!(hand.answered(seq), page, "the page behind {cursor:?}");

                seq += 1;
                let ran = hand.store.ran().before_read;
                hand.store.before_read(peer_put(rig, granting()));
                let moved = turn(hand.did(), RequestKind::RowKeys);
                assert_eq!(
                    hand.store.ran().before_read,
                    ran + 1,
                    "the scope's put ran inside the page behind {cursor:?}"
                );
                assert_eq!(
                    moved.refused,
                    Some(KernelError::Contended),
                    "a page behind {cursor:?} whose scope moved under it"
                );
                assert_eq!(hand.answered(seq), RunReply::Refused(RunRefusal::Busy));

                seq += 1;
                rig.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
                let narrowed = turn(hand.did(), RequestKind::RowKeys);
                assert_eq!(
                    narrowed.refused,
                    Some(KernelError::Denied(DenialKind::Read)),
                    "a page behind {cursor:?} under a scope that lost the read"
                );
                assert_eq!(hand.answered(seq), RunReply::Refused(RunRefusal::Denied));
                rig.put(granting());

                seq += 1;
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
                assert_eq!(
                    hand.answered(seq),
                    page,
                    "the page behind {cursor:?} once the grant is back"
                );
            }
        }

        /// The test expects the task key first, followed by each part in key order.
        #[test]
        fn row_keys_list_each_part_in_key_order_whatever_the_rows_states() {
            let seed = tod_seed();
            let name = "row_keys_list_each_part_in_key_order_whatever_the_rows_states";
            let mut draws = Stream::new(seed, name);
            let (first_op, first_wait) = (draws.index(5), draws.index(4));
            let world = World::new();
            let task = world.task("mixed");
            let (row, _) = world.rig.task(task);
            let op_states = [
                OperationState::Confirmed,
                OperationState::Unknown,
                OperationState::Failed,
                OperationState::Dispatched,
                OperationState::Intended,
            ];
            let wait_states = [
                WaitState::Cancelled,
                WaitState::Open,
                WaitState::Completed,
                WaitState::TimedOut,
            ];
            let (mut operations, mut waits) = (Vec::new(), Vec::new());
            for n in 0..10 {
                let Record::Operation(mut operation) = confirmed_operation(&world, &row, n) else {
                    unreachable!("a confirmed operation is an operation");
                };
                operation.state = op_states[(n as usize + first_op) % op_states.len()];
                operations.push(Key::Operation(operation.id));
                world.rig.put(Record::Operation(operation));
            }
            for n in 0..8 {
                let Record::Wait(mut wait) = padded_wait(&world, &row, 0) else {
                    unreachable!("a padded wait is a wait");
                };
                wait.state = wait_states[(n + first_wait) % wait_states.len()];
                waits.push(Key::Wait(wait.correlation_id));
                world.rig.put(Record::Wait(wait));
            }
            operations.sort_unstable();
            waits.sort_unstable();
            let whole = world.rig.kernel.wake_context(task).unwrap();
            let ranked = whole.operations.iter().map(|row| Key::Operation(row.id));
            let mut ranked: Vec<Key> = ranked.collect();
            assert_ne!(
                ranked, operations,
                "the context ranks its operations by state, apart from their key order"
            );
            ranked.sort_unstable();
            assert_eq!(ranked, operations, "the context's operations");
            let ranked = whole.waits.iter().map(|row| Key::Wait(row.correlation_id));
            let mut ranked: Vec<Key> = ranked.collect();
            assert_ne!(
                ranked, waits,
                "the context lists its open waits first, apart from their key order"
            );
            ranked.sort_unstable();
            assert_eq!(ranked, waits, "the context's waits");
            let events = pending_of(&world, task);
            let listed = [vec![Key::Task(task)], operations, waits, events].concat();
            let mut asks = vec![Ask::Fixed(RunRequest::RowKeys { after: None })];
            asks.extend(listed.iter().map(behind));
            let mut hand = world.plain(64);
            hand.play_with(reader(asks));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                hand.answered(1),
                one_page(&listed, 0),
                "the task's key, then each part in key order"
            );
            for (at, cursor) in listed.iter().enumerate() {
                assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
                assert_eq!(
                    hand.answered(at as u64 + 2),
                    one_page(&listed, at + 1),
                    "the page behind {cursor:?}"
                );
            }
        }

        #[test]
        fn row_keys_list_the_pending_events_of_the_task_alone() {
            let seed = tod_seed();
            let name = "row_keys_list_the_pending_events_of_the_task_alone";
            let more = Stream::new(seed, name).between(0, 3);
            let world = World::new();
            let rig = &world.rig;
            let goal = rig.take_in(arrival("membership"));
            let task = rig.kernel.bind(goal).unwrap().expect("a new task");
            let bound = |key: &str, status: EventStatus| {
                let id = rig.take_in(arrival(key));
                let mut event = rig.event(id);
                event.task = Some(task);
                event.status = status;
                rig.put(Record::Event(event));
                id
            };
            let mut stays = vec![goal, bound("stays", EventStatus::Pending)];
            for n in 0..more {
                stays.push(bound(&format!("stays-{n}"), EventStatus::Pending));
            }
            let leaves = bound("leaves", EventStatus::Pending);
            let handled = bound("handled", EventStatus::Handled);
            let sorted = |ids: &[EventId]| {
                let mut keys: Vec<Key> = ids.iter().copied().map(Key::Event).collect();
                keys.sort_unstable();
                keys
            };
            let continued = rig.correlation();
            let pending = [stays.clone(), vec![leaves]].concat();
            let before = [vec![Key::Task(task)], sorted(&pending)].concat();
            let own = vec![Key::Task(task), Key::Wait(continued)];
            let after = [own, sorted(&stays)].concat();
            let cursor = Key::Event(handled);
            let follows = before[1..].iter().filter(|key| **key > cursor).cloned();
            let follows: Vec<Key> = follows.collect();
            let none = Ask::Fixed(RunRequest::RowKeys { after: None });
            let waits = vec![wait_on(continued, START + LONG)];
            let step = Committed::new(vec![leaves], waits, vec![], StepEnd::Continue);
            let asks = vec![
                none.clone(),
                behind(&cursor),
                Ask::Fixed(RunRequest::CommitStep(step)),
                none,
                Ask::Fixed(RunRequest::WakeContext),
            ];
            let mut hand = world.plain(64);
            hand.play_with(reader(asks));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                hand.answered(1),
                one_page(&before, 0),
                "the task's key and its pending events, with the handled event left out"
            );
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                hand.answered(2),
                one_page(&follows, 0),
                "behind the handled event's key stand the pending events that follow it"
            );
            assert_eq!(turn(hand.did(), RequestKind::CommitStep).refused, None);
            assert_eq!(hand.answered(3), RunReply::Stepped);
            for id in [leaves, handled] {
                assert_eq!(rig.event_status(id), EventStatus::Handled);
            }
            assert_eq!(turn(hand.did(), RequestKind::RowKeys).refused, None);
            assert_eq!(
                hand.answered(4),
                one_page(&after, 0),
                "the event that the run's step handled leaves the page, and the step's wait joins it"
            );
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(context) = hand.answered(5) else {
                panic!("a small context is replied: {:?}", hand.answered(5));
            };
            let pending: Vec<Key> = context
                .pending_events
                .iter()
                .copied()
                .map(Key::Event)
                .collect();
            assert_eq!(pending, after[2..], "the context's pending events");
        }

        #[test]
        fn fresh_session_finishes_after_a_worker_kill() {
            let seed = tod_seed();
            tool_wait_leg(seed);
            let measured = dead_hold_leg(seed, None);
            assert_eq!(dead_hold_leg(seed, Some(measured)), measured);
            failed_wake_leg(seed);
        }

        fn finishing_run(world: &World, seed: u64) -> (Hand, TaskId, EventId) {
            let task = world.task("unhandled");
            let mut hand = world.plain(64);
            hand.play(seed, |_| finisher());
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(context) = hand.answered(1) else {
                panic!("a wake context is replied: {:?}", hand.answered(1));
            };
            let [event] = context.pending_events[..] else {
                panic!("one pending event: {:?}", context.pending_events);
            };
            (hand, task, event)
        }

        #[test]
        fn an_event_whose_payload_reads_absent_stays_unhandled() {
            let seed = tod_seed();
            for other in [false, true] {
                let world = World::new();
                let (mut hand, task, event) = finishing_run(&world, seed);
                let row = world.rig.row(&Key::Event(event));
                let hash = world.rig.event(event).payload_hash;
                if other {
                    *locked(&hand.puts.other_get) = Some(b"other bytes".to_vec());
                } else {
                    hand.puts.miss_get.store(true, Ordering::SeqCst);
                }
                let reads = hand.puts.gets().len();
                let step = turn(hand.did(), RequestKind::CommitStep);
                assert_eq!(
                    step.refused,
                    Some(KernelError::PayloadMissing),
                    "other bytes: {other}"
                );
                assert_eq!(hand.answered(2), RunReply::Refused(RunRefusal::Invalid));
                assert_eq!(hand.puts.gets()[reads..], [hash], "other bytes: {other}");
                assert_eq!(
                    world.rig.row(&Key::Event(event)),
                    row,
                    "other bytes: {other}"
                );
                let held = world.rig.event(event);
                assert_eq!((held.status, held.task), (EventStatus::Pending, Some(task)));
                assert_eq!(world.rig.task(task).0.state, TaskState::Running);
            }
        }

        #[test]
        fn an_event_whose_payload_read_fails_stays_unhandled() {
            let seed = tod_seed();
            let world = World::new();
            let (mut hand, task, event) = finishing_run(&world, seed);
            let row = world.rig.row(&Key::Event(event));
            let hash = world.rig.event(event).payload_hash;
            hand.puts.fail_get.store(true, Ordering::SeqCst);
            let reads = hand.puts.gets().len();
            assert_eq!(hand.did(), PassKind::Ended(EndCause::Unsettled));
            assert_eq!(hand.puts.gets()[reads..], [hash]);
            assert_eq!(world.rig.row(&Key::Event(event)), row);
            let held = world.rig.event(event);
            assert_eq!((held.status, held.task), (EventStatus::Pending, Some(task)));
            assert_eq!(world.rig.task(task).0.state, TaskState::Running);
        }

        #[test]
        fn turn_cap_ends_a_loop_on_tool_calls() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls");
            let cap = u32::try_from(draws.between(1, 6)).unwrap();
            let input = tool_input(&mut draws);
            let world = World::new();
            let task = world.task("looped");
            let mut hand = world.plain(cap);
            let looped = Role::looping(vec![Step::Ask(RunRequest::RunTool(input))]);
            hand.play(seed, move |_| looped.clone());
            hand.start();
            let mut jobs = Vec::new();
            for seq in 1..=u64::from(cap) {
                assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
                let RunReply::Correlation(job) = hand.answered(seq) else {
                    panic!(
                        "call {seq} is answered with its id: {:?}",
                        hand.answered(seq)
                    );
                };
                assert!(!jobs.contains(&job), "call {seq} takes a wait of its own");
                jobs.push(job);
            }
            let mut waits: Vec<_> = world
                .waits_of(task)
                .iter()
                .map(|w| (w.correlation_id, w.state))
                .collect();
            waits.sort_unstable_by_key(|(id, _)| *id);
            let mut want: Vec<_> = jobs.iter().map(|job| (*job, WaitState::Open)).collect();
            want.sort_unstable_by_key(|(id, _)| *id);
            assert_eq!(waits, want, "one open wait for each call");
            let answers: Vec<_> = world
                .submitted()
                .iter()
                .map(|s| (s.correlation, s.answer))
                .collect();
            let new: Vec<_> = jobs.iter().map(|job| (*job, Ok(Submitted::New))).collect();
            assert_eq!(answers, new, "one submission for each call");
            let (before, submitted) = (snapshot(world.rig.observer()), world.submitted());
            let calls = world.rig.ports.model_access().calls().len();
            assert_eq!(hand.did(), PassKind::Ended(EndCause::TurnCap));
            let next = u64::from(cap) + 1;
            assert!(
                hand.log().contains(&RunEvent::Asked(next)),
                "the next request was handed over"
            );
            assert_eq!(hand.reply(next), None, "the capped request has no answer");
            assert_eq!(hand.stops(), 1, "one stop");
            assert_eq!(
                snapshot(world.rig.observer()),
                before,
                "the cap writes nothing"
            );
            assert_eq!(world.submitted(), submitted, "the cap submits nothing");
            assert_eq!(world.rig.ports.model_access().calls().len(), calls);
            for (n, job) in jobs.iter().enumerate() {
                let result = format!("result {n}");
                world.push(world.rig.ports.sandbox().finish(*job, result.as_bytes()));
            }
            world.at(world.expiry(task) + 1);
            let mut fresh = world.plain(64);
            fresh.play(seed, |_| finisher());
            fresh.start();
            for job in &jobs {
                assert_eq!(world.rig.wait(*job).state, WaitState::Completed);
            }
            assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(world.rig.task(task).0.state, TaskState::Done);
            model_stop_leg(seed);
            model_refused_leg(seed, false);
            model_refused_leg(seed, true);
            lost_outputs_leg(seed);
            late_output_leg(seed);
            revoked_read_leg(seed);
        }

        #[test]
        fn job_of_another_task_is_refused() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "job_of_another_task_is_refused");
            let input = tool_input(&mut draws);
            let logs = [
                drawn_bytes(&mut draws, 1, 64),
                drawn_bytes(&mut draws, 1, 64),
            ];
            let own_log = drawn_bytes(&mut draws, 1, 64);
            let from = draws.between(0, own_log.len() as u64 - 1);
            let max = u32::try_from(draws.between(1, 2 * own_log.len() as u64)).unwrap();
            let world = World::new();
            let task = world.task("reader");
            let near = world.task("near");
            let far = task_elsewhere(&world);
            let jobs = [
                foreign_job(&world, near, &input, &logs[0]),
                foreign_job(&world, far, &input, &logs[1]),
            ];
            let none = world.rig.correlation();
            let read = |job, max| Ask::Fixed(RunRequest::JobRead { job, from: 0, max });
            let mut asks = Vec::new();
            for job in jobs {
                asks.extend([read(job, 0), read(job, max)]);
            }
            asks.extend([read(none, 0), read(none, max)]);
            asks.push(Ask::Fixed(RunRequest::RunTool(input.clone())));
            let marked = own_log.len() as u64;
            asks.extend([
                Ask::Own { from, max },
                Ask::Own { from: 0, max: 0 },
                Ask::Own { from: 0, max: 0 },
                read(none, 0),
                Ask::Own { from, max },
                Ask::Own { from, max: 1 },
                Ask::Own {
                    from: marked,
                    max: u32::MAX,
                },
                Ask::Own { from: 0, max: 0 },
                Ask::Own { from: 0, max: 0 },
            ]);
            asks.extend([Ask::Own { from: 0, max: 0 }, Ask::Own { from, max }]);
            asks.extend([
                Ask::Fixed(RunRequest::RunTool(input.clone())),
                Ask::Own { from: 0, max: 0 },
                Ask::Own { from: 0, max: 0 },
            ]);
            let mut hand = world.plain(64);
            hand.play_with(move |_| {
                Box::new(Reader {
                    asks: asks.clone(),
                    own: None,
                    at: 0,
                })
            });
            hand.start();
            assert_eq!(world.rig.task(task).0.state, TaskState::Running);
            let mut seq = 0;
            for _ in jobs {
                for _ in 0..2 {
                    seq += 1;
                    let before = snapshot(world.rig.observer());
                    let read = turn(hand.did(), RequestKind::JobRead);
                    assert_eq!(read.refused, None, "the relay refuses before any verb");
                    let wrong = RunReply::Refused(RunRefusal::WrongTask);
                    assert_eq!(hand.answered(seq), wrong, "request {seq}");
                    assert_eq!(snapshot(world.rig.observer()), before, "B's rows stand");
                }
            }
            let absent = Some(KernelError::NotFound(Key::Wait(none)));
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, absent);
            assert_eq!(hand.answered(seq), RunReply::Refused(RunRefusal::Invalid));
            seq += 1;
            let absent = turn(hand.did(), RequestKind::JobRead).refused;
            assert_eq!(absent, Some(KernelError::NotFound(Key::Wait(none))));
            assert_eq!(hand.answered(seq), RunReply::Refused(RunRefusal::Invalid));
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
            let RunReply::Correlation(own) = hand.answered(seq) else {
                panic!("the run's own call is answered: {:?}", hand.answered(seq));
            };
            world.rig.ports.sandbox().append(own, &own_log);
            world.rig.ports.sandbox().append(own, MARKED);
            let whole = [&own_log[..], MARKED].concat();
            seq += 1;
            let fault = PortErrorKind::Unavailable;
            hand.store.fail_get_of(Key::Wait(own), fault);
            let before = snapshot(world.rig.observer());
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(hand.store.ran().read_faults, 1, "the wait's load failed");
            let busy = RunReply::Refused(RunRefusal::Busy);
            assert_eq!(hand.answered(seq), busy, "a failed ownership load");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(hand.answered(seq), RunReply::Presence(Presence::Live));
            world.rig.ports.sandbox().sever();
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(
                hand.answered(seq),
                RunReply::Presence(Presence::Unknown),
                "the probe of a job whose sandbox is out of reach"
            );
            world.rig.ports.sandbox().restore();
            seq += 1;
            let listed = turn(hand.did(), RequestKind::JobRead).refused;
            assert_eq!(listed, Some(KernelError::NotFound(Key::Wait(none))));
            let invalid = RunReply::Refused(RunRefusal::Invalid);
            assert_eq!(
                hand.answered(seq),
                invalid,
                "an unlisted id beside a listed job"
            );
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            let start = usize::try_from(from).unwrap();
            let end = whole.len().min(start + max as usize);
            let next = end as u64;
            let result = log_reply(own, &whole[start..end], next);
            assert_eq!(hand.answered(seq), result);
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            let one = log_reply(own, &whole[start..=start], from + 1);
            assert_eq!(
                hand.answered(seq),
                one,
                "a read whose max is 1 reads one byte"
            );
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            let tail = RunReply::JobLog {
                bytes: [&result_header(own)[..], MARKED_RESULT].concat(),
                next: whole.len() as u64,
            };
            assert_eq!(
                hand.answered(seq),
                tail,
                "a read of the marked bytes to the log's end, in the bytes of its tool result"
            );
            let logs: Vec<_> = hand
                .log()
                .into_iter()
                .filter_map(|event| match event {
                    RunEvent::Answered(n, reply @ RunReply::JobLog { .. }) => Some((n, reply)),
                    _ => None,
                })
                .collect();
            let own_reads = [(seq - 2, result), (seq - 1, one), (seq, tail)];
            assert_eq!(logs, own_reads, "the run's own reads alone carry log bytes");
            let rig = &world.rig;
            let revoked = Record::Scope(rig.scope_record(rig.scope, None, &[]));
            hand.store
                .after_get(Key::Scope(rig.scope), peer_put(rig, revoked));
            seq += 1;
            let raced = turn(hand.did(), RequestKind::JobRead).refused;
            let ran = hand.store.ran().after_get;
            assert_eq!(
                ran, 1,
                "the grant left behind the presence read's scope read"
            );
            assert_eq!(raced, Some(KernelError::Denied(DenialKind::Read)));
            let denied = RunReply::Refused(RunRefusal::Denied);
            assert_eq!(
                hand.answered(seq),
                denied,
                "a grant that left inside the read"
            );
            rig.put(Record::Scope(rig.scope_record(
                rig.scope,
                None,
                &[rig.scope],
            )));
            world.push(world.rig.ports.sandbox().finish(own, b"the job's result"));
            let done = hand.worker.take_in();
            assert_eq!(
                done.settled, 1,
                "the take-in settles the job's wait: {done:?}"
            );
            assert_eq!(world.rig.wait(own).state, WaitState::Completed);
            seq += 1;
            let before = snapshot(world.rig.observer());
            let settled = turn(hand.did(), RequestKind::JobRead).refused;
            assert_eq!(settled, Some(KernelError::NotFound(Key::Wait(own))));
            let invalid = RunReply::Refused(RunRefusal::Invalid);
            assert_eq!(hand.answered(seq), invalid, "the presence of a settled job");
            assert_eq!(snapshot(world.rig.observer()), before, "the rows stand");
            let rig = &world.rig;
            rig.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
            for _ in 0..2 {
                seq += 1;
                let denied = turn(hand.did(), RequestKind::JobRead).refused;
                assert_eq!(denied, Some(KernelError::Denied(DenialKind::Read)));
                let reply = RunReply::Refused(RunRefusal::Denied);
                assert_eq!(hand.answered(seq), reply, "a revoked grant, request {seq}");
            }
            rig.put(Record::Scope(rig.scope_record(
                rig.scope,
                None,
                &[rig.scope],
            )));
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
            let RunReply::Correlation(second) = hand.answered(seq) else {
                panic!("the second call is answered: {:?}", hand.answered(seq));
            };
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(
                hand.answered(seq),
                RunReply::Presence(Presence::Live),
                "the probe of the second job on its live instance"
            );
            let live = world.live();
            let last = live.iter().map(|(_, held)| held.until).max();
            world
                .rig
                .ports
                .compute()
                .reap(last.expect("a live instance"));
            assert!(world.live().is_empty(), "every instance ended");
            assert_eq!(world.rig.wait(second).state, WaitState::Open);
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(
                hand.answered(seq),
                RunReply::Presence(Presence::Gone),
                "the probe of a job whose instance ended"
            );
        }

        /// The sandbox wrapper revokes the scope's read grant inside the job read's own probe, and the read
        /// returns `Denied(Read)`. The control leaves the hook unarmed and answers `Live`.
        #[test]
        fn job_presence_rechecks_its_rows_behind_the_probe() {
            let seed = tod_seed();
            let name = "job_presence_rechecks_its_rows_behind_the_probe";
            let input = tool_input(&mut Stream::new(seed, name));
            for hooked in [true, false] {
                let mut world = World::new();
                let sandbox = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(sandbox.clone());
                let task = world.task("probed");
                let own = Ask::Own { from: 0, max: 0 };
                let call = Ask::Fixed(RunRequest::RunTool(input.clone()));
                let mut hand = world.plain(64);
                hand.play_with(reader(vec![call, own.clone(), own]));
                hand.start();
                assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
                let RunReply::Correlation(job) = hand.answered(1) else {
                    panic!("the run's call is answered: {:?}", hand.answered(1));
                };
                assert_eq!(world.rig.wait(job).state, WaitState::Open);
                assert_eq!(world.rig.wait(job).task, task);
                let rig = &world.rig;
                let fired = Arc::new(AtomicBool::new(false));
                if hooked {
                    let revoked = Record::Scope(rig.scope_record(rig.scope, None, &[]));
                    let (revoke, flag) = (peer_put(rig, revoked), fired.clone());
                    sandbox.arm(job, move || {
                        revoke();
                        flag.store(true, Ordering::SeqCst);
                    });
                }
                let probed = sandbox.probes().len();
                let read = turn(hand.did(), RequestKind::JobRead);
                let probes = sandbox.probes()[probed..].to_vec();
                assert_eq!(
                    probes,
                    [(ResourceHandle::Job(job), Presence::Live)],
                    "hooked {hooked}: the read probes its job once, and the sandbox answers live"
                );
                if !hooked {
                    assert_eq!(read.refused, None, "the control's read");
                    assert_eq!(hand.answered(2), RunReply::Presence(Presence::Live));
                    continue;
                }
                assert!(
                    fired.load(Ordering::SeqCst),
                    "the grant left inside the read's own probe"
                );
                let denied = Some(KernelError::Denied(DenialKind::Read));
                assert_eq!(read.refused, denied, "a grant that left inside the probe");
                let reply = RunReply::Refused(RunRefusal::Denied);
                assert_eq!(hand.answered(2), reply);
                let again = turn(hand.did(), RequestKind::JobRead);
                assert_eq!(again.refused, denied, "a read under the revoked grant");
                assert_eq!(hand.answered(3), reply);
                assert_eq!(
                    sandbox.probes().len(),
                    probed + 1,
                    "a read under the revoked grant probes nothing"
                );
            }
        }

        #[test]
        fn checkpoint_renders_a_job_probe_for_an_open_wait_of_the_task_alone() {
            let seed = tod_seed();
            let name = "checkpoint_renders_a_job_probe_for_an_open_wait_of_the_task_alone";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let states = [Presence::Unknown, Presence::Gone, Presence::Live];
            let drawn: [Presence; 6] = std::array::from_fn(|_| states[draws.index(3)]);
            let first = draws.index(6);

            let world = World::new();
            let rig = &world.rig;
            let task = world.task("probed");
            let (kernel, _, _) = world.second();
            let lease = kernel.claim(task).unwrap();
            let [kept, settled, noted] =
                [(); 3].map(|()| kernel.run_tool(&lease, input.clone()).unwrap());
            let theirs = foreign_job(&world, world.task("beside"), &input, b"");
            let stray = rig.correlation();
            let mut wait = rig.wait(settled);
            wait.state = WaitState::Completed;
            rig.put(Record::Wait(wait));
            let created = rig.wait(noted).created_at;
            let note = call_note_id(CallKind::Tool, noted, created).expect("a tool note's id");
            let Record::Note(mut note) = rig.row(&Key::Note(note)).into_record() else {
                panic!("a note under a note key");
            };
            note.compartment = CompartmentId::of(ScopeId::mint(rig.at(), 77).unwrap());
            rig.put(Record::Note(note));
            let Record::Wait(mut bare) = padded_wait(&world, &rig.task(task).0, 0) else {
                unreachable!("a padded wait is a wait");
            };
            bare.state = WaitState::Open;
            let unnoted = bare.correlation_id;
            rig.put(Record::Wait(bare));
            assert_eq!(
                [kept, noted, unnoted].map(|job| (rig.wait(job).task, rig.wait(job).state)),
                [(task, WaitState::Open); 3],
                "three of the task's waits stand open"
            );
            assert_ne!(rig.wait(theirs).task, task, "a job of another task");
            let ids = [kept, settled, noted, unnoted, theirs, stray];
            let mut probes: Vec<(CorrelationId, Presence)> = ids.into_iter().zip(drawn).collect();
            probes.rotate_left(first);
            let run = RunId::mint(rig.at(), rig.draw()).unwrap();
            kernel.begin_run(&lease, run, &probes).unwrap();
            let mut want = Vec::new();
            for state in states {
                let rendered = probes
                    .iter()
                    .filter(|(id, probe)| *probe == state && [kept, stray].contains(id));
                want.extend(rendered.map(|(id, _)| format!("job {id} {state:?}")));
            }
            assert_eq!(
                job_lines(&world, task),
                want,
                "the checkpoint holds the probe of the task's open wait with its tool note and the \
                 probe that names no stored wait; the probes of a settled wait, of a wait whose \
                 note stands in another compartment, of a wait with no tool note and of another \
                 task's wait stay out"
            );

            let plants = [
                None,
                Some((false, Some(WaitState::Cancelled))),
                Some((false, Some(WaitState::Open))),
                Some((true, Some(WaitState::Cancelled))),
                Some((true, None)),
            ];
            for change in plants {
                let mut world = World::new();
                let sandbox = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(sandbox.clone());
                let task = world.task("probed");
                let (holder, _, _) = world.second();
                let lease = holder.claim(task).unwrap();
                let job = holder.run_tool(&lease, input.clone()).unwrap();
                world.at(lease.expires_at.as_millis() + 1);
                let beside = world.task("beside");
                let (peer, _, _) = world.second();
                peer.claim(beside).unwrap();
                let mut hand = world.plain(64);
                hand.play_with(reader(vec![]));
                let fired = Arc::new(AtomicBool::new(false));
                let wait = world.rig.wait(job);
                let note = call_note_id(CallKind::Tool, job, wait.created_at);
                let note = Key::Note(note.expect("a tool note's id"));
                let stood = [Key::Wait(job), note.clone()].map(|key| world.rig.row(&key));
                if let Some((behind_the_context, state)) = change {
                    let put = match state {
                        Some(state) => {
                            let mut wait = wait;
                            wait.state = state;
                            if state == WaitState::Open {
                                wait.task = beside;
                            }
                            Record::Wait(wait)
                        }
                        None => stood[1].record().clone(),
                    };
                    let (write, flag) = (peer_put(&world.rig, put), fired.clone());
                    let write = move || {
                        write();
                        flag.store(true, Ordering::SeqCst);
                    };
                    if behind_the_context {
                        let (store, again) = (Arc::downgrade(&hand.store), note.clone());
                        hand.store.after_get(note.clone(), move || {
                            store.upgrade().unwrap().after_get(again, write);
                        });
                    } else {
                        sandbox.arm(job, write);
                    }
                }
                hand.start();
                assert_eq!(
                    sandbox.probes(),
                    [(ResourceHandle::Job(job), Presence::Live)],
                    "{change:?}: the waking pass probes the task's job once, and it is live"
                );
                assert_eq!(
                    fired.load(Ordering::SeqCst),
                    change.is_some(),
                    "{change:?}: the write of the wait, or of the note where the plant names no state, \
                     ran inside that probe, or inside the checkpoint's read of the job's note, behind \
                     its read of the wait"
                );
                if change == Some((true, None)) {
                    let rows = [Key::Wait(job), note].map(|key| world.rig.row(&key));
                    let raised = Versioned::new(stood[1].record().clone(), stood[1].version() + 1);
                    assert_eq!(
                        rows,
                        [stood[0].clone(), raised],
                        "the wait stands at its version, and the tool note with its body one version on"
                    );
                }
                let want: Vec<String> = match change {
                    None => vec![format!("job {job} Live")],
                    Some(_) => vec![],
                };
                assert_eq!(
                    job_lines(&world, task),
                    want,
                    "{change:?}: the run's checkpoint holds the probe of a wait the task holds open \
                     and that stands with its note, and of no wait that was settled or moved to \
                     another task inside the probe or behind the checkpoint's read of it, and of no \
                     wait whose note was put again behind the checkpoint's read of that note"
                );
            }
        }

        #[test]
        fn stale_session_changes_nothing_after_a_takeover() {
            let seed = tod_seed();
            for verb in [RequestKind::RunTool, RequestKind::RequestEffect] {
                takeover_leg(seed, verb);
            }
        }

        #[test]
        fn waking_pass_submits_a_stored_tool_call_whose_job_is_gone() {
            let seed = tod_seed();
            let name = "waking_pass_submits_a_stored_tool_call_whose_job_is_gone";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let mut world = World::new();
            let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(sent.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let mut fresh = world.plain(64);
            fresh.play_with(taker(&input));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert!(
                sent.sent().is_empty() && world.submitted().len() == 1,
                "the seeking pass, its take-in and its claim submit nothing"
            );
            assert_eq!(fresh.did(), PassKind::Started);
            assert_eq!(
                sent.sent(),
                [(stored.instance, job, input.input.clone())],
                "one repeat under the stored id, with the stored command, on the instance of the wait's limit"
            );
            assert_eq!(
                shape(&world.submitted()[1..]),
                [(stored.instance, job, Ok(Submitted::New))],
                "the sandbox takes the repeat"
            );
            assert_eq!(
                job_lines(&world, task),
                [format!("job {job} Live")],
                "the checkpoint lists the job live"
            );
            assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(fresh.did(), PassKind::Ended(EndCause::Parked));
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            world.push(world.rig.ports.sandbox().finish(job, &result));
            assert_eq!(
                fresh.did(),
                PassKind::Claimed,
                "the job's result settles the wait and the parker claims its task"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Completed);
            assert_eq!(fresh.did(), PassKind::Started);
            assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(world.rig.task(task).0.state, TaskState::Done);
            assert_eq!(
                sent.sent().len(),
                1,
                "the task finishes with no further submit"
            );
            assert_eq!(world.submitted().len(), 2);

            let mut world = World::new();
            let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(sent.clone());
            let task = world.task("three calls");
            let (holder, _, _) = world.second();
            let lease = holder.claim(task).unwrap();
            let sandbox = world.rig.ports.sandbox();
            let inputs: Vec<ToolRequest> = (0..3u8)
                .map(|n| {
                    let mut each = input.clone();
                    each.input.push(n);
                    each
                })
                .collect();
            let calls: Vec<_> = [None, Some(()), Some(())]
                .into_iter()
                .zip(&inputs)
                .enumerate()
                .map(|(n, (lost, each))| {
                    if n == 2 {
                        let live = world.live();
                        let first = live.iter().map(|(_, held)| held.until.as_millis()).max();
                        let later = Timestamp::from_millis(first.expect("an instance") + 1);
                        let _ = world.rig.ports.compute().provision(task, later).unwrap();
                    }
                    if lost.is_some() {
                        sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
                    }
                    holder.run_tool(&lease, each.clone()).unwrap()
                })
                .collect();
            let gone = &calls[1..];
            assert_ne!(
                calls[0], gone[0],
                "the live call and the first gone call have ids of their own"
            );
            let firsts = world.submitted();
            let first_of = |job: &CorrelationId| {
                let first = firsts.iter().find(|submit| submit.correlation == *job);
                first.expect("the call's first submit").instance
            };
            let mut own: Vec<_> = gone
                .iter()
                .zip(&inputs[1..])
                .map(|(job, each)| (first_of(job), *job, each.input.clone()))
                .collect();
            own.sort_unstable();
            assert_ne!(
                first_of(&gone[0]),
                first_of(&gone[1]),
                "the two gone calls stand on instances of their own"
            );
            world.at(lease.expires_at.as_millis() + 1);
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            fresh.start();
            let mut sent_again = sent.sent();
            sent_again.sort_unstable();
            assert_eq!(
                sent_again, own,
                "each gone call is repeated once, with its own command on its own instance"
            );
            let mut repeated: Vec<_> = sent.sent().iter().map(|(_, id, _)| *id).collect();
            repeated.sort_unstable();
            let mut want = gone.to_vec();
            want.sort_unstable();
            assert_eq!(
                repeated, want,
                "one repeat for each gone call, none for the live one"
            );
            let mut lines = job_lines(&world, task);
            lines.sort_unstable();
            let mut all: Vec<_> = calls.iter().map(|job| format!("job {job} Live")).collect();
            all.sort_unstable();
            assert_eq!(lines, all, "the checkpoint lists every call live");
            assert!(
                calls
                    .iter()
                    .all(|job| world.rig.wait(*job).state == WaitState::Open)
            );

            let mut world = World::new();
            let task = world.task("gone beside unknown");
            let (holder, _, _) = world.second();
            let lease = holder.claim(task).unwrap();
            let mut pair = [
                holder.run_tool(&lease, inputs[0].clone()).unwrap(),
                holder.run_tool(&lease, inputs[1].clone()).unwrap(),
            ];
            pair.sort_unstable();
            let [gone, unknown] = pair;
            world.at(lease.expires_at.as_millis() + 1);
            let (probed, sandbox, _) = restart(&mut world);
            probed.arm(gone, move || sandbox.sever());
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            fresh.start();
            assert_eq!(
                probed.probes()[..2],
                [
                    (ResourceHandle::Job(gone), Presence::Gone),
                    (ResourceHandle::Job(unknown), Presence::Unknown)
                ],
                "one read of the jobs holds a gone call and one whose probe reached no sandbox"
            );
            assert_eq!(
                world.rig.wait(gone).state,
                WaitState::Cancelled,
                "a gone call beside a call that reads unknown is served"
            );
            assert_eq!(
                world.rig.wait(unknown).state,
                WaitState::Open,
                "a call that reads unknown is left"
            );
            assert_eq!(job_lines(&world, task), [format!("job {unknown} Unknown")]);

            let mut world = World::new();
            let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(sent.clone());
            let task = world.task("two of one limit");
            let compute = world.rig.ports.compute();
            let shared = Timestamp::from_millis(START + LONG + 1);
            let other = compute
                .provision(task, Timestamp::from_millis(START + LONG))
                .unwrap();
            let low = compute.provision(task, shared).unwrap();
            let high = compute.provision(task, shared).unwrap();
            assert!(
                other < low && low < high,
                "held lists the instances in handle order"
            );
            let (holder, _, _) = world.second();
            let lease = holder.claim(task).unwrap();
            let sandbox = world.rig.ports.sandbox();
            sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
            let job = holder.run_tool(&lease, input.clone()).unwrap();
            assert_eq!(
                shape(&world.submitted()),
                [(high, job, Err(PortErrorKind::OutcomeUnknown))],
                "the call's first submit names the greatest handle of the latest limit"
            );
            let later = Timestamp::from_millis(START + LONG + 2);
            let above = compute.provision(task, later).unwrap();
            assert!(
                high < above,
                "an instance of a later limit stands at a greater handle"
            );
            world.at(lease.expires_at.as_millis() + 1);
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            fresh.start();
            assert_eq!(
                sent.sent(),
                [(high, job, input.input.clone())],
                "the repeat names the call's own instance, beside a second instance of its limit and \
                 one of another limit at lower handles"
            );
            assert_eq!(world.submitted()[1].answer, Ok(Submitted::New));
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
        }

        #[test]
        fn repeat_answered_duplicate_starts_no_second_job() {
            let seed = tod_seed();
            let name = "repeat_answered_duplicate_starts_no_second_job";
            let input = tool_input(&mut Stream::new(seed, name));
            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job, instance) = (stored.task, stored.job, stored.instance);
            let (late, command) = (world.rig.ports.ports().sandbox, input.input.clone());
            let landed = Arc::new(AtomicBool::new(false));
            let flag = landed.clone();
            probed.arm(job, move || {
                let answer = late.submit(instance, job, &command).map_err(|e| e.kind());
                flag.store(answer == Ok(Submitted::New), Ordering::SeqCst);
            });
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            fresh.start();
            assert!(
                landed.load(Ordering::SeqCst),
                "the earlier holder's late submit landed inside the waking pass's probe"
            );
            assert_eq!(
                probed.probes(),
                [
                    (ResourceHandle::Job(job), Presence::Gone),
                    (ResourceHandle::Job(job), Presence::Live)
                ],
                "the probe ahead of the repeat reads gone, and the second read of the jobs reads live"
            );
            let unavailable = Err(PortErrorKind::Unavailable);
            assert_eq!(
                shape(&world.submitted()),
                [
                    (instance, job, unavailable),
                    (instance, job, Ok(Submitted::New)),
                    (instance, job, Ok(Submitted::Duplicate))
                ],
                "the repeat under the stored id answers duplicate, and no second job starts"
            );
            assert_eq!(probed.sent(), [(instance, job, input.input.clone())]);
            assert_eq!(job_lines(&world, task), [format!("job {job} Live")]);
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the wait stands open"
            );
        }

        #[test]
        fn repeat_that_the_sandbox_did_not_take_leaves_the_wait_open() {
            let seed = tod_seed();
            let name = "repeat_that_the_sandbox_did_not_take_leaves_the_wait_open";
            let input = tool_input(&mut Stream::new(seed, name));
            let legs = [
                (None, Presence::Live),
                (Some(PortErrorKind::OutcomeUnknown), Presence::Gone),
                (Some(PortErrorKind::Refused), Presence::Gone),
                (Some(PortErrorKind::Unavailable), Presence::Gone),
            ];
            for (fault, behind) in legs {
                let mut world = World::new();
                let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(sent.clone());
                let stored = dead_call(&world, &input, None);
                let (task, job, instance) = (stored.task, stored.job, stored.instance);
                let sandbox = world.rig.ports.sandbox();
                match fault {
                    None => sandbox.lose_next_submit_response(),
                    Some(kind) => sandbox.fail_next_submit(kind),
                }
                let answer = Err(fault.unwrap_or(PortErrorKind::OutcomeUnknown));
                let (submits, lines) = wake_once(&world, task);
                assert_eq!(
                    shape(&submits),
                    [(instance, job, answer)],
                    "{fault:?}: one repeat under the stored id"
                );
                assert_eq!(lines, [format!("job {job} {behind:?}")], "{fault:?}");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{fault:?}");

                sandbox.sever();
                let (submits, lines) = wake_once(&world, task);
                sandbox.restore();
                assert!(
                    submits.is_empty(),
                    "{fault:?}: a job that reads unknown gets no submit"
                );
                assert_eq!(lines, [format!("job {job} Unknown")], "{fault:?}");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{fault:?}");

                let (submits, lines) = wake_once(&world, task);
                let again = match behind {
                    Presence::Gone => vec![(instance, job, Ok(Submitted::New))],
                    _ => vec![],
                };
                assert_eq!(
                    shape(&submits),
                    again,
                    "{fault:?}: a later pass submits a job that reads gone again, and a live job never"
                );
                assert_eq!(lines, [format!("job {job} Live")], "{fault:?}");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{fault:?}");
                let each = |(at, id, command): &(Instance, CorrelationId, Vec<u8>)| {
                    (*at, *id, command == &input.input) == (instance, job, true)
                };
                assert!(
                    sent.sent().iter().all(each),
                    "{fault:?}: every repeat is the call's own"
                );
            }
        }

        #[test]
        fn stored_call_with_no_live_instance_of_its_limit_is_cancelled() {
            let seed = tod_seed();
            let name = "stored_call_with_no_live_instance_of_its_limit_is_cancelled";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let shift = draws.between(1, 1_000);
            let ahead = draws.between(1, 20_000);
            let legs = [
                "released",
                "ended",
                "a later limit",
                "an earlier limit",
                "at its limit",
                "past its limit",
                "at its limit inside the read",
            ];
            for leg in legs {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let at_limit = leg.contains("its limit");
                let until = at_limit.then_some(START + LEASE_TERM_MS + 1 + ahead);
                let stored = dead_call(&world, &input, until);
                let (task, job, instance) = (stored.task, stored.job, stored.instance);
                let open = world.rig.wait(job);
                let compute = world.rig.ports.compute();
                match leg {
                    "released" => Compute::release(compute, instance).unwrap(),
                    "ended" => compute.reap(stored.deadline),
                    "a later limit" | "an earlier limit" => {
                        Compute::release(compute, instance).unwrap();
                        let limit = stored.deadline.as_millis();
                        let later = leg == "a later limit";
                        let other = if later { limit + shift } else { limit - shift };
                        let other = Timestamp::from_millis(other);
                        let _ = compute.provision(task, other).unwrap();
                    }
                    _ => {}
                }
                let mut fresh = world.plain(64);
                fresh.play_with(taker(&input));
                let commits = applied(&fresh);
                if at_limit {
                    world.at(stored.deadline.as_millis() - 1);
                }
                assert_eq!(fresh.did(), PassKind::Claimed, "{leg}");
                if at_limit {
                    let past = u64::from(leg == "past its limit");
                    let at = stored.deadline.as_millis() + past;
                    if leg == "at its limit inside the read" {
                        let (puts, clock) = (fresh.puts.clone(), world.rig.worker_store());
                        let reach = move || clock.set(Timestamp::from_millis(at));
                        probed.arm(job, move || {
                            *locked(&puts.before_get) = Some(Box::new(reach))
                        });
                    } else {
                        world.at(at);
                    }
                }
                assert_eq!(fresh.did(), PassKind::Started, "{leg}");
                assert_eq!(world.submitted().len(), 1, "{leg}: no submit");
                if at_limit {
                    assert_eq!(world.rig.wait(job).state, WaitState::Open, "{leg}");
                    assert_eq!(job_lines(&world, task), [format!("job {job} Gone")]);
                    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
                    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Parked));
                    assert_eq!(
                        fresh.did(),
                        PassKind::Claimed,
                        "the wait is left for its timeout"
                    );
                    assert_eq!(world.rig.wait(job).state, WaitState::TimedOut);
                    assert_eq!(world.submitted().len(), 1, "{leg}: no submit");
                    continue;
                }
                let cancelled = world.rig.wait(job);
                assert_eq!(cancelled.state, WaitState::Cancelled, "{leg}");
                let mut want = open.clone();
                want.state = WaitState::Cancelled;
                assert_eq!(
                    cancelled, want,
                    "{leg}: the cancel changes the wait's state alone"
                );
                let cancels = putting(&commits, &Key::Wait(job));
                let [cancel] = &cancels[..] else {
                    panic!("{leg}: one commit puts the wait: {cancels:?}");
                };
                let token = world.rig.task(task).0.fencing_token;
                let fence = |guard: &Guard| matches!(guard, Guard::Fence(t, k) if (*t, *k) == (task, token));
                assert!(
                    cancel.guards().iter().any(fence),
                    "{leg}: the cancel commits under the waking lease's fence"
                );
                let puts: Vec<_> = cancel
                    .puts()
                    .iter()
                    .map(|put| put.record().clone())
                    .collect();
                assert_eq!(
                    puts,
                    [Record::Wait(cancelled)],
                    "{leg}: the cancel puts the wait alone"
                );
                assert_eq!(job_lines(&world, task), Vec::<String>::new(), "{leg}");
                let late = world
                    .rig
                    .ports
                    .sandbox()
                    .submit(instance, job, &input.input);
                assert_eq!(
                    late.map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "{leg}: a stalled holder's late submit behind the cancel is refused"
                );
                assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
                assert_eq!(turn(fresh.did(), RequestKind::RunTool).refused, None);
                let RunReply::Correlation(again) = fresh.answered(2) else {
                    panic!("{leg}: the run calls again: {:?}", fresh.answered(2));
                };
                assert_ne!(again, job, "{leg}: a new call takes a new id");
                let submits = world.submitted();
                let made: Vec<_> = submits.iter().map(|s| (s.correlation, s.answer)).collect();
                let refused = Err(PortErrorKind::Refused);
                assert_eq!(
                    made[1..],
                    [(job, refused), (again, Ok(Submitted::New))],
                    "{leg}: one job starts, the new call's"
                );
            }

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            Compute::release(world.rig.ports.compute(), stored.instance).unwrap();
            let open = world.rig.wait(job);
            let mut fresh = world.plain(64);
            fresh.play_with(taker(&input));
            let commits = applied(&fresh);
            let store = fresh.store.clone();
            probed.arm(job, move || store.lose_commit_reply_after(0));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a cancel whose commit answers an error ends the wake"
            );
            let attempts = fresh.store.commit_attempts();
            assert_eq!(
                attempts.last(),
                Some(&Err(CommitError::Unavailable)),
                "the cancel's commit lost its reply: {attempts:?}"
            );
            assert!(fresh.runner.runs().is_empty(), "no run");
            assert!(checkpoint_jobs(&world, task).is_empty(), "no checkpoint");
            assert_eq!(world.submitted().len(), 1, "no submit");
            let cancels = putting(&commits, &Key::Wait(job));
            let [cancel] = &cancels[..] else {
                panic!("one applied commit puts the wait: {cancels:?}");
            };
            let mut cancelled = open;
            cancelled.state = WaitState::Cancelled;
            let puts: Vec<_> = cancel
                .puts()
                .iter()
                .map(|put| put.record().clone())
                .collect();
            assert_eq!(
                puts,
                [Record::Wait(cancelled.clone())],
                "the commit whose reply was lost is the cancel, and it put the wait alone"
            );
            assert_eq!(
                world.rig.wait(job),
                cancelled,
                "the cancel applied: the wait's row differs from the open one by its state alone"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let job = stored.job;
            Compute::release(world.rig.ports.compute(), stored.instance).unwrap();
            let mut fresh = world.plain(64);
            fresh.play_with(taker(&input));
            let puts = fresh.puts.clone();
            probed.arm(job, move || puts.miss_get.store(true, Ordering::SeqCst));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(fresh.did(), PassKind::Started);
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Cancelled,
                "a call with no instance of its limit is cancelled, whatever the blob store holds"
            );
            assert!(
                fresh.puts.miss_get.load(Ordering::SeqCst),
                "the cancel reads no command"
            );
        }

        #[test]
        fn failed_instance_read_ends_the_wake_with_no_submit_and_no_cancel() {
            let seed = tod_seed();
            let name = "failed_instance_read_ends_the_wake_with_no_submit_and_no_cancel";
            let input = tool_input(&mut Stream::new(seed, name));
            let mut world = World::new();
            let stored = dead_call(&world, &input, None);
            let (task, job, instance) = (stored.task, stored.job, stored.instance);
            let compute = HeldFails::over(world.rig.ports.ports().compute);
            world.compute = Some(compute.clone());
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a failed read of the instances ends the wake"
            );
            assert_eq!(
                compute.helds(),
                1,
                "the waking pass read the instances once"
            );
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(fresh.runner.runs().is_empty(), "no run");
            assert!(checkpoint_jobs(&world, task).is_empty(), "no checkpoint");

            world.at(world.expiry(task) + 1);
            fresh.start();
            assert_eq!(
                shape(&world.submitted()[1..]),
                [(instance, job, Ok(Submitted::New))],
                "the next wake serves the call"
            );
            assert_eq!(job_lines(&world, task), [format!("job {job} Live")]);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let job = stored.job;
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let store = fresh.store.clone();
            probed.arm(job, move || {
                store.fail_next_clock(PortErrorKind::Unavailable)
            });
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a failed clock read behind the instances ends the wake"
            );
            assert_eq!(fresh.store.ran().clock_faults, 1, "the clock read failed");
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(fresh.runner.runs().is_empty(), "no run");

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let job = stored.job;
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let puts = fresh.puts.clone();
            probed.arm(job, move || puts.fail_get.store(true, Ordering::SeqCst));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a failed read of the command ends the wake"
            );
            assert!(
                !fresh.puts.fail_get.load(Ordering::SeqCst),
                "the command's read failed"
            );
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(fresh.runner.runs().is_empty(), "no run");

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let commits = applied(&fresh);
            let puts = fresh.puts.clone();
            probed.arm(job, move || puts.miss_get.store(true, Ordering::SeqCst));
            fresh.start();
            assert!(
                !fresh.puts.miss_get.load(Ordering::SeqCst),
                "the blob store answered that it holds no command"
            );
            assert!(probed.sent().is_empty(), "no submit of a missing command");
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty(),
                "no commit puts the wait"
            );
            let entry = IndexEntry::OpenWaitTask(task);
            let jobs_reads = fresh
                .store
                .page_reads()
                .iter()
                .filter(|(read, _)| *read == entry)
                .count();
            assert_eq!(
                jobs_reads, 2,
                "the waking pass reads the jobs again behind a gone report"
            );
            assert_eq!(
                job_lines(&world, task),
                [format!("job {job} Gone")],
                "the wake starts and its checkpoint lists the job gone"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let job = stored.job;
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let mut other = input.input.clone();
            other.push(0xff);
            let puts = fresh.puts.clone();
            probed.arm(job, move || *locked(&puts.other_get) = Some(other));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a command read whose bytes do not hash to the note's command ends the wake"
            );
            assert!(
                locked(&fresh.puts.other_get).is_none(),
                "the read answered other bytes"
            );
            assert!(probed.sent().is_empty(), "other bytes get no job");
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(fresh.runner.runs().is_empty(), "no run");

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let (puts, store) = (fresh.puts.clone(), fresh.store.clone());
            let fail = move || store.fail_get_of(Key::Task(task), PortErrorKind::Unavailable);
            probed.arm(job, move || {
                *locked(&puts.before_get) = Some(Box::new(fail))
            });
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a failed read of the task ahead of the submit ends the wake"
            );
            assert!(
                locked(&fresh.puts.before_get).is_none(),
                "the read of the task failed behind the command's read"
            );
            assert!(probed.sent().is_empty(), "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(fresh.runner.runs().is_empty(), "no run");
        }

        #[test]
        fn wait_settled_behind_the_probe_is_not_submitted() {
            let seed = tod_seed();
            let name = "wait_settled_behind_the_probe_is_not_submitted";
            let input = tool_input(&mut Stream::new(seed, name));
            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let result = arrival("result").with_correlation_id(job);
            probed.arm(job, peer_arrival(&world, result, Some(job)));
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let commits = applied(&fresh);
            fresh.start();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the waking pass probed the job once, gone"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Completed,
                "the wait settled inside the probe and stays settled"
            );
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert!(putting(&commits, &Key::Wait(job)).is_empty(), "no cancel");
            assert_eq!(job_lines(&world, task), Vec::<String>::new());

            for during_read in [false, true] {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let stored = dead_call(&world, &input, None);
                let mut fresh = world.plain(64);
                fresh.play_with(reader(vec![]));
                assert_eq!(fresh.did(), PassKind::Claimed);
                let rig = &world.rig;
                let revoke = peer_put(rig, Record::Scope(rig.scope_record(rig.scope, None, &[])));
                let puts = fresh.puts.clone();
                probed.arm(stored.job, move || {
                    if during_read {
                        *locked(&puts.before_get) = Some(Box::new(revoke));
                    } else {
                        revoke();
                    }
                });
                assert_eq!(fresh.did(), PassKind::Ended(EndCause::NotStarted));
                assert_eq!(fresh.puts.withins().len(), usize::from(during_read));
                assert_eq!(
                    probed.probes(),
                    vec![
                        (ResourceHandle::Job(stored.job), Presence::Gone);
                        1 + usize::from(during_read)
                    ],
                    "a revocation in the probe ends the wake at the denial, ahead of the second \
                     read of the jobs; a revocation inside the command's read ends the repeat \
                     quietly, and the wake reads the jobs again"
                );
                assert_eq!(fresh.puts.gets(), [], "no pass reads the command whole");
                assert_eq!(world.submitted().len(), 1, "no repeat after revocation");
                assert_eq!(world.rig.wait(stored.job).state, WaitState::Open);
            }

            let elsewhere = CompartmentId::of(ScopeId::STORE);
            for change in ["another task", "a note elsewhere", "a wait elsewhere"] {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let stored = dead_call(&world, &input, None);
                let job = stored.job;
                let mut wait = world.rig.wait(job);
                assert_ne!(wait.compartment, elsewhere, "{change}");
                match change {
                    "another task" => {
                        let other = world.task("other");
                        let compute = world.rig.ports.compute();
                        let _ = compute.provision(other, stored.deadline).unwrap();
                        wait.task = other;
                        probed.arm(job, peer_put(&world.rig, Record::Wait(wait)));
                    }
                    "a note elsewhere" => {
                        let id = call_note_id(CallKind::Tool, job, wait.created_at).unwrap();
                        let row = world.rig.row(&Key::Note(id)).into_record();
                        let Record::Note(mut note) = row else {
                            panic!("a note under the call's note key: {row:?}");
                        };
                        note.compartment = elsewhere;
                        world.rig.put(Record::Note(note));
                    }
                    _ => {
                        let blobs = world.rig.ports.ports().blob_store;
                        let _ = blobs.put(elsewhere, &input.input).unwrap();
                        wait.compartment = elsewhere;
                        probed.arm(job, peer_put(&world.rig, Record::Wait(wait)));
                    }
                }
                let mut fresh = world.plain(64);
                fresh.play_with(reader(vec![]));
                let commits = applied(&fresh);
                assert_eq!(fresh.did(), PassKind::Claimed, "{change}");
                let began = match change {
                    "a wait elsewhere" => PassKind::Ended(EndCause::NotStarted),
                    _ => PassKind::Started,
                };
                assert_eq!(
                    fresh.did(),
                    began,
                    "{change}: the run's own reads refuse a wait outside its task's compartment"
                );
                let probes = match change {
                    "a note elsewhere" => vec![],
                    _ => vec![(ResourceHandle::Job(job), Presence::Gone)],
                };
                assert_eq!(
                    probed.probes(),
                    probes,
                    "{change}: a call is probed where its note stands in its wait's compartment"
                );
                assert!(probed.sent().is_empty(), "{change}: no submit");
                assert_eq!(world.submitted().len(), 1, "{change}: no submit");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{change}");
                assert!(
                    putting(&commits, &Key::Wait(job)).is_empty(),
                    "{change}: no cancel"
                );
            }

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let job = stored.job;
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let commits = applied(&fresh);
            assert_eq!(fresh.did(), PassKind::Claimed);
            let mut forged = world.rig.wait(job);
            forged.deadline = forged.created_at;
            world.rig.put(Record::Wait(forged.clone()));
            let _ = fresh.did();
            assert_eq!(
                probed.probes().first(),
                Some(&(ResourceHandle::Job(job), Presence::Gone))
            );
            assert!(
                probed.sent().is_empty(),
                "a wait whose deadline lies at its creation gets no job"
            );
            assert_eq!(world.rig.wait(job), forged, "and no cancel");
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, first) = (stored.task, stored.job);
            let mut stale = world.plain(64);
            stale.play_with(reader(vec![]));
            assert_eq!(stale.did(), PassKind::Claimed);
            let past = Timestamp::from_millis(world.expiry(task) + 1);
            let (successor, store, _) = world.second();
            let clock = world.rig.worker_store();
            let call = input.clone();
            let taken = move || {
                clock.set(past);
                let lease = successor.claim(task).unwrap();
                let records = store.records();
                records.kill_after(records.commits() + 1);
                let called = successor.run_tool(&lease, call);
                assert_eq!(
                    called,
                    Err(KernelError::Unavailable),
                    "the successor's submit failed"
                );
            };
            stale.store.before_get(Key::Task(task), taken);
            world
                .rig
                .ports
                .sandbox()
                .fail_next_submit(PortErrorKind::Unavailable);
            assert_eq!(
                stale.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a holder whose token is no longer the lease's ends its wake behind the jobs' read"
            );
            let waits = world.waits_of(task);
            let theirs: Vec<_> = waits
                .iter()
                .filter(|wait| wait.correlation_id != first)
                .collect();
            let [theirs] = theirs[..] else {
                panic!("the successor stored one call: {waits:?}");
            };
            assert_eq!(
                theirs.state,
                WaitState::Open,
                "the successor's cancel did not land"
            );
            assert!(
                probed.sent().is_empty(),
                "a stale holder's waking pass over a successor's open wait submits nothing"
            );
            let started = world
                .submitted()
                .iter()
                .filter(|s| s.answer == Ok(Submitted::New))
                .count();
            assert_eq!(started, 0, "no job starts for either call");

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, first) = (stored.task, stored.job);
            let (mut stale, pages) = paged_hand(&world, 64);
            stale.play_with(reader(vec![]));
            assert_eq!(stale.did(), PassKind::Claimed);
            let key = Key::Task(task);
            let (claimed, held) = (world.rig.row(&key), stale.store.reads(&key));
            let past = Timestamp::from_millis(world.expiry(task) + 1);
            let (successor, store, _) = world.second();
            let (clock, call) = (world.rig.worker_store(), input.clone());
            let seen = Arc::new(Mutex::new(None));
            let (at_take, reads) = (seen.clone(), stale.store.clone());
            let taken = move || {
                let row = clock.get(&Key::Task(task)).unwrap();
                let read = reads.reads(&Key::Task(task));
                *locked(&at_take) = Some((row, clock.now().unwrap(), read));
                clock.set(past);
                let lease = successor.claim(task).unwrap();
                let records = store.records();
                records.kill_after(records.commits() + 1);
                let called = successor.run_tool(&lease, call);
                assert_eq!(
                    called,
                    Err(KernelError::Unavailable),
                    "the successor's submit failed"
                );
            };
            *locked(&pages.before_page) = Some((IndexEntry::OpenWaitTask(task), Box::new(taken)));
            world
                .rig
                .ports
                .sandbox()
                .fail_next_submit(PortErrorKind::Unavailable);
            assert_eq!(
                stale.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a holder whose lease a successor took inside the jobs' read ends its wake"
            );
            let at_page = locked(&seen).take();
            let (row, now, read) =
                at_page.expect("the successor took the lease inside the read of the task's jobs");
            assert_eq!(
                row.as_ref(),
                Some(&claimed),
                "up to the jobs' read the task's row stood as the holder's claim wrote it"
            );
            let Record::Task(leased) = claimed.into_record() else {
                panic!("a task under the task's key");
            };
            assert!(
                read > held && leased.lease_expires_at.is_some_and(|expiry| now <= expiry),
                "ahead of the jobs' read the waking pass read that row, inside its lease's term"
            );
            assert_ne!(
                world.rig.task(task).0.fencing_token,
                leased.fencing_token,
                "the successor's claim holds the lease"
            );
            assert!(
                stale.store.reads(&key) > read,
                "behind the jobs' read the waking pass read the task's row again"
            );
            let waits = world.waits_of(task);
            let theirs: Vec<_> = waits
                .iter()
                .filter(|wait| wait.correlation_id != first)
                .collect();
            let [theirs] = theirs[..] else {
                panic!("the successor stored one call: {waits:?}");
            };
            assert_eq!(theirs.state, WaitState::Open);
            assert!(
                probed.sent().is_empty(),
                "a lease read ahead of the jobs' read does not carry a repeat: the pass reads the \
                 lease behind the jobs' read and submits neither call"
            );
            let started = world
                .submitted()
                .iter()
                .filter(|s| s.answer == Ok(Submitted::New))
                .count();
            assert_eq!(started, 0, "no job starts for either call");
            let probes = probed.probes();
            let both = [first, theirs.correlation_id];
            let both = both.map(|id| (ResourceHandle::Job(id), Presence::Gone));
            assert!(
                probes.len() == 2 && both.iter().all(|probe| probes.contains(probe)),
                "the jobs' read held the successor's call beside the first, each gone: {probes:?}"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let (peer, store, _) = world.second();
            let cancel = move || {
                let records = store.records();
                records.kill_after(records.commits() + 1);
                let _ = peer.cancel_task(task);
            };
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let puts = fresh.puts.clone();
            probed.arm(job, move || {
                *locked(&puts.before_get) = Some(Box::new(cancel))
            });
            assert_eq!(fresh.did(), PassKind::Claimed);
            let ended = fresh.did();
            assert!(
                matches!(ended, PassKind::Ended(_)),
                "a task cancelled behind the probe starts no run: {ended:?}"
            );
            assert_eq!(
                world.rig.task(task).0.state,
                TaskState::Cancelled,
                "the task's cancel committed inside the command's read"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the cancel's sweep of the waits did not land"
            );
            assert!(
                probed.sent().is_empty(),
                "a task cancelled behind the probe and ahead of the submit gets no job"
            );
            assert_eq!(world.submitted().len(), 1);

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let (peer, store, _) = world.second();
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let seen = Arc::new(Mutex::new(None));
            let (at_cancel, reads) = (seen.clone(), fresh.store.clone());
            let cancel = move || {
                *locked(&at_cancel) = Some(reads.gets().len());
                let records = store.records();
                records.kill_after(records.commits() + 1);
                let _ = peer.cancel_task(task);
            };
            let (puts, rows) = (fresh.puts.clone(), fresh.store.clone());
            let scope = Key::Scope(world.rig.scope);
            let chain = scope.clone();
            probed.arm(job, move || {
                *locked(&puts.before_get) = Some(Box::new(move || rows.after_get(chain, cancel)));
            });
            assert_eq!(fresh.did(), PassKind::Claimed);
            let ended = fresh.did();
            assert!(
                matches!(ended, PassKind::Ended(_)),
                "a task cancelled behind the scope rows' reads starts no run: {ended:?}"
            );
            assert_eq!(
                world.rig.task(task).0.state,
                TaskState::Cancelled,
                "the task's cancel committed between the scope rows' reads and the task's read"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the cancel's sweep of the waits did not land"
            );
            assert_eq!(
                fresh.puts.withins().len(),
                1,
                "the command was read ahead of the cancel"
            );
            assert!(
                probed.sent().is_empty(),
                "a task cancelled behind the scope rows' reads and ahead of the task's read gets no job"
            );
            assert_eq!(world.submitted().len(), 1);
            let at = locked(&seen).take();
            let at = at.expect("the cancel ran behind a read of the scope row");
            let gets = fresh.store.gets();
            assert_eq!(
                (gets.get(at - 1), gets.get(at)),
                (Some(&scope), Some(&Key::Task(task))),
                "the cancel fell behind the last read of the chain's scope rows, and the next read is \
                 the task's row"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let other = world.task("foreign");
            let (holder, _, _) = world.second();
            let lease = holder.claim(other).unwrap();
            let sandbox = world.rig.ports.sandbox();
            sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
            let foreign = holder.run_tool(&lease, input.clone()).unwrap();
            let row = world.rig.row(&Key::Wait(foreign));
            let (mut fresh, pages) = paged_hand(&world, 64);
            *locked(&pages.foreign) = Some((IndexEntry::OpenWaitTask(task), row));
            fresh.play_with(reader(vec![]));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a page of the task's jobs that holds another task's row fails the jobs read"
            );
            assert!(
                probed
                    .probes()
                    .iter()
                    .all(|(handle, _)| *handle == ResourceHandle::Job(job)),
                "another task's open wait in the task's page is not probed: {:?}",
                probed.probes()
            );
            assert!(
                Key::Wait(job) < Key::Wait(foreign),
                "the task's own row sorts ahead of the other task's row in the page"
            );
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the jobs' read probes the task's own row once, ahead of the other task's row, and \
                 refuses the page at that row"
            );
            assert!(probed.sent().is_empty(), "and no call is served");
            assert_eq!(world.rig.wait(foreign).state, WaitState::Open);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            *locked(&pages.foreign) = None;
            world.at(world.expiry(task) + 1);
            fresh.start();
            let sent: Vec<_> = probed.sent().iter().map(|(_, id, _)| *id).collect();
            assert_eq!(
                sent,
                [job],
                "with a page in the port's contract the task's own call is served"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            let mut closed = world.rig.wait(job);
            closed.correlation_id = world.rig.correlation();
            closed.state = WaitState::Cancelled;
            let key = Key::Wait(closed.correlation_id);
            world.rig.put(Record::Wait(closed));
            let row = world.rig.row(&key);
            let (mut fresh, pages) = paged_hand(&world, 64);
            *locked(&pages.foreign) = Some((IndexEntry::OpenWaitTask(task), row));
            fresh.play_with(reader(vec![]));
            assert_eq!(fresh.did(), PassKind::Claimed);
            assert_eq!(
                fresh.did(),
                PassKind::Ended(EndCause::NotStarted),
                "a page of the task's jobs that holds a wait of the task that is not open fails the jobs read"
            );
            assert!(
                Key::Wait(job) < key,
                "the open row sorts ahead of the closed one in the page"
            );
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the jobs' read probes the open row once, ahead of the closed one, and refuses the \
                 page at that row"
            );
            assert!(probed.sent().is_empty(), "and no call is served");
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert!(fresh.runner.runs().is_empty(), "no run");
        }

        #[test]
        fn restarted_host_cancels_a_parked_call_and_the_task_finishes() {
            let seed = tod_seed();
            let name = "restarted_host_cancels_a_parked_call_and_the_task_finishes";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let start = draws.between(START, START + LEASE_TERM_MS);
            let mut world = World::new();
            let (task, job, kept) = parked_call(&world, "parked", &input, false);
            let expiry = kept.expires_at.as_millis();
            assert_eq!(
                expiry,
                START + LEASE_TERM_MS,
                "the kept lease expires one lease term after the claim"
            );
            world.at(start);
            let parked = world.rig.task(task).0;
            let open = world.rig.wait(job);
            let (probed, sandbox, compute) = restart(&mut world);
            let mut second = world.plain(64);
            second.play_with(taker(&input));
            let commits = applied(&second);
            assert_eq!(
                second.did(),
                PassKind::Idle,
                "the kept lease stands until its expiry"
            );
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the first take-in probes the parked call"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Cancelled,
                "the walk cancels the wait of a call whose job and instance are lost"
            );
            let row = world.rig.task(task).0;
            assert_eq!(row.state, TaskState::Pending);
            let lease = |row: &Task| (row.lease_holder, row.lease_expires_at, row.fencing_token);
            assert_eq!(
                lease(&row),
                lease(&parked),
                "the task keeps the lease its park kept"
            );
            let cancels = putting(&commits, &Key::Wait(job));
            let [cancel] = &cancels[..] else {
                panic!("one commit puts the wait: {cancels:?}");
            };
            let fenced = |guard: &Guard| matches!(guard, Guard::Fence(..));
            assert!(
                !cancel.guards().iter().any(fenced),
                "the walk's cancel holds no fence"
            );
            let mut keys: Vec<_> = cancel.puts().iter().map(|put| put.key()).collect();
            assert_eq!(
                keys,
                [Key::Task(task), Key::Wait(job)],
                "the cancel puts the task ahead of the wait"
            );
            keys.sort();
            let mut want = vec![Key::Task(task), Key::Wait(job)];
            want.sort();
            assert_eq!(keys, want, "the cancel puts the task and the wait");
            let mut pending = parked.clone();
            pending.state = TaskState::Pending;
            let mut cancelled = open.clone();
            cancelled.state = WaitState::Cancelled;
            assert_eq!(row, pending, "the cancel changes the task's state alone");
            assert_eq!(
                world.rig.wait(job),
                cancelled,
                "the cancel changes the wait's state alone"
            );
            let records: Vec<_> = cancel
                .puts()
                .iter()
                .map(|put| put.record().clone())
                .collect();
            assert!(
                records.contains(&Record::Task(pending))
                    && records.contains(&Record::Wait(cancelled)),
                "the cancel puts those rows: {records:?}"
            );

            world.at(expiry + 1);
            second.start();
            assert_eq!(turn(second.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(context) = second.answered(1) else {
                panic!("a wake context: {:?}", second.answered(1));
            };
            let read: Vec<_> = context
                .waits
                .iter()
                .map(|w| (w.correlation_id, w.state))
                .collect();
            assert_eq!(
                read,
                [(job, WaitState::Cancelled)],
                "the run reads the cancel"
            );
            assert_eq!(turn(second.did(), RequestKind::RunTool).refused, None);
            let RunReply::Correlation(again) = second.answered(2) else {
                panic!("the run calls again: {:?}", second.answered(2));
            };
            assert_ne!(again, job, "a new call takes a new id");
            let live = compute.live();
            let [(owner, held)] = &live[..] else {
                panic!("the new call provisions one instance: {live:?}");
            };
            assert_eq!((*owner, held.until), (task, world.rig.wait(again).deadline));
            let made: Vec<_> = sandbox
                .submitted()
                .iter()
                .map(|s| (s.correlation, s.answer))
                .collect();
            assert_eq!(made, [(again, Ok(Submitted::New))]);
            assert_eq!(second.did(), PassKind::Ended(EndCause::Parked));
            world.push(sandbox.finish(again, &result));
            assert_eq!(second.did(), PassKind::Claimed);
            assert_eq!(second.did(), PassKind::Started);
            assert_eq!(turn(second.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(second.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(world.rig.task(task).0.state, TaskState::Done);
            let done = world.rig.observer().now().unwrap().as_millis();
            assert!(
                done - start <= LEASE_TERM_MS + 1,
                "the task finishes inside one lease term and one millisecond of the second worker's start"
            );
            assert!(
                done < world.rig.wait(job).deadline.as_millis(),
                "the task finishes ahead of the lost call's deadline"
            );
        }

        /// When the parked call's stored command reads absent, `take_in()` reports `[Key::Wait(job)]` in `lost`
        /// and the wait stays `WaitState::Open`.
        #[test]
        fn walk_reports_an_absent_command_and_leaves_the_parked_call_open_and_unmade() {
            let seed = tod_seed();
            let name =
                "a_parked_call_whose_stored_command_reads_absent_does_not_stay_open_and_unmade";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let world = World::new();
            let (task, job, _) = parked_call(&world, "unmade", &input, true);
            let submits = shape(&world.submitted());
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.puts.miss_get.store(true, Ordering::SeqCst);
            let took = walker.worker.take_in();
            let mut want = TakeIn::default();
            want.lost = vec![Key::Wait(job)];
            assert_eq!(took, want);
            let cap = MAX_FRAME_BODY_LEN as u64;
            let command = ContentHash::of(&input.input);
            assert_eq!(walker.puts.withins(), [(command, cap, Bounded::Absent)]);
            assert_eq!(shape(&world.submitted()), submits, "no submit");
            let keys = |commit: &Transaction| commit.puts().iter().map(|put| put.key()).collect();
            let put: Vec<Vec<Key>> = locked(&commits).iter().map(keys).collect();
            let cursor = Key::SourceCursor(world.rig.source.clone());
            assert_eq!(
                put,
                [vec![cursor]],
                "the walker commits the intake's cursor alone"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);

            let world = World::new();
            let (first, named, _) = parked_call(&world, "named", &input, true);
            world.at(START + 1);
            let mut changed = input.clone();
            changed.input.push(1);
            let (second, unread, _) = parked_call(&world, "unread", &changed, true);
            world.at(START + 2);
            let mut last = input.clone();
            last.input.push(2);
            let (third, behind, _) = parked_call(&world, "behind", &last, true);
            let deadline = |job: CorrelationId| world.rig.wait(job).deadline;
            assert!(deadline(named) < deadline(unread) && deadline(unread) < deadline(behind));
            let submits = shape(&world.submitted());
            let mut walker = world.plain(64);
            let other = b"other bytes".to_vec();
            let wrong = other.len();
            for (job, answer) in [(named, None), (unread, Some(other)), (behind, None)] {
                let puts = walker.puts.clone();
                walker
                    .store
                    .before_get(Key::Wait(job), move || match answer {
                        Some(bytes) => *locked(&puts.other_get) = Some(bytes),
                        None => puts.miss_get.store(true, Ordering::SeqCst),
                    });
            }
            let took = walker.worker.take_in();
            let mut want = TakeIn::default();
            want.lost = vec![Key::Wait(named), Key::Wait(behind)];
            assert_eq!(took, want, "each absent command once, in the walk's order");
            let read = |call: &ToolRequest, kept| (ContentHash::of(&call.input), cap, kept);
            assert_eq!(
                walker.puts.withins(),
                [
                    read(&input, Bounded::Absent),
                    read(&changed, Bounded::Within(wrong)),
                    read(&last, Bounded::Absent),
                ],
                "the walk goes on past each call it names"
            );
            assert_eq!(shape(&world.submitted()), submits, "no submit");
            for (task, job) in [(first, named), (second, unread), (third, behind)] {
                assert_eq!(world.rig.wait(job).state, WaitState::Open);
                assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            }
            let kept = walker.worker.take_lost();
            assert_eq!(kept, [Key::Wait(named), Key::Wait(behind)]);
            assert_eq!(walker.worker.take_lost(), []);
        }

        #[test]
        fn walk_reports_an_absent_command_when_another_wait_wakes_the_task() {
            let world = World::new();
            let input = tool_input(&mut Stream::new(tod_seed(), "walk racing a wake"));
            let task = world.task("two waits");
            let (peer, _, _) = world.second();
            let lease = peer.claim(task).unwrap();
            let other = world.rig.correlation();
            peer.register_wait(&lease, wait_on(other, START + 1))
                .unwrap();
            world
                .rig
                .ports
                .sandbox()
                .fail_next_submit(PortErrorKind::OutcomeUnknown);
            let job = peer.run_tool(&lease, input.clone()).unwrap();
            park(&peer, &lease);
            let submits = world.submitted();
            let mut walker = world.plain(64);
            let clock = world.rig.worker_store();
            walker.store.before_get(Key::Wait(job), move || {
                clock.set(Timestamp::from_millis(START + 1));
                assert_eq!(
                    peer.settle_wait(other, Settlement::Timeout),
                    Ok(SettleOutcome::Settled)
                );
            });
            walker.puts.miss_get.store(true, Ordering::SeqCst);
            let took = walker.worker.take_in();
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.submitted(), submits);
            assert_eq!(
                walker.puts.withins(),
                [(
                    ContentHash::of(&input.input),
                    MAX_FRAME_BODY_LEN as u64,
                    Bounded::Absent
                )]
            );
            assert_eq!(took.lost, [Key::Wait(job)]);
        }

        #[test]
        fn next_walk_submits_a_parked_call_whose_first_submit_was_lost() {
            let seed = tod_seed();
            let name = "next_walk_submits_a_parked_call_whose_first_submit_was_lost";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let count = draws.between(1, 4);
            let mut inside: Vec<u64> = (0..count)
                .map(|_| draws.between(1, LEASE_TERM_MS - 2))
                .collect();
            inside.sort_unstable();
            inside.push(LEASE_TERM_MS - 1);
            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let mut walker = world.plain(64);
            walker.worker.take_in();
            world.at(START + 1);
            let (task, job, _) = parked_call(&world, "lost", &input, true);
            assert_eq!(
                world.rig.wait(job).created_at.as_millis(),
                START + 1,
                "the call's deadline lies one millisecond past the bound of the walk that ended at START"
            );
            let first = shape(&world.submitted());
            let [(instance, id, answer)] = first[..] else {
                panic!("the call made one submit: {first:?}");
            };
            assert_eq!((id, answer), (job, Err(PortErrorKind::OutcomeUnknown)));
            for step in inside {
                world.at(START + step);
                walker.worker.take_in();
                assert!(
                    probed.probes().is_empty(),
                    "no probe inside the period, {step} ms into it"
                );
                assert!(
                    probed.sent().is_empty(),
                    "no submit {step} ms into the period"
                );
            }
            world.at(START + LEASE_TERM_MS);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "one probe at the period's end"
            );
            assert_eq!(
                probed.sent(),
                [(instance, job, input.input.clone())],
                "one repeat under the stored id with the stored command"
            );
            assert_eq!(world.submitted()[1].answer, Ok(Submitted::New));
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);

            let world = World::new();
            let mut walker = world.plain(64);
            let reads = |walker: &Hand| walker.store.due_reads(DueIndex::OpenWaitDeadline);
            world.at(u64::MAX - 1);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                2,
                "the due walk's page and a short page of the walk"
            );
            world.at(u64::MAX);
            walker.worker.take_in();
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                4,
                "at the clock's ceiling a walk that ended one millisecond before is not due"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, inside, _) = parked_call(&world, "at the bound", &input, true);
            let bound = world.rig.wait(inside).deadline;
            assert_eq!(
                bound.as_millis(),
                START + SANDBOX_TERM_MS,
                "the call's deadline lies one sandbox term past START, the bound of a walk that starts there"
            );
            let mut own = input.clone();
            own.input.push(1);
            let task = world.task("past the bound");
            let later = Timestamp::from_millis(bound.as_millis() + 1);
            let beyond = world.rig.ports.compute().provision(task, later).unwrap();
            let (holder, _, _) = world.second();
            let lease = holder.claim(task).unwrap();
            let sandbox = world.rig.ports.sandbox();
            sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
            let outside = holder.run_tool(&lease, own.clone()).unwrap();
            park(&holder, &lease);
            let parked = world.rig.wait(outside);
            assert_eq!(
                (parked.deadline, parked.state, world.rig.task(task).0.state),
                (later, WaitState::Open, TaskState::Waiting),
                "ahead of the first walk a parked call stands one millisecond past that bound"
            );
            let first = world.submitted()[0].instance;
            let note = call_note_id(CallKind::Tool, outside, parked.created_at).unwrap();
            let mut walker = world.plain(64);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(inside), Presence::Gone)],
                "a walk that starts at START visits the call whose deadline lies at its bound, and no \
                 call one millisecond past it"
            );
            assert_eq!(probed.sent(), [(first, inside, input.input.clone())]);
            assert_eq!(
                (
                    walker.store.reads(&Key::Task(task)),
                    walker.store.reads(&Key::Note(note))
                ),
                (0, 0),
                "that walk reads neither the task nor the note of the call past its bound"
            );
            world.at(START + LEASE_TERM_MS);
            walker.worker.take_in();
            assert_eq!(
                probed.probes()[1..],
                [
                    (ResourceHandle::Job(inside), Presence::Live),
                    (ResourceHandle::Job(outside), Presence::Gone)
                ],
                "the next walk's bound lies past the call's deadline, and that walk visits it"
            );
            assert_eq!(probed.sent()[1..], [(beyond, outside, own.input.clone())]);
        }

        #[test]
        fn walk_leaves_running_tasks_other_waits_and_live_jobs() {
            let seed = tod_seed();
            let name = "walk_leaves_running_tasks_other_waits_and_live_jobs";
            let input = tool_input(&mut Stream::new(seed, name));
            let states = [
                "running",
                "pending",
                "registered",
                "question",
                "live",
                "unknown",
                "half a lease",
            ];
            for state in states {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let (task, wait) = match state {
                    "running" => {
                        let stored = dead_call(&world, &input, None);
                        (stored.task, stored.job)
                    }
                    "registered" => {
                        let task = world.task(state);
                        let (holder, _, _) = world.second();
                        let lease = holder.claim(task).unwrap();
                        let awaited = world.rig.correlation();
                        holder
                            .register_wait(&lease, wait_on(awaited, START + LONG))
                            .unwrap();
                        park(&holder, &lease);
                        (task, awaited)
                    }
                    "pending" => {
                        let (task, job, _) = parked_call(&world, state, &input, true);
                        let mut woken = world.rig.task(task).0;
                        woken.state = TaskState::Pending;
                        world.rig.put(Record::Task(woken));
                        (task, job)
                    }
                    "question" => {
                        let task = world.task(state);
                        let (holder, _, _) = world.second();
                        let lease = holder.claim(task).unwrap();
                        let text = Statement::new("which build?").unwrap();
                        let asked = holder.ask_person(&lease, Question::new(text)).unwrap();
                        park(&holder, &lease);
                        world.at(world.rig.wait(asked).deadline.as_millis() - 1);
                        (task, asked)
                    }
                    "half a lease" => {
                        let (task, job, _) = parked_call(&world, state, &input, true);
                        let mut half = world.rig.task(task).0;
                        half.lease_expires_at = None;
                        world.rig.put(Record::Task(half));
                        (task, job)
                    }
                    _ => {
                        let (task, job, _) = parked_call(&world, state, &input, false);
                        (task, job)
                    }
                };
                if state == "unknown" {
                    world.rig.ports.sandbox().sever();
                }
                let (submits, row) = (world.submitted(), world.rig.row(&Key::Task(task)));
                let mut walker = world.plain(64);
                walker.worker.take_in();
                let want = match state {
                    "live" => vec![(ResourceHandle::Job(wait), Presence::Live)],
                    "unknown" => vec![(ResourceHandle::Job(wait), Presence::Unknown)],
                    _ => vec![],
                };
                assert_eq!(
                    probed.probes(),
                    want,
                    "{state}: the walk probes a parked tool call alone"
                );
                assert_eq!(
                    world.submitted(),
                    submits,
                    "{state}: the walk submits nothing"
                );
                assert_eq!(world.rig.wait(wait).state, WaitState::Open, "{state}");
                assert_eq!(
                    world.rig.row(&Key::Task(task)),
                    row,
                    "{state}: the task's row stands"
                );
                let created = world.rig.wait(wait).created_at;
                let note = call_note_id(CallKind::Tool, wait, created).unwrap();
                let parked = !["running", "pending", "half a lease"].contains(&state);
                assert_eq!(
                    walker.store.reads(&Key::Note(note)),
                    usize::from(parked),
                    "{state}: the walk's page holds the wait, and the walk reads the tool-call note of a \
                     well-formed parked task's wait alone"
                );
            }
        }

        #[test]
        fn walk_serves_nothing_for_a_task_or_a_wait_that_moved_behind_the_probe() {
            let seed = tod_seed();
            let name = "walk_serves_nothing_for_a_task_or_a_wait_that_moved_behind_the_probe";
            let input = tool_input(&mut Stream::new(seed, name));

            let mut world = World::new();
            let task = world.task("woken");
            let (holder, _, _) = world.second();
            let lease = holder.claim(task).unwrap();
            let job = holder.run_tool(&lease, input.clone()).unwrap();
            let awaited = world.rig.correlation();
            let other = wait_on(awaited, START + LONG);
            holder.register_wait(&lease, other).unwrap();
            park(&holder, &lease);
            let (probed, _, _) = restart(&mut world);
            let woke = arrival("woke").with_correlation_id(awaited);
            probed.arm(job, peer_arrival(&world, woke, Some(awaited)));
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            let parked = world.rig.row(&Key::Task(task));
            let mut woken = world.rig.task(task).0;
            woken.state = TaskState::Pending;
            let row = Versioned::new(Record::Task(woken), parked.version() + 1);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(awaited).state,
                WaitState::Completed,
                "the task's other wait settled inside the probe"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "a task that woke behind the probe keeps its wait"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);
            assert_eq!(
                world.rig.row(&Key::Task(task)),
                row,
                "a task that woke behind the probe keeps the row of its wake"
            );
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty()
                    && putting(&commits, &Key::Task(task)).is_empty(),
                "the walk writes neither the woken task's row nor its wait"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "cancelled", &input, true);
            let (peer, _, _) = world.second();
            let closed = Arc::new(Mutex::new(None));
            let read = closed.clone();
            let observer = world.rig.worker_store();
            probed.arm(job, move || {
                peer.cancel_task(task).unwrap();
                let row = observer.get(&Key::Wait(job)).unwrap();
                *locked(&read) = Some(row.expect("the cancelled wait's row"));
            });
            let submits = world.submitted();
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Cancelled,
                "the task's cancel settled the wait inside the probe"
            );
            assert_eq!(
                world.submitted(),
                submits,
                "a wait that left open behind the probe gets no submit"
            );
            let closed = locked(&closed)
                .take()
                .expect("the hook read the wait's row behind the cancel");
            assert_eq!(
                world.rig.row(&Key::Wait(job)),
                closed,
                "the walk leaves the wait's row as the cancel inside the probe wrote it"
            );
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty()
                    && putting(&commits, &Key::Task(task)).is_empty(),
                "no commit of the walker puts the wait that the cancel closed or its task"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "cancelled, wait open", &input, true);
            let (peer, store, _) = world.second();
            probed.arm(job, move || {
                let records = store.records();
                records.kill_after(records.commits() + 1);
                let _ = peer.cancel_task(task);
            });
            let (submits, live) = (world.submitted(), world.live());
            let mut walker = world.plain(64);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.task(task).0.state,
                TaskState::Cancelled,
                "the task's cancel committed inside the probe"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the cancel's sweep of the waits did not land"
            );
            let limit = world.rig.wait(job).deadline;
            assert!(
                matches!(&live[..], [(owner, held)] if (*owner, held.until) == (task, limit))
                    && world.live() == live,
                "the call's instance stands, so the rule is at its repeat"
            );
            assert!(
                walker.puts.withins().is_empty() && walker.puts.gets().is_empty(),
                "the repeat for a cancelled task ends ahead of the command's read"
            );
            assert!(probed.sent().is_empty(), "no submit for a cancelled task");
            assert_eq!(world.submitted(), submits);

            let mut world = World::new();
            let (task, job, kept) = parked_call(&world, "claimed", &input, false);
            world.at(kept.expires_at.as_millis() + 1);
            let (probed, _, _) = restart(&mut world);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            let (peer, _, _) = world.second();
            let granted = Arc::new(Mutex::new(None));
            let grant = granted.clone();
            let claim = move || *locked(&grant) = Some(peer.claim(task));
            let store = walker.store.clone();
            probed.arm(job, move || store.before_commit(claim));
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            let lease = locked(&granted)
                .take()
                .expect("a claim ran at the walk's commit");
            let lease = lease.expect("the claim takes the parked task over");
            let attempts = walker.store.commit_attempts();
            let conflicts = attempts.iter().filter(|attempt| attempt.is_err()).count();
            assert!(
                conflicts == 1 && matches!(attempts.last(), Some(Err(CommitError::Conflict(_)))),
                "the walk's cancel met the claim at its commit: {attempts:?}"
            );
            let row = world.rig.task(task).0;
            assert_eq!(
                (row.state, row.fencing_token),
                (TaskState::Running, lease.token),
                "the claim stands"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the cancel plans again and leaves a running task's wait"
            );
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "moved", &input, true);
            let other = world.task("other");
            let mut wait = world.rig.wait(job);
            let compute = world.rig.ports.compute();
            let _ = compute.provision(other, wait.deadline).unwrap();
            wait.task = other;
            probed.arm(job, peer_put(&world.rig, Record::Wait(wait)));
            let (submits, row) = (world.submitted(), world.rig.row(&Key::Task(task)));
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.submitted(),
                submits,
                "a wait moved to another task behind the probe gets no submit"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(
                world.rig.row(&Key::Task(task)),
                row,
                "the parked task's row stands"
            );
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "moved at the cancel", &input, false);
            let other = world.task("other");
            let (holder, _, _) = world.second();
            let lease = holder.claim(other).unwrap();
            let awaited = world.rig.correlation();
            holder
                .register_wait(&lease, wait_on(awaited, START + LONG))
                .unwrap();
            park(&holder, &lease);
            let mut moved = world.rig.wait(job);
            moved.task = other;
            let mv = peer_put(&world.rig, Record::Wait(moved));
            let (probed, _, _) = restart(&mut world);
            let (mut walker, gets) = paged_hand(&world, 64);
            let commits = applied(&walker);
            let rows = |world: &World| {
                let row = |task: TaskId| world.rig.row(&Key::Task(task));
                (row(task), row(other))
            };
            let before = rows(&world);
            let again = gets.clone();
            let at_cancel = move || again.arm(Key::Wait(job), mv);
            probed.arm(job, move || gets.arm(Key::Wait(job), at_cancel));
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            let wait = world.rig.wait(job);
            assert_eq!(
                (wait.task, wait.state),
                (other, WaitState::Open),
                "a wait moved to another task inside the cancel's plan is not cancelled"
            );
            assert_eq!(rows(&world), before, "neither task's row changes");
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            for timing in ["at the cancel's read", "at the cancel's commit"] {
                let mut world = World::new();
                let (task, job, _) = parked_call(&world, timing, &input, false);
                let mut moved = world.rig.wait(job);
                moved.deadline = Timestamp::from_millis(moved.deadline.as_millis() + 1);
                let mv = peer_put(&world.rig, Record::Wait(moved.clone()));
                let (probed, _, _) = restart(&mut world);
                let (mut walker, gets) = paged_hand(&world, 64);
                let commits = applied(&walker);
                let row = world.rig.row(&Key::Task(task));
                if timing == "at the cancel's read" {
                    let again = gets.clone();
                    let at_cancel = move || again.arm(Key::Wait(job), mv);
                    probed.arm(job, move || gets.arm(Key::Wait(job), at_cancel));
                } else {
                    let store = walker.store.clone();
                    probed.arm(job, move || store.before_commit(mv));
                }
                walker.worker.take_in();
                assert_eq!(
                    probed.probes(),
                    [(ResourceHandle::Job(job), Presence::Gone)],
                    "{timing}"
                );
                assert_eq!(
                    world.rig.wait(job),
                    moved,
                    "{timing}: a wait whose deadline moved behind the rule's judgment is not cancelled"
                );
                assert_eq!(
                    world.rig.row(&Key::Task(task)),
                    row,
                    "{timing}: the task's row stands"
                );
                assert!(putting(&commits, &Key::Wait(job)).is_empty(), "{timing}");
                if timing == "at the cancel's commit" {
                    let attempts = walker.store.commit_attempts();
                    assert!(
                        matches!(attempts.last(), Some(Err(CommitError::Conflict(_)))),
                        "{timing}: the first commit met the move and the plan ended with none: {attempts:?}"
                    );
                }
            }

            let elsewhere = CompartmentId::of(ScopeId::STORE);
            for change in ["a note elsewhere", "a wait elsewhere"] {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let (task, job, _) = parked_call(&world, change, &input, true);
                let mut wait = world.rig.wait(job);
                assert_ne!(wait.compartment, elsewhere, "{change}");
                if change == "a note elsewhere" {
                    let id = call_note_id(CallKind::Tool, job, wait.created_at).unwrap();
                    let row = world.rig.row(&Key::Note(id)).into_record();
                    let Record::Note(mut note) = row else {
                        panic!("a note under the call's note key: {row:?}");
                    };
                    note.compartment = elsewhere;
                    world.rig.put(Record::Note(note));
                } else {
                    let blobs = world.rig.ports.ports().blob_store;
                    let _ = blobs.put(elsewhere, &input.input).unwrap();
                    wait.compartment = elsewhere;
                    probed.arm(job, peer_put(&world.rig, Record::Wait(wait)));
                }
                let (submits, row) = (world.submitted(), world.rig.row(&Key::Task(task)));
                let mut walker = world.plain(64);
                let commits = applied(&walker);
                walker.worker.take_in();
                let probes = match change {
                    "a note elsewhere" => vec![],
                    _ => vec![(ResourceHandle::Job(job), Presence::Gone)],
                };
                assert_eq!(probed.probes(), probes, "{change}");
                assert_eq!(
                    world.submitted(),
                    submits,
                    "{change}: the walk submits nothing"
                );
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{change}");
                assert_eq!(
                    world.rig.row(&Key::Task(task)),
                    row,
                    "{change}: the task's row stands"
                );
                assert!(putting(&commits, &Key::Wait(job)).is_empty(), "{change}");
            }

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "forged deadline", &input, false);
            let mut forged = world.rig.wait(job);
            forged.deadline = forged.created_at;
            let forge = peer_put(&world.rig, Record::Wait(forged.clone()));
            let (probed, _, _) = restart(&mut world);
            probed.arm(job, forge);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job),
                forged,
                "a wait whose deadline lies at its creation gets no cancel from the walk"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "half at the cancel", &input, false);
            let mut half = world.rig.task(task).0;
            half.lease_expires_at = None;
            let plant = peer_put(&world.rig, Record::Task(half.clone()));
            let (probed, _, _) = restart(&mut world);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            let store = walker.store.clone();
            probed.arm(job, move || store.before_get(Key::Task(task), plant));
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "a task whose lease reads half written at the cancel's read gets no cancel"
            );
            assert_eq!(
                world.rig.task(task).0,
                half,
                "the walk leaves that row as it stands"
            );
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let (task, job, kept) = parked_call(&world, "parked again", &input, false);
            world.at(kept.expires_at.as_millis() + 1);
            let (probed, _, _) = restart(&mut world);
            let mut walker = world.plain(64);
            let (peer, _, _) = world.second();
            let granted = Arc::new(Mutex::new(None));
            let grant = granted.clone();
            let observer = world.rig.worker_store();
            let reparked = move || {
                let lease = peer.claim(task).unwrap();
                park(&peer, &lease);
                let row = observer
                    .get(&Key::Task(task))
                    .unwrap()
                    .expect("the parked row");
                let Record::Task(row) = row.into_record() else {
                    panic!("a task under the task's key");
                };
                *locked(&grant) = Some((lease, row));
            };
            let open = world.rig.wait(job);
            let store = walker.store.clone();
            probed.arm(job, move || store.before_commit(reparked));
            walker.worker.take_in();
            let (lease, second) = locked(&granted)
                .take()
                .expect("a claim and a park ran at the walk's commit");
            let attempts = walker.store.commit_attempts();
            let conflicts = attempts.iter().filter(|attempt| attempt.is_err()).count();
            assert!(
                conflicts == 1 && matches!(attempts.last(), Some(Ok(()))),
                "the walk's cancel met the park at its commit, planned again and committed: {attempts:?}"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Cancelled);
            let row = world.rig.task(task).0;
            assert_eq!(
                (row.state, row.fencing_token, row.lease_expires_at),
                (TaskState::Pending, lease.token, Some(lease.expires_at)),
                "the cancel keeps the lease of the second park"
            );
            let mut pending = second;
            pending.state = TaskState::Pending;
            assert_eq!(
                row, pending,
                "the cancel changes the second park's row by its state alone"
            );
            let mut cancelled = open;
            cancelled.state = WaitState::Cancelled;
            assert_eq!(
                world.rig.wait(job),
                cancelled,
                "and the wait by its state alone"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "completed", &input, true);
            let result = arrival("result").with_correlation_id(job);
            let settle = peer_arrival(&world, result, Some(job));
            let closed = Arc::new(Mutex::new(None));
            let read = closed.clone();
            let observer = world.rig.worker_store();
            probed.arm(job, move || {
                settle();
                let row = observer.get(&Key::Wait(job)).unwrap();
                *locked(&read) = Some(row.expect("the settled wait's row"));
            });
            let submits = world.submitted();
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                (world.rig.wait(job).state, world.rig.task(task).0.state),
                (WaitState::Completed, TaskState::Pending),
                "the wait settled inside the probe and its task woke"
            );
            assert_eq!(
                world.submitted(),
                submits,
                "a wait that settled behind the walk's probe is not submitted, beside a task that is not cancelled"
            );
            let closed = locked(&closed)
                .take()
                .expect("the hook read the wait's row behind the settle");
            assert_eq!(
                world.rig.row(&Key::Wait(job)),
                closed,
                "the walk leaves the wait's row as the settle inside the probe wrote it"
            );
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty()
                    && putting(&commits, &Key::Task(task)).is_empty(),
                "no commit of the walker puts the wait that the settle closed or its task"
            );
        }

        #[test]
        fn walk_reads_a_page_a_take_in_and_reaches_a_call_behind_the_first() {
            let seed = tod_seed();
            let name = "walk_reads_a_page_a_take_in_and_reaches_a_call_behind_the_first";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let fillers = draws.between(16, 31);
            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "behind", &input, true);
            let filler = world.rig.task(world.task("filler")).0;
            for n in 0..fillers {
                let wait = Wait::new(
                    world.rig.correlation(),
                    filler.id,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(START + LONG + n),
                    CancelRule::WithTask,
                    filler.scope,
                    filler.compartment,
                    world.rig.at(),
                );
                world.rig.put(Record::Wait(wait));
            }
            assert!(world.rig.wait(job).deadline.as_millis() > START + LONG + fillers);
            let mut walker = world.plain(64);
            let reads = |walker: &Hand| walker.store.due_reads(DueIndex::OpenWaitDeadline);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                2,
                "the due walk's page and one page of the walk"
            );
            assert!(
                probed.probes().is_empty(),
                "the first page holds open waits of a task that is not parked"
            );
            walker.worker.take_in();
            assert_eq!(reads(&walker), 4, "one page of the walk a take-in");
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the second page reaches the call"
            );
            let instance = world.submitted()[0].instance;
            assert_eq!(probed.sent(), [(instance, job, input.input.clone())]);
            assert_eq!(world.submitted()[1].answer, Ok(Submitted::New));

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "pinned", &input, true);
            let term = world.rig.wait(job).deadline.as_millis() - START;
            let filler = world.rig.task(world.task("filler")).0;
            let wait_at = |deadline: u64| {
                let wait = Wait::new(
                    world.rig.correlation(),
                    filler.id,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(deadline),
                    CancelRule::WithTask,
                    filler.scope,
                    filler.compartment,
                    world.rig.at(),
                );
                world.rig.put(Record::Wait(wait));
            };
            for n in 0..16 {
                wait_at(START + LONG + n);
            }
            let mut walker = world.plain(64);
            let reads = |walker: &Hand| walker.store.due_reads(DueIndex::OpenWaitDeadline);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                2,
                "the due walk's page and a full first page"
            );
            world.at(START + 17);
            for n in 1..=16 {
                wait_at(START + term + n);
            }
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the second page reaches the call"
            );
            world.at(START + 18);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                5,
                "waits whose deadline lies past the bound of the walk's first page stay out of the walk, \
                 so its second page is short and ends it"
            );
            world.at(START + LEASE_TERM_MS + 5);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                6,
                "a period counts from the short page that ended the walk, not from its first page"
            );
            world.at(START + 17 + LEASE_TERM_MS);
            walker.worker.take_in();
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [
                    (ResourceHandle::Job(job), Presence::Gone),
                    (ResourceHandle::Job(job), Presence::Live)
                ],
                "the next walk probes the call again"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "unread", &input, true);
            let filler = world.rig.task(world.task("filler")).0;
            for n in 0..16 {
                let wait = Wait::new(
                    world.rig.correlation(),
                    filler.id,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(START + LONG + n),
                    CancelRule::WithTask,
                    filler.scope,
                    filler.compartment,
                    world.rig.at(),
                );
                world.rig.put(Record::Wait(wait));
            }
            let mut walker = world.plain(64);
            let reads = |walker: &Hand| walker.store.due_reads(DueIndex::OpenWaitDeadline);
            walker.worker.take_in();
            assert_eq!(
                reads(&walker),
                2,
                "the due walk's page and a full first page"
            );
            let store = walker.store.clone();
            walker
                .store
                .before_get(Key::Scope(ScopeId::STORE), move || {
                    store.fail_next_read(PortErrorKind::Unavailable)
                });
            walker.worker.take_in();
            assert_eq!(
                (reads(&walker), walker.store.ran().read_faults),
                (4, 1),
                "the read of the walk's second page failed"
            );
            assert!(
                probed.probes().is_empty(),
                "a failed page read serves nothing"
            );
            walker.worker.take_in();
            assert_eq!(
                (reads(&walker), probed.probes()),
                (6, vec![(ResourceHandle::Job(job), Presence::Gone)]),
                "the next take-in reads that page again from the cursor that stood, and reaches the call"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "walked", &input, true);
            let (holder, _, _) = world.second();
            let lease = holder.claim(world.task("due")).unwrap();
            let due = world.rig.correlation();
            holder
                .register_wait(&lease, wait_on(due, START + LONG))
                .unwrap();
            park(&holder, &lease);
            world.at(START + LONG);
            let mut walker = world.plain(64);
            let (first, second) = (walker.store.clone(), walker.store.clone());
            let fail = move || second.fail_next_read(PortErrorKind::Unavailable);
            walker.store.after_read(move || first.after_read(fail));
            walker.worker.take_in();
            assert_eq!(
                (walker.store.ran().read_faults, world.rig.wait(due).state),
                (1, WaitState::Open),
                "the due walk's page read failed, so the due wait is not settled"
            );
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the walk runs in a take-in whose due page failed"
            );
            walker.worker.take_in();
            assert_eq!(
                world.rig.wait(due).state,
                WaitState::TimedOut,
                "the next take-in's due walk settles the due wait"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "no clock", &input, true);
            let mut walker = world.plain(64);
            let (first, second, third) = (
                walker.store.clone(),
                walker.store.clone(),
                walker.store.clone(),
            );
            let fail = move || third.fail_next_clock(PortErrorKind::Unavailable);
            let behind_due_page = move || second.after_read(fail);
            walker
                .store
                .after_read(move || first.after_read(behind_due_page));
            walker.worker.take_in();
            assert_eq!(
                (walker.store.ran().clock_faults, reads(&walker)),
                (1, 1),
                "the walk's read of the clock failed, and the take-in read the due walk's page alone"
            );
            assert!(
                probed.probes().is_empty(),
                "a failed clock read serves nothing"
            );
            walker.worker.take_in();
            assert_eq!(
                (reads(&walker), probed.probes()),
                (3, vec![(ResourceHandle::Job(job), Presence::Gone)]),
                "the next take-in starts the walk"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let mut tied: Vec<_> = (0..3u8)
                .map(|n| {
                    let mut own = input.clone();
                    own.input.push(n);
                    let (_, job, _) = parked_call(&world, &format!("tied {n}"), &own, true);
                    let submits = world.submitted();
                    let made = submits.last().expect("the call's first submit");
                    assert_eq!(made.correlation, job);
                    (job, made.instance, own.input)
                })
                .collect();
            tied.sort_by_key(|(job, _, _)| Key::Wait(*job));
            let deadline = world.rig.wait(tied[0].0).deadline;
            assert!(
                tied.iter()
                    .all(|(job, _, _)| world.rig.wait(*job).deadline == deadline),
                "the three parked calls hold one deadline"
            );
            filler_waits(&world, 15);
            assert!(deadline.as_millis() > START + LONG + 15);
            let mut walker = world.plain(64);
            let gone = |(job, _, _): &(CorrelationId, Instance, Vec<u8>)| {
                (ResourceHandle::Job(*job), Presence::Gone)
            };
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [gone(&tied[0])],
                "the walk's first page holds fifteen earlier waits and ends inside the tie, at its \
                 first call in key order"
            );
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                tied.iter().map(gone).collect::<Vec<_>>(),
                "the next page starts behind the pair of the deadline and the key, so the walk \
                 visits the tie's tail"
            );
            let repeats: Vec<_> = tied
                .iter()
                .map(|(job, instance, command)| (*instance, *job, command.clone()))
                .collect();
            assert_eq!(
                probed.sent(),
                repeats,
                "each call of the tie is repeated once, on its own instance"
            );
            walker.worker.take_in();
            assert_eq!(
                (reads(&walker), probed.sent().len()),
                (5, 3),
                "the short second page ended the walk: the next take-in reads the due walk's page alone"
            );

            let mut world = World::new();
            let page = usize::try_from(draws.between(2, 15)).unwrap();
            world.page = PageLimit::new(page);
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "behind a page of another size", &input, true);
            filler_waits(&world, u64::try_from(page).unwrap());
            let (mut walker, pages) = paged_hand(&world, 64);
            let limits = || pages.due_limits(DueIndex::OpenWaitDeadline);
            walker.worker.take_in();
            assert_eq!(
                limits(),
                [page, page],
                "the due walk's page and the walk's page each ask for the worker's `RunLimits::page` of \
                 {page} rows"
            );
            assert!(
                probed.probes().is_empty(),
                "a first page of {page} rows holds the {page} earlier waits and ends ahead of the call"
            );
            walker.worker.take_in();
            assert_eq!(limits(), [page; 4]);
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "the second page of {page} rows reaches the call"
            );
        }

        #[test]
        fn failed_instance_read_in_a_walk_cancels_nothing() {
            let seed = tod_seed();
            let name = "failed_instance_read_in_a_walk_cancels_nothing";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let inside = draws.between(1, LEASE_TERM_MS - 1);
            let mut world = World::new();
            let sent = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(sent.clone());
            let (first, failed, _) = parked_call(&world, "failed", &input, true);
            world.at(START + 1);
            let mut own = input.clone();
            own.input.push(1);
            let (_, served, _) = parked_call(&world, "served", &own, true);
            assert!(world.rig.wait(failed).deadline < world.rig.wait(served).deadline);
            let submits = world.submitted();
            let instance_of = |job: CorrelationId| {
                let call = submits.iter().find(|submit| submit.correlation == job);
                call.expect("the call's first submit").instance
            };
            let compute = HeldFails::over(world.rig.ports.ports().compute);
            world.compute = Some(compute.clone());
            let mut walker = world.plain(64);
            walker.worker.take_in();
            assert_eq!(
                compute.helds(),
                2,
                "a failed read of the instances, then one that answered"
            );
            assert_eq!(
                sent.sent(),
                [(instance_of(served), served, own.input.clone())],
                "the walk goes on past the call whose serve failed and serves the next"
            );
            assert_eq!(
                world.rig.wait(failed).state,
                WaitState::Open,
                "the failed read cancels nothing"
            );
            assert_eq!(world.rig.task(first).0.state, TaskState::Waiting);

            world.at(START + 1 + inside);
            walker.worker.take_in();
            assert_eq!(sent.sent().len(), 1, "no walk inside the period");
            world.at(START + 1 + LEASE_TERM_MS);
            walker.worker.take_in();
            assert_eq!(
                sent.sent()[1..],
                [(instance_of(failed), failed, input.input.clone())],
                "the next walk serves the call"
            );
            assert_eq!(world.rig.wait(failed).state, WaitState::Open);
            assert_eq!(world.rig.wait(served).state, WaitState::Open);
        }

        #[test]
        fn a_completion_whose_payload_is_lost_leaves_its_wait_open() {
            let seed = tod_seed();
            let name = "a_completion_whose_payload_is_lost_leaves_its_wait_open";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let world = World::new();
            let (task, job, _) = parked_call(&world, "completed", &input, false);
            let finished = world.rig.ports.sandbox().finish(job, &result);
            let event = world.rig.take_in(finished);
            let store = world.rig.observer();
            let rows = store.pending_events_by_correlation(job, None, PageLimit::MAX);
            let keys: Vec<Key> = rows.unwrap().iter().map(|row| row.record().key()).collect();
            assert_eq!(keys, [Key::Event(event)], "one pending completion");
            let hash = world.rig.event(event).payload_hash;
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.puts.miss_get.store(true, Ordering::SeqCst);
            let took = walker.worker.take_in();
            let mut want = TakeIn::default();
            (want.bound, want.offered) = (1, 1);
            want.lost = vec![Key::Event(event)];
            assert_eq!(took, want);
            assert_eq!(walker.puts.gets(), [hash]);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.event_status(event), EventStatus::Pending);
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert_eq!(putting(&commits, &Key::Wait(job)), []);

            let mut seeker = world.plain(64);
            for _ in 0..2 {
                seeker.puts.miss_get.store(true, Ordering::SeqCst);
                assert_eq!(seeker.did(), PassKind::Idle);
            }
            assert_eq!(seeker.worker.take_lost(), [Key::Event(event)]);
            assert_eq!(seeker.worker.take_lost(), []);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.event_status(event), EventStatus::Pending);

            let mut failing = world.plain(64);
            failing.puts.fail_get.store(true, Ordering::SeqCst);
            let took = failing.worker.take_in();
            let mut want = TakeIn::default();
            want.offered = 1;
            assert_eq!(took, want, "a failed read names no key");
            assert_eq!(failing.puts.gets(), [hash]);
            assert!(
                !failing.puts.fail_get.load(Ordering::SeqCst),
                "the read met the fault"
            );
            assert_eq!(failing.worker.take_lost(), []);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.event_status(event), EventStatus::Pending);

            let took = walker.worker.take_in();
            let mut want = TakeIn::default();
            (want.offered, want.settled) = (1, 1);
            assert_eq!(took, want, "a whole read settles the wait");
            assert_eq!(
                walker.worker.take_lost(),
                [],
                "the loss-free take-in replaced the list"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Completed);
            assert_eq!(world.rig.event_status(event), EventStatus::Handled);

            let world = World::new();
            let (task, job, _) = parked_call(&world, "due", &input, false);
            let finished = world.rig.ports.sandbox().finish(job, &result);
            let event = world.rig.take_in(finished);
            let store = world.rig.observer();
            let rows = store.pending_events_by_correlation(job, None, PageLimit::MAX);
            let keys: Vec<Key> = rows.unwrap().iter().map(|row| row.record().key()).collect();
            assert_eq!(keys, [Key::Event(event)], "one pending completion");
            let hash = world.rig.event(event).payload_hash;
            world.at(world.rig.wait(job).deadline.as_millis());
            let mut due = world.plain(64);
            due.puts.miss_get.store(true, Ordering::SeqCst);
            let took = due.worker.take_in();
            let mut want = TakeIn::default();
            (want.bound, want.offered) = (1, 1);
            want.lost = vec![Key::Event(event)];
            assert_eq!(
                took, want,
                "the due page offers the deferred completion no second time"
            );
            assert_eq!(due.puts.gets(), [hash]);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.event_status(event), EventStatus::Pending);
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);

            let mut unlisted = world.plain(64);
            let entry = IndexEntry::PendingSource(world.rig.source.clone());
            let fault = PortErrorKind::Unavailable;
            unlisted.store.fail_read_of(entry.clone(), fault);
            unlisted.puts.miss_get.store(true, Ordering::SeqCst);
            let took = unlisted.worker.take_in();
            assert_eq!(unlisted.store.faults_at(), [(entry, fault)]);
            let mut want = TakeIn::default();
            want.offered = 1;
            want.lost = vec![Key::Event(event)];
            assert_eq!(
                took, want,
                "the due page names the completion its source's page left unread"
            );
            assert_eq!(unlisted.puts.gets(), [hash]);
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            assert_eq!(world.rig.event_status(event), EventStatus::Pending);
        }

        #[test]
        fn a_cancelled_task_s_event_is_retired_with_no_read_of_its_payload() {
            let world = World::new();
            let event = world.rig.take_in(arrival("retired"));
            let task = world.rig.kernel.bind(event).unwrap().expect("a new task");
            world.rig.kernel.cancel_task(task).unwrap();
            let mut walker = world.plain(64);
            walker.puts.miss_get.store(true, Ordering::SeqCst);
            let took = walker.worker.take_in();
            let mut want = TakeIn::default();
            want.retired = 1;
            assert_eq!(took, want);
            assert_eq!(walker.puts.gets(), []);
            assert!(
                walker.puts.miss_get.load(Ordering::SeqCst),
                "no read met the armed miss"
            );
            assert_eq!(world.rig.event_status(event), EventStatus::Handled);
        }

        #[test]
        fn walk_leaves_a_lost_call_whose_completion_stands_stored() {
            let seed = tod_seed();
            let name = "walk_leaves_a_lost_call_whose_completion_stands_stored";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "stored", &input, false);
            let finished = world.rig.ports.sandbox().finish(job, &result);
            let store = peer_arrival(&world, finished, None);
            let (probed, _, _) = restart(&mut world);
            probed.arm(job, store);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "the stored completion holds the walk's cancel"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty(),
                "no cancel commits"
            );
            let took = walker.worker.take_in();
            assert_eq!(
                took.settled, 1,
                "the next take-in settles the wait with the result"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Completed);
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "unread", &input, false);
            let (probed, _, _) = restart(&mut world);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            let store = walker.store.clone();
            probed.arm(job, move || {
                store.fail_next_read(PortErrorKind::Unavailable)
            });
            walker.worker.take_in();
            assert_eq!(
                walker.store.ran().read_faults,
                1,
                "the search for a stored completion failed"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "a failed read of the stored completions cancels nothing"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(putting(&commits, &Key::Wait(job)).is_empty());

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "behind a page", &input, false);
            let other = world.task("other");
            for n in 0..PageLimit::MAX.get() {
                let wrong = arrival(&format!("wrong-{n}"));
                world
                    .rig
                    .take_in(wrong.with_correlation_id(job).with_task(other));
            }
            world.at(START + 1);
            let finished = world.rig.ports.sandbox().finish(job, &result);
            peer_arrival(&world, finished, None)();
            let (probed, _, _) = restart(&mut world);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "a completion stored behind a full page of the call's pending events holds the walk's cancel"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty(),
                "no cancel commits"
            );
        }

        #[test]
        fn note_that_cites_another_wait_drives_no_recovery() {
            let seed = tod_seed();
            let name = "note_that_cites_another_wait_drives_no_recovery";
            let input = tool_input(&mut Stream::new(seed, name));
            let cite = |world: &World, job: CorrelationId, cites: &str| {
                let made = world.rig.wait(job).created_at;
                let id = call_note_id(CallKind::Tool, job, made).unwrap();
                let row = world.rig.row(&Key::Note(id)).into_record();
                let Record::Note(mut note) = row else {
                    panic!("a note under the call's note key: {row:?}");
                };
                assert_eq!(
                    note.sources,
                    [Key::Wait(job)],
                    "{cites}: run_tool's note cites its wait alone"
                );
                let other = Key::Wait(world.rig.correlation());
                note.sources = match cites {
                    "another wait" => vec![other],
                    "its wait and another" => vec![Key::Wait(job), other],
                    _ => vec![],
                };
                world.rig.put(Record::Note(note));
            };
            for cites in ["another wait", "its wait and another", "no source"] {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let stored = dead_call(&world, &input, None);
                let (task, job) = (stored.task, stored.job);
                cite(&world, job, cites);
                let mut fresh = world.plain(64);
                fresh.play_with(reader(vec![]));
                let commits = applied(&fresh);
                fresh.start();
                assert!(
                    probed.probes().is_empty(),
                    "{cites}: the waking pass probes no call whose note cites other than its wait alone"
                );
                assert!(probed.sent().is_empty(), "{cites}: no repeat");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{cites}");
                assert!(
                    putting(&commits, &Key::Wait(job)).is_empty(),
                    "{cites}: no cancel"
                );
                assert_eq!(
                    job_lines(&world, task),
                    Vec::<String>::new(),
                    "{cites}: the checkpoint lists no job"
                );

                for lost in [false, true] {
                    let mut world = World::new();
                    let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                    world.sandbox = Some(probed.clone());
                    let (task, job, _) = parked_call(&world, cites, &input, !lost);
                    let probed = match lost {
                        true => restart(&mut world).0,
                        false => probed,
                    };
                    cite(&world, job, cites);
                    let row = world.rig.row(&Key::Task(task));
                    let mut walker = world.plain(64);
                    let commits = applied(&walker);
                    walker.worker.take_in();
                    assert!(
                        probed.probes().is_empty(),
                        "{cites}, instance lost {lost}: the walk probes no such call"
                    );
                    assert!(
                        probed.sent().is_empty(),
                        "{cites}, instance lost {lost}: no repeat"
                    );
                    assert_eq!(
                        walker.store.reads(&Key::Wait(job)),
                        0,
                        "{cites}, instance lost {lost}: the walk reads the wait's row no further"
                    );
                    assert_eq!(world.rig.wait(job).state, WaitState::Open, "{cites}");
                    assert_eq!(
                        world.rig.row(&Key::Task(task)),
                        row,
                        "{cites}, instance lost {lost}: the task's row stands"
                    );
                    assert!(
                        putting(&commits, &Key::Wait(job)).is_empty(),
                        "{cites}, instance lost {lost}: no cancel"
                    );
                }
            }
        }

        #[test]
        fn walk_leaves_a_call_whose_completion_the_take_in_deferred() {
            let seed = tod_seed();
            let name = "walk_leaves_a_call_whose_completion_the_take_in_deferred";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let mut world = World::new();
            let (bare_task, bare, _) = parked_call(&world, "bare", &input, false);
            let mut own = input.clone();
            own.input.push(1);
            let (task, job, _) = parked_call(&world, "deferred", &own, false);
            let finished = world.rig.ports.sandbox().finish(job, &result);
            let event = world.rig.take_in(finished);
            let (probed, _, _) = restart(&mut world);
            let (mut walker, pages) = paged_hand(&world, 64);
            *locked(&pages.unlisted) = Some((job, 0));
            let commits = applied(&walker);
            walker
                .store
                .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
            let took = walker.worker.take_in();
            assert_eq!(
                (took.bound, took.offered, took.settled),
                (0, 0, 0),
                "the bind of the completion failed, so the take-in deferred it"
            );
            let probes = probed.probes();
            let both = [bare, job].map(|id| (ResourceHandle::Job(id), Presence::Gone));
            assert!(
                probes.len() == 2 && both.iter().all(|probe| probes.contains(probe)),
                "the walk probes both lost calls once: {probes:?}"
            );
            assert_eq!(
                *locked(&pages.unlisted),
                Some((job, 1)),
                "the walk's search for a stored completion ran once and answered none"
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Open,
                "a completion that the take-in deferred holds the walk's cancel"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty(),
                "no cancel commits"
            );
            assert_eq!(
                world.rig.wait(bare).state,
                WaitState::Cancelled,
                "the same walk cancels the lost call that no deferred completion matches"
            );
            assert_eq!(world.rig.task(bare_task).0.state, TaskState::Pending);
            let took = walker.worker.take_in();
            assert_eq!(
                (took.offered, took.settled),
                (1, 1),
                "the next take-in settles the wait with the result"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Completed);
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);

            for stray in ["another task", "another compartment"] {
                let mut world = World::new();
                let (task, job, _) = parked_call(&world, stray, &input, false);
                let open = world.rig.wait(job);
                let same_id = arrival("stray").with_correlation_id(job);
                let event = if stray == "another task" {
                    let other = world.task("other");
                    world.rig.take_in(same_id.with_task(other))
                } else {
                    let event = world.rig.take_in(same_id);
                    let mut moved = world.rig.event(event);
                    moved.compartment = CompartmentId::of(ScopeId::STORE);
                    world.rig.put(Record::Event(moved));
                    event
                };
                let stored = world.rig.event(event);
                assert_eq!(
                    (stored.correlation_id, stored.status),
                    (Some(job), EventStatus::Pending),
                    "{stray}: a pending event holds the call's id"
                );
                assert!(
                    stored.task.is_some_and(|bound| bound != task)
                        || stored.compartment != open.compartment,
                    "{stray}: and it does not complete the call's wait"
                );
                let (probed, _, _) = restart(&mut world);
                let mut walker = world.plain(64);
                let commits = applied(&walker);
                walker
                    .store
                    .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
                let took = walker.worker.take_in();
                assert_eq!(
                    (took.bound, took.offered, walker.store.ran().read_faults),
                    (0, 0, 1),
                    "{stray}: the bind of the event failed, so the take-in deferred it"
                );
                assert_eq!(
                    probed.probes(),
                    [(ResourceHandle::Job(job), Presence::Gone)],
                    "{stray}"
                );
                let mut cancelled = open;
                cancelled.state = WaitState::Cancelled;
                assert_eq!(
                    world.rig.wait(job),
                    cancelled,
                    "{stray}: a deferred event of the call's id that does not complete its wait holds \
                     no cancel"
                );
                assert_eq!(world.rig.task(task).0.state, TaskState::Pending, "{stray}");
                assert_eq!(putting(&commits, &Key::Wait(job)).len(), 1, "{stray}");
            }

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "beside an instance", &input, true);
            let instance = world.submitted()[0].instance;
            let open = world.rig.wait(job);
            let event = world
                .rig
                .take_in(arrival("result").with_correlation_id(job));
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker
                .store
                .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
            let took = walker.worker.take_in();
            assert_eq!(
                (took.bound, took.offered, took.settled),
                (0, 0, 0),
                "the bind of the completion failed, so the take-in deferred it"
            );
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                probed.sent(),
                [(instance, job, input.input.clone())],
                "a deferred completion holds the walk's cancel alone: beside an instance of the \
                 wait's limit the walk repeats the call"
            );
            assert_eq!(world.submitted()[1].answer, Ok(Submitted::New));
            assert_eq!(world.rig.wait(job), open, "the wait stands open");
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert!(putting(&commits, &Key::Wait(job)).is_empty());
            let took = walker.worker.take_in();
            assert_eq!(
                (took.offered, took.settled),
                (1, 1),
                "the next take-in settles the wait with the deferred completion"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Completed);
        }

        #[test]
        fn walk_cancel_judges_again_behind_a_re_park() {
            let seed = tod_seed();
            let name = "walk_cancel_judges_again_behind_a_re_park";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let result = drawn_bytes(&mut draws, 1, 40);
            let legs = [
                ("an instance", "at the cancel's read", false),
                ("an instance", "at the cancel's commit", false),
                ("a completion", "at the cancel's read", false),
                ("a completion", "at the cancel's commit", false),
                ("an instance", "at the cancel's commit", true),
                ("a completion", "at the cancel's commit", true),
                (
                    "a completion behind a page",
                    "at the cancel's commit",
                    false,
                ),
            ];
            for (back, timing, unread) in legs {
                let leg = format!("{back} {timing}, second judgment unread: {unread}");
                let mut world = World::new();
                let (task, job, kept) = parked_call(&world, &leg, &input, false);
                world.at(kept.expires_at.as_millis() + 1);
                let open = world.rig.wait(job);
                if back == "a completion behind a page" {
                    let other = world.task("other");
                    for n in 0..PageLimit::MAX.get() {
                        let wrong = arrival(&format!("wrong-{n}"));
                        world
                            .rig
                            .take_in(wrong.with_correlation_id(job).with_task(other));
                    }
                    world.at(kept.expires_at.as_millis() + 2);
                }
                let finished = world.rig.ports.sandbox().finish(job, &result);
                let arrive = peer_arrival(&world, finished, None);
                let (probed, sandbox, compute) = restart(&mut world);
                let held = HeldFails::at(compute.clone(), 1);
                if unread && back == "an instance" {
                    world.compute = Some(held.clone());
                }
                let (mut walker, gets) = paged_hand(&world, 64);
                let commits = applied(&walker);
                let (peer, _, _) = world.second();
                let observer = world.rig.worker_store();
                let parked = Arc::new(Mutex::new(None));
                let (second, deadline) = (parked.clone(), open.deadline);
                let reparked = move || {
                    let lease = peer.claim(task).unwrap();
                    park(&peer, &lease);
                    let came = match back {
                        "an instance" => Some(compute.provision(task, deadline).unwrap()),
                        _ => {
                            arrive();
                            None
                        }
                    };
                    let row = observer.get(&Key::Task(task)).unwrap();
                    *locked(&second) = Some((row.expect("the parked row"), came));
                };
                if timing == "at the cancel's read" {
                    let again = gets.clone();
                    let at_cancel = move || again.arm(Key::Wait(job), reparked);
                    probed.arm(job, move || gets.arm(Key::Wait(job), at_cancel));
                } else {
                    let (store, search) = (walker.store.clone(), walker.store.clone());
                    let at_commit = move || {
                        reparked();
                        if unread && back == "a completion" {
                            search.fail_next_read(PortErrorKind::Unavailable);
                        }
                    };
                    probed.arm(job, move || store.before_commit(at_commit));
                }
                walker.worker.take_in();
                assert_eq!(
                    probed.probes(),
                    [(ResourceHandle::Job(job), Presence::Gone)],
                    "{leg}"
                );
                if unread {
                    let failed = match back {
                        "an instance" => held.helds() - 1,
                        _ => walker.store.ran().read_faults,
                    };
                    assert_eq!(
                        failed, 1,
                        "{leg}: the second judgment's read of {back} failed"
                    );
                }
                let (second, came) = locked(&parked)
                    .take()
                    .unwrap_or_else(|| panic!("{leg}: a claim and a park ran"));
                assert_eq!(
                    world.rig.wait(job),
                    open,
                    "{leg}: a cancel that meets a later park judges again and leaves the wait"
                );
                assert_eq!(
                    world.rig.row(&Key::Task(task)),
                    second,
                    "{leg}: the second park's row stands"
                );
                assert!(
                    putting(&commits, &Key::Wait(job)).is_empty(),
                    "{leg}: no cancel commits"
                );
                let attempts = walker.store.commit_attempts();
                let conflicts = attempts.iter().filter(|attempt| attempt.is_err()).count();
                let met = usize::from(timing == "at the cancel's commit");
                assert_eq!(
                    conflicts, met,
                    "{leg}: the cancel's commits that met the park: {attempts:?}"
                );
                if back == "a completion behind a page" {
                    continue;
                }
                if let Some(instance) = came {
                    let now = world.rig.observer().now().unwrap().as_millis();
                    world.at(now + LEASE_TERM_MS);
                    walker.worker.take_in();
                    assert_eq!(
                        probed.sent(),
                        [(instance, job, input.input.clone())],
                        "{leg}: the next walk repeats the call on the instance that came back"
                    );
                    assert_eq!(shape(&sandbox.submitted())[0].2, Ok(Submitted::New));
                    assert_eq!(world.rig.wait(job), open, "{leg}");
                } else {
                    let took = walker.worker.take_in();
                    assert_eq!(
                        took.settled, 1,
                        "{leg}: the next take-in settles the wait with the result"
                    );
                    assert_eq!(world.rig.wait(job).state, WaitState::Completed, "{leg}");
                }
            }

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "undisturbed", &input, false);
            let (_, _, compute) = restart(&mut world);
            let held = HeldFails::at(compute, usize::MAX);
            world.compute = Some(held.clone());
            let mut walker = world.plain(64);
            walker.worker.take_in();
            assert_eq!(world.rig.wait(job).state, WaitState::Cancelled);
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);
            assert_eq!(
                held.helds(),
                1,
                "a cancel whose task row stands as the walk read it reads the instances once"
            );
        }

        #[test]
        fn walk_visits_no_call_under_the_stores_pause() {
            let seed = tod_seed();
            let name = "walk_visits_no_call_under_the_stores_pause";
            let input = tool_input(&mut Stream::new(seed, name));
            let pause = |world: &World, at: Option<Timestamp>| {
                let mut store = Scope::store(world.rig.at());
                store.paused_at = at;
                world.rig.put(Record::Scope(store));
            };
            let scope_reads = |walker: &Hand| walker.store.reads(&Key::Scope(ScopeId::STORE));
            let page_reads = |walker: &Hand| walker.store.due_reads(DueIndex::OpenWaitDeadline);

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "paused", &input, true);
            pause(&world, Some(world.rig.at()));
            let (submits, row) = (world.submitted(), world.rig.row(&Key::Task(task)));
            let instance = submits[0].instance;
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            for take_in in 1..=2 {
                walker.worker.take_in();
                assert_eq!(
                    (scope_reads(&walker), page_reads(&walker)),
                    (take_in, take_in),
                    "take-in {take_in} under the pause: the walk reads the store's scope row and no page"
                );
                assert!(
                    probed.probes().is_empty(),
                    "take-in {take_in}: under the pause the walk probes no call"
                );
                assert_eq!(world.submitted(), submits, "take-in {take_in}: no submit");
                assert_eq!(world.rig.wait(job).state, WaitState::Open);
                assert_eq!(
                    world.rig.row(&Key::Task(task)),
                    row,
                    "take-in {take_in}: the task's row stands"
                );
            }
            assert!(putting(&commits, &Key::Wait(job)).is_empty(), "no cancel");
            pause(&world, None);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "behind the resume the next take-in's walk probes the call"
            );
            assert_eq!(
                probed.sent(),
                [(instance, job, input.input.clone())],
                "and repeats it under the stored id with the stored command"
            );
            assert_eq!(world.submitted()[1].answer, Ok(Submitted::New));
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            let read = scope_reads(&walker);
            walker.worker.take_in();
            assert_eq!(
                scope_reads(&walker),
                read,
                "a take-in in which no walk is due reads no scope row"
            );

            let mut world = World::new();
            let (task, job, _) = parked_call(&world, "lost under a pause", &input, false);
            let (probed, _, _) = restart(&mut world);
            pause(&world, Some(world.rig.at()));
            let (open, row) = (world.rig.wait(job), world.rig.row(&Key::Task(task)));
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert!(
                probed.probes().is_empty(),
                "under the pause the walk probes no lost call"
            );
            assert_eq!(
                world.rig.wait(job),
                open,
                "under the pause the walk cancels nothing"
            );
            assert_eq!(
                world.rig.row(&Key::Task(task)),
                row,
                "the task's row stands"
            );
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty()
                    && putting(&commits, &Key::Task(task)).is_empty(),
                "the walk writes neither row under the pause"
            );
            pause(&world, None);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)]
            );
            assert_eq!(
                world.rig.wait(job).state,
                WaitState::Cancelled,
                "behind the resume the next take-in's walk cancels the lost call's wait"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Pending);

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "unread", &input, true);
            let submits = world.submitted();
            let mut walker = world.plain(64);
            walker
                .store
                .fail_get_of(Key::Scope(ScopeId::STORE), PortErrorKind::Unavailable);
            walker.worker.take_in();
            assert_eq!(scope_reads(&walker), 1, "the walk's read of the row failed");
            assert_eq!(
                page_reads(&walker),
                1,
                "the take-in read the due walk's page, and behind the failed read no page of the walk"
            );
            assert!(
                probed.probes().is_empty() && world.submitted() == submits,
                "a failed read of the store's scope row serves nothing"
            );
            assert_eq!(world.rig.wait(job).state, WaitState::Open);
            walker.worker.take_in();
            assert_eq!(
                probed.sent(),
                [(submits[0].instance, job, input.input.clone())],
                "the next take-in reads the row and serves the call"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (task, job, _) = parked_call(&world, "out of shape", &input, true);
            let mut bent = Scope::store(world.rig.at());
            bent.budget = Budget::capped_at(Cost::from_billionths(1));
            assert_ne!(bent, Scope::store(world.rig.at()));
            assert_eq!(bent.paused_at, None);
            world.rig.put(Record::Scope(bent));
            let (submits, row) = (world.submitted(), world.rig.row(&Key::Task(task)));
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            for take_in in 1..=2 {
                walker.worker.take_in();
                assert_eq!(
                    (scope_reads(&walker), page_reads(&walker)),
                    (take_in, take_in),
                    "take-in {take_in}: beside a store's scope row out of the store's shape that holds \
                     no pause, the walk reads that row and no page"
                );
                assert!(
                    probed.probes().is_empty() && world.submitted() == submits,
                    "take-in {take_in}: such a row serves nothing"
                );
                assert_eq!(world.rig.wait(job).state, WaitState::Open);
                assert_eq!(world.rig.row(&Key::Task(task)), row);
            }
            assert!(putting(&commits, &Key::Wait(job)).is_empty(), "no cancel");
            pause(&world, None);
            walker.worker.take_in();
            assert_eq!(
                probed.sent(),
                [(submits[0].instance, job, input.input.clone())],
                "behind a row of the store's shape the next take-in's walk serves the call"
            );

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (_, job, _) = parked_call(&world, "behind", &input, true);
            let filler = world.rig.task(world.task("filler")).0;
            for n in 0..16 {
                let wait = Wait::new(
                    world.rig.correlation(),
                    filler.id,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(START + LONG + n),
                    CancelRule::WithTask,
                    filler.scope,
                    filler.compartment,
                    world.rig.at(),
                );
                world.rig.put(Record::Wait(wait));
            }
            let submits = world.submitted();
            let mut walker = world.plain(64);
            walker.worker.take_in();
            assert_eq!(
                page_reads(&walker),
                2,
                "the due walk's page and a full first page of the walk"
            );
            pause(&world, Some(world.rig.at()));
            walker.worker.take_in();
            assert_eq!(
                page_reads(&walker),
                3,
                "under the pause a walk under way reads no page"
            );
            assert!(probed.probes().is_empty());
            pause(&world, None);
            walker.worker.take_in();
            assert_eq!(page_reads(&walker), 5);
            assert_eq!(
                probed.probes(),
                [(ResourceHandle::Job(job), Presence::Gone)],
                "behind the resume the walk goes on at its second page and reaches the call"
            );
            assert_eq!(
                probed.sent(),
                [(submits[0].instance, job, input.input.clone())]
            );
        }

        #[test]
        fn stored_command_past_the_frame_bound_is_refused_by_its_length_alone() {
            let seed = tod_seed();
            let name = "stored_command_past_the_frame_bound_is_refused_by_its_length_alone";
            let mut draws = Stream::new(seed, name);
            let input = tool_input(&mut draws);
            let mut sized = |len: usize| {
                let mut command = tool_input(&mut draws).input;
                command.resize(len, draws.draw() as u8);
                ToolRequest::new(command)
            };
            let (full, long) = (sized(MAX_FRAME_BODY_LEN), sized(MAX_FRAME_BODY_LEN + 1));
            let cap = MAX_FRAME_BODY_LEN as u64;
            let (long_hash, full_hash) =
                (ContentHash::of(&long.input), ContentHash::of(&full.input));
            let past = (long_hash, cap, Bounded::Longer(cap + 1));
            let at = (full_hash, cap, Bounded::Within(MAX_FRAME_BODY_LEN));
            let lengthen = |world: &World, job: CorrelationId| {
                let wait = world.rig.wait(job);
                let id = call_note_id(CallKind::Tool, job, wait.created_at).unwrap();
                let row = world.rig.row(&Key::Note(id)).into_record();
                let Record::Note(mut note) = row else {
                    panic!("a note under the call's note key: {row:?}");
                };
                let blobs = world.rig.ports.ports().blob_store;
                note.body = blobs.put(wait.compartment, &long.input).unwrap();
                assert_eq!(note.body, long_hash);
                world.rig.put(Record::Note(note));
            };

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let stored = dead_call(&world, &input, None);
            let (task, job) = (stored.task, stored.job);
            lengthen(&world, job);
            let mut fresh = world.plain(64);
            fresh.play_with(reader(vec![]));
            let commits = applied(&fresh);
            for wake in 1..=2 {
                assert_eq!(fresh.did(), PassKind::Claimed);
                assert_eq!(
                    fresh.did(),
                    PassKind::Ended(EndCause::NotStarted),
                    "wake {wake}: a stored command one byte past the frame's body bound ends the wake"
                );
                assert_eq!(
                    fresh.puts.withins(),
                    vec![past; wake],
                    "wake {wake}: one read within the frame's body bound, which answers the stored \
                     length and no byte"
                );
                world.at(world.expiry(task) + 1);
            }
            assert_eq!(fresh.puts.gets(), [], "the waking pass reads no blob whole");
            assert!(probed.sent().is_empty(), "no submit of the command");
            assert_eq!(world.submitted().len(), 1, "no submit");
            assert_eq!(world.rig.wait(job).state, WaitState::Open, "no cancel");
            assert!(
                putting(&commits, &Key::Wait(job)).is_empty(),
                "no commit puts the wait"
            );
            assert!(fresh.runner.runs().is_empty(), "no run");
            assert!(checkpoint_jobs(&world, task).is_empty(), "no checkpoint");

            let mut world = World::new();
            let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
            world.sandbox = Some(probed.clone());
            let (parked, refused, _) = parked_call(&world, "past the bound", &input, true);
            lengthen(&world, refused);
            world.at(START + 1);
            let (_, served, _) = parked_call(&world, "at the bound", &full, true);
            assert!(world.rig.wait(refused).deadline < world.rig.wait(served).deadline);
            let submits = world.submitted();
            let [_, lost] = &submits[..] else {
                panic!("each call made one submit: {submits:?}");
            };
            assert_eq!(lost.correlation, served);
            let mut walker = world.plain(64);
            let commits = applied(&walker);
            walker.worker.take_in();
            assert_eq!(
                probed.probes(),
                [refused, served].map(|job| (ResourceHandle::Job(job), Presence::Gone)),
                "the walk probes both parked calls"
            );
            assert_eq!(
                walker.puts.withins(),
                [past, at],
                "one read within the bound for each call: the stored length and no byte past the \
                 bound, the whole command at it"
            );
            assert_eq!(walker.puts.gets(), [], "the walk reads no blob whole");
            let hashed = |(instance, job, command): (Instance, CorrelationId, Vec<u8>)| {
                (instance, job, ContentHash::of(&command))
            };
            assert_eq!(
                probed.sent().into_iter().map(hashed).collect::<Vec<_>>(),
                [(lost.instance, served, full_hash)],
                "the walk passes the command past the bound and repeats the one at the bound"
            );
            assert_eq!(world.rig.wait(refused).state, WaitState::Open, "no cancel");
            assert_eq!(world.rig.task(parked).0.state, TaskState::Waiting);
            assert!(
                putting(&commits, &Key::Wait(refused)).is_empty(),
                "no commit puts the wait"
            );
        }

        #[test]
        fn repeat_judges_read_authority_on_one_state_of_the_chain() {
            let seed = tod_seed();
            let name = "repeat_judges_read_authority_on_one_state_of_the_chain";
            let input = tool_input(&mut Stream::new(seed, name));
            let denied = || PassKind::Ended(EndCause::NotStarted);
            let legs = [
                ("a move between two granting parents", PassKind::Started, 2),
                ("a grant removed for good", denied(), 1),
                ("the reverse mix", denied(), 2),
            ];
            for (leg, did, probes) in legs {
                let mut world = World::new();
                let probed = ProbeHook::over(world.rig.ports.ports().sandbox);
                world.sandbox = Some(probed.clone());
                let stored = dead_call(&world, &input, None);
                let (task, job) = (stored.task, stored.job);
                let rig = &world.rig;
                let child = rig.scope;
                let [old, new] = [(); 2].map(|()| ScopeId::mint(rig.at(), rig.draw()).unwrap());
                let scope = |id, parent, grants: bool| {
                    let reads = if grants { vec![child] } else { vec![] };
                    Record::Scope(rig.scope_record(id, parent, &reads))
                };
                let reverse = leg == "the reverse mix";
                rig.put(scope(old, None, true));
                rig.put(scope(new, None, !reverse));
                rig.put(scope(child, Some(old), true));
                let mut fresh = world.plain(64);
                fresh.play_with(reader(vec![]));
                assert_eq!(fresh.did(), PassKind::Claimed, "{leg}");
                let first = reverse.then(|| peer_put(rig, scope(old, None, false)));
                let rows = match leg {
                    "a grant removed for good" => vec![scope(old, None, false)],
                    _ => vec![scope(child, Some(new), true), scope(old, None, reverse)],
                };
                let peer = rig.worker_store();
                let seen = Arc::new(Mutex::new(Vec::new()));
                let (at_edit, reads) = (seen.clone(), fresh.store.clone());
                let edit = move || {
                    *locked(&at_edit) = reads.gets();
                    let commit = rows.into_iter().fold(Transaction::new(), |commit, row| {
                        let stored = peer.get(&row.key()).unwrap().expect("a stored scope");
                        let version = stored.version();
                        let expect = tod_core::ports::record_store::Expect::Version(version);
                        commit.put(row, expect)
                    });
                    assert_eq!(peer.commit(commit), Ok(()));
                };
                let store = fresh.store.clone();
                probed.arm(job, move || {
                    if let Some(first) = first {
                        first();
                    }
                    store.before_get(Key::Scope(old), edit);
                });
                assert_eq!(
                    fresh.did(),
                    did,
                    "{leg}: rows of two committed states answer no denial, and a chain that reads \
                     one state without the grant answers one"
                );
                let gets = locked(&seen).clone();
                assert_eq!(
                    gets.rchunks(3).next(),
                    Some(&[Key::Task(task), Key::Scope(child), Key::Scope(old)][..]),
                    "{leg}: the edit committed inside the repeat's reads of the chain, behind the \
                     child's row and ahead of the old parent's"
                );
                assert_eq!(
                    probed.probes(),
                    vec![(ResourceHandle::Job(job), Presence::Gone); probes],
                    "{leg}: a denial ends the wake at the first read of the jobs, and a quiet end \
                     of the repeat lets the wake read them again"
                );
                assert!(
                    fresh.puts.withins().is_empty() && fresh.puts.gets().is_empty(),
                    "{leg}: no read of the command"
                );
                assert!(probed.sent().is_empty(), "{leg}: no submit");
                assert_eq!(world.submitted().len(), 1, "{leg}");
                assert_eq!(world.rig.wait(job).state, WaitState::Open, "{leg}");
            }
        }

        /// The leading `0xff` makes every 100-byte provider body invalid UTF-8.
        fn provider_body(draws: &mut Stream) -> Vec<u8> {
            let mut body = drawn_bytes(draws, 100, 100);
            body[0] = 0xff;
            body
        }

        fn asks(body: &[u8]) -> Step {
            Step::Ask(RunRequest::ProviderCall(body.to_vec()))
        }

        #[track_caller]
        fn forwarded(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) {
            let stand_in = world.rig.ports.model_access();
            let sent = stand_in.forwards().into_iter();
            let sent: Vec<_> = sent.map(|f| (f.model, f.max_output, f.body)).collect();
            let want = bodies.iter().cloned();
            let want: Vec<_> = want.map(|body| (policy.model.clone(), 64, body)).collect();
            assert_eq!(sent, want, "each body reached the port once, as asked");
            assert!(stand_in.calls().is_empty(), "no `call` was sent");
        }

        #[track_caller]
        fn settled(world: &World, billionths: u64) {
            let spend = world.spend().expect("a spend row");
            assert!(spend.holds.is_empty(), "no hold stands");
            assert_eq!(spend.settled.billionths(), billionths);
        }

        fn entries(world: &World, task: TaskId, label: TraceLabel) -> Vec<TraceEntry> {
            let mut found = world.rig.trace_entries();
            found.retain(|entry| entry.task == task && entry.kind == label.kind());
            found
        }

        #[track_caller]
        fn one_entry(world: &World, task: TaskId, label: TraceLabel) -> TraceEntry {
            let mut found = entries(world, task, label);
            assert_eq!(found.len(), 1, "one entry of the label: {found:?}");
            found.remove(0)
        }

        fn held(world: &World, task: TaskId) -> (TaskState, Option<WorkerId>, u64) {
            let row = world.rig.task(task).0;
            (row.state, row.lease_holder, row.fencing_token.get())
        }

        #[test]
        fn a_malformed_body_ends_no_run_and_the_next_task_is_served() {
            let name = "a_malformed_body_ends_no_run_and_the_next_task_is_served";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = vec![provider_body(&mut draws), provider_body(&mut draws)];
            let world = World::new();
            let faulted = world.task("one");
            let wake = Step::Ask(RunRequest::WakeContext);
            let first = vec![asks(&bodies[0]), wake, Step::Handle(StepEnd::Finish)];
            let runs = vec![first, vec![asks(&bodies[1])]];
            let mut hand = provider_hand(&world, &policy, runs);
            hand.start();
            let served = world.task("other");
            let stand_in = world.rig.ports.model_access();
            stand_in.fail_next(ModelError::new(ModelFault::Invalid, "an armed fault"));
            assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
            assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Invalid));
            assert_eq!(turn(hand.did(), RequestKind::WakeContext).refused, None);
            assert_eq!(hand.stops(), 0, "the run goes on behind the fault");
            assert_eq!(hand.did(), PassKind::Ended(EndCause::Finished));
            hand.start();
            assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
            let answer = hand.answered(1);
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            forwarded(&world, &policy, &bodies);
            for (task, end) in [(faulted, TraceLabel::Fault), (served, TraceLabel::Output)] {
                let request = one_entry(&world, task, TraceLabel::Request);
                assert_eq!(request.run, one_entry(&world, task, end).run, "{end:?}");
            }
        }

        #[test]
        fn a_model_call_that_faults_invalid_still_ends_its_run() {
            let seed = tod_seed();
            let name = "a_model_call_that_faults_invalid_still_ends_its_run";
            let policy = policy(&mut Stream::new(seed, name));
            let world = World::new();
            let (mut hand, _) = model_hand(&world, seed, &policy);
            let stand_in = world.rig.ports.model_access();
            stand_in.fail_next(ModelError::new(ModelFault::Invalid, "an armed fault"));
            assert_eq!(hand.did(), PassKind::Ended(EndCause::ModelStop));
            assert_eq!(hand.reply(1), None, "the stopped request has no answer");
            assert_eq!(stand_in.calls().len(), 1, "the faulted call was sent");
        }

        #[test]
        fn a_provider_call_is_answered_by_its_outcome() {
            let name = "a_provider_call_is_answered_by_its_outcome";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies: Vec<_> = (0..8).map(|_| provider_body(&mut draws)).collect();
            let world = World::new();
            let task = world.task("provider");
            let first = bodies[..7].iter().map(|body| asks(body)).collect();
            let runs = vec![first, vec![asks(&bodies[7])]];
            let mut hand = provider_hand(&world, &policy, runs);
            hand.start();
            let lease = held(&world, task);
            assert_eq!(lease.0, TaskState::Running);
            let stand_in = world.rig.ports.model_access();
            let recover = |recovery| Some(RunRefusal::Recover(recovery));
            let (back_off, compact, retry) = (
                recover(ModelRecovery::BackOff),
                recover(ModelRecovery::Compact),
                recover(ModelRecovery::Retry),
            );
            let invalid = Some(RunRefusal::Invalid);
            let table = [
                (ModelFault::Throttled, "throttled", 0, back_off),
                (ModelFault::Overloaded, "overloaded", 0, back_off),
                (ModelFault::TooLong, "too-long", 0, compact),
                (ModelFault::Server, "server", 356_000, retry),
                (ModelFault::Unknown, "unknown", 356_000, retry),
                (ModelFault::Invalid, "invalid", 0, invalid),
                (ModelFault::Unauthorized, "unauthorized", 0, None),
            ];
            assert_eq!(ModelFault::ALL, table.map(|(class, ..)| class));
            let mut charged = 0;
            for (at, (class, name, charge, refusal)) in table.into_iter().enumerate() {
                stand_in.fail_next(ModelError::new(class, "an armed fault"));
                let did = hand.did();
                if refusal.is_some() {
                    let refused = turn(did, RequestKind::ProviderCall).refused;
                    assert_eq!(refused, None, "{name}");
                } else {
                    assert_eq!(did, PassKind::Ended(EndCause::ModelStop), "{name}");
                }
                let reply = hand.reply(at as u64 + 1);
                assert_eq!(reply, refusal.map(RunReply::Refused), "{name}");
                assert_eq!(hand.stops(), usize::from(refusal.is_none()), "{name}");
                assert_eq!(held(&world, task), lease, "{name}: the lease stands");
                forwarded(&world, &policy, &bodies[..=at]);
                charged += charge;
                settled(&world, charged);
                let faults = entries(&world, task, TraceLabel::Fault);
                assert_eq!(faults.len(), at + 1, "{name}: one fault entry a call");
                let id = run_entry_id(faults[0].run, TraceLabel::Fault, at as u64);
                let fault = faults.iter().find(|entry| entry.id == id);
                let fault = fault.unwrap_or_else(|| panic!("{name}: no fault at position {at}"));
                assert_eq!(fault.cost.billionths(), charge, "{name}");
                let class = PayloadRef::Stored(ContentHash::of(name.as_bytes()));
                assert_eq!(fault.payload_ref, class, "{name}");
            }

            world.at(world.expiry(task) + 1);
            hand.start();
            let lease = held(&world, task);
            stand_in.shape_next(AnswerShape {
                stop: Some(StopReason::Refused),
                ..AnswerShape::default()
            });
            assert_eq!(hand.did(), PassKind::Ended(EndCause::ModelRefused));
            let output = payloads(&world, task, TraceLabel::Output).pop();
            let output = output.expect("the refused answer is stored");
            assert_eq!(hand.answered(1), RunReply::Model(output));
            assert_eq!(hand.stops(), 1);
            assert_eq!(held(&world, task), lease, "the lease stands");
            forwarded(&world, &policy, &bodies);
        }

        #[test]
        fn a_run_is_served_the_kind_of_its_policy_alone() {
            let name = "a_run_is_served_the_kind_of_its_policy_alone";
            let mut draws = Stream::new(tod_seed(), name);
            let (model, provider) = (policy(&mut draws), provider_policy(&mut draws));
            let body = provider_body(&mut draws);
            let call = (RequestKind::ModelCall, RunRequest::ModelCall(body.clone()));
            let forward = (RequestKind::ProviderCall, RunRequest::ProviderCall(body));
            for (under_model, (kind, request)) in [(false, call), (true, forward)] {
                let world = World::new();
                world.task("kind");
                let runs = vec![vec![Step::Ask(request)]];
                let mut hand = provider_hand(&world, &provider, runs);
                if under_model {
                    let wait_budget = Cost::from_billionths(0);
                    hand.worker = hand.worker.with_model(model.clone(), wait_budget);
                }
                hand.start();
                refused_with_nothing_read(&world, &mut hand, kind);
            }
        }

        #[track_caller]
        fn refused_with_nothing_read(world: &World, hand: &mut Hand, kind: RequestKind) {
            refused_at(world, hand, kind, 1);
        }

        #[track_caller]
        fn refused_at(world: &World, hand: &mut Hand, kind: RequestKind, seq: u64) {
            let stand_in = world.rig.ports.model_access();
            let seen = |hand: &Hand| {
                let sent = (stand_in.calls().len(), stand_in.forwards().len());
                let rows = snapshot(world.rig.observer());
                let blobs = (hand.puts(), hand.puts.gets(), hand.puts.withins());
                let reads = (
                    hand.store.gets(),
                    hand.store.page_reads(),
                    hand.store.due_read_indexes(),
                    hand.store.lookups(),
                    hand.store.wait_limits(),
                );
                (rows, hand.commits(), blobs, reads, sent)
            };
            let before = seen(hand);
            assert_eq!(turn(hand.did(), kind).refused, None);
            let reply = hand.answered(seq);
            assert_eq!(reply, RunReply::Refused(RunRefusal::Invalid));
            assert_eq!(seen(hand), before, "{kind:?} reads and writes nothing");
        }

        #[test]
        fn the_other_kind_is_refused_behind_a_served_call_and_a_stored_wait() {
            let name = "the_other_kind_is_refused_behind_a_served_call_and_a_stored_wait";
            let mut draws = Stream::new(tod_seed(), name);
            let (model, provider) = (policy(&mut draws), provider_policy(&mut draws));
            let body = provider_body(&mut draws);
            let call = (RequestKind::ModelCall, RunRequest::ModelCall(body.clone()));
            let forward = (RequestKind::ProviderCall, RunRequest::ProviderCall(body));
            let legs = [
                (false, forward.clone(), call.clone()),
                (true, call, forward),
            ];
            for (under_model, served, refused) in legs {
                let world = World::new();
                world.task("kind");
                let wait = wait_on(world.rig.correlation(), START + LONG);
                let store = RunRequest::RegisterWait(wait);
                let asked = [served.1, store, refused.1].map(Step::Ask);
                let effect = Step::Effect {
                    kind: EffectKind::new("report").unwrap(),
                    destination: tracker(),
                };
                let runs = vec![asked.into_iter().chain([effect]).collect()];
                let mut hand = provider_hand(&world, &provider, runs);
                if under_model {
                    let wait_budget = Cost::from_billionths(0);
                    hand.worker = hand.worker.with_model(model.clone(), wait_budget);
                }
                hand.start();
                assert_eq!(turn(hand.did(), served.0).refused, None);
                let answer = hand.answered(1);
                assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
                assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
                assert_eq!(hand.answered(2), RunReply::Wait(WaitState::Open));
                refused_at(&world, &mut hand, refused.0, 3);
                assert_eq!(turn(hand.did(), RequestKind::RequestEffect).refused, None);
                let reply = hand.answered(4);
                let confirmed = matches!(reply, RunReply::Effect(_, OperationState::Confirmed));
                assert!(
                    confirmed,
                    "the refused request starts no read and plan: {reply:?}"
                );
            }
        }

        #[test]
        fn a_provider_call_under_no_policy_is_refused_with_nothing_read() {
            let name = "a_provider_call_under_no_policy_is_refused_with_nothing_read";
            let body = provider_body(&mut Stream::new(tod_seed(), name));
            let world = World::new();
            world.task("bare");
            world.set_cap(ROOMY);
            let mut hand = world.hand(64, None, |store| store);
            hand.play(tod_seed(), move |_| Role::once(vec![asks(&body)]));
            hand.start();
            refused_with_nothing_read(&world, &mut hand, RequestKind::ProviderCall);
        }

        #[test]
        fn an_empty_body_and_a_spaced_one_are_forwarded_as_asked() {
            let name = "an_empty_body_and_a_spaced_one_are_forwarded_as_asked";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let inner = provider_body(&mut draws);
            let spaced = [b" \t\n\x0c\r", &inner[..], b"\r\x0c\n\t "].concat();
            let zeroed = [&[0][..], &inner[..], &[0][..]].concat();
            let bodies = vec![Vec::new(), spaced, zeroed, b" \n".to_vec()];
            let world = World::new();
            world.task("bodies");
            let runs = vec![bodies.iter().map(|body| asks(body)).collect()];
            let mut hand = provider_hand(&world, &policy, runs);
            hand.start();
            for at in 1..=bodies.len() as u64 {
                assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
                let answer = hand.answered(at);
                assert!(
                    matches!(answer, RunReply::Model(_)),
                    "body {at}: {answer:?}"
                );
            }
            forwarded(&world, &policy, &bodies);
        }

        fn past_the_term(world: &World) -> impl Fn() + Send + Sync + 'static {
            let observer = world.rig.worker_store();
            move || observer.advance(31_000)
        }

        #[test]
        fn a_provider_call_past_the_lease_s_term_is_answered_under_one_worker() {
            let name = "a_provider_call_past_the_lease_s_term_is_answered_under_one_worker";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = vec![provider_body(&mut draws)];
            let mut world = World::new();
            let returned = world.keep_answers();
            let task = world.task("long");
            let wake = Step::Ask(RunRequest::WakeContext);
            let runs = vec![vec![asks(&bodies[0]), wake]];
            let mut hand = provider_hand(&world, &policy, runs);
            hand.start();
            let stand_in = world.rig.ports.model_access();
            stand_in.on_call(Box::new(past_the_term(&world)));
            assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
            let answer = returned.one();
            assert_eq!(answer.output.len(), 32);
            assert_eq!(hand.answered(1), RunReply::Model(answer.output.clone()));
            forwarded(&world, &policy, &bodies);
            settled(&world, 228_000);
            let run = one_entry(&world, task, TraceLabel::Checkpoint).run;
            for label in [TraceLabel::Request, TraceLabel::Output] {
                assert_eq!(one_entry(&world, task, label).run, run, "{label:?}");
            }
            assert_eq!(payloads(&world, task, TraceLabel::Output), [answer.output]);
            let now = || world.rig.observer().now().unwrap().as_millis();
            assert!(now() > world.expiry(task), "the call outlasted the lease");
            let pass = hand.worker.pass();
            assert!(pass.renewed, "the next pass renews");
            assert_eq!(turn(pass.did, RequestKind::WakeContext).refused, None);
            let (_, _, token) = held(&world, task);
            assert_eq!((token, world.expiry(task)), (1, now() + 30_000));
        }

        #[test]
        fn a_provider_call_past_the_term_is_paid_twice_under_two_workers() {
            let name = "a_provider_call_past_the_term_is_paid_twice_under_two_workers";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = vec![provider_body(&mut draws), provider_body(&mut draws)];
            let world = World::new();
            let task = world.task("shared");
            let effect = Step::Effect {
                kind: EffectKind::new("report").unwrap(),
                destination: tracker(),
            };
            let hand = |body| {
                let runs = vec![vec![asks(body), effect.clone()]];
                provider_hand(&world, &policy, runs)
            };
            let (mut first, second) = (hand(&bodies[0]), hand(&bodies[1]));
            first.start();
            let first_run = one_entry(&world, task, TraceLabel::Checkpoint).run;
            let second = Arc::new(Mutex::new(second));
            let (rival, late) = (Mutex::new(Some(second.clone())), past_the_term(&world));
            let stand_in = world.rig.ports.model_access();
            stand_in.on_call(Box::new(move || {
                let rival = locked(&rival).take();
                if let Some(rival) = rival {
                    late();
                    locked(&rival).start();
                }
            }));
            assert_eq!(first.did(), PassKind::Ended(EndCause::LeaseLost));
            assert_eq!(first.reply(1), None, "the first run reads no answer");
            assert_eq!(first.stops(), 1);
            let (_, _, token) = held(&world, task);
            assert_eq!(token, 2, "the second worker claimed inside the call");
            let output = one_entry(&world, task, TraceLabel::Output);
            assert_eq!(output.run, first_run);
            assert_eq!(output.cost.billionths(), 228_000);
            settled(&world, 228_000);

            let mut second = locked(&second);
            assert_eq!(turn(second.did(), RequestKind::ProviderCall).refused, None);
            let answer = second.answered(1);
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            forwarded(&world, &policy, &bodies);
            settled(&world, 456_000);
            assert_eq!(turn(second.did(), RequestKind::RequestEffect).refused, None);
            let reply = second.answered(2);
            let RunReply::Effect(id, OperationState::Confirmed) = reply else {
                panic!("the effect is confirmed: {reply:?}");
            };
            let rows = world.rig.observer().scan(RecordKind::Operation).unwrap();
            let rows: Vec<_> = rows.iter().map(|row| row.record().key()).collect();
            assert_eq!(rows, [Key::Operation(id)], "one ledger operation");
            assert_eq!(world.rig.operation(id).task, task);
            let destination = world.rig.ports.destination();
            assert_eq!(destination.sends(&tracker()), [id], "dispatched once");
            assert_eq!(destination.writes(&tracker()).len(), 1);
        }

        #[test]
        fn a_model_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on() {
            let seed = tod_seed();
            let name = "a_model_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on";
            let [policy] = planned(&mut Stream::new(seed, name), [16]);
            let world = World::new();
            world.set_cap(ROOMY);
            world.task("paused");
            let mut hand = world.hand(64, Some(&policy), |store| store);
            hand.play(seed, |_| {
                Role::once(vec![Step::Ask(RunRequest::ModelCall(b"turn".to_vec())); 2])
            });
            hand.start();
            world.rig.pause();
            let spend = world.spend();
            let before = snapshot(world.rig.observer());
            let refused = turn(hand.did(), RequestKind::ModelCall).refused;
            assert_eq!(refused, Some(KernelError::Paused));
            assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
            let stand_in = world.rig.ports.model_access();
            let sent = || (stand_in.calls().len(), stand_in.forwards().len());
            assert_eq!(sent(), (0, 0), "the paused call sends nothing");
            assert_eq!(world.spend(), spend, "the paused call holds nothing");
            assert_eq!(snapshot(world.rig.observer()), before);
            world.rig.resume();
            assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
            assert!(matches!(hand.answered(2), RunReply::Model(_)));
            assert_eq!(sent(), (1, 0), "the run's next call is served");
        }

        fn paused_behind_the_input(name: &str, resumed: bool) {
            let seed = tod_seed();
            let [policy] = planned(&mut Stream::new(seed, name), [16]);
            let world = World::new();
            let (mut hand, task) = model_hand(&world, seed, &policy);
            let resume = resumed.then(|| peer_put(&world.rig, world.rig.store_scope(None)));
            let mut moves = Some((world.rig.pause_hook(), resume));
            hand.store.record_commits(move |tx| {
                let mut puts = tx.puts().iter().map(|put| put.record());
                let input = TraceLabel::Input.kind();
                if puts.any(|put| matches!(put, Record::TraceEntry(entry) if entry.kind == input)) {
                    let (pause, resume) = moves.take().expect("one input commit");
                    pause();
                    if let Some(resume) = resume {
                        resume();
                    }
                }
            });
            let tried = hand.store.commit_attempts().len();
            let refused = turn(hand.did(), RequestKind::ModelCall).refused;
            assert_eq!(refused, Some(KernelError::OutcomeUnknown));
            let unknown = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(hand.answered(1), unknown);
            let conflict = Err(CommitError::Conflict(Key::Scope(ScopeId::STORE)));
            assert_eq!(
                hand.store.commit_attempts()[tried..],
                [Ok(()), Ok(()), conflict, Ok(())],
                "the hold, the input, the refused request and the settle"
            );
            assert_eq!(payloads(&world, task, TraceLabel::Input), [b"turn"]);
            assert!(payloads(&world, task, TraceLabel::Request).is_empty());
            let spend = world.spend().unwrap();
            assert_eq!((spend.holds.len(), spend.settled.billionths()), (0, 0));
            let stand_in = world.rig.ports.model_access();
            assert_eq!((stand_in.calls().len(), stand_in.forwards().len()), (0, 0));
            let store = world.rig.row(&Key::Scope(ScopeId::STORE));
            let paused =
                matches!(store.record(), Record::Scope(scope) if scope.paused_at.is_some());
            let moved = if resumed { (false, 2) } else { (true, 1) };
            assert_eq!((paused, store.version()), moved, "the store's row");
        }

        #[test]
        fn a_pause_behind_a_model_turn_s_input_reads_outcome_unknown_and_the_input_stands() {
            let name =
                "a_pause_behind_a_model_turn_s_input_reads_outcome_unknown_and_the_input_stands";
            paused_behind_the_input(name, false);
        }

        #[test]
        fn a_pause_and_its_resume_behind_a_model_turn_s_input_read_outcome_unknown() {
            let name = "a_pause_and_its_resume_behind_a_model_turn_s_input_read_outcome_unknown";
            paused_behind_the_input(name, true);
        }

        #[test]
        fn a_provider_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on() {
            let name = "a_provider_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [provider_body(&mut draws), provider_body(&mut draws)];
            let world = World::new();
            let task = world.task("paused");
            let run = bodies.iter().map(|body| asks(body)).collect();
            let mut hand = provider_hand(&world, &policy, vec![run]);
            hand.start();
            world.rig.pause();
            let before = snapshot(world.rig.observer());
            let refused = turn(hand.did(), RequestKind::ProviderCall).refused;
            assert_eq!(refused, Some(KernelError::Paused));
            assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
            forwarded(&world, &policy, &[]);
            let after = snapshot(world.rig.observer());
            assert_eq!(after, before, "no entry and no hold stands");
            world.rig.resume();
            assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
            let answer = hand.answered(2);
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            forwarded(&world, &policy, &bodies[1..]);
            one_entry(&world, task, TraceLabel::Request);
            settled(&world, 228_000);
        }

        #[test]
        fn a_tool_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on() {
            let seed = tod_seed();
            let name = "a_tool_call_under_the_store_s_pause_reads_denied_and_its_run_goes_on";
            let input = tool_input(&mut Stream::new(seed, name));
            let world = World::new();
            let task = world.task("paused");
            let mut hand = world.plain(64);
            hand.play(seed, move |_| {
                Role::once(vec![Step::Ask(RunRequest::RunTool(input.clone())); 2])
            });
            hand.start();
            world.rig.pause();
            let before = snapshot(world.rig.observer());
            let refused = turn(hand.did(), RequestKind::RunTool).refused;
            assert_eq!(refused, Some(KernelError::Paused));
            assert_eq!(hand.answered(1), RunReply::Refused(RunRefusal::Denied));
            assert_eq!(snapshot(world.rig.observer()), before, "no wait is stored");
            assert_eq!((world.live(), world.submitted()), (vec![], vec![]));
            world.rig.resume();
            let gets = hand.store.gets().len();
            assert_eq!(turn(hand.did(), RequestKind::RunTool).refused, None);
            let gets = hand.store.gets().split_off(gets);
            let waits = gets.iter().filter(|key| matches!(key, Key::Wait(_)));
            assert_eq!(waits.count(), 0, "the relay reloads no wait: {gets:?}");
            let waits = world.waits_of(task);
            let [wait] = &waits[..] else {
                panic!("one wait of the served call: {waits:?}");
            };
            assert_eq!(wait.state, WaitState::Open);
            assert_eq!(hand.answered(2), RunReply::Correlation(wait.correlation_id));
            assert_eq!(world.submitted().len(), 1, "the served call submits once");
        }

        fn once_behind_the_send(world: &World, edit: impl FnOnce() + Send + 'static) {
            let edit = Mutex::new(Some(edit));
            let hook = move || {
                let edit = locked(&edit).take().expect("one send");
                edit();
            };
            world.rig.ports.model_access().on_call(Box::new(hook));
        }

        fn contend_behind_the_send(world: &World, store: &Arc<Hooked>, task: TaskId) {
            let leased = world.rig.task(task).0;
            let mut raised = leased.clone();
            raised.fencing_token = raised.fencing_token.successor().unwrap();
            let puts = [&leased, &raised, &leased];
            let [rewrite, raise, lower] =
                puts.map(|row| peer_put(&world.rig, Record::Task(row.clone())));
            let store = Arc::downgrade(store);
            once_behind_the_send(world, move || {
                rewrite();
                let again = store.clone();
                let at_the_lease_read = move || {
                    raise();
                    again.upgrade().unwrap().before_commit(lower);
                };
                let store = store.upgrade().unwrap();
                store.before_get(Key::Task(task), at_the_lease_read);
            });
        }

        fn cancel_behind_the_send(world: &World, _: &Arc<Hooked>, task: TaskId) {
            let peer = world.rig.other_worker();
            once_behind_the_send(world, move || {
                assert_eq!(peer.cancel_task(task), Ok(()), "the host cancels the task");
            });
        }

        fn leave_behind_the_send(world: &World, _: &Arc<Hooked>, task: TaskId) {
            let mut left = world.rig.task(task).0;
            (left.lease_holder, left.lease_expires_at) = (None, None);
            once_behind_the_send(world, peer_put(&world.rig, Record::Task(left)));
        }

        fn park_behind_the_send(world: &World, _: &Arc<Hooked>, task: TaskId) {
            let mut parked = world.rig.task(task).0;
            parked.state = TaskState::Waiting;
            once_behind_the_send(world, peer_put(&world.rig, Record::Task(parked)));
        }

        fn public_run(world: &World) -> (Arc<Hooked>, Kernel, Lease, RunId) {
            world.set_cap(ROOMY);
            let task = world.task("public");
            let store = Hooked::over(world.rig.worker_store());
            let kernel = kernel_on(&world.rig, store.clone());
            let lease = kernel.claim(task).unwrap();
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            kernel.begin_run(&lease, run, &[]).unwrap();
            (store, kernel, lease, run)
        }

        #[test]
        fn contention_alone_reads_outcome_unknown_behind_a_provider_send() {
            type Edit = fn(&World, &Arc<Hooked>, TaskId);
            let name = "contention_alone_reads_outcome_unknown_behind_a_provider_send";
            let mut draws = Stream::new(tod_seed(), name);
            let (policy, body) = (provider_policy(&mut draws), provider_body(&mut draws));
            let edits: [(Edit, KernelError); 4] = [
                (contend_behind_the_send, KernelError::OutcomeUnknown),
                (cancel_behind_the_send, KernelError::TaskCancelled),
                (leave_behind_the_send, KernelError::NotLeased),
                (park_behind_the_send, KernelError::IllegalTransition),
            ];
            for (edit, want) in edits {
                let world = World::new();
                let (store, kernel, lease, run) = public_run(&world);
                edit(&world, &store, lease.task);
                let limit = Cost::from_billionths(u64::MAX);
                let answer = kernel.provider_call(&lease, run, &policy, &body, limit);
                assert_eq!(answer.map(|_| ()), Err(want));
                forwarded(&world, &policy, std::slice::from_ref(&body));
                settled(&world, 228_000);
            }
        }

        #[test]
        fn a_lease_read_that_contends_behind_a_model_send_reads_contended() {
            let name = "a_lease_read_that_contends_behind_a_model_send_reads_contended";
            let mut draws = Stream::new(tod_seed(), name);
            let (policy, text) = (policy(&mut draws), drawn_bytes(&mut draws, 1, 64));
            let world = World::new();
            let (store, kernel, lease, run) = public_run(&world);
            contend_behind_the_send(&world, &store, lease.task);
            let limit = Cost::from_billionths(u64::MAX);
            let answer = kernel.model_call(&lease, run, &policy, &text, limit);
            assert_eq!(answer.map(|_| ()), Err(KernelError::Contended));
            let moved = Err(CommitError::Conflict(Key::Task(lease.task)));
            let last = [moved.clone(), moved];
            let rule = "the release check and the lease read conflict";
            assert!(store.commit_attempts().ends_with(&last), "{rule}");
            let sent = world.rig.ports.model_access().calls().len();
            assert_eq!(sent, 1, "one send");
            let output = one_entry(&world, lease.task, TraceLabel::Output);
            settled(&world, output.cost.billionths());
        }

        #[track_caller]
        fn unknown_behind_the_send(
            world: &World,
            hand: &mut Hand,
            task: TaskId,
            (seq, charge): (u64, u64),
        ) {
            let leased = world.rig.task(task).0;
            contend_behind_the_send(world, &hand.store, task);
            let tried = hand.store.commit_attempts().len();
            let refused = turn(hand.did(), RequestKind::ProviderCall).refused;
            assert_eq!(refused, Some(KernelError::OutcomeUnknown));
            let unknown = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(hand.answered(seq), unknown);
            let moved = Err(CommitError::Conflict(Key::Task(task)));
            let attempts = [Ok(()), Ok(()), Ok(()), moved.clone(), moved];
            assert_eq!(
                hand.store.commit_attempts()[tried..],
                attempts,
                "the hold, the request, the output with the settle, the release check and the lease read"
            );
            assert_eq!(world.rig.task(task).0, leased, "the lease's token is back");
            let sent = world.rig.ports.model_access().forwards().len();
            assert_eq!(sent, 1, "one send");
            world.rig.ports.model_access().on_call(Box::new(|| ()));
            one_entry(world, task, TraceLabel::Request);
            let output = one_entry(world, task, TraceLabel::Output);
            assert_eq!(output.cost.billionths(), charge);
            settled(world, charge);
        }

        #[test]
        fn a_lease_read_that_contends_behind_a_provider_send_reads_outcome_unknown() {
            let name = "a_lease_read_that_contends_behind_a_provider_send_reads_outcome_unknown";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [0; 3].map(|_| provider_body(&mut draws));
            for (budget, sends) in [(583_999, 1), (584_000, 2)] {
                let world = World::new();
                let task = world.task("edited");
                let wait = wait_on(world.rig.correlation(), START + LONG);
                let mut run = vec![Step::Ask(RunRequest::RegisterWait(wait))];
                run.extend(bodies.iter().map(|body| asks(body)));
                let mut hand = provider_hand(&world, &policy, vec![run]);
                hand.worker = hand
                    .worker
                    .with_provider(policy.clone(), Cost::from_billionths(budget));
                hand.start();
                assert_eq!(turn(hand.did(), RequestKind::RegisterWait).refused, None);
                unknown_behind_the_send(&world, &mut hand, task, (2, 228_000));
                assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
                let answer = hand.answered(3);
                let quiet = RunReply::Refused(RunRefusal::Quiet);
                if sends == 2 {
                    assert!(
                        matches!(answer, RunReply::Model(_)),
                        "budget {budget}: {answer:?}"
                    );
                } else {
                    assert_eq!(answer, quiet, "budget {budget}");
                }
                assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
                assert_eq!(hand.answered(4), quiet, "budget {budget}");
                forwarded(&world, &policy, &bodies[..sends]);
            }
        }

        #[test]
        fn a_lease_read_that_contends_behind_a_free_provider_send_reads_outcome_unknown() {
            let name =
                "a_lease_read_that_contends_behind_a_free_provider_send_reads_outcome_unknown";
            let mut policy = provider_policy(&mut Stream::new(tod_seed(), name));
            policy.max_output = 0;
            let world = World::new();
            let task = world.task("free");
            let mut hand = provider_hand(&world, &policy, vec![vec![asks(&[])]]);
            hand.start();
            unknown_behind_the_send(&world, &mut hand, task, (1, 0));
        }

        type Held = (u64, u64, Option<(RunId, u64)>);

        fn spent(world: &World) -> (u64, Vec<Held>) {
            let spend = world.spend().expect("a spend row");
            let holds = spend.holds.iter().map(|hold| {
                let at = hold.reserved_at.as_millis();
                (hold.amount.billionths(), at, hold.call)
            });
            (spend.settled.billionths(), holds.collect())
        }

        fn quote(body: &[u8]) -> u64 {
            1_000 * body.len() as u64 + 4_000 * 64
        }

        fn price(body: &[u8]) -> u64 {
            1_000 * body.len() as u64 + 4_000 * 32
        }

        fn caller(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) -> Hand {
            let mut hand = world.hand(64, None, |store| store);
            let wait_budget = Cost::from_billionths(0);
            hand.worker = hand.worker.with_provider(policy.clone(), wait_budget);
            let steps: Vec<Step> = bodies.iter().map(|body| asks(body)).collect();
            hand.play(tod_seed(), move |_| Role::once(steps.clone()));
            hand
        }

        fn started(world: &World, policy: &ProviderPolicy, bodies: &[Vec<u8>]) -> Hand {
            let mut hand = caller(world, policy, bodies);
            hand.start();
            hand
        }

        fn past_the_lease(world: &World, task: TaskId) {
            world.at(world.expiry(task) + 1);
        }

        #[track_caller]
        fn answers(hand: &mut Hand, seq: u64) {
            assert_eq!(turn(hand.did(), RequestKind::ProviderCall).refused, None);
            let answer = hand.answered(seq);
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
        }

        #[test]
        fn a_dead_call_that_was_never_sent_is_settled_at_nothing() {
            let name = "a_dead_call_that_was_never_sent_is_settled_at_nothing";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let quotes = bodies.each_ref().map(|body| quote(body));
            let (low, high) = (quotes[0].min(quotes[1]), quotes[0].max(quotes[1]));
            let world = World::new();
            world.set_cap(high + draws.between(0, low - 1));
            let task = world.task("unsent");
            let mut first = started(&world, &policy, &bodies[..1]);
            dies_in_its_call(&mut first, 2);
            let run = one_entry(&world, task, TraceLabel::Checkpoint).run;
            let dead = (quotes[0], START, Some((run, 0)));
            assert_eq!(spent(&world), (0, vec![dead]));
            assert!(entries(&world, task, TraceLabel::Request).is_empty());

            past_the_lease(&world, task);
            let mut second = started(&world, &policy, &bodies[1..]);
            assert_eq!(spent(&world), (0, vec![]));
            answers(&mut second, 1);
            settled(&world, price(&bodies[1]));
            forwarded(&world, &policy, &bodies[1..]);
        }

        #[test]
        fn a_dead_call_whose_settle_was_lost_is_settled_at_its_end_entry() {
            let name = "a_dead_call_whose_settle_was_lost_is_settled_at_its_end_entry";
            let mut draws = Stream::new(tod_seed(), name);
            for (end, fault) in [
                (TraceLabel::Output, None),
                (TraceLabel::Fault, Some(ModelFault::Throttled)),
                (TraceLabel::Fault, Some(ModelFault::Server)),
                (TraceLabel::LateOutput, None),
            ] {
                let policy = provider_policy(&mut draws);
                let first = drawn_bytes(&mut draws, 1, 200);
                let bodies = [first, drawn_bytes(&mut draws, 201, 400)];
                let world = World::new();
                let quotes = quote(&bodies[0]) + quote(&bodies[1]);
                world.set_cap(quotes + draws.between(0, 1 << 20));
                let task = world.task("unsettled");
                let mut hand = started(&world, &policy, &bodies);
                answers(&mut hand, 1);
                let request = one_entry(&world, task, TraceLabel::Request);
                let mut cost = price(&bodies[1]);
                if let Some(class) = fault {
                    let stand_in = world.rig.ports.model_access();
                    stand_in.fail_next(ModelError::new(class, "armed"));
                    let whole = class == ModelFault::Server;
                    cost = if whole { quote(&bodies[1]) } else { 0 };
                }
                if end == TraceLabel::LateOutput {
                    let mut next = request.clone();
                    next.id = run_entry_id(request.run, TraceLabel::Input, 2);
                    next.kind = TraceLabel::Input.kind();
                    world.rig.put(Record::TraceEntry(next));
                }
                dies_in_its_call(&mut hand, 4);
                let dead = (quote(&bodies[1]), START, Some((request.run, 1)));
                assert_eq!(
                    spent(&world),
                    (price(&bodies[0]), vec![dead]),
                    "{end:?} {fault:?}"
                );
                let id = run_entry_id(request.run, end, 1);
                let ends = entries(&world, task, end);
                let entry = ends.iter().find(|entry| entry.id == id);
                let entry = entry.unwrap_or_else(|| panic!("no {end:?} entry at position 1"));
                assert_eq!(entry.cost.billionths(), cost, "{end:?} {fault:?}");

                past_the_lease(&world, task);
                let _next = started(&world, &policy, &[]);
                settled(&world, price(&bodies[0]) + cost);
            }
        }

        #[test]
        fn a_dead_call_with_no_end_entry_is_charged_whole_at_the_call_bound() {
            let name = "a_dead_call_with_no_end_entry_is_charged_whole_at_the_call_bound";
            let mut draws = Stream::new(tod_seed(), name);
            for age in [59_999, 60_000] {
                let policy = provider_policy(&mut draws);
                let bodies = [drawn_bytes(&mut draws, 1, 400)];
                let hold = quote(&bodies[0]);
                let world = World::new();
                world.set_cap(hold + draws.between(0, 1 << 20));
                let task = world.task("unknown");
                let mut first = started(&world, &policy, &bodies);
                let reserved_at = START + draws.between(3, 900);
                world.at(reserved_at);
                dies_in_its_call(&mut first, 3);
                let request = one_entry(&world, task, TraceLabel::Request);
                let standing = (0, vec![(hold, reserved_at, Some((request.run, 0)))]);
                assert_eq!(spent(&world), standing);

                past_the_lease(&world, task);
                let _second = started(&world, &policy, &[]);
                assert_eq!(spent(&world), standing, "1 ms past the lease");
                assert!(world.expiry(task) < reserved_at + age, "the lease ended");
                let mut third = caller(&world, &policy, &[]);
                world.at(reserved_at + age);
                let last = run_entry_id(request.run, TraceLabel::LateOutput, 0);
                let observer = world.rig.worker_store();
                let hook = move || observer.advance(1);
                third.store.after_get(Key::TraceEntry(last), hook);
                third.start();
                assert_eq!(third.store.ran().after_get, 1, "the last read of the trace");
                if age < 60_000 {
                    assert_eq!(spent(&world), standing, "read 1 ms short of the bound");
                } else {
                    settled(&world, hold);
                }
            }
        }

        #[test]
        fn a_dead_call_of_an_ended_task_is_cleared_at_the_call_bound() {
            let name = "a_dead_call_of_an_ended_task_is_cleared_at_the_call_bound";
            let mut draws = Stream::new(tod_seed(), name);
            for kill in [2, 3, 4] {
                let policy = provider_policy(&mut draws);
                let world = World::new();
                let bodies = [(); 4].map(|()| drawn_bytes(&mut draws, 1, 400));
                let quotes: u64 = bodies.iter().map(|body| quote(body)).sum();
                world.set_cap(quotes + draws.between(0, 1 << 20));
                let (mut dead, mut tasks) = (Vec::new(), Vec::new());
                let keys = ["running", "waiting", "cancelled", "done"];
                for (key, body) in keys.into_iter().zip(&bodies) {
                    let task = world.task(key);
                    let mut hand = started(&world, &policy, std::slice::from_ref(body));
                    dies_in_its_call(&mut hand, kill);
                    let run = one_entry(&world, task, TraceLabel::Checkpoint).run;
                    dead.push((quote(body), START, Some((run, 0))));
                    tasks.push(task);
                }
                assert_eq!(spent(&world), (0, dead.clone()));

                let [running, waiting, cancelled, done] = tasks[..] else {
                    unreachable!("four tasks");
                };
                world.at(START + 40_000);
                let (other, _, _) = world.second();
                other.claim(running).unwrap();
                let lease = other.claim(waiting).unwrap();
                let wait = wait_on(world.rig.correlation(), START + LONG);
                other.register_wait(&lease, wait).unwrap();
                park(&other, &lease);
                other.cancel_task(cancelled).unwrap();
                let lease = other.claim(done).unwrap();
                let pending = other.wake_context(done).unwrap().pending_events;
                let finish = Committed::new(pending, vec![], vec![], StepEnd::Finish);
                other.commit_step(&lease, finish).unwrap();
                let states: Vec<_> = tasks
                    .iter()
                    .map(|&task| world.rig.task(task).0.state)
                    .collect();
                let want = [
                    TaskState::Running,
                    TaskState::Waiting,
                    TaskState::Cancelled,
                    TaskState::Done,
                ];
                assert_eq!(states, want);

                let charge = |body: &Vec<u8>| match kill {
                    2 => 0,
                    3 => quote(body),
                    _ => price(body),
                };
                let charged = charge(&bodies[2]) + charge(&bodies[3]);
                let cleared = (charged, dead[..2].to_vec());
                for (age, want) in [(59_999, (0, dead.clone())), (60_000, cleared)] {
                    world.at(START + age);
                    let task = world.task(&format!("starts at {age}"));
                    let _starts = started(&world, &policy, &[]);
                    assert_eq!(held(&world, task).2, 1, "a worker claimed the new task");
                    assert_eq!(spent(&world), want, "kill {kill} at the age {age}");
                }
            }
        }

        #[test]
        fn a_dead_hold_is_cleared_under_the_lease_and_at_the_row_s_version() {
            let name = "a_dead_hold_is_cleared_under_the_lease_and_at_the_row_s_version";
            let mut draws = Stream::new(tod_seed(), name);
            for claimed in [true, false] {
                let policy = provider_policy(&mut draws);
                let bodies = [drawn_bytes(&mut draws, 1, 400)];
                let amount = draws.between(1, 1 << 20);
                let world = World::new();
                world.set_cap(quote(&bodies[0]) + amount);
                let task = world.task("dead");
                let mut first = started(&world, &policy, &bodies);
                dies_in_its_call(&mut first, 2);
                let standing = spent(&world);
                assert_eq!(standing.1.len(), 1);

                past_the_lease(&world, task);
                let (peer, _, _) = world.second();
                let beside = peer.claim(world.task("beside")).unwrap();
                let at = world.rig.observer().now().unwrap().as_millis();
                let mut second = caller(&world, &policy, &[]);
                assert_eq!(second.did(), PassKind::Claimed);
                assert_eq!(held(&world, task).2, 2, "the second worker's claim");
                if claimed {
                    before_commit_number(&second, 2, handoff(&world, task));
                } else {
                    let id = world.rig.correlation();
                    before_commit_number(&second, 2, move || {
                        let amount = Cost::from_billionths(amount);
                        peer.reserve_spend(&beside, id, amount).unwrap();
                    });
                }
                assert_eq!(second.did(), PassKind::Started);
                assert_eq!(second.store.ran().before_commit, 2, "claimed: {claimed}");
                let row = Key::Spend(world.rig.scope);
                let attempts = second.store.commit_attempts();
                if claimed {
                    assert_eq!(attempts.last(), Some(&Err(CommitError::Fenced(task))));
                    assert_eq!(held(&world, task).2, 3, "the later claim");
                    assert_eq!(spent(&world), standing, "every hold stands");
                } else {
                    assert!(attempts.ends_with(&[Err(CommitError::Conflict(row)), Ok(())]));
                    assert_eq!(spent(&world), (0, vec![(amount, at, None)]));
                }
            }
        }

        #[test]
        fn a_failed_pass_ends_no_wake_and_keeps_what_it_cleared() {
            let name = "a_failed_pass_ends_no_wake_and_keeps_what_it_cleared";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let task = world.task("twice");
            let mut first = started(&world, &policy, &bodies[..1]);
            dies_in_its_call(&mut first, 4);
            let (_, holds) = spent(&world);
            assert_eq!(holds.len(), 1);

            past_the_lease(&world, task);
            let mut second = caller(&world, &policy, &bodies[1..]);
            let row = Key::Spend(world.rig.scope);
            second.store.fail_get_of(row, PortErrorKind::Unavailable);
            second.start();
            assert_eq!(second.store.ran().read_faults, 1, "the pass's read failed");
            assert_eq!(spent(&world), (0, holds.clone()));
            dies_in_its_call(&mut second, 4);
            let (_, both) = spent(&world);
            assert_eq!((both.len(), both[0]), (2, holds[0]));

            past_the_lease(&world, task);
            let mut third = caller(&world, &policy, &[]);
            assert_eq!(third.did(), PassKind::Claimed);
            let records = third.store.records();
            records.kill_after(records.commits() + 2);
            assert_eq!(third.did(), PassKind::Started);
            assert!(third.store.records().killed(), "the second hold's commit");
            assert_eq!(spent(&world), (price(&bodies[0]), vec![both[1]]));

            past_the_lease(&world, task);
            let _fourth = started(&world, &policy, &[]);
            settled(&world, price(&bodies[0]) + price(&bodies[1]));
        }

        #[test]
        fn a_pass_ends_at_its_first_failed_read_with_every_hold_standing() {
            let name = "a_pass_ends_at_its_first_failed_read_with_every_hold_standing";
            let mut draws = Stream::new(tod_seed(), name);
            for leg in [
                "row",
                "clock",
                "checkpoint",
                "task",
                "request",
                "output",
                "settle",
                "lease",
                "fault",
                "late-output",
            ] {
                let policy = provider_policy(&mut draws);
                let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
                let world = World::new();
                let quotes = quote(&bodies[0]) + quote(&bodies[1]);
                world.set_cap(quotes + draws.between(0, 1 << 20));
                let task = world.task("unread");
                let row = Key::Spend(world.rig.scope);
                let mut first = started(&world, &policy, &bodies);
                let has_end = !matches!(leg, "fault" | "late-output");
                if has_end {
                    let (store, key) = (first.store.clone(), row.clone());
                    before_commit_number(&first, 2, move || {
                        store.fail_get_of(key, PortErrorKind::Unavailable);
                    });
                    answers(&mut first, 1);
                } else {
                    refuse_two_commits(&mut first, 3, price(&bodies[0]));
                }
                dies_in_its_call(&mut first, 4);
                let run = one_entry(&world, task, TraceLabel::Checkpoint).run;
                let dead = [0, 1].map(|at| (quote(&bodies[at]), START, Some((run, at as u64))));
                assert_eq!(spent(&world), (0, dead.to_vec()));

                past_the_lease(&world, task);
                let mut second = caller(&world, &policy, &[]);
                let store = second.store.clone();
                let entry = |label| Key::TraceEntry(run_entry_id(run, label, 0));
                let fail = |key| store.fail_get_of(key, PortErrorKind::Unavailable);
                let behind = |read: Key, key: Key| {
                    let store = store.clone();
                    let hook = move || store.fail_get_of(key, PortErrorKind::Unavailable);
                    second.store.after_get(read, hook);
                };
                match leg {
                    "row" => fail(row),
                    "checkpoint" => fail(entry(TraceLabel::Checkpoint)),
                    "request" => fail(entry(TraceLabel::Request)),
                    "output" => fail(entry(TraceLabel::Output)),
                    "fault" => fail(entry(TraceLabel::Fault)),
                    "late-output" => fail(entry(TraceLabel::LateOutput)),
                    "lease" => {
                        let (store, key) = (store.clone(), Key::Task(task));
                        second.store.record_commits(move |commit| {
                            if let Record::TraceEntry(_) = commit.puts()[0].record() {
                                store.fail_get_of(key.clone(), PortErrorKind::Unavailable);
                            }
                        });
                    }
                    "task" => behind(entry(TraceLabel::Checkpoint), Key::Task(task)),
                    "settle" => behind(row.clone(), row),
                    _ => {
                        let store = store.clone();
                        let hook = move || store.fail_next_clock(PortErrorKind::Unavailable);
                        second.store.after_get(row, hook);
                    }
                }
                second.start();
                let ran = second.store.ran();
                assert_eq!(ran.read_faults + ran.clock_faults, 1, "{leg}");
                let row_reads = second.store.reads(&Key::Spend(world.rig.scope));
                assert!(leg != "lease" || row_reads == 0, "{leg}");
                assert_eq!(spent(&world), (0, dead.to_vec()), "{leg}");

                past_the_lease(&world, task);
                let _third = started(&world, &policy, &[]);
                let charge = if has_end { price } else { quote };
                settled(&world, charge(&bodies[0]) + price(&bodies[1]));
            }
        }

        #[test]
        fn a_dead_hold_whose_run_has_no_checkpoint_stands_alone() {
            let name = "a_dead_hold_whose_run_has_no_checkpoint_stands_alone";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [(); 2].map(|()| drawn_bytes(&mut draws, 1, 400));
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let mut runs = Vec::new();
            for (key, body) in ["damaged", "whole"].into_iter().zip(&bodies) {
                let task = world.task(key);
                let mut hand = started(&world, &policy, std::slice::from_ref(body));
                dies_in_its_call(&mut hand, 4);
                runs.push(one_entry(&world, task, TraceLabel::Checkpoint).run);
                world.rig.kernel.cancel_task(task).unwrap();
            }
            world.at(START + 60_000);
            world.task("starts");
            let mut hand = caller(&world, &policy, &[]);
            let checkpoint = run_entry_id(runs[0], TraceLabel::Checkpoint, 0);
            hand.store.answer_absent(Some(Key::TraceEntry(checkpoint)));
            hand.start();
            let stands = (quote(&bodies[0]), START, Some((runs[0], 0)));
            assert_eq!(spent(&world), (price(&bodies[1]), vec![stands]));
        }

        #[test]
        fn a_dead_hold_is_charged_at_most_its_amount() {
            let name = "a_dead_hold_is_charged_at_most_its_amount";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let short = drawn_bytes(&mut draws, 1, 200);
            let bodies = [short, drawn_bytes(&mut draws, 329, 500)];
            let (hold, cost) = (quote(&bodies[0]), price(&bodies[1]));
            assert!(cost > hold, "the later call costs more than the first held");
            let world = World::new();
            world.set_cap(hold + quote(&bodies[1]) + draws.between(0, 1 << 20));
            let task = world.task("refused");
            let mut hand = started(&world, &policy, &bodies);
            let run = one_entry(&world, task, TraceLabel::Checkpoint).run;
            let scope = world.rig.row(&Key::Scope(world.rig.scope)).into_record();
            let (moves, store) = (peer_put(&world.rig, scope), hand.store.clone());
            let row = Key::Spend(world.rig.scope);
            before_commit_number(&hand, 2, move || {
                moves();
                store.fail_get_of(row, PortErrorKind::Unavailable);
            });
            let refused = turn(hand.did(), RequestKind::ProviderCall).refused;
            assert_eq!(refused, Some(KernelError::Contended));
            assert_eq!(hand.store.ran().read_faults, 1, "the settle's read failed");
            let dead = (hold, START, Some((run, 0)));
            assert_eq!(spent(&world), (0, vec![dead]));
            assert!(entries(&world, task, TraceLabel::Request).is_empty());
            // The stored row is an earlier build's: the next call took the left hold's position.
            share_a_position(&world, || answers(&mut hand, 2));
            let request = one_entry(&world, task, TraceLabel::Request);
            assert_eq!(request.id, run_entry_id(run, TraceLabel::Request, 0));
            assert_eq!(spent(&world), (cost, vec![dead]));
            assert_eq!(hand.did(), PassKind::Ended(EndCause::PeerGone));

            past_the_lease(&world, task);
            let _next = started(&world, &policy, &[]);
            settled(&world, cost + hold);
        }

        #[test]
        fn a_first_worker_that_settles_behind_the_bound_changes_no_charge() {
            let name = "a_first_worker_that_settles_behind_the_bound_changes_no_charge";
            let mut draws = Stream::new(tod_seed(), name);
            let policy = provider_policy(&mut draws);
            let bodies = [drawn_bytes(&mut draws, 1, 400)];
            let world = World::new();
            world.set_cap(quote(&bodies[0]) + draws.between(0, 1 << 20));
            let task = world.task("late");
            let mut first = started(&world, &policy, &bodies);
            let rival = Mutex::new(Some(caller(&world, &policy, &[])));
            let seen = Arc::new(Mutex::new(None));
            let (observer, met) = (world.rig.worker_store(), seen.clone());
            let row = Key::Spend(world.rig.scope);
            let inside = move || {
                let mut rival = locked(&rival).take().expect("one call is sent");
                observer.advance(60_000);
                rival.start();
                *locked(&met) = observer.get(&row).unwrap().map(Versioned::into_record);
            };
            world.rig.ports.model_access().on_call(Box::new(inside));
            assert_eq!(first.did(), PassKind::Ended(EndCause::LeaseLost));
            let charged = locked(&seen).take();
            let Some(Record::Spend(charged)) = charged else {
                panic!("the rival's start left a spend row: {charged:?}");
            };
            assert!(charged.holds.is_empty());
            assert_eq!(charged.settled.billionths(), quote(&bodies[0]));
            assert_eq!(
                world.spend(),
                Some(charged),
                "the late settle finds no hold"
            );
            let output = one_entry(&world, task, TraceLabel::Output);
            assert_eq!(output.cost.billionths(), price(&bodies[0]));
        }
    }
}
