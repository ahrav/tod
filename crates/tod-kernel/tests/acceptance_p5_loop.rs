use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, InMemoryRecordStore, IndexEntry, PageLimit, PendingEvent,
    PendingSummary, Put, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction,
    Versioned,
};
use tod_core::ports::runner::{
    FailedCall, InMemoryRunner, PeerMove, RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer,
    Submitted,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Alert, AlertKind, CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    EffectKind, EventId, EventStatus, FencingToken, IntakeFailure, Key, Note, NoteId, Operation,
    OperationId, OperationState, Receipt, Scope, ScopeId, Serves, SourceCursor, SourceId, Task,
    TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{
    EffectRequest, HealthState, LEASE_TERM_MS, Lease, RESTART_BOUND, SettleOutcome, Settlement,
    StepEnd,
};
use tod_kernel::{
    CheckStage, DenialKind, EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, Turn,
    Worker, WorkerPass,
};

#[path = "support/script.rs"]
mod script;
mod support;

use script::{Role, Step};
use support::*;

const LONG: u64 = 600_000;

/// One relayed `register_wait` that stores a new wait accounts for three additional reads of the wait's key.
const REGISTRATION_READS: usize = 3;

struct Fixture {
    rig: Rig,
    store: Arc<Hooked>,
    clocked: Arc<Clocked>,
    runner: Arc<InMemoryRunner>,
    logged: Arc<Logged>,
    blobs: Arc<PutLog>,
    destination: Arc<Scripted>,
    own: InMemoryPorts,
    worker: Worker,
}

impl Fixture {
    /// `skew` offsets the worker's initial clock from `START` in milliseconds. `extra` names sources that the
    /// fixture registers beside the rig's.
    fn new(limits: RunLimits, skew: i64, extra: &[&str]) -> Self {
        Self::over(Arc::new(InMemoryRunner::default()), limits, skew, extra)
    }

    fn over(runner: Arc<InMemoryRunner>, limits: RunLimits, skew: i64, extra: &[&str]) -> Self {
        let rig = Rig::new();
        let mut sources = vec![rig.source.clone()];
        for name in extra {
            let source = SourceId::new(name).unwrap();
            let compartment = CompartmentId::of(rig.scope);
            let cursor = SourceCursor::new(
                source.clone(),
                STALE_AFTER_MS,
                rig.scope,
                compartment,
                rig.at(),
            );
            rig.put(Record::SourceCursor(cursor));
            sources.push(source);
        }
        let store = Hooked::over(rig.worker_store());
        let clocked = Arc::new(Clocked {
            inner: store.clone(),
            cap: AtomicU64::new(u64::MAX),
            fail_now: AtomicBool::new(false),
            fail_get: Mutex::new(None),
            fail_summary: AtomicBool::new(false),
            summary_reads: AtomicUsize::new(0),
            fail_due: Mutex::new(None),
            show_claimable: Mutex::new(None),
            after_now: Mutex::new(None),
            clock_down: AtomicBool::new(false),
            refuse_commit: AtomicBool::new(false),
            gets: AtomicUsize::new(0),
            pending_of_calls: AtomicUsize::new(0),
            pending_record_reads: AtomicUsize::new(0),
            wait_index_reads: AtomicUsize::new(0),
        });
        let own = rig.ports.worker();
        let at = START.checked_add_signed(skew).unwrap();
        own.clock().set(Timestamp::from_millis(at));
        let destination = rig.destination.sharing("worker", vec![]);
        let mut ports = own.ports();
        ports.record_store = clocked.clone();
        ports.destination = destination.clone();
        let blobs = Arc::new(PutLog {
            inner: ports.blob_store.clone(),
            puts: Mutex::new(vec![]),
        });
        ports.blob_store = blobs.clone();
        let logged = Arc::new(Logged {
            inner: runner.clone(),
            submits: Mutex::new(vec![]),
            submitted: Mutex::new(vec![]),
            submit_errors: Mutex::new(vec![]),
            stop_errors: Mutex::new(vec![]),
            polls: AtomicUsize::new(0),
            asked: Mutex::new(vec![]),
            answers: Mutex::new(vec![]),
            fail_poll: Mutex::new(None),
            stops: Mutex::new(vec![]),
            stop_tasks: Mutex::new(vec![]),
            on_submit: Mutex::new(None),
            panic_stop: AtomicBool::new(false),
        });
        let worker = Worker::new(ports, logged.clone(), sources, limits).unwrap();
        Self {
            rig,
            store,
            clocked,
            runner,
            logged,
            blobs,
            destination,
            own,
            worker,
        }
    }

    /// Subsequent submissions use `role(task)` and the same `seed`.
    fn play(&self, seed: u64, role: impl Fn(TaskId) -> Role + Send + Sync + 'static) {
        let make = move |task| script::peer(role(task), seed);
        self.runner.on_submit(Box::new(make));
    }

    fn pass(&mut self) -> WorkerPass {
        self.worker.pass()
    }

    fn did(&mut self) -> PassKind {
        self.pass().did
    }

    fn at(&self, millis: u64) {
        self.rig
            .observer()
            .set(Timestamp::from_millis(START + millis));
    }

    fn now(&self) -> u64 {
        self.rig.observer().now().unwrap().as_millis()
    }

    fn task(&self, key: &str) -> TaskId {
        let event = self.rig.take_in(arrival(key));
        self.rig.kernel.bind(event).unwrap().expect("a new task")
    }

    fn run(&self) -> CorrelationId {
        *self.runner.runs().last().expect("an accepted run")
    }

    fn log(&self) -> Vec<RunEvent> {
        self.runner.log(self.run())
    }

    fn reply(&self, seq: u64) -> RunReply {
        let log = self.log();
        let found = log.into_iter().find_map(|event| match event {
            RunEvent::Answered(n, reply) if n == seq => Some(reply),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("no answer to request {seq}"))
    }

    fn submits(&self) -> Vec<(CorrelationId, TaskId)> {
        locked(&self.logged.submits).clone()
    }

    fn polls(&self) -> usize {
        self.logged.polls.load(Ordering::SeqCst)
    }

    fn stops(&self) -> usize {
        let log = self.log();
        log.iter()
            .filter(|event| **event == RunEvent::Stopped)
            .count()
    }

    fn counted(&self) -> Arc<AtomicUsize> {
        let applied = Arc::new(AtomicUsize::new(0));
        let counted = applied.clone();
        self.store.record_commits(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        applied
    }

    /// `start` returns the store time of the claim pass, which precedes the start pass.
    fn start(&mut self) -> u64 {
        assert_eq!(self.did(), PassKind::Claimed);
        let granted = self.now();
        assert_eq!(self.did(), PassKind::Started);
        granted
    }

    fn clear_check(&self) {
        let key = Key::SourceCursor(self.rig.source.clone());
        let Record::SourceCursor(mut row) = self.rig.row(&key).into_record() else {
            panic!("a cursor row under the cursor key");
        };
        row.checked_at = None;
        self.rig.put(Record::SourceCursor(row));
    }

    fn expiry(&self, task: TaskId) -> u64 {
        let expiry = self.rig.task(task).0.lease_expires_at;
        expiry.expect("a leased task").as_millis()
    }

    fn listed(&self, task: TaskId) -> bool {
        let work = self.rig.kernel.next_work(PageLimit::MAX).unwrap();
        work.claimable.contains(&task)
    }

    /// A `Running` task becomes claimable 1 ms after its lease expires.
    fn listed_past_expiry(&self, task: TaskId) {
        assert_eq!(self.rig.task(task).0.state, TaskState::Running);
        let expiry = self.expiry(task);
        self.at(expiry - START);
        assert!(!self.listed(task), "the task stands unlisted at its expiry");
        self.at(expiry + 1 - START);
        assert!(self.listed(task), "the task is listed 1 ms past its expiry");
    }

    /// The new scope alone reads the note's compartment.
    fn foreign_note(&self) -> Key {
        let scope = ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap();
        self.rig
            .put(Record::Scope(self.rig.scope_record(scope, None, &[scope])));
        let id = NoteId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let body = ContentHash::of(b"a foreign note");
        let note = Note::new(id, body, scope, CompartmentId::of(scope), self.rig.at());
        self.rig.put(Record::Note(note));
        Key::Note(id)
    }
}

/// `submits` includes run ids from failed `submit` calls.
struct Logged {
    inner: Arc<InMemoryRunner>,
    submits: Mutex<Vec<(CorrelationId, TaskId)>>,
    submitted: Mutex<Vec<Result<Submitted, PortErrorKind>>>,
    submit_errors: Mutex<Vec<PortErrorKind>>,
    stop_errors: Mutex<Vec<PortErrorKind>>,
    polls: AtomicUsize,
    asked: Mutex<Vec<RunRequest>>,
    answers: Mutex<Vec<(CorrelationId, u64)>>,
    fail_poll: Mutex<Option<PortErrorKind>>,
    stops: Mutex<Vec<CorrelationId>>,
    stop_tasks: Mutex<Vec<TaskId>>,
    on_submit: Mutex<Option<Hook>>,
    panic_stop: AtomicBool,
}

impl Logged {
    fn named(&self, run: CorrelationId, task: TaskId) {
        assert!(
            locked(&self.submits).contains(&(run, task)),
            "a poll, an answer and a stop name the task of the worker's submit under the id"
        );
    }
}

impl Runner for Logged {
    fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        if let Some(hook) = locked(&self.on_submit).take() {
            hook();
        }
        locked(&self.submits).push((run, task));
        let submitted = self.inner.submit(run, task);
        locked(&self.submitted).push(submitted.as_ref().copied().map_err(PortError::kind));
        submitted.inspect_err(|error| locked(&self.submit_errors).push(error.kind()))
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        self.named(run, task);
        self.polls.fetch_add(1, Ordering::SeqCst);
        if let Some(kind) = locked(&self.fail_poll).take() {
            return Err(PortError::new(kind, "an armed poll failure"));
        }
        let polled = self.inner.poll(run, task);
        if let Ok(RunPoll::Asked { request, .. }) = &polled {
            locked(&self.asked).push(request.clone());
        }
        polled
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        self.named(run, task);
        locked(&self.answers).push((run, seq));
        self.inner.answer(run, task, seq, reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        locked(&self.stops).push(run);
        locked(&self.stop_tasks).push(task);
        self.named(run, task);
        assert!(
            !self.panic_stop.load(Ordering::SeqCst),
            "an armed stop panic"
        );
        self.inner
            .stop(run, task)
            .inspect_err(|error| locked(&self.stop_errors).push(error.kind()))
    }
}

/// `puts` records attempted writes, including those that return `Err`.
struct PutLog {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
}

impl BlobStore for PutLog {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push(bytes.to_vec());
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

struct ReadClock {
    inner: Arc<dyn Clock>,
    reads: AtomicUsize,
}

impl Clock for ReadClock {
    fn now(&self) -> Timestamp {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.now()
    }
}

struct DrawLog {
    inner: Arc<dyn Entropy>,
    draws: Mutex<Vec<u128>>,
}

impl Entropy for DrawLog {
    fn next_u128(&self) -> u128 {
        let draw = self.inner.next_u128();
        locked(&self.draws).push(draw);
        draw
    }
}

fn counted(ports: &mut Ports) -> (Arc<ReadClock>, Arc<DrawLog>) {
    let clock = Arc::new(ReadClock {
        inner: ports.clock.clone(),
        reads: AtomicUsize::new(0),
    });
    let entropy = Arc::new(DrawLog {
        inner: ports.entropy.clone(),
        draws: Mutex::new(vec![]),
    });
    ports.clock = clock.clone();
    ports.entropy = entropy.clone();
    (clock, entropy)
}

enum Failing {
    Row(Key),
    Operations,
}

/// `Clocked::get` panics when its count reaches `GETS_A_READING`. Each `now` call resets the count.
const GETS_A_READING: usize = 1 << 16;

struct Clocked {
    inner: Arc<Hooked>,
    cap: AtomicU64,
    fail_now: AtomicBool,
    /// While armed, each `get` of the named rows fails `Unavailable`. With the flag set, the failures start
    /// after the next commit that applies.
    fail_get: Mutex<Option<(Failing, bool)>>,
    fail_summary: AtomicBool,
    summary_reads: AtomicUsize,
    /// The count of `records_due` reads that answer before one fails `Unavailable`.
    fail_due: Mutex<Option<usize>>,
    /// The next `ClaimableFrom` read consumes the stored pair and inserts the row at the stored index.
    show_claimable: Mutex<Option<(usize, Versioned)>>,
    /// With `after_now` set, the next `now` that reaches `inner.now()` consumes the timestamp, sets the clock to it,
    /// and returns the pre-update result.
    after_now: Mutex<Option<Timestamp>>,
    /// While set, each `now` call fails `Unavailable`.
    clock_down: AtomicBool,
    refuse_commit: AtomicBool,
    /// The count of `get` calls since the last `now` call.
    gets: AtomicUsize,
    pending_of_calls: AtomicUsize,
    pending_record_reads: AtomicUsize,
    wait_index_reads: AtomicUsize,
}

impl RecordStore for Clocked {
    fn max_version(&self) -> u64 {
        let cap = self.cap.load(Ordering::SeqCst);
        cap.min(self.inner.max_version())
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.gets.store(0, Ordering::SeqCst);
        if self.fail_now.swap(false, Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed clock failure",
            ));
        }
        if self.clock_down.load(Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed run of clock failures",
            ));
        }
        if let Some(at) = locked(&self.after_now).take() {
            let now = self.inner.now();
            self.inner.records().set(at);
            return now;
        }
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let gets = self.gets.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(
            gets < GETS_A_READING,
            "{gets} gets behind one clock reading"
        );
        let fails = match &*locked(&self.fail_get) {
            Some((Failing::Row(named), false)) => named == key,
            Some((Failing::Operations, false)) => matches!(key, Key::Operation(_)),
            _ => false,
        };
        if fails {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed get failure",
            ));
        }
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.summary_reads.fetch_add(1, Ordering::Relaxed);
        if self.fail_summary.swap(false, Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an armed count failure",
            ));
        }
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.wait_index_reads.fetch_add(1, Ordering::Relaxed);
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.wait_index_reads.fetch_add(1, Ordering::Relaxed);
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        if matches!(entry, IndexEntry::PendingSource(_)) {
            self.pending_record_reads.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.records_with(entry, after, limit)
    }

    fn pending_of(
        &self,
        source: &SourceId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<PendingEvent>, PortError> {
        self.pending_of_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.pending_of(source, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let mut armed = locked(&self.fail_due);
        match armed.as_mut() {
            Some(0) => {
                *armed = None;
                return Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "an armed due-read failure",
                ));
            }
            Some(left) => *left -= 1,
            None => {}
        }
        drop(armed);
        let mut page = self.inner.records_due(index, through, after, limit)?;
        if index == DueIndex::ClaimableFrom
            && let Some((at, row)) = locked(&self.show_claimable).take()
        {
            page.insert(at, row);
            page.truncate(limit.get());
        }
        Ok(page)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        if self.refuse_commit.swap(false, Ordering::SeqCst) {
            return Err(CommitError::Invalid);
        }
        let cap = self.max_version();
        let past = |put: &&Put| put.expect().next().is_none_or(|next| next > cap);
        if cap < self.inner.max_version()
            && let Some(put) = transaction.puts().iter().find(past)
        {
            return Err(CommitError::Conflict(put.key()));
        }
        let applied = self.inner.commit(transaction);
        if applied.is_ok()
            && let Some((_, after_commit)) = locked(&self.fail_get).as_mut()
        {
            *after_commit = false;
        }
        applied
    }
}

struct PanicsOnReply(RunRequest);

impl ScriptedPeer for PanicsOnReply {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        assert!(reply.is_none(), "the peer panics on its first reply");
        PeerMove::Ask(self.0.clone())
    }
}

/// The panic test expects the caught payload to equal the `assert!` message from `PanicsOnReply::next`.
const PLACED_PANIC: &str = "the peer panics on its first reply";

fn limits(turns: u32, deadline_ms: u64, page: u64) -> RunLimits {
    let page = PageLimit::new(usize::try_from(page).unwrap()).unwrap();
    RunLimits::new(turns, deadline_ms, page)
}

fn turn(did: PassKind, request: RequestKind) -> Turn {
    match did {
        PassKind::Relayed(turn) if turn.request == request => turn,
        other => panic!("a pass relays a {request:?} request, got {other:?}"),
    }
}

fn effect(kind: &str) -> Step {
    let kind = EffectKind::new(kind).unwrap();
    Step::Effect {
        kind,
        destination: tracker(),
    }
}

fn finisher() -> Role {
    Role::once(vec![
        Step::Ask(RunRequest::WakeContext),
        Step::Handle(StepEnd::Finish),
    ])
}

fn reader(key: Key) -> Role {
    Role::looping(vec![Step::Ask(RunRequest::Read(key))])
}

fn first_then(
    first: impl Fn(TaskId) -> Role + Send + Sync + 'static,
    then: Role,
) -> impl Fn(TaskId) -> Role + Send + Sync + 'static {
    let runs = AtomicUsize::new(0);
    move |task| match runs.fetch_add(1, Ordering::SeqCst) {
        0 => first(task),
        _ => then.clone(),
    }
}

fn bump_operations(store: InMemoryRecordStore) -> impl FnOnce() + Send + 'static {
    move || {
        for row in store.scan(RecordKind::Operation).unwrap() {
            let expect = Expect::Version(row.version());
            let put = Transaction::new().put(row.into_record(), expect);
            assert_eq!(store.commit(put), Ok(()));
        }
    }
}

fn bump_row(store: InMemoryRecordStore, key: Key) -> impl FnOnce() + Send + 'static {
    move || {
        let row = store.get(&key).unwrap().expect("a stored row");
        let put = Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
        assert_eq!(store.commit(put), Ok(()));
    }
}

fn claimed_with_a_due_wait(seed: u64, page: u64) -> (Fixture, TaskId, CorrelationId) {
    let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
    let task = fx.task("due");
    fx.play(seed, move |_| reader(Key::Task(task)));
    assert_eq!(fx.did(), PassKind::Claimed);
    let (row, id, at) = (fx.rig.task(task).0, fx.rig.correlation(), fx.rig.at());
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let wait = Wait::new(id, task, trigger, at, rule, row.scope, row.compartment, at);
    fx.rig.put(Record::Wait(wait));
    (fx, task, id)
}

fn next_draw(fx: &Fixture) -> u128 {
    fx.own.ports().entropy.next_u128()
}

mod acceptance {
    mod p5 {
        use super::super::*;

        #[test]
        fn worker_walks_the_wake_path() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "worker_walks_the_wake_path");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("held");
            let killed = Hooked::over(fx.rig.worker_store());
            let handle = fx.rig.destination.sharing("earlier", vec![]);
            let earlier = kernel_of(&fx.rig, killed.clone(), handle);
            let lease = earlier.claim(task).unwrap();
            let kind = EffectKind::new("held").unwrap();
            let request = EffectRequest::new(kind, tracker(), b"held".to_vec());
            let held = earlier.request_effect(&lease, request).unwrap();
            let records = killed.records();
            records.kill_after(records.commits() + 1);
            assert_eq!(
                earlier.dispatch(&lease, held),
                Err(KernelError::Unavailable)
            );
            assert!(records.killed(), "the kill refused the outcome commit");
            assert_eq!(fx.rig.operation(held).state, OperationState::Dispatched);

            let listed = Arc::new(Mutex::new(Vec::new()));
            let (seen, runner) = (listed.clone(), fx.runner.clone());
            fx.store.record_commits(move |transaction| {
                let confirms = transaction.puts().iter().any(|put| {
                    matches!(put.record(), Record::Operation(operation)
                        if operation.id == held && operation.state == OperationState::Confirmed)
                });
                if confirms {
                    locked(&seen).push(runner.runs().len());
                }
            });
            let intent = EffectRequest::new(
                EffectKind::new("send").unwrap(),
                tracker(),
                b"step".to_vec(),
            );
            let stepped =
                tod_core::verbs::Step::new(vec![], vec![], vec![intent], StepEnd::Continue);
            let steps = vec![
                Step::Ask(RunRequest::WakeContext),
                Step::Ask(RunRequest::CommitStep(stepped)),
                effect("send"),
                effect("send"),
                Step::Handle(StepEnd::Finish),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.at(lease.expires_at.as_millis() + 1 - START);
            assert_eq!(fx.did(), PassKind::Claimed);
            let (observer, runner) = (fx.rig.worker_store(), fx.runner.clone());
            fx.store.before_get(Key::Task(task), move || {
                let row = observer.get(&Key::Operation(held)).unwrap().unwrap();
                let confirmed = matches!(row.record(), Record::Operation(operation)
                    if operation.state == OperationState::Confirmed);
                assert!(confirmed, "reconcile_task precedes wake_context");
                assert!(runner.runs().is_empty(), "wake_context precedes submit");
            });
            assert_eq!(fx.did(), PassKind::Started);
            assert_eq!(
                fx.store.ran().before_get,
                1,
                "the waking pass read the context"
            );
            assert_eq!(
                *locked(&listed),
                [0],
                "reconcile_task confirms the held write before submit"
            );
            assert_eq!(turn(fx.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(context) = fx.reply(1) else {
                panic!("request 1 is answered with the wake context");
            };
            let shown = context.operations.iter().find(|row| row.id == held);
            assert_eq!(shown.map(|row| row.state), Some(OperationState::Confirmed));

            let sends = fx.rig.ports.destination().sends(&tracker());
            let step = turn(fx.did(), RequestKind::CommitStep);
            assert_eq!((step.refused, step.dispatched), (None, false));
            assert_eq!(fx.reply(2), RunReply::Stepped);
            assert_eq!(
                fx.rig.ports.destination().sends(&tracker()),
                sends,
                "a step's effect is an intent alone"
            );
            let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
            let intended: Vec<_> = rows
                .into_iter()
                .filter_map(|row| match row.into_record() {
                    Record::Operation(operation) if operation.id != held => Some(operation),
                    _ => None,
                })
                .collect();
            let [intended] = &intended[..] else {
                panic!("the step stores one intent: {intended:?}");
            };
            assert_eq!(intended.state, OperationState::Intended);

            assert!(turn(fx.did(), RequestKind::RequestEffect).dispatched);
            let RunReply::Effect(sent, OperationState::Confirmed) = fx.reply(3) else {
                panic!(
                    "the requested effect is sent and confirmed: {:?}",
                    fx.reply(3)
                );
            };
            assert_eq!(sent, intended.id, "the request sends the step's intent");
            assert!(!turn(fx.did(), RequestKind::RequestEffect).dispatched);
            assert_eq!(
                fx.reply(4),
                RunReply::Effect(sent, OperationState::Confirmed)
            );
            let sends = fx.rig.ports.destination().sends(&tracker());
            assert_eq!(
                sends.iter().filter(|id| **id == sent).count(),
                1,
                "one send"
            );
            let writes = fx.rig.ports.destination().writes(&tracker());
            let write = writes
                .iter()
                .find(|write| write.operation_id() == sent)
                .unwrap();
            let payloads: Vec<Vec<u8>> = locked(&fx.logged.asked)
                .iter()
                .filter_map(|request| match request {
                    RunRequest::RequestEffect(effect) => Some(effect.payload.clone()),
                    _ => None,
                })
                .collect();
            let [first, second] = &payloads[..] else {
                panic!("two effect requests were handed over: {payloads:?}");
            };
            assert_ne!(first, second, "the second ask carries other bytes");
            assert_eq!(
                write.payload(),
                &first[..],
                "the write holds the first bytes"
            );
            // An effect ask's bytes are `script::payload(seed, n)`, with `n` the count of replies the script
            // has received: two before the first effect ask and three before the second.
            let (first, second) = (script::payload(seed, 2), script::payload(seed, 3));
            assert_ne!(first, second, "the second ask carries other bytes");
            assert_eq!(
                write.payload(),
                &first[..],
                "the write holds the first bytes"
            );
            assert_eq!(fx.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(fx.stops(), 1, "the worker stops the finished run once");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Done);

            let lost = fx.task("lost");
            let steps = vec![
                Step::Ask(RunRequest::WakeContext),
                effect("lost"),
                effect("lost"),
            ];
            fx.play(
                seed,
                first_then(move |_| Role::once(steps.clone()), finisher()),
            );
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            fx.rig.ports.destination().lose_next_response();
            assert!(turn(fx.did(), RequestKind::RequestEffect).dispatched);
            let RunReply::Effect(unknown, OperationState::Unknown) = fx.reply(2) else {
                panic!("a lost response is replied as Unknown: {:?}", fx.reply(2));
            };
            assert!(!turn(fx.did(), RequestKind::RequestEffect).dispatched);
            assert_eq!(
                fx.reply(3),
                RunReply::Effect(unknown, OperationState::Unknown)
            );
            let sends = fx.rig.ports.destination().sends(&tracker());
            assert_eq!(
                sends.iter().filter(|id| **id == unknown).count(),
                1,
                "one send"
            );
            let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(lost));
            assert_eq!(fx.did(), PassKind::Ended(EndCause::PeerGone));
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the end writes nothing"
            );
            assert_eq!(fx.expiry(lost), expiry, "the end keeps the expiry");
            assert_eq!(fx.stops(), 1, "the worker stops the gone peer once");
            fx.listed_past_expiry(lost);
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            let RunReply::WakeContext(context) = fx.reply(1) else {
                panic!("the next wake's request 1 is answered with the wake context");
            };
            let shown = context.operations.iter().find(|row| row.id == unknown);
            assert_eq!(shown.map(|row| row.state), Some(OperationState::Confirmed));
            assert_eq!(fx.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(fx.stops(), 1, "the worker stops the finished run once");
        }

        #[test]
        fn relay_takes_one_request_at_a_time() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "relay_takes_one_request_at_a_time");
            let page = stream.between(4, 16);
            let waits = stream.between(1, 4);
            let far = Timestamp::from_millis(START + 10 * LONG);
            let mut steps = vec![Step::Ask(RunRequest::WakeContext)];
            for _ in 0..waits {
                for in_step in [false, true] {
                    steps.push(Step::Wait {
                        deadline: far,
                        in_step,
                    });
                }
            }
            steps.push(Step::Handle(StepEnd::Park));
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let (applied, wrote) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (counted, writes) = (applied.clone(), wrote.clone());
            fx.store.record_commits(move |transaction| {
                counted.fetch_add(1, Ordering::SeqCst);
                if transaction
                    .puts()
                    .iter()
                    .any(|put| matches!(put.record(), Record::Task(_) | Record::Wait(_)))
                {
                    writes.fetch_add(1, Ordering::SeqCst);
                }
            });
            let role = Role::once(steps.clone());
            fx.play(seed, move |_| role.clone());
            let task = fx.task("one-at-a-time");
            fx.start();
            for (k, step) in (1..).zip(&steps) {
                let before = applied.load(Ordering::SeqCst);
                let written = wrote.load(Ordering::SeqCst);
                let did = fx.did();
                let commits = applied.load(Ordering::SeqCst) - before;
                assert_eq!(
                    locked(&fx.logged.answers).len(),
                    k,
                    "pass {k} tried one answer"
                );
                let asked = fx
                    .log()
                    .iter()
                    .filter(|event| matches!(event, RunEvent::Asked(_)))
                    .count();
                assert!(asked <= k, "{k} passes hand over at most {k} requests");
                match step {
                    Step::Wait { in_step, .. } => {
                        let (kind, reply) = if *in_step {
                            (RequestKind::CommitStep, RunReply::Stepped)
                        } else {
                            (RequestKind::RegisterWait, RunReply::Wait(WaitState::Open))
                        };
                        assert_eq!(turn(did, kind).refused, None);
                        assert_eq!(fx.reply(k as u64), reply);
                        assert_eq!(commits, 1, "a wait or a step is one applied transaction");
                        assert_eq!(
                            wrote.load(Ordering::SeqCst) - written,
                            1,
                            "a wait or a step is one applied transaction"
                        );
                        if !*in_step {
                            let id = script::wait_at(seed, k as u64 - 1, far).correlation_id;
                            assert_eq!(
                                fx.store.reads(&Key::Wait(id)),
                                REGISTRATION_READS,
                                "pass {k} calls register_wait once"
                            );
                        }
                    }
                    Step::Handle(_) => {
                        assert_eq!(did, PassKind::Ended(EndCause::Parked));
                        assert_eq!(fx.stops(), 1, "the worker stops the parked run once");
                        assert_eq!(fx.reply(k as u64), RunReply::Stepped);
                        assert_eq!(commits, 1, "the park is one applied transaction");
                    }
                    _ => {
                        assert_eq!(turn(did, RequestKind::WakeContext).refused, None);
                        assert_eq!(commits, 0, "a wake context commits nothing");
                    }
                }
            }
            let log = fx.log();
            for (at, event) in log.iter().enumerate() {
                if let RunEvent::Asked(n) = event
                    && *n > 1
                {
                    let answered = matches!(&log[at - 1], RunEvent::Answered(m, _) if *m == n - 1);
                    assert!(
                        answered,
                        "answer {} stands before hand-over {n}: {log:?}",
                        n - 1
                    );
                }
            }
            assert_eq!(fx.rig.task(task).0.state, TaskState::Waiting);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let (applied, wrote) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (counted, writes) = (applied.clone(), wrote.clone());
            fx.store.record_commits(move |transaction| {
                counted.fetch_add(1, Ordering::SeqCst);
                if transaction
                    .puts()
                    .iter()
                    .any(|put| matches!(put.record(), Record::Task(_) | Record::Wait(_)))
                {
                    writes.fetch_add(1, Ordering::SeqCst);
                }
            });
            let steps = vec![
                Step::Ask(RunRequest::WakeContext),
                Step::Wait {
                    deadline: far,
                    in_step: true,
                },
                Step::Hang,
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            let task = fx.task("failed-answer");
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            fx.runner
                .fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
            let before = applied.load(Ordering::SeqCst);
            let written = wrote.load(Ordering::SeqCst);
            assert_eq!(fx.did(), PassKind::Ended(EndCause::AnswerFailed));
            assert_eq!(
                applied.load(Ordering::SeqCst) - before,
                1,
                "the step committed once"
            );
            assert_eq!(
                wrote.load(Ordering::SeqCst) - written,
                1,
                "the step committed once"
            );
            let log = fx.log();
            let answered = log
                .iter()
                .any(|event| matches!(event, RunEvent::Answered(2, _)));
            assert!(!answered, "request 2 holds no answer: {log:?}");
            let stops = log
                .iter()
                .filter(|event| **event == RunEvent::Stopped)
                .count();
            assert_eq!(stops, 1, "one stop");
            assert_eq!(
                locked(&fx.logged.answers).len(),
                2,
                "the failed answer counts one"
            );
            let stepped = fx.rig.task(task);
            for _ in 0..3 {
                assert_eq!(fx.did(), PassKind::Idle);
            }
            assert_eq!(
                locked(&fx.logged.answers).len(),
                2,
                "no answer is tried again"
            );
            assert_eq!(fx.log(), log, "no request of the run is handed over again");
            assert_eq!(fx.rig.task(task), stepped, "no verb repeats");
            // A wait put again in an idle pass keeps the task's row and adds one to `wrote`.
            assert_eq!(wrote.load(Ordering::SeqCst) - written, 1, "no verb repeats");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let applied = fx.counted();
            let steps = vec![
                Step::Wait {
                    deadline: far,
                    in_step: false,
                },
                Step::Hang,
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("early-completion");
            let early = script::wait_at(seed, 0, far).correlation_id;
            let completion = fx.rig.take_in(arrival("early").with_correlation_id(early));
            fx.start();
            let (before, read) = (
                applied.load(Ordering::SeqCst),
                fx.store.reads(&Key::Wait(early)),
            );
            assert_eq!(turn(fx.did(), RequestKind::RegisterWait).refused, None);
            assert_eq!(
                fx.reply(1),
                RunReply::Wait(WaitState::Completed),
                "the reply is the state register_wait returned"
            );
            assert_eq!(
                applied.load(Ordering::SeqCst) - before,
                1,
                "the wait and its completion are one applied transaction"
            );
            assert_eq!(
                fx.store.reads(&Key::Wait(early)) - read,
                REGISTRATION_READS,
                "the pass calls register_wait once"
            );
            assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);
        }

        #[test]
        fn run_acts_as_the_task_of_its_lease() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "run_acts_as_the_task_of_its_lease");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let other = fx.rig.leased_task("other");
            let held = fx.rig.correlation();
            let far = START + 10 * LONG;
            let state = fx.rig.kernel.register_wait(&other, wait_on(held, far));
            assert_eq!(state, Ok(WaitState::Open));
            let rows = |fx: &Fixture| {
                (
                    fx.rig.row(&Key::Task(other.task)),
                    fx.rig.row(&Key::Wait(held)),
                )
            };
            let others = rows(&fx);
            let denied = fx.foreign_note();
            let cursor = Key::SourceCursor(fx.rig.source.clone());
            let named = wait_on(held, far);
            let in_step =
                tod_core::verbs::Step::new(vec![], vec![named.clone()], vec![], StepEnd::Continue);
            let fresh = fx.rig.correlation();
            let mixed = tod_core::verbs::Step::new(
                vec![],
                vec![wait_on(fresh, far), named.clone()],
                vec![],
                StepEnd::Continue,
            );
            let steps = vec![
                Step::Ask(RunRequest::Read(denied)),
                Step::AskAfterRefusal(RunRefusal::Denied, RunRequest::RegisterWait(named)),
                Step::AskAfterRefusal(RunRefusal::WrongTask, RunRequest::CommitStep(in_step)),
                Step::Ask(RunRequest::CommitStep(mixed)),
                Step::Ask(RunRequest::Read(cursor.clone())),
                Step::Ask(RunRequest::Read(cursor.clone())),
                Step::Ask(RunRequest::Read(cursor.clone())),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("actor");
            fx.start();

            let before = snapshot(fx.rig.observer());
            let read = turn(fx.did(), RequestKind::Read);
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the denied read writes nothing"
            );
            assert_eq!(read.refused, Some(KernelError::Denied(DenialKind::Read)));
            assert!(matches!(fx.reply(1), RunReply::Refused(RunRefusal::Denied)));
            for (seq, request) in [
                (2, RequestKind::RegisterWait),
                (3, RequestKind::CommitStep),
                (4, RequestKind::CommitStep),
            ] {
                let before = snapshot(fx.rig.observer());
                assert_eq!(
                    turn(fx.did(), request).refused,
                    None,
                    "the relay calls no verb"
                );
                assert!(matches!(
                    fx.reply(seq),
                    RunReply::Refused(RunRefusal::WrongTask)
                ));
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "the store stands equal"
                );
            }
            let unstored = fx.rig.observer().get(&Key::Wait(fresh)).unwrap();
            assert_eq!(unstored, None, "the refused step stores no wait");

            fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
            let failed = fx.rig.kernel.intake(&fx.rig.source, 8);
            assert_eq!(failed, Err(KernelError::SourceUnreadable));
            let stored_failure = |fx: &Fixture| match fx.rig.row(&cursor).into_record() {
                Record::SourceCursor(cursor) => cursor.last_failure.expect("a stored failure"),
                other => panic!("{other:?} under a cursor key"),
            };
            let stored = stored_failure(&fx);
            assert!(
                !stored.reason().detail().is_empty(),
                "the stored failure holds a text"
            );
            assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
            let RunReply::Record(Record::SourceCursor(served)) = fx.reply(5) else {
                panic!("the cursor is served: {:?}", fx.reply(5));
            };
            let crossed = served.last_failure.expect("the served failure");
            assert_eq!(crossed.at(), stored.at());
            assert_eq!(crossed.reason().kind(), stored.reason().kind());
            assert_eq!(crossed.reason().detail(), "", "the detail stays home");
            assert_eq!(stored_failure(&fx), stored, "the stored row keeps its text");
            for (seq, kind) in [
                (6, PortErrorKind::Refused),
                (7, PortErrorKind::OutcomeUnknown),
            ] {
                let Record::SourceCursor(mut placed) = fx.rig.row(&cursor).into_record() else {
                    panic!("a cursor under a cursor key");
                };
                let text = PortError::new(kind, "a text that stays home");
                placed.last_failure = Some(IntakeFailure::new(fx.rig.at(), text));
                fx.rig.put(Record::SourceCursor(placed));
                let stored = stored_failure(&fx);
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let RunReply::Record(Record::SourceCursor(served)) = fx.reply(seq) else {
                    panic!("the cursor is served: {:?}", fx.reply(seq));
                };
                let crossed = served.last_failure.expect("the served failure");
                assert_eq!((crossed.at(), crossed.reason().kind()), (stored.at(), kind));
                assert_eq!(crossed.reason().detail(), "", "{kind:?}");
                assert_eq!(stored_failure(&fx), stored, "the stored row keeps its text");
            }
            assert_eq!(fx.did(), PassKind::Ended(EndCause::PeerGone));
            assert_eq!(rows(&fx), others, "the second task's rows stand equal");
        }

        #[test]
        fn lease_is_renewed_by_the_stores_clock() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "lease_is_renewed_by_the_stores_clock");
            let page = stream.between(4, 16);
            let skew = i64::try_from(stream.between(1, 25_000)).unwrap();
            let mut steps = Vec::new();
            while steps.iter().sum::<u64>() <= 3 * LEASE_TERM_MS {
                steps.push(stream.between(1_000, 10_000));
            }
            for skew in [skew, -skew] {
                let mut fx = Fixture::new(limits(200, LONG, page), skew, &[]);
                fx.play(seed, |_| Role::once(vec![Step::Hang]));
                let task = fx.task("renewed");
                let granted = fx.start() - START;
                let held = fx.rig.task(task);
                fx.at(granted + 9_999);
                let early = fx.pass();
                assert_eq!((early.renewed, early.did), (false, PassKind::Quiet));
                assert_eq!(
                    fx.rig.task(task),
                    held,
                    "the task keeps its expiry and version"
                );
                fx.at(granted + 10_000);
                let due = fx.pass();
                assert_eq!((due.renewed, due.did), (true, PassKind::Quiet));
                let renewed = fx.rig.task(task).0;
                assert_eq!(
                    renewed.fencing_token, held.0.fencing_token,
                    "the token stands"
                );
                assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS);
                let second = fx.rig.other_worker();
                let mut last = fx.now();
                for step in [9_999, 1].iter().chain(&steps) {
                    let before = fx.rig.task(task);
                    let now = fx.now() + step;
                    fx.at(now - START);
                    let due = now - last >= 10_000;
                    let pass = fx.pass();
                    assert_eq!((pass.renewed, pass.did), (due, PassKind::Quiet), "{now}");
                    if due {
                        assert_eq!(fx.expiry(task), now + LEASE_TERM_MS);
                        last = now;
                    } else {
                        assert_eq!(fx.rig.task(task), before, "no renewal before it is due");
                    }
                    assert_eq!(second.claim(task), Err(KernelError::LeaseHeld));
                }
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![Step::Hang]));
            let task = fx.task("renewed-waking");
            assert_eq!(fx.did(), PassKind::Claimed);
            let granted = fx.now() - START;
            fx.at(granted + 10_000);
            let woke = fx.pass();
            assert_eq!((woke.renewed, woke.did), (true, PassKind::Started));
            assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![Step::Hang]));
            let task = fx.task("renewed-waking-quiet");
            assert_eq!(fx.did(), PassKind::Claimed);
            let granted = fx.now() - START;
            fx.at(granted + 10_000);
            fx.runner
                .fail_next(FailedCall::SubmitDropped, PortErrorKind::OutcomeUnknown);
            let quiet = fx.pass();
            assert_eq!((quiet.renewed, quiet.did), (true, PassKind::Quiet));
            assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS);
            let woke = fx.pass();
            assert_eq!((woke.renewed, woke.did), (false, PassKind::Started));
        }

        #[test]
        fn turn_cap_ends_a_looping_run() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "turn_cap_ends_a_looping_run");
            let page = stream.between(4, 16);
            let turns = u32::try_from(stream.between(2, 6)).unwrap();
            for denied in [false, true] {
                let mut fx = Fixture::new(limits(turns, LONG, page), 0, &[]);
                let task = fx.task("looping");
                let key = if denied {
                    fx.foreign_note()
                } else {
                    Key::Task(task)
                };
                let looped = key.clone();
                fx.play(
                    seed,
                    first_then(move |_| reader(looped.clone()), finisher()),
                );
                fx.start();
                for n in 1..=u64::from(turns) {
                    let before = snapshot(fx.rig.observer());
                    let read = turn(fx.did(), RequestKind::Read);
                    if denied {
                        assert_eq!(read.refused, Some(KernelError::Denied(DenialKind::Read)));
                        assert_eq!(
                            snapshot(fx.rig.observer()),
                            before,
                            "a denied read writes nothing"
                        );
                        assert_eq!(fx.reply(n), RunReply::Refused(RunRefusal::Denied));
                    } else {
                        assert_eq!(read.refused, None);
                    }
                }
                let (before, reads) = (snapshot(fx.rig.observer()), fx.store.reads(&key));
                let answers = locked(&fx.logged.answers).len();
                assert_eq!(fx.did(), PassKind::Ended(EndCause::TurnCap));
                assert_eq!(
                    locked(&fx.logged.answers).len(),
                    answers,
                    "the pass at the cap tries no answer"
                );
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "the store stands equal"
                );
                assert_eq!(
                    fx.store.reads(&key),
                    reads,
                    "the request over the cap calls nothing"
                );
                let over = u64::from(turns) + 1;
                let answered = fx
                    .log()
                    .iter()
                    .any(|event| matches!(event, RunEvent::Answered(n, _) if *n == over));
                assert!(!answered, "the request over the cap has no answer");
                let log = fx.log();
                let asked = log.iter().position(|event| *event == RunEvent::Asked(over));
                let stopped = log.iter().position(|event| *event == RunEvent::Stopped);
                assert!(
                    asked.is_some() && asked < stopped,
                    "the request over the cap was handed over before the stop: {log:?}"
                );
                assert_eq!(fx.stops(), 1, "the worker stops the run at its cap");
                fx.listed_past_expiry(task);
                fx.start();
                turn(fx.did(), RequestKind::WakeContext);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Finished));
            }
        }

        #[test]
        fn deadline_ends_a_run_by_the_stores_clock() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "deadline_ends_a_run_by_the_stores_clock");
            let page = stream.between(4, 16);
            let deadline = stream.between(2, 5_000);
            let skew = i64::try_from(stream.between(1, 25_000)).unwrap();
            for (hangs, skew) in [(false, skew), (false, -skew), (true, skew), (true, -skew)] {
                let mut fx = Fixture::new(limits(200, deadline, page), skew, &[]);
                let task = fx.task("deadline");
                let read = Step::Ask(RunRequest::Read(Key::Task(task)));
                let first = if hangs {
                    Role::once(vec![read, Step::Hang])
                } else {
                    Role::looping(vec![read])
                };
                fx.play(seed, first_then(move |_| first.clone(), finisher()));
                assert_eq!(fx.did(), PassKind::Claimed);
                let boundary = fx.now() - START + 10_000;
                if hangs {
                    fx.at(boundary - deadline - 1);
                    fx.runner
                        .fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
                    assert_eq!(fx.did(), PassKind::Quiet);
                }
                fx.at(boundary - deadline);
                assert_eq!(fx.did(), PassKind::Started);
                let started = fx.now() - START;
                fx.at(started + deadline - 1);
                turn(fx.did(), RequestKind::Read);
                let asked = |fx: &Fixture| {
                    fx.log()
                        .iter()
                        .filter(|event| matches!(event, RunEvent::Asked(_)))
                        .count()
                };
                let (handed, polls) = (asked(&fx), fx.polls());
                fx.at(started + deadline);
                let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(task));
                let ended = fx.pass();
                let want = (false, PassKind::Ended(EndCause::Deadline));
                assert_eq!(
                    (ended.renewed, ended.did),
                    want,
                    "the deadline ends the run unrenewed"
                );
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "the end writes nothing"
                );
                assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                assert_eq!(
                    asked(&fx),
                    handed,
                    "the pass at the deadline hands over nothing"
                );
                assert_eq!(fx.polls(), polls, "the pass at the deadline polls nothing");
                assert_eq!(fx.stops(), 1, "the worker stops the run at its deadline");
                fx.listed_past_expiry(task);
                fx.start();
                turn(fx.did(), RequestKind::WakeContext);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Finished));
            }
        }

        #[test]
        fn cancel_and_lost_lease_stop_the_peer() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "cancel_and_lost_lease_stop_the_peer");
            let page = stream.between(4, 16);
            let relayed = stream.between(1, 3);
            for cancelled in [true, false] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("stopped");
                fx.play(seed, move |_| reader(Key::Task(task)));
                let granted = fx.start() - START;
                for _ in 0..relayed {
                    turn(fx.did(), RequestKind::Read);
                }
                let second = fx.rig.other_worker();
                if cancelled {
                    fx.at(granted + LEASE_TERM_MS / 3);
                    fx.rig.kernel.cancel_task(task).unwrap();
                } else {
                    fx.at(fx.expiry(task) + 1 - START);
                    second.claim(task).unwrap();
                }
                let (log, rows) = (fx.log(), fx.rig.task(task));
                let (attempts, polls) = (fx.store.commit_attempts().len(), fx.polls());
                let answers = locked(&fx.logged.answers).len();
                let pass = fx.pass();
                let cause = if cancelled {
                    EndCause::Cancelled
                } else {
                    EndCause::LeaseLost
                };
                assert_eq!((pass.renewed, pass.did), (true, PassKind::Ended(cause)));
                let after = fx.log();
                assert_eq!(after[..log.len()], log[..]);
                let tail = [RunEvent::Stopped, RunEvent::Ended(RunEnd::Stopped)];
                assert_eq!(after[log.len()..], tail, "one stop, and no poll or reply");
                assert_eq!(
                    fx.rig.task(task),
                    rows,
                    "the end leaves the task's row as it stood"
                );
                assert_eq!(fx.polls(), polls, "no poll follows the failed renewal");
                assert_eq!(locked(&fx.logged.answers).len(), answers, "no answer");
                let tried = &fx.store.commit_attempts()[attempts..];
                if cancelled {
                    assert_eq!(
                        tried,
                        [],
                        "renew refuses a cancelled task before any commit"
                    );
                } else {
                    let fenced = matches!(tried, [Err(CommitError::Fenced(_))]);
                    assert!(fenced, "renew's fence check alone runs: {tried:?}");
                }
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("cancelled-mid-run");
            let step = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Continue);
            let steps = vec![
                Step::Ask(RunRequest::Read(Key::Task(task))),
                Step::Ask(RunRequest::CommitStep(step)),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.start();
            fx.rig.kernel.cancel_task(task).unwrap();
            assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
            let rows = fx.rig.task(task);
            let RunReply::Record(Record::Task(read)) = fx.reply(1) else {
                panic!("the task's row is served: {:?}", fx.reply(1));
            };
            assert_eq!(read.state, TaskState::Cancelled);
            assert_eq!(read, rows.0, "reply 1 is the cancelled task's row");
            let answers = locked(&fx.logged.answers).len();
            let attempts = fx.store.commit_attempts().len();
            let pass = fx.pass();
            assert_eq!(
                (pass.renewed, pass.did),
                (false, PassKind::Ended(EndCause::LeaseLost))
            );
            assert!(
                fx.log().contains(&RunEvent::Asked(2)),
                "the step was handed over"
            );
            let tried = &fx.store.commit_attempts()[attempts..];
            let fenced = matches!(tried, [Err(CommitError::Fenced(_))]);
            assert!(fenced, "the step's one commit is fenced: {tried:?}");
            let answered = fx
                .log()
                .iter()
                .any(|event| matches!(event, RunEvent::Answered(2, _)));
            assert!(
                !answered,
                "the fenced step's refusal ends the run unanswered"
            );
            assert_eq!(fx.stops(), 1);
            assert_eq!(
                locked(&fx.logged.answers).len(),
                answers,
                "the fenced step's pass tries no answer"
            );
            assert_eq!(fx.rig.task(task), rows, "the refused step commits nothing");

            let legs = [(true, false), (false, false), (true, true), (false, true)];
            for (holder, renewal) in legs {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("half-lease-mid-run");
                let step = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Continue);
                let steps = vec![
                    Step::Ask(RunRequest::Read(Key::Task(task))),
                    Step::Ask(RunRequest::CommitStep(step)),
                ];
                fx.play(seed, move |_| Role::once(steps.clone()));
                let granted = fx.start() - START;
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let mut half = fx.rig.task(task).0;
                let token = half.fencing_token;
                if holder {
                    half.lease_holder = None;
                } else {
                    half.lease_expires_at = None;
                }
                fx.rig.put(Record::Task(half));
                if renewal {
                    fx.at(granted + LEASE_TERM_MS / 3);
                }
                let rows = fx.rig.task(task);
                assert_eq!(
                    rows.0.fencing_token, token,
                    "the row keeps the lease's token"
                );
                let (attempts, polls) = (fx.store.commit_attempts().len(), fx.polls());
                let answers = locked(&fx.logged.answers).len();
                let pass = fx.pass();
                assert_eq!(
                    (pass.renewed, pass.did),
                    (renewal, PassKind::Ended(EndCause::LeaseLost)),
                    "{holder} {renewal}: NotLeased ends the run"
                );
                assert_eq!(
                    (fx.polls() - polls, fx.log().contains(&RunEvent::Asked(2))),
                    (usize::from(!renewal), !renewal),
                    "{holder} {renewal}: the step is handed over, and no poll follows a failed renewal"
                );
                assert_eq!(
                    fx.store.commit_attempts()[attempts..],
                    [],
                    "{holder} {renewal}: the half lease is refused before any commit"
                );
                assert_eq!(
                    locked(&fx.logged.answers).len(),
                    answers,
                    "{holder} {renewal}: the pass tries no answer"
                );
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [fx.run()],
                    "{holder} {renewal}: one stop of the run"
                );
                assert_eq!(fx.stops(), 1, "{holder} {renewal}");
                assert_eq!(
                    fx.rig.task(task),
                    rows,
                    "{holder} {renewal}: the half lease stands as stored"
                );
            }
        }

        #[test]
        fn unknown_submit_starts_one_peer() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "unknown_submit_starts_one_peer");
            let page = stream.between(4, 16);
            for form in [FailedCall::SubmitApplied, FailedCall::SubmitDropped] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("unknown");
                fx.play(seed, move |_| reader(Key::Task(task)));
                assert_eq!(fx.did(), PassKind::Claimed);
                fx.runner.fail_next(form, PortErrorKind::OutcomeUnknown);
                assert_eq!(fx.did(), PassKind::Quiet);
                let entry = IndexEntry::OperationTask(task);
                fx.store.fail_read_of(entry, PortErrorKind::Unavailable);
                let reads = fx.store.reads(&Key::Task(task));
                assert_eq!(fx.did(), PassKind::Started);
                assert_eq!(fx.store.faults_at(), [], "the retry reads no operations");
                let again = fx.store.reads(&Key::Task(task));
                assert_eq!(again, reads, "the repeat makes the submit alone");
                let submits = fx.submits();
                assert_eq!(submits.len(), 2);
                assert_eq!(submits[0], submits[1], "the repeat uses the same id");
                assert_eq!(submits[0].1, task, "each submit names the claimed task");
                assert_eq!(fx.runner.runs(), [submits[0].0], "the runner lists one run");
                assert_eq!(fx.polls(), 0, "the worker first polls in a running pass");
                turn(fx.did(), RequestKind::Read);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("unknown-thrice");
            fx.play(seed, move |_| reader(Key::Task(task)));
            assert_eq!(fx.did(), PassKind::Claimed);
            let forms = [
                FailedCall::SubmitApplied,
                FailedCall::SubmitDropped,
                FailedCall::SubmitDropped,
            ];
            for (n, form) in (1..).zip(forms) {
                fx.runner.fail_next(form, PortErrorKind::OutcomeUnknown);
                let want = if n < 3 {
                    PassKind::Quiet
                } else {
                    PassKind::Ended(EndCause::NotStarted)
                };
                let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(task));
                assert_eq!(fx.did(), want);
                assert_eq!(fx.polls(), 0, "unknown submit {n} hands over no request");
                if n == 3 {
                    let after = snapshot(fx.rig.observer());
                    let fault = "wake UnknownOutcome unknown-outcome";
                    gained(&before, &after, task, None, &[Key::Task(task)], fault);
                    assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                }
            }
            let first = fx.run();
            assert_eq!(fx.submits(), [(first, task); 3]);
            assert_eq!(fx.stops(), 1, "the worker stops the unstarted run once");
            let log = fx.log();
            let answered = log
                .iter()
                .any(|event| matches!(event, RunEvent::Answered(..)));
            assert!(!answered, "no request was relayed");
            fx.listed_past_expiry(task);
            fx.start();
            assert_eq!(fx.runner.runs().len(), 2);
            assert_ne!(fx.run(), first, "the next run has another id");
        }

        #[test]
        fn take_in_binds_and_settles_what_was_left_pending() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "take_in_binds_and_settles_what_was_left_pending");
            let page = stream.between(4, 16);
            let count = stream.between(1, 3);
            let ahead = stream.between(2, 20_000);
            let keys: Vec<String> = (0..count).map(|n| format!("left-{n}")).collect();

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            for key in &keys {
                fx.rig.ports.intake().push(&fx.rig.source, arrival(key));
            }
            let took = fx.worker.take_in();
            assert_eq!((took.stored, took.bound), (keys.len(), keys.len()));
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            let rows = fx.rig.observer().records_with(&entry, None, PageLimit::MAX);
            let rows = rows.unwrap();
            assert_eq!(rows.len(), keys.len());
            for row in rows {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event under a pending source entry");
                };
                let task = event.task.expect("the take-in bound the event");
                assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let left: Vec<_> = keys
                .iter()
                .map(|key| fx.rig.take_in(arrival(key)))
                .collect();
            let took = fx.worker.take_in();
            assert_eq!((took.stored, took.bound), (0, left.len()));
            for &event in &left {
                let task = fx
                    .rig
                    .event(event)
                    .task
                    .expect("the take-in bound the event");
                assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let mut store = Scope::store(fx.rig.at());
            store.paused_at = Some(fx.rig.at());
            fx.rig.put(Record::Scope(store.clone()));
            let paused: Vec<_> = keys
                .iter()
                .map(|key| fx.rig.take_in(arrival(key)))
                .collect();
            let before = snapshot(fx.rig.observer());
            assert_eq!(
                fx.worker.take_in().bound,
                0,
                "a paused store binds no event"
            );
            let tasks = |rows: &[tod_core::ports::record_store::Versioned]| {
                rows.iter()
                    .filter(|row| matches!(row.record(), Record::Task(_)))
                    .count()
            };
            assert_eq!(
                tasks(&snapshot(fx.rig.observer())),
                tasks(&before),
                "no task is made"
            );
            store.paused_at = None;
            fx.rig.put(Record::Scope(store));
            assert_eq!(
                fx.worker.take_in().bound,
                paused.len(),
                "after the resume the take-in binds"
            );

            for (at, via_page, completes) in [
                (ahead - 1, true, true),
                (ahead, true, true),
                (ahead, false, true),
                (ahead, false, false),
            ] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + ahead);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Waiting);
                let done = arrival("done").with_correlation_id(awaited);
                let completion = if !completes {
                    None
                } else if via_page {
                    Some(fx.rig.take_in(done))
                } else {
                    let side = SourceId::new("side").unwrap();
                    let compartment = CompartmentId::of(fx.rig.scope);
                    let at = fx.rig.at();
                    let cursor = SourceCursor::new(
                        side.clone(),
                        STALE_AFTER_MS,
                        fx.rig.scope,
                        compartment,
                        at,
                    );
                    fx.rig.put(Record::SourceCursor(cursor));
                    fx.rig.ports.intake().push(&side, done);
                    Some(fx.rig.kernel.intake(&side, 8).unwrap().stored[0])
                };
                fx.at(at);
                let store = Arc::downgrade(&fx.store);
                fx.store.record_commits(move |transaction| {
                    if transaction.puts().iter().any(|put| {
                        matches!(put.record(), Record::Wait(wait)
                            if wait.correlation_id == awaited && wait.state == WaitState::Completed)
                    }) {
                        // The read hook catches post-completion lookups that leave the commit log unchanged.
                        store.upgrade().unwrap().before_get(Key::Wait(awaited), || {
                            panic!("the take-in reread the wait after completing it");
                        });
                    }
                });
                let took = fx.worker.take_in();
                let offered = usize::from(completes);
                assert_eq!(
                    (took.offered, took.settled),
                    (offered, 1),
                    "{at} {via_page} {completes}"
                );
                let bound = usize::from(completes);
                assert_eq!(took.bound, bound, "{at} {via_page} {completes}");
                let settled = if completes {
                    WaitState::Completed
                } else {
                    WaitState::TimedOut
                };
                assert_eq!(
                    fx.rig.wait(awaited).state,
                    settled,
                    "a pending completion takes no timeout"
                );
                if let Some(completion) = completion {
                    assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);
                }
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let due: Vec<CorrelationId> = ["due-0", "due-1"]
                .iter()
                .map(|key| {
                    let lease = fx.rig.leased_task(key);
                    let awaited = fx.rig.correlation();
                    let wait = wait_on(awaited, START + ahead);
                    let park =
                        tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                    fx.rig.kernel.commit_step(&lease, park).unwrap();
                    awaited
                })
                .collect();
            fx.at(ahead);
            let took = fx.worker.take_in();
            assert_eq!(
                (took.offered, took.settled),
                (0, 2),
                "one take-in settles each due wait of its page"
            );
            for awaited in &due {
                assert_eq!(fx.rig.wait(*awaited).state, WaitState::TimedOut);
            }
            fx.rig.take_in(arrival("again").with_correlation_id(due[0]));
            let took = fx.worker.take_in();
            assert_eq!(
                (took.offered, took.settled),
                (1, 0),
                "a completion offered to a settled wait settles nothing"
            );
            assert_eq!(fx.rig.wait(due[0]).state, WaitState::TimedOut);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let lease = fx.rig.leased_task("contended");
            let awaited = fx.rig.correlation();
            let wait = wait_on(awaited, START + ahead);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            fx.rig.kernel.commit_step(&lease, park).unwrap();
            let side = SourceId::new("side").unwrap();
            let compartment = CompartmentId::of(fx.rig.scope);
            let cursor = SourceCursor::new(
                side.clone(),
                STALE_AFTER_MS,
                fx.rig.scope,
                compartment,
                fx.rig.at(),
            );
            fx.rig.put(Record::SourceCursor(cursor));
            let done = arrival("done").with_correlation_id(awaited);
            fx.rig.ports.intake().push(&side, done);
            let completion = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
            fx.at(ahead);
            let store = fx.store.clone();
            let handles: Vec<_> = (0..8).map(|_| fx.rig.worker_store()).collect();
            fx.store.before_get(Key::Wait(awaited), move || {
                for handle in handles {
                    store.before_commit(bump_row(handle, Key::Wait(awaited)));
                }
            });
            let took = fx.worker.take_in();
            let ran = fx.store.ran();
            assert_eq!(
                (ran.before_get, ran.before_commit),
                (1, 8),
                "each commit of the offer met a moved wait"
            );
            assert_eq!((took.offered, took.settled), (1, 0));
            assert_eq!(
                fx.rig.wait(awaited).state,
                WaitState::Open,
                "a contended completion offer is followed by no timeout"
            );
            assert_eq!(fx.rig.event_status(completion), EventStatus::Pending);
            let took = fx.worker.take_in();
            assert_eq!((took.offered, took.settled), (1, 1));
            assert_eq!(fx.rig.wait(awaited).state, WaitState::Completed);
            assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let lease = fx.rig.leased_task("unmatched");
            let other = fx.rig.leased_task("other");
            let awaited = fx.rig.correlation();
            let wait = wait_on(awaited, START + ahead);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            fx.rig.kernel.commit_step(&lease, park).unwrap();
            let side = SourceId::new("side").unwrap();
            let compartment = CompartmentId::of(fx.rig.scope);
            let cursor = SourceCursor::new(
                side.clone(),
                STALE_AFTER_MS,
                fx.rig.scope,
                compartment,
                fx.rig.at(),
            );
            fx.rig.put(Record::SourceCursor(cursor));
            let done = arrival("done").with_correlation_id(awaited);
            fx.rig.ports.intake().push(&side, done);
            let completion = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
            fx.at(ahead);
            let mut moved = fx.rig.event(completion);
            moved.task = Some(other.task);
            let rebound = peer_put(&fx.rig, Record::Event(moved));
            fx.store.before_get(Key::Wait(awaited), rebound);
            let took = fx.worker.take_in();
            assert_eq!(fx.store.ran().before_get, 1, "the hook fired");
            assert_eq!(
                (took.offered, took.settled),
                (1, 1),
                "the timeout follows a completion offer refused WrongTask"
            );
            assert_eq!(fx.rig.wait(awaited).state, WaitState::TimedOut);
            let left = fx.rig.event(completion);
            assert_eq!(
                (left.status, left.task),
                (EventStatus::Pending, Some(other.task))
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("in-flight");
            fx.play(seed, move |_| reader(Key::Task(task)));
            fx.start();
            turn(fx.did(), RequestKind::Read);
            let arrived = fx.rig.take_in(arrival("mid-run"));
            assert_eq!(fx.worker.take_in().bound, 1);
            assert!(
                fx.rig
                    .event(arrived)
                    .task
                    .is_some_and(|bound| bound != task)
            );
            turn(fx.did(), RequestKind::Read);
        }

        #[test]
        fn take_in_retires_a_cancelled_tasks_events() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "take_in_retires_a_cancelled_tasks_events");
            let page = stream.between(4, 16);
            let pending_after = stream.between(1, 1_000);
            let moved = pending_after + stream.between(1, 1_000);
            for (hooked, raced, behind_event) in [
                (false, false, false),
                (true, false, false),
                (false, true, false),
                (false, true, true),
            ] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &["ci-2", "ci-3"]);
                let first = fx.rig.source.clone();
                let cursor_key = Key::SourceCursor(first.clone());
                let cursor = |fx: &Fixture| match fx.rig.row(&cursor_key).into_record() {
                    Record::SourceCursor(cursor) => cursor,
                    other => panic!("{other:?} under a cursor key"),
                };
                let mut set = cursor(&fx);
                set.pending_after_ms = pending_after;
                set.stale_after_ms = moved + STALE_AFTER_MS;
                fx.rig.put(Record::SourceCursor(set));
                let trigger = fx.rig.take_in(arrival("doomed"));
                let doomed = fx.rig.kernel.bind(trigger).unwrap().expect("a new task");
                let retired = fx.rig.event(trigger);
                assert_eq!(retired.task, Some(doomed));
                fx.rig.kernel.cancel_task(doomed).unwrap();

                let second = SourceId::new("ci-2").unwrap();
                let push = |fx: &Fixture, arrival| {
                    fx.rig.ports.intake().push(&second, arrival);
                    let stored = fx.rig.kernel.intake(&second, 8).unwrap().stored;
                    stored[0]
                };
                let live = push(&fx, arrival("live"));
                fx.rig.kernel.bind(live).unwrap().expect("a live task");
                let orphan = push(
                    &fx,
                    arrival("orphan").with_correlation_id(fx.rig.correlation()),
                );
                let named = arrival("named")
                    .with_task(doomed)
                    .with_correlation_id(fx.rig.correlation());
                let named = push(&fx, named);
                let third = SourceId::new("ci-3").unwrap();
                let push_third = |fx: &Fixture, arrival| {
                    fx.rig.ports.intake().push(&third, arrival);
                    let stored = fx.rig.kernel.intake(&third, 8).unwrap().stored;
                    stored[0]
                };
                let leased = |fx: &Fixture, key: &str| {
                    let trigger = push_third(fx, arrival(key));
                    let task = fx.rig.kernel.bind(trigger).unwrap().expect("a new task");
                    (trigger, fx.rig.kernel.claim(task).unwrap())
                };
                let (running, _) = leased(&fx, "running");
                let (waiting, parked) = leased(&fx, "waiting");
                let wait = wait_on(fx.rig.correlation(), START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&parked, park).unwrap();
                let (finished, done) = leased(&fx, "finished");
                let finish =
                    tod_core::verbs::Step::new(vec![finished], vec![], vec![], StepEnd::Finish);
                fx.rig.kernel.commit_step(&done, finish).unwrap();
                let late = push_third(&fx, arrival("late").with_task(done.task));
                let states = [TaskState::Running, TaskState::Waiting, TaskState::Done];
                for (event, state) in [running, waiting, late].into_iter().zip(states) {
                    let task = fx.rig.event(event).task.expect("a bound event");
                    assert_eq!(fx.rig.task(task).0.state, state, "{event:?}");
                }
                fx.at(moved);

                let health = fx.rig.kernel.intake_health(&first).unwrap();
                assert_eq!((health.state, health.pending), (HealthState::Busy, 1));
                let oldest = health
                    .oldest_pending_at
                    .expect("a pending event")
                    .as_millis();
                assert!(
                    fx.now() - oldest > pending_after,
                    "the event stands past the threshold"
                );
                let raised = fx.rig.kernel.raise_alerts(&first).unwrap();
                let [note] = raised[..] else {
                    panic!("old work holds and raises one note: {raised:?}");
                };
                let Record::Note(alert) = fx.rig.row(&Key::Note(note)).into_record() else {
                    panic!("a note under the raised id");
                };
                assert_eq!(
                    alert.sources,
                    std::slice::from_ref(&cursor_key),
                    "the note is the cursor's"
                );
                let old_work = ContentHash::of(b"tod alert v1: old work");
                assert_eq!(alert.body, old_work, "the note is the old-work alert");
                assert!(cursor(&fx).pending_alert_at.is_some());

                if hooked {
                    let row = fx.rig.task(doomed).0;
                    fx.store
                        .after_get(Key::Task(doomed), peer_put(&fx.rig, Record::Task(row)));
                }
                if raced {
                    let mut handled = fx.rig.event(trigger);
                    handled.status = EventStatus::Handled;
                    let put = peer_put(&fx.rig, Record::Event(handled));
                    let read = if behind_event {
                        Key::Event(trigger)
                    } else {
                        Key::Task(doomed)
                    };
                    fx.store.after_get(read, put);
                }
                let shapes = Arc::new(Mutex::new(Vec::new()));
                if !raced {
                    let seen = shapes.clone();
                    fx.store.record_commits(move |transaction| {
                        let retires = transaction.puts().iter().any(|put| {
                            matches!(put.record(), Record::Event(event)
                                if event.id == trigger && event.status == EventStatus::Handled)
                        });
                        if retires {
                            locked(&seen).push(transaction.clone());
                        }
                    });
                }
                let version = fx.rig.row(&Key::Event(trigger)).version();
                let task_version = fx.rig.task(doomed).1;
                let attempts = fx.store.commit_attempts().len();
                let want = usize::from(!raced);
                let took = fx.worker.take_in();
                assert_eq!(
                    (took.bound, took.offered, took.retired),
                    (0, 2, want),
                    "{hooked} {raced}"
                );
                let mut handled = retired.clone();
                handled.status = EventStatus::Handled;
                assert_eq!(
                    fx.rig.event(trigger),
                    handled,
                    "the retire changes the event's status alone"
                );
                if !raced {
                    let shapes = locked(&shapes).clone();
                    let [retire] = &shapes[..] else {
                        panic!("one retire commit: {shapes:?}");
                    };
                    let puts: Vec<_> = retire
                        .puts()
                        .iter()
                        .map(|put| (put.record().key(), put.expect()))
                        .collect();
                    assert_eq!(
                        puts,
                        [(Key::Event(trigger), Expect::Version(version))],
                        "{hooked}: the put expects the event's version read before the take-in"
                    );
                    let checked = fx.rig.task(doomed).1;
                    assert_eq!(
                        checked,
                        task_version + u64::from(hooked),
                        "the hook's rewrite alone moves the task's row"
                    );
                    let check = Guard::Check(Key::Task(doomed), Expect::Version(checked));
                    assert_eq!(
                        retire.guards(),
                        [check],
                        "{hooked}: one check on the task, at the version its row holds at the commit"
                    );
                }
                let tried = &fx.store.commit_attempts()[attempts..];
                let conflicts: Vec<_> = tried
                    .iter()
                    .filter_map(|tried| match tried {
                        Err(CommitError::Conflict(key)) => Some(key.clone()),
                        _ => None,
                    })
                    .collect();
                if raced {
                    assert_eq!(fx.store.ran().after_get, 1, "the hook fired");
                    assert_eq!(
                        fx.rig.row(&Key::Event(trigger)).version(),
                        version + 1,
                        "the peer's put alone moves the event"
                    );
                    let refused = vec![Key::Event(trigger); usize::from(behind_event)];
                    assert_eq!(conflicts, refused, "{tried:?}");
                }
                if hooked {
                    assert_eq!(fx.store.ran().after_get, 1, "the hook fired");
                    assert_eq!(conflicts, [Key::Task(doomed)], "{tried:?}");
                    let tried = &fx.store.commit_attempts()[attempts..];
                    let conflict = tried
                        .iter()
                        .position(|tried| matches!(tried, Err(CommitError::Conflict(_))));
                    let conflict = conflict.expect("the retire's first commit is refused");
                    assert_eq!(
                        tried[conflict + 1],
                        Ok(()),
                        "the retire plans again and commits"
                    );
                }
                let health = fx.rig.kernel.intake_health(&first).unwrap();
                assert_eq!(health.state, HealthState::Quiet);
                assert_eq!(fx.rig.kernel.raise_alerts(&first), Ok(vec![]));
                assert_eq!(cursor(&fx).pending_alert_at, None);
                for control in [live, orphan, named, running, waiting, late] {
                    assert_eq!(
                        fx.rig.event_status(control),
                        EventStatus::Pending,
                        "{control:?}"
                    );
                }
            }
        }

        #[test]
        fn first_pass_takes_in_and_claims_a_raw_arrival() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "first_pass_takes_in_and_claims_a_raw_arrival");
            let page = stream.between(4, 16);
            let key = format!("cold-{}", stream.between(0, 1_000));
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.rig.ports.intake().push(&fx.rig.source, arrival(&key));
            assert_eq!(fx.did(), PassKind::Claimed);
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            let rows = fx.rig.observer().records_with(&entry, None, PageLimit::MAX);
            let [row] = &rows.unwrap()[..] else {
                panic!("the pass stored one pending event");
            };
            let Record::Event(event) = row.record() else {
                panic!("an event under a pending source entry");
            };
            let task = event.task.expect("the pass bound the arrival");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
        }

        #[test]
        fn take_in_reads_on_past_a_failed_source_call() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "take_in_reads_on_past_a_failed_source_call");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &["ci-2"]);
            let cursor_key = Key::SourceCursor(fx.rig.source.clone());
            let failure = |fx: &Fixture| match fx.rig.row(&cursor_key).into_record() {
                Record::SourceCursor(cursor) => cursor.last_failure,
                other => panic!("{other:?} under a cursor key"),
            };
            let left = fx.rig.take_in(arrival("left"));
            assert_eq!(failure(&fx), None);
            fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
            let took = fx.worker.take_in();
            assert!(failure(&fx).is_some(), "the worker's intake failed");
            assert_eq!(
                (took.stored, took.bound),
                (0, 1),
                "the page is read past the failure"
            );
            assert!(fx.rig.event(left).task.is_some());

            let skipped = fx.rig.take_in(arrival("skipped"));
            let second = SourceId::new("ci-2").unwrap();
            fx.rig.ports.intake().push(&second, arrival("next"));
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            fx.store
                .fail_read_of(entry.clone(), PortErrorKind::Unavailable);
            let took = fx.worker.take_in();
            assert_eq!(
                fx.store.faults_at(),
                [(entry, PortErrorKind::Unavailable)],
                "the fault fired"
            );
            assert_eq!(
                (took.stored, took.bound),
                (1, 1),
                "the second source takes its turn"
            );
            assert_eq!(fx.rig.event(skipped).task, None);
            assert_eq!(
                fx.worker.take_in().bound,
                1,
                "a later take-in reads the page"
            );
            assert!(fx.rig.event(skipped).task.is_some());
        }

        #[test]
        fn poll_and_claim_faults_keep_or_end_the_work() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "poll_and_claim_faults_keep_or_end_the_work");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("polled");
            fx.play(seed, move |_| reader(Key::Task(task)));
            fx.start();
            for kind in [PortErrorKind::Unavailable, PortErrorKind::OutcomeUnknown] {
                *locked(&fx.logged.fail_poll) = Some(kind);
                let polls = fx.polls();
                assert_eq!(fx.did(), PassKind::Quiet, "{kind:?}");
                assert_eq!(fx.polls(), polls + 1, "the failed poll ran");
                assert_eq!(fx.stops(), 0, "a failed poll keeps the run");
            }
            turn(fx.did(), RequestKind::Read);
            assert!(matches!(fx.reply(1), RunReply::Record(_)));
            *locked(&fx.logged.fail_poll) = Some(PortErrorKind::Refused);
            assert_eq!(fx.did(), PassKind::Ended(EndCause::PeerGone));
            assert_eq!(fx.stops(), 1, "a refused poll ends the run with one stop");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let tasks = [fx.task("first"), fx.task("second")];
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let [head, tail] = listed[..] else {
                panic!("two claimable tasks: {listed:?}");
            };
            let reads = |fx: &Fixture| tasks.map(|task| fx.store.reads(&Key::Task(task)));
            let before = reads(&fx);
            let store = fx.store.clone();
            let records = store.records();
            let taken = fx.store.commit_attempts().len();
            fx.worker.take_in();
            let taken = fx.store.commit_attempts().len() - taken;
            fx.clear_check();
            records.kill_after(records.commits());
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(fx.did(), PassKind::Idle);
            assert!(records.killed(), "the kill refused a commit");
            let tried = &fx.store.commit_attempts()[attempts..];
            assert_eq!(
                tried.len(),
                taken + 1,
                "the take-in's commits and one claim commit: {tried:?}"
            );
            let refused = tried
                .iter()
                .all(|tried| *tried == Err(CommitError::Unavailable));
            assert!(refused, "the kill refused each commit: {tried:?}");
            let after = reads(&fx);
            let read = |task: TaskId| {
                let at = tasks.iter().position(|named| *named == task).unwrap();
                after[at] - before[at]
            };
            assert!(
                read(head) > read(tail),
                "the claim loop stops after the Unavailable claim: {before:?} {after:?}"
            );
            for task in tasks {
                assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("unlisted");
            *locked(&fx.clocked.fail_due) = Some(2);
            assert_eq!(
                fx.did(),
                PassKind::Idle,
                "a seeking pass whose claim page read fails is idle"
            );
            assert_eq!(*locked(&fx.clocked.fail_due), None, "the failure fired");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            assert_eq!(fx.did(), PassKind::Claimed);

            for at in [0, 1] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                let parked = fx.rig.row(&Key::Task(lease.task));
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Waiting);
                let listed = fx.task("listed");
                let ready = fx.rig.row(&Key::Task(listed));
                fx.at(LEASE_TERM_MS + 1);
                assert!(
                    fx.expiry(lease.task) < fx.now() && fx.now() < START + LONG,
                    "row {at}: the parked task's lease has ended and its wait is not yet due"
                );
                let taken = fx.store.commit_attempts().len();
                fx.worker.take_in();
                let taken = fx.store.commit_attempts().len() - taken;
                fx.clear_check();
                *locked(&fx.clocked.show_claimable) = Some((at, parked.clone()));
                let attempts = fx.store.commit_attempts().len();
                assert_eq!(
                    fx.did(),
                    PassKind::Idle,
                    "row {at}: a first claim page that shows a parked task's row is a failed read"
                );
                assert!(
                    locked(&fx.clocked.show_claimable).is_none(),
                    "row {at}: the page was read"
                );
                assert_eq!(
                    fx.store.commit_attempts().len() - attempts,
                    taken,
                    "row {at}: the pass attempts its take-in's commits and no claim commit"
                );
                assert_eq!(
                    fx.rig.row(&Key::Task(lease.task)),
                    parked,
                    "row {at}: the parked task stands as stored, at its version"
                );
                assert_eq!(fx.rig.wait(awaited).state, WaitState::Open, "row {at}");
                assert_eq!(
                    fx.rig.row(&Key::Task(listed)),
                    ready,
                    "row {at}: the pass claims no row of the refused page"
                );
                assert_eq!(
                    fx.did(),
                    PassKind::Claimed,
                    "row {at}: the next pass reads the first page again"
                );
                assert_eq!(fx.rig.task(listed).0.state, TaskState::Running, "row {at}");
                assert_eq!(
                    fx.rig.row(&Key::Task(lease.task)),
                    parked,
                    "row {at}: the next pass leaves the parked task as stored"
                );
            }
        }

        #[test]
        fn seeking_pass_claims_past_a_refused_claim() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "seeking_pass_claims_past_a_refused_claim");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let side = SourceId::new("side").unwrap();
            let compartment = CompartmentId::of(fx.rig.scope);
            let at = fx.rig.at();
            let cursor =
                SourceCursor::new(side.clone(), STALE_AFTER_MS, fx.rig.scope, compartment, at);
            fx.rig.put(Record::SourceCursor(cursor));
            for key in ["first", "second", "third"] {
                fx.rig.ports.intake().push(&side, arrival(key));
                let event = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
                fx.rig.kernel.bind(event).unwrap().expect("a new task");
            }
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let [head, tail, rest] = listed[..] else {
                panic!("three claimable tasks: {listed:?}");
            };
            let unclaimed = fx.rig.task(rest);
            let rival = fx.rig.other_worker();
            fx.store.before_get(Key::Task(head), move || {
                rival
                    .claim(head)
                    .expect("the rival claims the first listed task");
            });
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(fx.store.ran().before_get, 1, "the rival's claim ran");
            let (first, second) = (fx.rig.task(head).0, fx.rig.task(tail).0);
            assert_eq!(
                (first.state, second.state),
                (TaskState::Running, TaskState::Running)
            );
            assert!(first.lease_holder.is_some() && second.lease_holder.is_some());
            assert_ne!(
                first.lease_holder, second.lease_holder,
                "the worker claims the second listed task past the refused first"
            );
            assert_eq!(
                fx.rig.task(rest),
                unclaimed,
                "the pass claims no task after its first grant"
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let cursor =
                SourceCursor::new(side.clone(), STALE_AFTER_MS, fx.rig.scope, compartment, at);
            fx.rig.put(Record::SourceCursor(cursor));
            for key in ["first", "second"] {
                fx.rig.ports.intake().push(&side, arrival(key));
                let event = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
                fx.rig.kernel.bind(event).unwrap().expect("a new task");
            }
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let [head, tail] = listed[..] else {
                panic!("two claimable tasks: {listed:?}");
            };
            let unclaimed = fx.rig.task(head).0;
            let store = fx.store.clone();
            let handles: Vec<_> = (0..8).map(|_| fx.rig.worker_store()).collect();
            fx.store.before_get(Key::Task(head), move || {
                for handle in handles {
                    store.before_commit(bump_row(handle, Key::Task(head)));
                }
            });
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(fx.did(), PassKind::Claimed);
            let ran = fx.store.ran();
            assert_eq!((ran.before_get, ran.before_commit), (1, 8), "each hook ran");
            let tried = &fx.store.commit_attempts()[attempts..];
            let conflicts = tried
                .iter()
                .filter(|tried| **tried == Err(CommitError::Conflict(Key::Task(head))))
                .count();
            assert_eq!(conflicts, 8, "the first claim was Contended: {tried:?}");
            let (first, second) = (fx.rig.task(head).0, fx.rig.task(tail).0);
            assert_eq!(first, unclaimed, "the contended task stands unclaimed");
            assert_eq!(
                (second.state, second.lease_holder.is_some()),
                (TaskState::Running, true),
                "the worker claims the second listed task past the Contended first"
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let cursor =
                SourceCursor::new(side.clone(), STALE_AFTER_MS, fx.rig.scope, compartment, at);
            fx.rig.put(Record::SourceCursor(cursor));
            for key in ["first", "second"] {
                fx.rig.ports.intake().push(&side, arrival(key));
                let event = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
                fx.rig.kernel.bind(event).unwrap().expect("a new task");
            }
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let [head, tail] = listed[..] else {
                panic!("two claimable tasks: {listed:?}");
            };
            let mut half = fx.rig.task(head).0;
            half.lease_holder = Some(WorkerId::mint(at, fx.rig.draw()).unwrap());
            fx.rig.put(Record::Task(half));
            let relisted = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert_eq!(
                relisted,
                [head, tail],
                "a holder with no expiry stays listed"
            );
            let malformed = fx.rig.task(head);
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(
                fx.rig.task(head),
                malformed,
                "the task with half a lease stands as stored"
            );
            let second = fx.rig.task(tail).0;
            assert_eq!(
                (second.state, second.lease_holder.is_some()),
                (TaskState::Running, true),
                "the worker claims the second listed task past the half lease"
            );
        }

        fn claimable_pages(fx: &Fixture) -> usize {
            fx.store.due_reads(DueIndex::ClaimableFrom)
        }

        #[test]
        fn seeking_passes_claim_behind_a_full_page_at_the_restart_bound() {
            let name = "seeking_passes_claim_behind_a_full_page_at_the_restart_bound";
            let mut stream = Stream::new(tod_seed(), name);
            let page = 64;
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let (at, scope) = (fx.rig.at(), fx.rig.scope);
            let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
            let expired = Timestamp::from_millis(START - stream.between(1, 1_000));
            let task = |fx: &Fixture| {
                let id = TaskId::mint(at, fx.rig.draw()).unwrap();
                (
                    id,
                    Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at),
                )
            };
            let mut bound = Vec::new();
            for _ in 0..page {
                let (id, mut row) = task(&fx);
                row.state = TaskState::Running;
                row.lease_holder = Some(other);
                row.lease_expires_at = Some(expired);
                row.fencing_token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
                row.grants_since_step = RESTART_BOUND;
                fx.rig.put(Record::Task(row));
                bound.push(id);
            }
            let (pending, row) = task(&fx);
            fx.rig.put(Record::Task(row));
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert_eq!(
                PageLimit::MAX.get(),
                bound.len(),
                "one page of the largest limit"
            );
            assert_eq!(listed, bound, "the tasks at the bound fill the first page");
            let rows =
                |fx: &Fixture| -> Vec<_> { bound.iter().map(|&id| fx.rig.task(id)).collect() };
            let before = rows(&fx);
            let ids: Vec<NoteId> = before
                .iter()
                .map(|(row, _)| {
                    let alert = Alert::RestartBound {
                        task: row.id,
                        onset: row.created_at,
                        token: row.fencing_token,
                    };
                    alert.id().unwrap()
                })
                .collect();
            let mut keys: Vec<Key> = ids.iter().map(|id| Key::Note(*id)).collect();
            keys.sort();
            let notes = |fx: &Fixture| fx.rig.observer().scan(RecordKind::Note).unwrap();
            let text = AlertKind::RestartBound.text().as_bytes().to_vec();
            let lookups = |fx: &Fixture, from: usize| -> Vec<Key> {
                let gets = fx.store.gets();
                let looked =
                    |key: &&Key| matches!(key, Key::Note(_)) || **key == Key::Task(pending);
                gets[from..].iter().filter(looked).cloned().collect()
            };
            let ahead = Arc::new(Mutex::new(Vec::new()));
            let (seen, handle) = (ahead.clone(), fx.rig.worker_store());
            fx.store.before_get(Key::Task(pending), move || {
                *locked(&seen) = handle.scan(RecordKind::Note).unwrap();
            });
            let again = bound[stream.index(bound.len())];
            let (rival, refused) = (fx.rig.other_worker(), Arc::new(Mutex::new(None)));
            let answer = refused.clone();
            fx.store.after_get(Key::Task(pending), move || {
                *locked(&answer) = Some(rival.claim(again));
            });

            let from = fx.store.gets().len();
            let pages = claimable_pages(&fx);
            assert_eq!(
                fx.did(),
                PassKind::Claimed,
                "one pass reads behind the page whose every claim is refused"
            );
            assert_eq!(
                claimable_pages(&fx) - pages,
                2,
                "the pass reads two pages of the claimable index"
            );
            let mut page_order: Vec<Key> = ids.iter().map(|id| Key::Note(*id)).collect();
            page_order.push(Key::Task(pending));
            assert_eq!(
                lookups(&fx, from),
                page_order,
                "one lookup of each stand's note, in the page's order, ahead of the pending task's claim"
            );
            let written = notes(&fx);
            let stored: Vec<Key> = written.iter().map(|row| row.record().key()).collect();
            assert_eq!(stored, keys, "each refused claim writes its stand's note");
            let ran = fx.store.ran();
            assert_eq!(
                (ran.before_get, ran.after_get),
                (1, 1),
                "the two hooks at the pending task's claim ran"
            );
            assert_eq!(
                *locked(&refused),
                Some(Err(KernelError::RestartBound)),
                "inside the pending task's claim, a second worker's claim of one stand is refused at the stand's note"
            );
            assert_eq!(
                written,
                *locked(&ahead),
                "the 64 notes behind the grant stand as they stood ahead of it, each with its version and its payload"
            );
            let texts = locked(&fx.blobs.puts).clone();
            assert_eq!(
                texts,
                vec![text; bound.len()],
                "and puts its text, and nothing else"
            );
            let claimed = fx.rig.task(pending).0;
            assert_eq!(
                (
                    claimed.state,
                    claimed.lease_holder.is_some(),
                    claimed.grants_since_step
                ),
                (TaskState::Running, true, 1),
                "the worker claims the pending task behind the tasks at the bound"
            );
            assert_eq!(
                rows(&fx),
                before,
                "each row at the bound stands as stored, no cancel"
            );
        }

        #[test]
        fn seeking_passes_read_on_past_full_pages_at_the_restart_bound() {
            let name = "seeking_passes_read_on_past_full_pages_at_the_restart_bound";
            let mut stream = Stream::new(tod_seed(), name);
            let page = 64;
            let mut fixture = |resting: usize, eligible: usize| {
                let fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let (at, scope) = (fx.rig.at(), fx.rig.scope);
                let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
                let expired = Timestamp::from_millis(START - stream.between(2, 1_000));
                let task = |fx: &Fixture| {
                    let id = TaskId::mint(at, fx.rig.draw()).unwrap();
                    let row = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
                    (id, row)
                };
                let mut bound = Vec::new();
                for _ in 0..resting {
                    let (id, mut row) = task(&fx);
                    row.state = TaskState::Running;
                    row.lease_holder = Some(other);
                    row.lease_expires_at = Some(expired);
                    row.fencing_token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
                    row.grants_since_step = RESTART_BOUND;
                    fx.rig.put(Record::Task(row));
                    bound.push(id);
                }
                let mut pending = Vec::new();
                for _ in 0..eligible {
                    let (id, row) = task(&fx);
                    fx.rig.put(Record::Task(row));
                    pending.push(id);
                }
                (fx, bound, pending)
            };
            let rows = [
                (63, 1, false),
                (64, 2, false),
                (128, 3, false),
                (192, 4, false),
                (256, 1, true),
                (320, 2, true),
            ];
            for (resting, pages, idle) in rows {
                let row = format!("behind {resting} tasks at the bound");
                let (mut fx, bound, eligible) = fixture(resting, 4);
                let before: Vec<_> = bound.iter().map(|&id| fx.rig.task(id)).collect();
                let stands: Vec<Key> = bound.iter().map(|&id| Key::Task(id)).collect();
                for (n, &pending) in eligible.iter().enumerate() {
                    let what = format!("{row}, eligible task {n}");
                    let (pages, idle, stands) = match n {
                        0 => (pages, idle, &stands[..]),
                        _ => (resting / 64 + 1, false, &[][..]),
                    };
                    let from = fx.store.gets().len();
                    if idle {
                        let start = claimable_pages(&fx);
                        let did = fx.did();
                        assert_eq!(
                            did,
                            PassKind::Idle,
                            "{what}: four full pages of resting tasks"
                        );
                        let read = claimable_pages(&fx) - start;
                        assert_eq!(read, 4, "{what}: the idle pass reads four pages");
                    }
                    let start = claimable_pages(&fx);
                    assert_eq!(fx.did(), PassKind::Claimed, "{what}: the pass claims");
                    let read = claimable_pages(&fx) - start;
                    assert_eq!(read, pages, "{what}: the claiming pass's page reads");
                    let gets = fx.store.gets();
                    let task = |key: &&Key| matches!(key, Key::Task(_));
                    let tried: Vec<&Key> = gets[from..].iter().filter(task).collect();
                    let granted = Key::Task(pending);
                    let sweep: Vec<&Key> = stands.iter().chain([&granted]).collect();
                    assert_eq!(
                        tried, sweep,
                        "{what}: one claim of each resting task at its first listing, in the listing's order, ahead of the claimed task's"
                    );
                    let claimed = fx.rig.task(pending).0;
                    let held = (claimed.state, claimed.grants_since_step);
                    assert_eq!(held, (TaskState::Running, 1), "{what}: the claimed task");
                    fx.runner
                        .fail_next(FailedCall::SubmitDropped, PortErrorKind::Refused);
                    let submits = fx.submits().len();
                    let ended = PassKind::Ended(EndCause::NotStarted);
                    assert_eq!(fx.did(), ended, "{what}: the wake ends with no run");
                    let named: Vec<TaskId> = fx.submits()[submits..].iter().map(|s| s.1).collect();
                    assert_eq!(named, [pending], "{what}: one submit of the task");
                    let answered = locked(&fx.logged.submitted)[submits..].to_vec();
                    let refused = [Err(PortErrorKind::Refused)];
                    assert_eq!(answered, refused, "{what}: the runner refuses it");
                }
                let after: Vec<_> = bound.iter().map(|&id| fx.rig.task(id)).collect();
                assert_eq!(
                    after, before,
                    "{row}: each row at the bound stands as stored"
                );
                let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
                assert_eq!(notes.len(), resting, "{row}: one note for each stand");
            }

            let (mut fx, bound, _) = fixture(100, 0);
            fx.store
                .fail_get_of(Key::Task(bound[70]), PortErrorKind::Unavailable);
            let ends = [
                ("a claim answered Unavailable on the second page", 70),
                ("a short second page", 100),
                ("a short second page again", 100),
            ];
            for (what, noted) in ends {
                let start = claimable_pages(&fx);
                assert_eq!(
                    fx.did(),
                    PassKind::Idle,
                    "behind 100 tasks at the bound: {what}"
                );
                let read = claimable_pages(&fx) - start;
                let first = "the pass reads from the first page, the cursor dropped";
                assert_eq!(read, 2, "behind 100 tasks at the bound, {what}: {first}");
                let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
                let what = format!("{what}: the notes of the claims refused ahead of it");
                assert_eq!(notes.len(), noted, "behind 100 tasks at the bound, {what}");
            }

            let (mut fx, _, eligible) = fixture(64, 1);
            let what = "behind 64 tasks at the bound, a failed read of the second page";
            *locked(&fx.clocked.fail_due) = Some(3);
            let start = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Idle, "{what}");
            assert_eq!(
                *locked(&fx.clocked.fail_due),
                None,
                "{what}: the failure fired"
            );
            assert_eq!(claimable_pages(&fx) - start, 1, "{what}: one page answered");
            let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
            assert_eq!(notes.len(), 64, "{what}: the first page's notes");
            let state = fx.rig.task(eligible[0]).0.state;
            assert_eq!(state, TaskState::Pending, "{what}: the eligible task");
            let start = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Claimed, "{what}: the next pass");
            let read = claimable_pages(&fx) - start;
            let first = "the next pass reads from the first page, the cursor dropped";
            assert_eq!(read, 2, "{what}: {first}");

            let (mut fx, _, eligible) = fixture(64, 1);
            let what = "a full page whose first listed task answers NotLeased";
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let (mut half, _) = fx.rig.task(listed[0]);
            half.lease_holder = None;
            fx.rig.put(Record::Task(half));
            let relisted = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert_eq!(relisted, listed, "{what}: the listing stands");
            let start = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Idle, "{what}");
            assert_eq!(claimable_pages(&fx) - start, 1, "{what}: one page read");
            let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
            assert_eq!(
                notes.len(),
                63,
                "{what}: the notes of the page's other claims"
            );
            let state = fx.rig.task(eligible[0]).0.state;
            assert_eq!(
                state,
                TaskState::Pending,
                "{what}: the task behind the page"
            );
            let start = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Claimed, "{what}: the next pass");
            let read = claimable_pages(&fx) - start;
            assert_eq!(
                read, 1,
                "{what}: the next pass reads behind the kept cursor"
            );

            for cause in [
                KernelError::Paused,
                KernelError::Contended,
                KernelError::IllegalTransition,
            ] {
                let what = format!("a full page with a claim answered {cause:?}");
                let (mut fx, _, eligible) = fixture(64, 1);
                let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                let (first, last) = (listed[0], listed[63]);
                let mut store = Scope::store(fx.rig.at());
                let noted = match cause {
                    KernelError::Paused => {
                        store.paused_at = Some(fx.rig.at());
                        fx.rig.put(Record::Scope(store.clone()));
                        0
                    }
                    KernelError::Contended => {
                        contend(&fx, first);
                        63
                    }
                    _ => {
                        let worker = WorkerId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
                        let second = Kernel::new(fx.rig.worker_ports().0, worker);
                        let cancel = move || assert_eq!(second.cancel_task(last), Ok(()));
                        fx.store.after_get(Key::Task(first), cancel);
                        63
                    }
                };
                let (attempts, start) = (fx.store.commit_attempts().len(), claimable_pages(&fx));
                assert_eq!(fx.did(), PassKind::Idle, "{what}");
                assert_eq!(claimable_pages(&fx) - start, 1, "{what}: one page read");
                let conflict = Err(CommitError::Conflict(Key::Task(first)));
                let tried = &fx.store.commit_attempts()[attempts..];
                let conflicts = tried.iter().filter(|tried| **tried == conflict).count();
                let cancelled = fx.rig.task(last).0.state == TaskState::Cancelled;
                let planted = match cause {
                    KernelError::Paused => (0, false),
                    KernelError::Contended => (8, false),
                    _ => (0, true),
                };
                assert_eq!((conflicts, cancelled), planted, "{what}: the cause fired");
                let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
                let others = "the notes of the claims that answered RestartBound";
                assert_eq!(notes.len(), noted, "{what}: {others}");
                let state = fx.rig.task(eligible[0]).0.state;
                assert_eq!(
                    state,
                    TaskState::Pending,
                    "{what}: the task behind the page"
                );
                if cause == KernelError::Paused {
                    store.paused_at = None;
                    fx.rig.put(Record::Scope(store));
                }
                let start = claimable_pages(&fx);
                assert_eq!(fx.did(), PassKind::Claimed, "{what}: the next pass");
                let read = claimable_pages(&fx) - start;
                let (expected, next) = match cause {
                    KernelError::Paused => (
                        2,
                        "reads from the first page, the paused pass left no cursor",
                    ),
                    _ => (1, "reads behind the kept cursor"),
                };
                assert_eq!(read, expected, "{what}: the next pass {next}");
            }

            let mut places = Stream::new(tod_seed(), &format!("{name}: places"));
            let (mut fx, bound, eligible) = fixture(128, 1);
            let what = "a full second page with a claim answered LeaseHeld";
            let held = bound[64 + places.index(64)];
            let stored = fx.rig.task(held).0;
            let (holder, token) = (stored.lease_holder.unwrap(), stored.fencing_token);
            let lease = Lease::new(held, token, stored.lease_expires_at.unwrap());
            let second = Kernel::new(fx.rig.worker_ports().0, holder);
            let renewals = Arc::new(Mutex::new(Vec::new()));
            let log = renewals.clone();
            fx.store.before_get(Key::Task(held), move || {
                locked(&log).push(second.renew(&lease));
            });
            let (from, start) = (fx.store.gets().len(), claimable_pages(&fx));
            assert_eq!(fx.did(), PassKind::Idle, "{what}");
            let read = claimable_pages(&fx) - start;
            assert_eq!(read, 2, "{what}: two pages read, and no third");
            let renewed = Timestamp::from_millis(fx.now() + LEASE_TERM_MS);
            assert_eq!(
                *locked(&renewals),
                [Ok(Lease::new(held, token, renewed))],
                "{what}: the holder's renewal lands ahead of the claim's read"
            );
            let gets = fx.store.gets();
            let tried: Vec<Key> = gets[from..]
                .iter()
                .filter(|key| matches!(key, Key::Task(_)))
                .cloned()
                .collect();
            let listed: Vec<Key> = bound.iter().map(|&id| Key::Task(id)).collect();
            assert_eq!(
                tried, listed,
                "{what}: one claim of each task of the two full pages, in the listing's order"
            );
            let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
            let others = "the notes of the claims that answered RestartBound";
            assert_eq!(notes.len(), 127, "{what}: {others}");
            let state = fx.rig.task(eligible[0]).0.state;
            assert_eq!(
                state,
                TaskState::Pending,
                "{what}: the task behind the second page"
            );
            let start = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Claimed, "{what}: the next pass");
            let read = claimable_pages(&fx) - start;
            assert_eq!(
                read, 1,
                "{what}: the next pass reads behind the kept cursor"
            );
            let claimed = fx.rig.task(eligible[0]).0;
            let granted = (claimed.state, claimed.grants_since_step);
            assert_eq!(
                granted,
                (TaskState::Running, 1),
                "{what}: the next pass claims the task behind the second page"
            );

            let (mut fx, bound, eligible) = fixture(63, 1);
            let what = "a full page with a cancel in its middle";
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            let full: Vec<TaskId> = bound.iter().chain(&eligible).copied().collect();
            assert_eq!(
                listed, full,
                "{what}: 63 resting tasks and the eligible task fill the page"
            );
            let middle = bound[1 + places.index(61)];
            let second = fx.rig.other_worker();
            let cancel = move || assert_eq!(second.cancel_task(middle), Ok(()));
            fx.store.after_get(Key::Task(listed[0]), cancel);
            let start = claimable_pages(&fx);
            assert_eq!(
                fx.did(),
                PassKind::Claimed,
                "{what}: the pass claims the eligible task behind the cancelled one"
            );
            assert_eq!(claimable_pages(&fx) - start, 1, "{what}: one page read");
            let cancelled = fx.rig.task(middle).0.state;
            assert_eq!(cancelled, TaskState::Cancelled, "{what}: the cause fired");
            let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
            let others = "the notes of the claims that answered RestartBound";
            assert_eq!(notes.len(), 62, "{what}: {others}");
            let claimed = fx.rig.task(eligible[0]).0;
            let granted = (claimed.state, claimed.grants_since_step);
            assert_eq!(
                granted,
                (TaskState::Running, 1),
                "{what}: the eligible task, the page's last"
            );
        }

        #[test]
        fn a_task_parked_by_eight_failed_wakes_runs_to_its_end_behind_the_rest() {
            let seed = tod_seed();
            let name = "a_task_parked_by_eight_failed_wakes_runs_to_its_end_behind_the_rest";
            let mut stream = Stream::new(seed, name);
            let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
            let event = fx.rig.take_in(arrival("parked"));
            let task = fx.rig.kernel.bind(event).unwrap().expect("a new task");
            fx.play(seed, |_| finisher());
            for wake in 1..=RESTART_BOUND {
                if wake > 1 {
                    fx.listed_past_expiry(task);
                }
                let submits = fx.submits().len();
                assert_eq!(fx.did(), PassKind::Claimed, "wake {wake}");
                fx.runner
                    .fail_next(FailedCall::SubmitDropped, PortErrorKind::Refused);
                let ended = PassKind::Ended(EndCause::NotStarted);
                assert_eq!(fx.did(), ended, "wake {wake} ends before a step");
                assert_eq!(fx.rig.task(task).0.grants_since_step, wake, "wake {wake}");
                let named: Vec<TaskId> = fx.submits()[submits..].iter().map(|s| s.1).collect();
                assert_eq!(named, [task], "wake {wake}: one submit of the task");
                let answered = locked(&fx.logged.submitted)[submits..].to_vec();
                let refused = [Err(PortErrorKind::Refused)];
                assert_eq!(answered, refused, "wake {wake}: the runner refuses it");
            }
            assert_eq!(fx.runner.runs(), [], "no run started");
            let parked = fx.rig.task(task);
            let expiry = parked.0.lease_expires_at.unwrap().as_millis();
            let end = expiry + 10 * LEASE_TERM_MS;
            let alert = Alert::RestartBound {
                task,
                onset: parked.0.created_at,
                token: parked.0.fencing_token,
            };
            let note = Key::Note(alert.id().unwrap());
            for (at, looks) in [
                (expiry + 1, 1),
                (expiry + stream.between(2, 10 * LEASE_TERM_MS), 0),
                (end, 0),
            ] {
                fx.at(at - START);
                let (pages, read) = (claimable_pages(&fx), fx.store.reads(&note));
                assert_eq!(fx.did(), PassKind::Idle, "at {at}: inside the rest");
                assert_eq!(claimable_pages(&fx) - pages, 1, "at {at}: one short page");
                let looked = fx.store.reads(&note) - read;
                assert_eq!(
                    looked, looks,
                    "at {at}: the first pass's claim is refused at the stand's note, and a later pass makes no claim"
                );
                assert_eq!(fx.rig.task(task), parked, "at {at}: the row unchanged");
            }
            let notes = fx.rig.observer().scan(RecordKind::Note).unwrap();
            assert_eq!(notes.len(), 1, "the refusals write the stand's one note");
            let pending = fx.rig.event(event);
            let bound = (pending.status, pending.task);
            let what = "the delivery stays pending through the rest";
            assert_eq!(bound, (EventStatus::Pending, Some(task)), "{what}");
            fx.at(end + 1 - START);
            assert_eq!(
                fx.did(),
                PassKind::Claimed,
                "the first pass behind the rest"
            );
            assert_eq!(fx.rig.task(task).0.grants_since_step, RESTART_BOUND + 1);
            assert_eq!(fx.did(), PassKind::Started, "the ninth wake starts its run");
            assert_eq!(turn(fx.did(), RequestKind::WakeContext).refused, None);
            let RunReply::WakeContext(context) = fx.reply(1) else {
                panic!("request 1 is answered with the wake context");
            };
            let shown = (context.task.id, context.pending_events);
            let what = "the recovered run's context names the task and its one delivery";
            assert_eq!(shown, (task, vec![event]), "{what}");
            let pending = fx.rig.event(event);
            let bound = (pending.status, pending.task);
            let what = "the delivery stays pending ahead of the finish";
            assert_eq!(bound, (EventStatus::Pending, Some(task)), "{what}");
            assert_eq!(
                fx.did(),
                PassKind::Ended(EndCause::Finished),
                "the run finishes"
            );
            let (done, _) = fx.rig.task(task);
            let ended = (done.state, done.grants_since_step);
            assert_eq!(
                ended,
                (TaskState::Done, 0),
                "the task is done with a count of 0"
            );
            let handled = fx.rig.event(event);
            let marked = (handled.status, handled.task);
            let what = "the finished run handles the delivery that woke its task";
            assert_eq!(marked, (EventStatus::Handled, Some(task)), "{what}");
        }

        #[test]
        fn seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal() {
            let name =
                "seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal";
            claims_behind_a_full_page_whose_last_task_moves(name, Planted::RenewalAfterTheRefusal);
        }

        #[test]
        fn seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim() {
            let name =
                "seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim";
            claims_behind_a_full_page_whose_last_task_moves(name, Planted::RenewalInsideTheClaim);
        }

        #[test]
        fn seeking_passes_claim_behind_a_full_page_whose_last_task_is_cancelled_in_the_pass() {
            let name =
                "seeking_passes_claim_behind_a_full_page_whose_last_task_is_cancelled_in_the_pass";
            claims_behind_a_full_page_whose_last_task_moves(name, Planted::CancelAfterTheRefusal);
        }

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Planted {
            RenewalAfterTheRefusal,
            RenewalInsideTheClaim,
            CancelAfterTheRefusal,
        }

        fn claims_behind_a_full_page_whose_last_task_moves(name: &str, planted: Planted) {
            let mut stream = Stream::new(tod_seed(), name);
            let page = 64;
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let (at, scope) = (fx.rig.at(), fx.rig.scope);
            let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
            let expired = Timestamp::from_millis(START - stream.between(1, 1_000));
            let token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
            let task = |fx: &Fixture| {
                let id = TaskId::mint(at, fx.rig.draw()).unwrap();
                (
                    id,
                    Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at),
                )
            };
            let mut bound = Vec::new();
            for _ in 0..page {
                let (id, mut row) = task(&fx);
                row.state = TaskState::Running;
                row.lease_holder = Some(other);
                row.lease_expires_at = Some(expired);
                row.fencing_token = token;
                row.grants_since_step = RESTART_BOUND;
                fx.rig.put(Record::Task(row));
                bound.push(id);
            }
            let (pending, row) = task(&fx);
            fx.rig.put(Record::Task(row));
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert_eq!(listed, bound, "the tasks at the bound fill the first page");
            let last = bound[bound.len() - 1];
            let stored = fx.rig.task(last).0;
            let alert = Alert::RestartBound {
                task: last,
                onset: stored.created_at,
                token,
            };
            let note = Key::Note(alert.id().unwrap());

            let second = Kernel::new(fx.rig.worker_ports().0, other);
            let answers = Arc::new(Mutex::new(Vec::new()));
            let log = answers.clone();
            let cancels = planted == Planted::CancelAfterTheRefusal;
            let inside = planted == Planted::RenewalInsideTheClaim;
            let commit = move || {
                let answer = if cancels {
                    second.cancel_task(last).map(|()| None)
                } else {
                    let lease = Lease::new(last, token, expired);
                    second.renew(&lease).map(Some)
                };
                locked(&log).push(answer);
            };
            if inside {
                fx.store.after_get(Key::Task(last), commit);
            } else {
                let (mut commit, refused) = (Some(commit), note.clone());
                fx.store.record_commits(move |applied| {
                    let noted = applied.puts().iter().any(|put| put.key() == refused);
                    if let Some(commit) = commit.take_if(|_| noted) {
                        commit();
                    }
                });
            }
            let due = |fx: &Fixture, task| {
                DueIndex::ClaimableFrom.time_of(&Record::Task(fx.rig.task(task).0))
            };
            fx.at(1);
            assert_eq!(
                due(&fx, pending),
                Some(Timestamp::from_millis(fx.now() - 1)),
                "the store's clock stands one millisecond past the pending task's claimable time"
            );
            let read = fx.store.reads(&Key::Task(last));
            let (from, pages) = (fx.store.gets().len(), claimable_pages(&fx));
            let (did, read_pages) = if inside {
                (PassKind::Idle, 1)
            } else {
                (PassKind::Claimed, 2)
            };
            assert_eq!(
                fx.did(),
                did,
                "every claim of the first page is refused, and a page of RestartBound answers alone is read on"
            );
            assert_eq!(
                claimable_pages(&fx) - pages,
                read_pages,
                "the first pass reads one page of the claimable index, and two where it reads on"
            );
            assert_eq!(
                fx.store.reads(&Key::Task(last)) - read,
                1 + usize::from(inside),
                "the first pass reads the last task in its claim alone: once, and once more where the renewal conflicts the note's commit"
            );
            let renewed = Timestamp::from_millis(fx.now() + LEASE_TERM_MS);
            let mut moved = stored;
            let (granted, later) = if cancels {
                moved.state = TaskState::Cancelled;
                moved.fencing_token = token.successor().unwrap();
                (None, None)
            } else {
                moved.lease_expires_at = Some(renewed);
                let lease = Lease::new(last, token, renewed);
                (
                    Some(lease),
                    Some(Timestamp::from_millis(renewed.as_millis() + 1)),
                )
            };
            assert_eq!(
                *locked(&answers),
                [Ok(granted)],
                "the holder's one renewal under the last token, or the one cancel, is granted inside the first pass"
            );
            assert_eq!(
                fx.rig.observer().get(&note).unwrap().is_some(),
                !inside,
                "it commits behind the last refusal's note, or ahead of it inside the claim"
            );
            assert_eq!(
                fx.rig.task(last).0,
                moved,
                "the renewal moves the last task's expiry past the store's clock, the cancel its state and its token, and nothing else"
            );
            assert_eq!(
                due(&fx, last),
                later,
                "the renewed task is claimable one millisecond past its expiry, and the cancelled task at no time"
            );

            let from = if inside {
                let from = fx.store.gets().len();
                let pages = claimable_pages(&fx);
                assert_eq!(
                    fx.did(),
                    PassKind::Claimed,
                    "the next pass reads behind the page's last pair as the page listed it"
                );
                assert_eq!(
                    claimable_pages(&fx) - pages,
                    1,
                    "the next pass reads one page of the claimable index"
                );
                from
            } else {
                let gets = fx.store.gets();
                let behind = gets[from..].iter().rposition(|key| *key == Key::Task(last));
                from + behind.expect("the 64th claim's read") + 1
            };
            let gets = fx.store.gets();
            let tasks: Vec<&Key> = gets[from..]
                .iter()
                .filter(|key| matches!(key, Key::Task(_)))
                .collect();
            assert_eq!(
                tasks,
                [&Key::Task(pending)],
                "and claims no task of the first page again, in the next pass or behind the 64th claim"
            );
            let claimed = fx.rig.task(pending).0;
            assert_eq!(
                (
                    claimed.state,
                    claimed.lease_holder.is_some(),
                    claimed.grants_since_step
                ),
                (TaskState::Running, true, 1),
                "the worker claims the pending task behind the tasks at the bound"
            );
        }

        #[test]
        fn seeking_passes_at_a_page_of_one_claim_behind_each_listing_of_a_task_at_the_bound() {
            let name =
                "seeking_passes_at_a_page_of_one_claim_behind_each_listing_of_a_task_at_the_bound";
            let mut stream = Stream::new(tod_seed(), name);
            let expired = START - stream.between(1, 1_000);
            let gap = stream.between(1, 1_000);
            claims_at_a_page_of_one_behind_a_task_at_the_bound(expired, gap, false);
            claims_at_a_page_of_one_behind_a_task_at_the_bound(expired, gap, true);
        }

        /// `Seen` records one worker pass: `pages` counts its reads of the claimable index, `reads` tracks the
        /// task and note keys the worker reads, and `puts` tracks the task and note keys of its applied commits.
        #[derive(Debug, PartialEq, Eq)]
        struct Seen {
            did: PassKind,
            pages: usize,
            reads: Vec<Key>,
            puts: Vec<Key>,
        }

        fn pass_seen(fx: &mut Fixture, written: &Mutex<Vec<Key>>) -> Seen {
            let (gets, commits) = (fx.store.gets().len(), locked(written).len());
            let pages = claimable_pages(fx);
            let did = fx.did();
            let read = fx.store.gets();
            let reads = read[gets..]
                .iter()
                .filter(|key| matches!(key, Key::Task(_) | Key::Note(_)));
            Seen {
                did,
                pages: claimable_pages(fx) - pages,
                reads: reads.cloned().collect(),
                puts: locked(written)[commits..].to_vec(),
            }
        }

        fn row_at(store: &InMemoryRecordStore, task: TaskId) -> (Task, u64) {
            let row = store.get(&Key::Task(task)).unwrap();
            let row = row.expect("a stored task");
            let version = row.version();
            match row.into_record() {
                Record::Task(task) => (task, version),
                other => panic!("{other:?} under a task key"),
            }
        }

        fn claims_at_a_page_of_one_behind_a_task_at_the_bound(
            expired: u64,
            gap: u64,
            late_renewal: bool,
        ) {
            let leg = if late_renewal {
                "behind a late renewal"
            } else {
                "with no renewal"
            };
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let (at, scope) = (fx.rig.at(), fx.rig.scope);
            let compartment = CompartmentId::of(scope);
            let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
            let token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
            let expired = Timestamp::from_millis(expired);
            let renewed = Timestamp::from_millis(START + LEASE_TERM_MS);
            let relisted = Timestamp::from_millis(renewed.as_millis() + 1);
            let eligible = Timestamp::from_millis(relisted.as_millis() + gap);

            let bound = TaskId::mint(at, fx.rig.draw()).unwrap();
            let mut row = Task::new(bound, Serves::Goal, scope, compartment, at);
            row.state = TaskState::Running;
            row.lease_holder = Some(other);
            row.lease_expires_at = Some(expired);
            row.fencing_token = token;
            row.grants_since_step = RESTART_BOUND;
            fx.rig.put(Record::Task(row));
            let pending = TaskId::mint(eligible, fx.rig.draw()).unwrap();
            let row = Task::new(pending, Serves::Goal, scope, compartment, eligible);
            fx.rig.put(Record::Task(row));
            let stored = fx.rig.task(bound);
            let alert = Alert::RestartBound {
                task: bound,
                onset: stored.0.created_at,
                token,
            };
            let note = Key::Note(alert.id().unwrap());
            let due = |fx: &Fixture, task| {
                DueIndex::ClaimableFrom.time_of(&Record::Task(fx.rig.task(task).0))
            };
            assert_eq!(
                (fx.now(), due(&fx, bound), due(&fx, pending)),
                (
                    START,
                    Some(Timestamp::from_millis(expired.as_millis() + 1)),
                    Some(eligible)
                ),
                "{leg}: at the start the task at the bound is due, and the pending task falls due more than a lease term later"
            );

            let renewer = Hooked::over(fx.rig.worker_store());
            let mut ports = fx.rig.worker_ports().0;
            ports.record_store = renewer.clone();
            let holder = Kernel::new(ports, other);
            let clock = fx.rig.worker_store();
            let past = Timestamp::from_millis(eligible.as_millis() + 1);
            let renewals = Arc::new(Mutex::new(Vec::new()));
            let relisting = Arc::new(Mutex::new(None));
            let mut renewal = late_renewal.then(|| {
                let renewals = renewals.clone();
                let relisting = relisting.clone();
                move || {
                    let answer = holder.renew(&Lease::new(bound, token, expired));
                    let row = row_at(&clock, bound);
                    locked(&renewals).push((answer, renewer.commit_attempts()));
                    clock.set(past);
                    let listed = holder.next_work(PageLimit::MAX).unwrap().claimable;
                    *locked(&relisting) = Some((row, listed));
                }
            });
            let written = Arc::new(Mutex::new(Vec::new()));
            let log = written.clone();
            let noted = note.clone();
            let rows = fx.rig.worker_store();
            let first = Arc::new(Mutex::new(None));
            let at_refusal = first.clone();
            fx.store.record_commits(move |applied| {
                let keys = applied.puts().iter().map(Put::key);
                locked(&log).extend(keys.filter(|key| matches!(key, Key::Task(_) | Key::Note(_))));
                let refused = applied.puts().iter().any(|put| put.key() == noted);
                if refused {
                    locked(&at_refusal).get_or_insert_with(|| row_at(&rows, bound));
                }
                if let Some(renew) = renewal.take_if(|_| refused) {
                    renew();
                }
            });
            let listed = if late_renewal {
                vec![bound]
            } else {
                fx.at(past.as_millis() - START);
                vec![bound, pending]
            };
            assert_eq!(
                fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable,
                listed,
                "{leg}: the task at the bound is listed ahead of the pending task, which is listed from one millisecond past its claimable time"
            );
            let (pages, reads) = if late_renewal {
                let (task, granted) = (Key::Task(bound), Key::Task(pending));
                (3, vec![task, note.clone(), granted])
            } else {
                (2, vec![Key::Task(bound), note.clone(), Key::Task(pending)])
            };
            assert_eq!(
                pass_seen(&mut fx, &written),
                Seen {
                    did: PassKind::Claimed,
                    pages,
                    reads,
                    puts: vec![note.clone(), Key::Task(pending)],
                },
                "{leg}: one pass claims the task at the bound, refused with its note's put, the task listed again behind a late renewal, passed with no claim, and the pending task, granted"
            );
            assert_eq!(
                fx.now(),
                past.as_millis(),
                "{leg}: the store's clock past the pending task's claimable time"
            );
            let refused = locked(&first).take();
            let refused = refused.expect("a read behind the commit of the first refusal's note");
            assert_eq!(
                refused, stored,
                "{leg}: the first refused claim leaves the task's row at its stored version"
            );

            let mut standing = stored;
            if late_renewal {
                assert_eq!(
                    *locked(&renewals),
                    [(Ok(Lease::new(bound, token, renewed)), vec![Ok(())])],
                    "the holder's one renewal under the last token is granted at its first commit, behind the applied commit of the first refusal's note, until one lease term past the clock it read"
                );
                standing.0.lease_expires_at = Some(renewed);
                standing.1 += 1;
                let relisting = locked(&relisting).take();
                let (row, listed) = relisting.expect("a read and a listing behind the renewal");
                assert_eq!(
                    row, standing,
                    "the renewal's commit moves the task's expiry, one version on, and nothing else"
                );
                assert!(
                    renewed.as_millis() < fx.now(),
                    "the store's clock has passed the renewed expiry"
                );
                assert_eq!(
                    (due(&fx, bound), listed),
                    (Some(relisted), vec![bound, pending]),
                    "the renewed task is due again, one millisecond past its expiry and ahead of the pending task"
                );
            }
            let claimed = fx.rig.task(pending).0;
            assert_eq!(
                (
                    claimed.state,
                    claimed.lease_holder.is_some(),
                    claimed.grants_since_step
                ),
                (TaskState::Running, true, 1),
                "{leg}: the worker holds the pending task at a count of 1"
            );
            let text = AlertKind::RestartBound.text().as_bytes().to_vec();
            assert_eq!(
                (fx.rig.task(bound), locked(&fx.blobs.puts).clone()),
                (standing, vec![text]),
                "{leg}: the task at the bound stands ungranted, one version on behind the renewal, and the walk puts the alert's text once"
            );
        }

        #[test]
        fn seeking_passes_claim_behind_a_full_page_of_refused_claims() {
            let seed = tod_seed();
            let name = "seeking_passes_claim_behind_a_full_page_of_refused_claims";
            let mut stream = Stream::new(seed, name);
            for page in [1, stream.between(2, 4)] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let at = fx.rig.at();
                for n in 0..page + 2 {
                    fx.task(&format!("listed-{n}"));
                }
                let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                let Some((&healthy, refused)) = listed.split_last() else {
                    panic!("a listed task behind the refused ones")
                };
                assert_eq!(
                    refused.len() as u64,
                    page + 1,
                    "the other tasks fill one page and open the next"
                );
                for (n, &task) in refused.iter().enumerate() {
                    let mut half = fx.rig.task(task).0;
                    if n % 2 == 0 {
                        half.lease_holder = Some(WorkerId::mint(at, fx.rig.draw()).unwrap());
                    } else {
                        half.lease_expires_at = Some(Timestamp::from_millis(START - 2));
                    }
                    fx.rig.put(Record::Task(half));
                }
                let rows = |fx: &Fixture| -> Vec<_> {
                    let rows = refused.iter().map(|&task| fx.rig.task(task));
                    rows.collect()
                };
                let halves = rows(&fx);
                let relisted = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                assert_eq!(
                    relisted.last(),
                    Some(&healthy),
                    "{page}: every half lease stays listed ahead of the claimable task"
                );
                let rival = fx.rig.other_worker();
                for &task in refused {
                    assert_eq!(rival.claim(task), Err(KernelError::NotLeased), "{page}");
                }

                let full_pages = refused.len() as u64 / page;
                for _ in 0..full_pages {
                    assert_eq!(
                        fx.did(),
                        PassKind::Idle,
                        "{page}: every claim of a full page is refused"
                    );
                }
                assert_eq!(
                    fx.did(),
                    PassKind::Claimed,
                    "{page}: a seeking pass reads behind the refused pages"
                );
                let claimed = fx.rig.task(healthy).0;
                assert_eq!(
                    (claimed.state, claimed.lease_holder.is_some()),
                    (TaskState::Running, true),
                    "{page}: the worker claims the task behind the refused rows"
                );
                assert_eq!(
                    rows(&fx),
                    halves,
                    "{page}: each half lease stands as stored"
                );

                fx.runner
                    .fail_next(FailedCall::SubmitDropped, PortErrorKind::Refused);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted), "{page}");
                for _ in 0..=full_pages {
                    assert_eq!(
                        fx.did(),
                        PassKind::Idle,
                        "{page}: the refused pages again, and a short page behind them ends the walk"
                    );
                }
                let mut repaired = fx.rig.task(refused[0]).0;
                repaired.lease_expires_at = Some(Timestamp::from_millis(START - 3));
                assert!(
                    repaired.is_well_formed(),
                    "{page}: an expired lease of another holder"
                );
                fx.rig.put(Record::Task(repaired));
                assert_eq!(
                    fx.did(),
                    PassKind::Claimed,
                    "{page}: the walk starts again at the first page and claims the repaired task"
                );
                let claimed = fx.rig.task(refused[0]).0;
                assert_eq!(
                    (claimed.state, claimed.lease_holder.is_some()),
                    (TaskState::Running, true),
                    "{page}"
                );
            }
        }

        #[test]
        fn relay_answers_a_refused_step_and_goes_on() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "relay_answers_a_refused_step_and_goes_on");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("refused-step");
            let steps = vec![
                Step::Ask(RunRequest::WakeContext),
                Step::Handle(StepEnd::Continue),
                Step::Ask(RunRequest::Read(Key::Task(task))),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            let before = snapshot(fx.rig.observer());
            let step = turn(fx.did(), RequestKind::CommitStep);
            assert_eq!(step.refused, Some(KernelError::IllegalTransition));
            assert_eq!(fx.reply(2), RunReply::Refused(RunRefusal::Invalid));
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the refused step commits nothing"
            );
            assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
            assert!(matches!(fx.reply(3), RunReply::Record(_)));

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("refused-ends");
            let kind = EffectKind::new("send").unwrap();
            let intent = EffectRequest::new(kind, tracker(), b"step".to_vec());
            let intends =
                tod_core::verbs::Step::new(vec![], vec![], vec![intent], StepEnd::Continue);
            let far = Timestamp::from_millis(START + 10 * LONG);
            let crowd: Vec<_> = (0..64)
                .map(|place| script::wait_at(seed, place, far))
                .collect();
            let crowded = tod_core::verbs::Step::new(vec![], crowd, vec![], StepEnd::Continue);
            let absent = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let unheld =
                tod_core::verbs::Step::new(vec![absent], vec![], vec![], StepEnd::Continue);
            let steps = vec![
                Step::Ask(RunRequest::WakeContext),
                Step::Ask(RunRequest::CommitStep(intends)),
                Step::Ask(RunRequest::WakeContext),
                Step::Handle(StepEnd::Finish),
                Step::Handle(StepEnd::Park),
                Step::Ask(RunRequest::CommitStep(crowded)),
                Step::Ask(RunRequest::CommitStep(unheld)),
                effect("send"),
                Step::Handle(StepEnd::Finish),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            assert_eq!(turn(fx.did(), RequestKind::CommitStep).refused, None);
            turn(fx.did(), RequestKind::WakeContext);
            let intended = |seq: u64| match fx.reply(seq) {
                RunReply::WakeContext(context) => context.operations.len(),
                other => panic!("request {seq} is answered with the wake context: {other:?}"),
            };
            assert_eq!(
                (intended(1), intended(3)),
                (0, 1),
                "each wake context is read in its own pass and shows the step's intent"
            );
            let refusals = [
                KernelError::Unproven(CheckStage::Evidence),
                KernelError::IllegalTransition,
                KernelError::TooLarge,
                KernelError::NotFound(Key::Event(absent)),
            ];
            for (seq, refusal) in (4..).zip(refusals) {
                let before = snapshot(fx.rig.observer());
                let unproven = matches!(refusal, KernelError::Unproven(_));
                let step = turn(fx.did(), RequestKind::CommitStep);
                assert_eq!(step.refused, Some(refusal), "request {seq}");
                assert_eq!(fx.reply(seq), RunReply::Refused(RunRefusal::Invalid));
                let after = snapshot(fx.rig.observer());
                if unproven {
                    let ground = "refused DeniedByPolicy evidence";
                    let asked = Some((begun(&before, task), seq));
                    gained(&before, &after, task, asked, &[], ground);
                } else {
                    assert_eq!(after, before, "refused request {seq} commits nothing");
                }
                assert_eq!(fx.stops(), 0, "a refused final step keeps the run");
            }
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
            assert!(turn(fx.did(), RequestKind::RequestEffect).dispatched);
            assert!(matches!(
                fx.reply(8),
                RunReply::Effect(_, OperationState::Confirmed)
            ));
            assert_eq!(fx.did(), PassKind::Ended(EndCause::Finished));
            assert_eq!(fx.rig.task(task).0.state, TaskState::Done);
        }

        #[test]
        fn take_in_rereads_a_source_whose_pages_stay_full() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "take_in_rereads_a_source_whose_pages_stay_full");
            let key = format!("stuck-{}", stream.between(0, 1_000));
            for store_moves in [true, false] {
                let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
                let mut store = Scope::store(fx.rig.at());
                store.paused_at = Some(fx.rig.at());
                fx.rig.put(Record::Scope(store.clone()));
                fx.rig.ports.intake().push(&fx.rig.source, arrival(&key));
                let took = fx.worker.take_in();
                assert_eq!(
                    (took.stored, took.bound),
                    (1, 0),
                    "a paused store binds nothing"
                );
                let entry = IndexEntry::PendingSource(fx.rig.source.clone());
                let rows = fx.rig.observer().records_with(&entry, None, PageLimit::MAX);
                let [row] = &rows.unwrap()[..] else {
                    panic!("the take-in stored one pending event");
                };
                let Record::Event(stuck) = row.record().clone() else {
                    panic!("an event under a pending source entry");
                };
                assert_eq!(stuck.task, None);
                store.paused_at = None;
                fx.rig.put(Record::Scope(store));
                for n in 1..=3 {
                    fx.own.clock().set(Timestamp::from_millis(START + n));
                    if store_moves {
                        fx.at(n);
                    }
                    let later = format!("{key}-later-{n}");
                    fx.rig.ports.intake().push(&fx.rig.source, arrival(&later));
                    assert_eq!(
                        fx.worker.take_in().stored,
                        1,
                        "take-in {n} stores one event"
                    );
                    assert!(
                        fx.rig.event(stuck.id).task.is_some(),
                        "the scan after a counted scan starts at the first page: {store_moves} {n}"
                    );
                }
                if !store_moves {
                    assert_eq!(fx.now(), START, "the store's clock stood still");
                }
                assert!(
                    fx.rig.event(stuck.id).task.is_some(),
                    "a later scan reads the first page again and binds the event: {store_moves}"
                );
            }
        }

        #[test]
        fn take_in_scan_keeps_its_cursor_for_its_counted_pages() {
            let seed = tod_seed();
            let mut stream =
                Stream::new(seed, "take_in_scan_keeps_its_cursor_for_its_counted_pages");
            let key = format!("left-{}", stream.between(0, 1_000));
            let store_three = |fx: &Fixture| -> Vec<_> {
                (0..3)
                    .map(|n| {
                        fx.rig.ports.clock().set(Timestamp::from_millis(START + n));
                        fx.rig.take_in(arrival(&format!("{key}-{n}")))
                    })
                    .collect()
            };

            let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            let mut store = Scope::store(fx.rig.at());
            store.paused_at = Some(fx.rig.at());
            fx.rig.put(Record::Scope(store.clone()));
            let left = store_three(&fx);
            assert_eq!(fx.worker.take_in().bound, 0, "a paused store binds nothing");
            store.paused_at = None;
            fx.rig.put(Record::Scope(store));
            let bound: Vec<usize> = (0..2).map(|_| fx.worker.take_in().bound).collect();
            assert_eq!(
                bound,
                [1, 2],
                "the scan reads its second page, then the first page again"
            );
            for event in left {
                assert!(fx.rig.event(event).task.is_some());
            }

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let left = store_three(&fx);
            assert_eq!(fx.worker.take_in().bound, 1);
            assert!(fx.rig.event(left[0]).task.is_some());
            assert_eq!(fx.rig.event(left[1]).task, None);
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            fx.store
                .fail_read_of(entry.clone(), PortErrorKind::Unavailable);
            assert_eq!(fx.worker.take_in().bound, 0);
            assert_eq!(
                fx.store.faults_at(),
                [(entry, PortErrorKind::Unavailable)],
                "the fault fired"
            );
            assert_eq!(
                fx.worker.take_in().bound,
                1,
                "the scan reads on past the failed page read"
            );
            assert!(fx.rig.event(left[1]).task.is_some());
            assert_eq!(fx.rig.event(left[2]).task, None);

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let left = store_three(&fx);
            fx.clocked.fail_summary.store(true, Ordering::SeqCst);
            let bound: Vec<usize> = (0..5).map(|_| fx.worker.take_in().bound).collect();
            assert!(
                !fx.clocked.fail_summary.load(Ordering::SeqCst),
                "the count failure fired"
            );
            assert_eq!(
                bound,
                [1, 1, 1, 0, 0],
                "a scan whose count read failed reads on to its short page"
            );
            for event in left {
                assert!(fx.rig.event(event).task.is_some());
            }

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let mut store = Scope::store(fx.rig.at());
            store.paused_at = Some(fx.rig.at());
            fx.rig.put(Record::Scope(store.clone()));
            let left = store_three(&fx);
            let bound: Vec<usize> = (0..3).map(|_| fx.worker.take_in().bound).collect();
            assert_eq!(bound, [0, 0, 0], "a paused store binds nothing");
            store.paused_at = None;
            fx.rig.put(Record::Scope(store));
            fx.own.clock().set(Timestamp::from_millis(START + 3));
            let later = arrival(&format!("{key}-later"));
            fx.rig.ports.intake().push(&fx.rig.source, later);
            let took = fx.worker.take_in();
            assert_eq!((took.stored, took.bound), (1, 1));
            assert!(
                fx.rig.event(left[0]).task.is_some(),
                "a scan that read its three counted pages, each full, starts at the first page"
            );
            assert_eq!(fx.rig.event(left[1]).task, None);
            assert_eq!(fx.rig.event(left[2]).task, None);
        }

        #[test]
        fn step_refuses_a_wait_another_task_registers_mid_pass() {
            let seed = tod_seed();
            let mut stream =
                Stream::new(seed, "step_refuses_a_wait_another_task_registers_mid_pass");
            let page = stream.between(4, 16);
            for from_commit in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let peer = fx.rig.other_worker();
                let event = fx.rig.take_in(arrival("other"));
                let other = fx.rig.kernel.bind(event).unwrap().expect("a new task");
                let other = peer.claim(other).unwrap();
                let raced = fx.rig.correlation();
                let far = START + 10 * LONG;
                let step = tod_core::verbs::Step::new(
                    vec![],
                    vec![wait_on(raced, far)],
                    vec![],
                    StepEnd::Continue,
                );
                let steps = vec![Step::Ask(RunRequest::CommitStep(step)), Step::Hang];
                fx.play(seed, move |_| Role::once(steps.clone()));
                let actor = fx.task("actor");
                fx.start();
                let registered = other.clone();
                let register = move || {
                    let state = peer.register_wait(&registered, wait_on(raced, far));
                    assert_eq!(state, Ok(WaitState::Open));
                };
                if from_commit {
                    fx.store.before_commit(register);
                } else {
                    fx.store.after_get(Key::Wait(raced), register);
                }
                let (row, attempts) = (fx.rig.task(actor), fx.store.commit_attempts().len());
                let step = turn(fx.did(), RequestKind::CommitStep);
                let ran = fx.store.ran();
                assert_eq!(
                    (ran.after_get, ran.before_commit),
                    (usize::from(!from_commit), usize::from(from_commit)),
                    "the hook fired"
                );
                assert_eq!(step.refused, Some(KernelError::WrongTask));
                assert_eq!(fx.reply(1), RunReply::Refused(RunRefusal::WrongTask));
                assert_eq!(fx.rig.task(actor), row, "the actor's row stands equal");
                assert_eq!(fx.rig.wait(raced).task, other.task);
                let tried = &fx.store.commit_attempts()[attempts..];
                if from_commit {
                    let conflict = Err(CommitError::Conflict(Key::Wait(raced)));
                    assert_eq!(tried, [conflict], "the step's first commit conflicts");
                } else {
                    assert_eq!(tried, [], "the refused step tries no commit");
                }
            }
        }

        #[test]
        fn effect_contended_after_its_intent_answers_outcome_unknown() {
            let seed = tod_seed();
            let mut stream = Stream::new(
                seed,
                "effect_contended_after_its_intent_answers_outcome_unknown",
            );
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![effect("send"), Step::Hang]));
            fx.task("contended");
            fx.start();
            for _ in 0..8 {
                fx.store
                    .before_commit(bump_operations(fx.rig.worker_store()));
            }
            fx.store.before_commit(|| {});
            let sends = fx.rig.ports.destination().sends(&tracker());
            let effect = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.store.ran().before_commit, 9, "each hook ran");
            assert!(effect.dispatched);
            assert_eq!(effect.refused, Some(KernelError::Contended));
            assert_eq!(
                fx.reply(1),
                RunReply::Refused(RunRefusal::OutcomeUnknown),
                "a contended mark behind the stored intent is no busy reply"
            );
            let tried = fx.store.commit_attempts();
            let conflicts = tried
                .iter()
                .filter(|tried| matches!(tried, Err(CommitError::Conflict(_))))
                .count();
            assert_eq!(conflicts, 8, "dispatch's eight marks conflict: {tried:?}");
            assert_eq!(fx.rig.ports.destination().sends(&tracker()), sends);
            let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
            let [row] = &rows[..] else {
                panic!("the intent stands as one operation: {rows:?}");
            };
            let Record::Operation(operation) = row.record() else {
                panic!("{row:?} under an operation kind");
            };
            assert_eq!(operation.state, OperationState::Intended);
        }

        #[test]
        fn effect_contended_before_its_intent_answers_busy() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "effect_contended_before_its_intent_answers_busy");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| {
                Role::once(vec![
                    effect("send"),
                    Step::AskAfterRefusal(RunRefusal::Denied, RunRequest::WakeContext),
                ])
            });
            let task = fx.task("contended-intent");
            fx.start();
            for _ in 0..8 {
                fx.store
                    .before_commit(bump_row(fx.rig.worker_store(), Key::Task(task)));
            }
            let (sends, attempts) = (
                fx.rig.ports.destination().sends(&tracker()),
                fx.store.commit_attempts().len(),
            );
            let effect = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.store.ran().before_commit, 8, "each hook ran");
            assert_eq!(
                (effect.refused, effect.dispatched),
                (Some(KernelError::Contended), false)
            );
            assert_eq!(
                fx.reply(1),
                RunReply::Refused(RunRefusal::Busy),
                "the contended intent committed nothing"
            );
            let tried = &fx.store.commit_attempts()[attempts..];
            let conflict = Err(CommitError::Conflict(Key::Task(task)));
            assert_eq!(
                tried,
                vec![conflict; 8],
                "the intent's eight commits conflict"
            );
            assert_eq!(fx.rig.ports.destination().sends(&tracker()), sends);
            let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
            assert_eq!(rows, [], "no operation is stored");
            assert_eq!(
                fx.did(),
                PassKind::Ended(EndCause::PeerGone),
                "Busy does not match Denied"
            );
        }

        #[test]
        fn effect_whose_task_read_fails_stores_no_intent() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "effect_whose_task_read_fails_stores_no_intent");
            let page = stream.between(4, 16);
            // When `second` is true, the hook cancels the task or arms a read fault after the pass's first
            // task-row read.
            for leg in [(false, false), (true, false), (false, true), (true, true)] {
                let (cancelled, second) = leg;
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                fx.play(seed, |_| Role::once(vec![effect("send"), Step::Hang]));
                let task = fx.task("task-read");
                fx.start();
                let puts = locked(&fx.blobs.puts).len();
                let struck = Arc::new(Mutex::new(None));
                if second {
                    let (seen, watch) = (struck.clone(), fx.rig.worker_store());
                    let (canceller, faulted) = (fx.rig.other_worker(), fx.store.clone());
                    fx.store.after_get(Key::Task(task), move || {
                        if cancelled {
                            canceller.cancel_task(task).unwrap();
                        } else {
                            faulted.fail_get_of(Key::Task(task), PortErrorKind::Unavailable);
                        }
                        *locked(&seen) = Some(snapshot(&watch));
                    });
                } else if cancelled {
                    fx.rig.kernel.cancel_task(task).unwrap();
                } else {
                    fx.store
                        .fail_get_of(Key::Task(task), PortErrorKind::Unavailable);
                }
                let before = snapshot(fx.rig.observer());
                let (attempts, reads) = (
                    fx.store.commit_attempts().len(),
                    fx.store.reads(&Key::Task(task)),
                );
                let answers = locked(&fx.logged.answers).len();
                let pass = fx.pass();
                assert!(!pass.renewed, "{leg:?}: renewal is not due in the pass");
                let placed = locked(&struck).take();
                assert_eq!(
                    (fx.store.ran().after_get, placed.is_some()),
                    (usize::from(second), second),
                    "{leg:?}: the hook ran behind the pass's first read of the task row"
                );
                let before = placed.unwrap_or(before);
                let tried = &fx.store.commit_attempts()[attempts..];
                if cancelled {
                    assert_eq!(pass.did, PassKind::Ended(EndCause::LeaseLost), "{leg:?}");
                    assert!(
                        fx.log().contains(&RunEvent::Asked(1)),
                        "the effect request was handed over"
                    );
                    assert_eq!(locked(&fx.logged.answers).len(), answers, "no answer");
                    let fenced = matches!(tried, [Err(CommitError::Fenced(_))]);
                    assert!(fenced, "{leg:?}: one fence check alone runs: {tried:?}");
                    assert_eq!(fx.stops(), 1);
                } else {
                    let effect = turn(pass.did, RequestKind::RequestEffect);
                    assert_eq!(fx.store.ran().read_faults, 1, "the armed read failed");
                    assert_eq!(
                        (effect.refused, effect.dispatched),
                        (Some(KernelError::Unavailable), false),
                        "{leg:?}"
                    );
                    assert_eq!(fx.reply(1), RunReply::Refused(RunRefusal::OutcomeUnknown));
                    assert_eq!(
                        tried,
                        [],
                        "{leg:?}: no commit is tried behind the failed read"
                    );
                    assert_eq!(fx.stops(), 0, "the refusal keeps the run");
                }
                let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
                assert_eq!(rows, [], "{leg:?}: no operation is stored");
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "{leg:?}: every row stands as it was"
                );
                assert_eq!(
                    locked(&fx.blobs.puts).len(),
                    puts,
                    "{leg:?}: no payload is put"
                );
                assert_eq!(
                    fx.destination.calls(),
                    vec![],
                    "{leg:?}: no lookup and no send"
                );
                assert_eq!(
                    fx.store.reads(&Key::Task(task)),
                    reads + 1 + usize::from(second),
                    "{leg:?}: the pass reads the task row once for the relay and, behind a read that held, \
                     once for the verb"
                );
            }
        }

        #[test]
        fn dropped_worker_stops_its_run() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "dropped_worker_stops_its_run");
            let page = stream.between(4, 16);
            let stopped = |runner: &InMemoryRunner| {
                let run = *runner.runs().last().expect("an accepted run");
                let log = runner.log(run);
                log.iter()
                    .filter(|event| **event == RunEvent::Stopped)
                    .count()
            };

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![Step::Hang]));
            let task = fx.task("running");
            fx.start();
            assert_eq!(fx.stops(), 0);
            let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(task));
            drop(fx.worker);
            assert_eq!(
                stopped(&fx.runner),
                1,
                "the drop stops the running run once"
            );
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the drop writes nothing"
            );
            let kept = fx.rig.task(task).0.lease_expires_at;
            assert_eq!(kept.map(Timestamp::as_millis), Some(expiry));

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![Step::Hang]));
            let task = fx.task("waking");
            assert_eq!(fx.did(), PassKind::Claimed);
            fx.runner
                .fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
            assert_eq!(fx.did(), PassKind::Quiet);
            assert_eq!(fx.stops(), 0);
            let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(task));
            drop(fx.worker);
            assert_eq!(
                stopped(&fx.runner),
                1,
                "the drop stops the submitted run once"
            );
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the drop writes nothing"
            );
            let kept = fx.rig.task(task).0.lease_expires_at;
            assert_eq!(kept.map(Timestamp::as_millis), Some(expiry));

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| {
                Role::once(vec![Step::Ask(RunRequest::WakeContext)])
            });
            fx.task("gone");
            fx.start();
            turn(fx.did(), RequestKind::WakeContext);
            assert_eq!(fx.did(), PassKind::Ended(EndCause::PeerGone));
            assert_eq!(fx.stops(), 1);
            let before = snapshot(fx.rig.observer());
            drop(fx.worker);
            assert_eq!(stopped(&fx.runner), 1, "the ended run takes no second stop");
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the drop writes nothing"
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            assert_eq!(fx.did(), PassKind::Idle);
            let before = snapshot(fx.rig.observer());
            drop(fx.worker);
            assert_eq!(fx.runner.runs(), [], "a seeking worker holds no run");
            assert_eq!(
                *locked(&fx.logged.stops),
                [],
                "the drop of a seeking worker calls no stop"
            );
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the drop writes nothing"
            );
        }

        #[test]
        fn settled_end_stands_when_its_answer_fails() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "settled_end_stands_when_its_answer_fails");
            let page = stream.between(4, 16);
            let far = Timestamp::from_millis(START + 10 * LONG);
            for then in [StepEnd::Park, StepEnd::Finish] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let mut steps = vec![Step::Ask(RunRequest::WakeContext)];
                if then == StepEnd::Park {
                    steps.push(Step::Wait {
                        deadline: far,
                        in_step: true,
                    });
                }
                steps.push(Step::Handle(then));
                let last = steps.len() as u64;
                fx.play(seed, move |_| Role::once(steps.clone()));
                let task = fx.task("settled");
                fx.start();
                for _ in 1..last {
                    assert!(matches!(fx.did(), PassKind::Relayed(_)));
                }
                fx.runner
                    .fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
                let (cause, state) = match then {
                    StepEnd::Park => (EndCause::Parked, TaskState::Waiting),
                    _ => (EndCause::Finished, TaskState::Done),
                };
                assert_eq!(fx.did(), PassKind::Ended(cause));
                assert_eq!(fx.rig.task(task).0.state, state);
                let run = fx.run();
                let tried = locked(&fx.logged.answers)
                    .iter()
                    .filter(|answer| **answer == (run, last))
                    .count();
                assert_eq!(tried, 1, "the worker tried one answer to request {last}");
                let answered = fx
                    .log()
                    .iter()
                    .any(|event| matches!(event, RunEvent::Answered(n, _) if *n == last));
                assert!(!answered, "request {last} holds no answer");
                assert_eq!(fx.stops(), 1, "one stop");
            }
        }

        #[test]
        fn panic_inside_a_pass_leaves_one_stop() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "panic_inside_a_pass_leaves_one_stop");
            let page = stream.between(4, 16);
            for drops in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("panicked");
                let read = RunRequest::Read(Key::Task(task));
                let make =
                    move |_| -> Box<dyn ScriptedPeer> { Box::new(PanicsOnReply(read.clone())) };
                fx.runner.on_submit(Box::new(make));
                fx.start();
                let caught = catch_unwind(AssertUnwindSafe(|| fx.worker.pass()));
                assert!(caught.is_err(), "the peer's panic crosses the pass");
                let payload = caught.expect_err("the pass panicked");
                let text = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
                assert_eq!(
                    text,
                    Some(PLACED_PANIC),
                    "the panic that crosses the pass is the one the peer raises"
                );
                let (run, log) = (fx.run(), fx.log());
                assert_eq!(fx.stops(), 0, "the caught panic stopped nothing");
                if drops {
                    drop(fx.worker);
                } else {
                    assert_eq!(fx.did(), PassKind::Idle, "the next pass seeks");
                }
                let after = fx.runner.log(run);
                assert!(log.contains(&RunEvent::Asked(1)), "{log:?}");
                assert_eq!(after[..log.len()], log[..]);
                let tail = [RunEvent::Stopped, RunEvent::Ended(RunEnd::Stopped)];
                assert_eq!(
                    after[log.len()..],
                    tail,
                    "one stop and no further hand-over: {drops}"
                );
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![Step::Hang]));
            let task = fx.task("stop-panics");
            fx.start();
            fx.logged.panic_stop.store(true, Ordering::SeqCst);
            let run = fx.run();
            let worker = fx.worker;
            let caught = catch_unwind(AssertUnwindSafe(move || {
                let _alive = worker;
                panic!("a panic while the worker lives");
            }));
            assert!(caught.is_err(), "the outer panic is caught");
            assert_eq!(*locked(&fx.logged.stops), [run], "the drop tried one stop");
            assert_eq!(
                *locked(&fx.logged.stop_tasks),
                [task],
                "the stop of the unwind names the task of the worker's lease"
            );
            assert_eq!(fx.runner.log(run), [], "the panicking stop reached no run");
        }

        #[test]
        fn failed_clock_reading_keeps_the_run() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "failed_clock_reading_keeps_the_run");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("clock");
            fx.play(seed, move |_| reader(Key::Task(task)));
            fx.start();
            let (polls, answers) = (fx.polls(), locked(&fx.logged.answers).len());
            let (log, row) = (fx.log(), fx.rig.task(task));
            fx.clocked.fail_now.store(true, Ordering::SeqCst);
            let pass = fx.pass();
            assert_eq!((pass.renewed, pass.did), (false, PassKind::Quiet));
            assert!(
                !fx.clocked.fail_now.load(Ordering::SeqCst),
                "the failure fired"
            );
            assert_eq!(fx.polls(), polls, "no poll");
            assert_eq!(locked(&fx.logged.answers).len(), answers, "no answer");
            assert_eq!(fx.log(), log, "no stop and no hand-over");
            assert_eq!(fx.rig.task(task), row, "no renewal");
            assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
            assert!(matches!(fx.reply(1), RunReply::Record(_)));
        }

        #[test]
        fn refused_submit_ends_the_wake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "refused_submit_ends_the_wake");
            let page = stream.between(4, 16);
            for kind in [PortErrorKind::Unavailable, PortErrorKind::Refused] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("refused-submit");
                fx.play(seed, move |_| reader(Key::Task(task)));
                assert_eq!(fx.did(), PassKind::Claimed);
                fx.runner.fail_next(FailedCall::SubmitDropped, kind);
                fx.store.before_get(
                    Key::Task(task),
                    bump_row(fx.rig.worker_store(), Key::Task(task)),
                );
                let expiry = fx.expiry(task);
                let before = Arc::new(Mutex::new(None));
                let (seen, observer) = (before.clone(), fx.rig.worker_store());
                *locked(&fx.logged.on_submit) = Some(Box::new(move || {
                    *locked(&seen) = Some(snapshot(&observer));
                }));
                assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted), "{kind:?}");
                assert_eq!(fx.store.ran().before_get, 1, "the pre-submit write applied");
                let before = locked(&before).take().expect("the submit ran");
                let fault = match kind {
                    PortErrorKind::Unavailable => "wake Unavailable unavailable",
                    _ => "wake InvalidInput refused",
                };
                let after = snapshot(fx.rig.observer());
                gained(&before, &after, task, None, &[Key::Task(task)], fault);
                assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                let submits = fx.submits();
                let [(refused, named)] = submits[..] else {
                    panic!("one submit: {submits:?}");
                };
                assert_eq!(named, task);
                assert_eq!(fx.runner.runs(), [], "the refused submit started no run");
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [],
                    "a first submit that accepted nothing leaves no run to stop"
                );
                fx.listed_past_expiry(task);
                fx.start();
                assert_ne!(fx.run(), refused, "the next wake mints another id");
                turn(fx.did(), RequestKind::Read);

                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("refused-repeat");
                fx.play(seed, move |_| reader(Key::Task(task)));
                assert_eq!(fx.did(), PassKind::Claimed);
                fx.runner
                    .fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
                assert_eq!(fx.did(), PassKind::Quiet);
                fx.runner.fail_next(FailedCall::SubmitDropped, kind);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted), "{kind:?}");
                let accepted = fx.run();
                assert_eq!(fx.submits(), [(accepted, task); 2]);
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [accepted],
                    "{kind:?}: the unknown submit may have started a run, so the end stops its id"
                );
                assert_eq!(fx.stops(), 1, "{kind:?}: the accepted run is stopped once");
            }
        }

        #[test]
        fn failed_renewal_ends_a_waking_pass() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "failed_renewal_ends_a_waking_pass");
            let page = stream.between(4, 16);
            for cancelled in [true, false] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("waking");
                fx.play(seed, move |_| reader(Key::Task(task)));
                assert_eq!(fx.did(), PassKind::Claimed);
                let granted = fx.now() - START;
                let second = fx.rig.other_worker();
                let cause = if cancelled {
                    fx.at(granted + LEASE_TERM_MS / 3);
                    fx.rig.kernel.cancel_task(task).unwrap();
                    EndCause::Cancelled
                } else {
                    fx.at(fx.expiry(task) + 1 - START);
                    second.claim(task).unwrap();
                    EndCause::LeaseLost
                };
                let rows = fx.rig.task(task);
                let pass = fx.pass();
                assert_eq!((pass.renewed, pass.did), (true, PassKind::Ended(cause)));
                assert_eq!(fx.submits(), [], "the ended wake submits no run");
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [],
                    "a wake with no submit calls no stop"
                );
                assert_eq!(
                    fx.rig.task(task),
                    rows,
                    "the end leaves the task's row as it stood"
                );
                assert_eq!(fx.did(), PassKind::Idle, "the next pass seeks");
            }
        }

        #[test]
        fn renewal_refused_for_now_is_due_again() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "renewal_refused_for_now_is_due_again");
            let page = stream.between(4, 16);
            for killed in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("renewing");
                fx.play(seed, move |_| reader(Key::Task(task)));
                let granted = fx.start() - START;
                fx.at(granted + LEASE_TERM_MS / 3);
                let expiry = fx.expiry(task);
                let attempts = fx.store.commit_attempts().len();
                if killed {
                    let records = fx.store.records();
                    records.kill_after(records.commits());
                } else {
                    for _ in 0..8 {
                        fx.store
                            .before_commit(bump_row(fx.rig.worker_store(), Key::Task(task)));
                    }
                }
                let pass = fx.pass();
                assert!(pass.renewed, "the renewal was due: {killed}");
                turn(pass.did, RequestKind::Read);
                let tried = &fx.store.commit_attempts()[attempts..];
                let refusal = if killed {
                    vec![Err(CommitError::Unavailable)]
                } else {
                    vec![Err(CommitError::Conflict(Key::Task(task))); 8]
                };
                assert_eq!(tried, refusal, "renew's commits were refused");
                assert_eq!(
                    fx.expiry(task),
                    expiry,
                    "the refused renewal moved no expiry"
                );
                assert_eq!(fx.stops(), 0, "a renewal refused for now keeps the run");
                let pass = fx.pass();
                assert!(pass.renewed, "the renewal is due again: {killed}");
                turn(pass.did, RequestKind::Read);
                if !killed {
                    assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS);
                }
            }
        }

        #[test]
        fn unavailable_final_step_ends_the_run_unsettled() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "unavailable_final_step_ends_the_run_unsettled");
            let page = stream.between(4, 16);
            let far = Timestamp::from_millis(START + 10 * LONG);
            let wait = Step::Wait {
                deadline: far,
                in_step: true,
            };
            for then in [StepEnd::Park, StepEnd::Finish] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let mut steps = vec![Step::Ask(RunRequest::WakeContext)];
                if then == StepEnd::Park {
                    steps.push(wait.clone());
                }
                steps.extend([wait.clone(), Step::Handle(then)]);
                let last = steps.len() as u64;
                fx.play(seed, move |_| Role::once(steps.clone()));
                let task = fx.task("unsettled");
                fx.start();
                for _ in 2..last {
                    assert!(matches!(fx.did(), PassKind::Relayed(_)));
                }
                let store = fx.store.clone();
                let records = store.records();
                records.kill_after(records.commits());
                let before = snapshot(fx.rig.observer());
                let step = turn(fx.did(), RequestKind::CommitStep);
                assert!(records.killed(), "the kill refused the step's commit");
                assert_eq!(step.refused, Some(KernelError::Unavailable));
                assert_eq!(
                    fx.reply(last - 1),
                    RunReply::Refused(RunRefusal::OutcomeUnknown),
                    "an Unavailable continuing step is answered and the run goes on"
                );
                assert_eq!(fx.stops(), 0);
                let answers = locked(&fx.logged.answers).len();
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Unsettled), "{then:?}");
                assert!(
                    fx.log().contains(&RunEvent::Asked(last)),
                    "the final step was handed over"
                );
                assert_eq!(
                    locked(&fx.logged.answers).len(),
                    answers,
                    "an Unavailable final step takes no answer"
                );
                assert_eq!(fx.stops(), 1, "one stop");
                assert_eq!(snapshot(fx.rig.observer()), before, "no commit applied");
                assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
            }
        }

        #[test]
        fn effect_is_replied_as_a_state_when_its_outcome_was_lost_or_raced() {
            let seed = tod_seed();
            let mut stream = Stream::new(
                seed,
                "effect_is_replied_as_a_state_when_its_outcome_was_lost_or_raced",
            );
            let page = stream.between(4, 16);
            let sent = |fx: &Fixture| fx.rig.ports.destination().sends(&tracker()).len();
            let stored = |fx: &Fixture| {
                let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
                let [row] = &rows[..] else {
                    panic!("one operation: {rows:?}");
                };
                match row.record() {
                    Record::Operation(operation) => operation.clone(),
                    other => panic!("{other:?} under an operation kind"),
                }
            };

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let steps = vec![effect("send"), effect("send"), Step::Hang];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("outcome-lost");
            fx.start();
            for _ in 0..8 {
                fx.store
                    .before_commit(bump_operations(fx.rig.worker_store()));
            }
            fx.store.before_commit(|| {});
            fx.store.before_commit(|| {});
            let first = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.store.ran().before_commit, 10, "each hook ran");
            assert_eq!(
                (first.refused, first.dispatched),
                (Some(KernelError::Contended), true)
            );
            assert_eq!(
                fx.reply(1),
                RunReply::Refused(RunRefusal::OutcomeUnknown),
                "a contended outcome commit behind a delivered send is no busy reply"
            );
            let marked = stored(&fx);
            assert_eq!(marked.state, OperationState::Dispatched);
            assert_eq!(sent(&fx), 1, "the mark's send left");
            let again = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!((again.refused, again.dispatched), (None, true));
            assert_eq!(
                fx.reply(2),
                RunReply::Effect(marked.id, OperationState::Confirmed),
                "the host dispatches a stored Dispatched again and confirms it"
            );
            assert_eq!(stored(&fx).state, OperationState::Confirmed);
            assert_eq!(sent(&fx), 1, "one send");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let steps = vec![effect("send"), effect("send"), Step::Hang];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("refused-by-the-destination");
            fx.start();
            fx.destination.fail_next(PortErrorKind::Refused);
            let first = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.destination.faults_ran(), 1, "the destination refused");
            assert_eq!((first.refused, first.dispatched), (None, true));
            let failed = stored(&fx);
            assert_eq!(failed.state, OperationState::Failed);
            assert_eq!(
                fx.reply(1),
                RunReply::Effect(failed.id, OperationState::Failed),
                "a refused send is replied as the state Failed"
            );
            let again = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(
                (again.refused, again.dispatched),
                (None, false),
                "a stored Failed is replied with no dispatch"
            );
            assert_eq!(
                fx.reply(2),
                RunReply::Effect(failed.id, OperationState::Failed)
            );
            let delivers = fx.destination.calls();
            let delivers = delivers.iter().filter(|call| call.0 == "deliver").count();
            assert_eq!(delivers, 1, "one deliver call");
            assert_eq!(sent(&fx), 0, "the refused send reached no destination");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let steps = vec![effect("send"), effect("send"), Step::Hang];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("operation-unread");
            fx.start();
            *locked(&fx.clocked.fail_get) = Some((Failing::Operations, true));
            let first = turn(fx.did(), RequestKind::RequestEffect);
            *locked(&fx.clocked.fail_get) = None;
            assert_eq!(
                (first.refused, first.dispatched),
                (Some(KernelError::Unavailable), false),
                "a failed read of the stored operation goes to the map"
            );
            assert_eq!(fx.reply(1), RunReply::Refused(RunRefusal::OutcomeUnknown));
            let intended = stored(&fx);
            assert_eq!(intended.state, OperationState::Intended);
            assert_eq!(sent(&fx), 0, "an unread operation is not sent");
            let again = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!((again.refused, again.dispatched), (None, true));
            assert_eq!(
                fx.reply(2),
                RunReply::Effect(intended.id, OperationState::Confirmed)
            );
            assert_eq!(sent(&fx), 1, "one send");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![effect("send"), Step::Hang]));
            let task = fx.task("outcome-raced");
            fx.start();
            let row = fx.rig.task(task).0;
            let expiry = row.lease_expires_at.expect("a leased task");
            let lease = Lease::new(task, row.fencing_token, expiry);
            let handle = fx.rig.destination.sharing("second handle", vec![]);
            let second = kernel_of(&fx.rig, Hooked::over(fx.rig.worker_store()), handle);
            let observer = fx.rig.worker_store();
            let raced = Arc::new(Mutex::new(None));
            let seen = raced.clone();
            fx.store.before_commit(move || {
                let rows = observer.scan(RecordKind::Operation).unwrap();
                let [row] = &rows[..] else {
                    panic!("the intent stands as one operation: {rows:?}");
                };
                let Record::Operation(operation) = row.record() else {
                    panic!("{row:?} under an operation kind");
                };
                *locked(&seen) = Some(second.dispatch(&lease, operation.id));
            });
            fx.store.before_commit(|| {});
            fx.rig.ports.destination().lose_next_response();
            let effect_turn = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.store.ran().before_commit, 2, "each hook ran");
            assert_eq!(
                *locked(&raced),
                Some(Ok(OperationState::Unknown)),
                "the second handle stored Unknown between the relay's read and its dispatch"
            );
            assert_eq!((effect_turn.refused, effect_turn.dispatched), (None, true));
            let unknown = stored(&fx);
            assert_eq!(unknown.state, OperationState::Unknown);
            assert_eq!(
                fx.reply(1),
                RunReply::Effect(unknown.id, OperationState::Unknown),
                "a raced Unknown is replied as a state"
            );
            assert_eq!(sent(&fx), 1, "one send");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.play(seed, |_| Role::once(vec![effect("send"), Step::Hang]));
            let task = fx.task("cancelled-before-the-mark");
            fx.start();
            let canceller = fx.rig.other_worker();
            fx.store.before_commit(move || {
                canceller.cancel_task(task).unwrap();
            });
            fx.store.before_commit(|| {});
            let answers = locked(&fx.logged.answers).len();
            assert_eq!(fx.did(), PassKind::Ended(EndCause::Cancelled));
            assert_eq!(fx.store.ran().before_commit, 2, "each hook ran");
            assert!(
                fx.log().contains(&RunEvent::Asked(1)),
                "the effect request was handed over"
            );
            assert_eq!(
                locked(&fx.logged.answers).len(),
                answers,
                "a cancel met by dispatch ends the run with no answer"
            );
            assert_eq!(fx.stops(), 1, "one stop");
            assert_eq!(sent(&fx), 0, "a cancelled task's effect is not sent");
            assert_eq!(stored(&fx).state, OperationState::Intended);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Cancelled);
            fx.worker.take_in();
            let key = Key::Task(task);
            let reads = fx.store.reads(&key);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads, "a cancelled run adds no entry");
        }

        #[test]
        fn relay_refuses_a_wait_it_cannot_judge_as_its_own() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "relay_refuses_a_wait_it_cannot_judge_as_its_own");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let far = START + 10 * LONG;
            let other = fx.rig.leased_task("other");
            let settled = fx.rig.correlation();
            let soon = fx.now() + 1;
            let state = fx.rig.kernel.register_wait(&other, wait_on(settled, soon));
            assert_eq!(state, Ok(WaitState::Open));
            fx.at(soon - START);
            let timed_out = fx.rig.kernel.settle_wait(settled, Settlement::Timeout);
            assert_eq!(timed_out, Ok(SettleOutcome::Settled));
            assert_eq!(fx.rig.wait(settled).state, WaitState::TimedOut);
            let in_step = |id: CorrelationId, then: StepEnd| {
                let waits = vec![wait_on(id, far)];
                let step = tod_core::verbs::Step::new(vec![], waits, vec![], then);
                RunRequest::CommitStep(step)
            };
            let [unread, unread_in_step, unconfirmed] = [(); 3].map(|()| fx.rig.correlation());
            let steps = vec![
                Step::Ask(RunRequest::RegisterWait(wait_on(settled, far))),
                Step::Ask(in_step(settled, StepEnd::Park)),
                Step::Ask(RunRequest::RegisterWait(wait_on(unread, far))),
                Step::Ask(in_step(unread_in_step, StepEnd::Finish)),
                Step::Ask(RunRequest::RegisterWait(wait_on(unconfirmed, far))),
                Step::Hang,
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            let actor = fx.task("actor");
            fx.start();

            for (seq, request) in [(1, RequestKind::RegisterWait), (2, RequestKind::CommitStep)] {
                let before = snapshot(fx.rig.observer());
                assert_eq!(
                    turn(fx.did(), request).refused,
                    None,
                    "the relay calls no verb"
                );
                assert_eq!(fx.reply(seq), RunReply::Refused(RunRefusal::WrongTask));
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "another task's settled wait stands equal"
                );
            }

            for (seq, request, id) in [
                (3, RequestKind::RegisterWait, unread),
                (4, RequestKind::CommitStep, unread_in_step),
            ] {
                *locked(&fx.clocked.fail_get) = Some((Failing::Row(Key::Wait(id)), false));
                let before = snapshot(fx.rig.observer());
                let (attempts, reads) = (
                    fx.store.commit_attempts().len(),
                    fx.store.reads(&Key::Task(actor)),
                );
                assert_eq!(turn(fx.did(), request).refused, None);
                assert_eq!(
                    fx.reply(seq),
                    RunReply::Refused(RunRefusal::Busy),
                    "a failed ownership load is answered busy"
                );
                assert_eq!(
                    (
                        fx.store.commit_attempts().len(),
                        fx.store.reads(&Key::Task(actor))
                    ),
                    (attempts, reads),
                    "nothing is called behind a failed ownership load"
                );
                assert_eq!(snapshot(fx.rig.observer()), before);
                *locked(&fx.clocked.fail_get) = None;
            }

            *locked(&fx.clocked.fail_get) = Some((Failing::Row(Key::Wait(unconfirmed)), true));
            assert_eq!(turn(fx.did(), RequestKind::RegisterWait).refused, None);
            assert_eq!(
                fx.reply(5),
                RunReply::Refused(RunRefusal::OutcomeUnknown),
                "a failed load after the registration is answered outcome unknown"
            );
            *locked(&fx.clocked.fail_get) = None;
            let stored = fx.rig.wait(unconfirmed);
            assert_eq!(
                (stored.task, stored.state),
                (actor, WaitState::Open),
                "the registration stands"
            );
        }

        #[test]
        fn worker_new_mints_its_id_from_the_clock_and_one_draw() {
            let seed = tod_seed();
            let mut stream =
                Stream::new(seed, "worker_new_mints_its_id_from_the_clock_and_one_draw");
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let tasks = [fx.task("first"), fx.task("second")];
            let own = fx.rig.ports.worker();
            own.clock().set(Timestamp::from_millis(START));
            let mut ports = own.ports();
            ports.record_store = NoScan::over(fx.rig.worker_store());
            let runner = Arc::new(InMemoryRunner::default());
            let sources = vec![fx.rig.source.clone()];
            let mut second = Worker::new(ports, runner, sources, limits(200, LONG, page)).unwrap();
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(second.pass().did, PassKind::Claimed);
            let holders = tasks.map(|task| fx.rig.task(task).0.lease_holder);
            assert!(holders.iter().all(Option::is_some), "{holders:?}");
            assert_ne!(
                holders[0], holders[1],
                "two workers made at one instant hold distinct ids"
            );

            let own = fx.rig.ports.worker();
            let reading = Timestamp::from_millis(START + stream.between(1, LONG));
            own.clock().set(reading);
            let mut ports = own.ports();
            let (clock, entropy) = counted(&mut ports);
            ports.record_store = NoScan::over(fx.rig.worker_store());
            let runner = Arc::new(InMemoryRunner::default());
            let sources = vec![fx.rig.source.clone()];
            let mut third = Worker::new(ports, runner, sources, limits(200, LONG, page)).unwrap();
            assert_eq!(
                clock.reads.load(Ordering::SeqCst),
                1,
                "Worker::new reads its clock once"
            );
            let draws = locked(&entropy.draws).clone();
            assert_eq!(draws.len(), 1, "Worker::new takes one draw");
            let task = fx.task("third");
            assert_eq!(third.pass().did, PassKind::Claimed);
            assert_eq!(
                fx.rig.task(task).0.lease_holder,
                WorkerId::mint(reading, draws[0]),
                "the worker's id holds its clock's reading, away from the store's time, and its one draw"
            );

            let late = fx.rig.ports.worker();
            late.clock().set(Timestamp::from_millis(u64::MAX));
            let mut ports = late.ports();
            let (clock, entropy) = counted(&mut ports);
            let runner = Arc::new(InMemoryRunner::default());
            let made = Worker::new(ports, runner, vec![], limits(200, LONG, page));
            assert_eq!(
                made.err(),
                Some(KernelError::OutOfRange),
                "a clock outside the id range mints no worker"
            );
            assert_eq!(
                (
                    clock.reads.load(Ordering::SeqCst),
                    locked(&entropy.draws).len()
                ),
                (1, 1),
                "the refused mint read its clock once and took one draw"
            );
        }

        #[test]
        fn worker_debug_shows_its_limits_and_its_sources() {
            let mut stream =
                Stream::new(tod_seed(), "worker_debug_shows_its_limits_and_its_sources");
            let run_limits = limits(7, LONG, stream.between(1, 16));
            let fx = Fixture::new(run_limits, 0, &["second"]);
            let second = SourceId::new("second").unwrap();
            let scans: Vec<(SourceId, Option<(Key, usize)>)> =
                vec![(fx.rig.source.clone(), None), (second, None)];
            assert_eq!(
                format!("{:?}", fx.worker),
                format!("Worker {{ limits: {run_limits:?}, sources: {scans:?}, .. }}"),
                "the text holds the limits and each source with its scan"
            );
        }

        #[test]
        fn failed_waking_read_ends_the_wake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "failed_waking_read_ends_the_wake");
            let page = stream.between(4, 16);
            for reconciling in [true, false] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("unread");
                fx.play(seed, move |_| reader(Key::Task(task)));
                assert_eq!(fx.did(), PassKind::Claimed);
                let entry = if reconciling {
                    IndexEntry::OperationTask(task)
                } else {
                    IndexEntry::WaitTask(task)
                };
                fx.store
                    .fail_read_of(entry.clone(), PortErrorKind::Unavailable);
                let (before, expiry) = (snapshot(fx.rig.observer()), fx.expiry(task));
                assert_eq!(
                    fx.did(),
                    PassKind::Ended(EndCause::NotStarted),
                    "{reconciling}"
                );
                assert_eq!(
                    fx.store.faults_at(),
                    [(entry, PortErrorKind::Unavailable)],
                    "the fault fired"
                );
                assert_eq!(fx.submits(), [], "the ended wake submits no run");
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [],
                    "a wake with no submit calls no stop"
                );
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "the end writes nothing"
                );
                assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                fx.listed_past_expiry(task);
                fx.start();
                turn(fx.did(), RequestKind::Read);
            }
        }

        #[test]
        fn another_tasks_run_is_refused_after_an_unknown_submit() {
            let seed = tod_seed();
            let label = "another_tasks_run_is_refused_after_an_unknown_submit";
            let page = Stream::new(seed, label).between(4, 16);
            let asker = |_| Role::looping(vec![Step::Ask(RunRequest::WakeContext)]);
            let mut first = Fixture::new(limits(200, LONG, page), 0, &[]);
            let owner = first.task("shared");
            first.play(seed, asker);
            first.start();
            turn(first.did(), RequestKind::WakeContext);
            let run = first.run();

            let runner = first.runner.clone();
            let mut second = Fixture::over(runner, limits(200, LONG, page), 0, &[]);
            let later = Timestamp::from_millis(START + 1);
            second.rig.ports.clock().set(later);
            let other = second.task("shared");
            assert_ne!(other, owner, "a task bound 1 ms later has another id");
            assert_eq!(second.did(), PassKind::Claimed);
            let before = first.runner.log(run);
            let unknown = PortErrorKind::OutcomeUnknown;
            second.runner.fail_next(FailedCall::SubmitDropped, unknown);
            assert_eq!(
                second.did(),
                PassKind::Quiet,
                "the submit's outcome is unknown"
            );
            let (commits, rows) = (second.counted(), snapshot(second.rig.observer()));
            assert_eq!(
                second.did(),
                PassKind::Ended(EndCause::NotStarted),
                "the runner refuses the repeat under the first task's run id"
            );
            let after = snapshot(second.rig.observer());
            let fault = "wake InvalidInput refused";
            gained(&rows, &after, other, None, &[Key::Task(other)], fault);
            assert_eq!(
                *locked(&second.logged.submit_errors),
                [PortErrorKind::OutcomeUnknown, PortErrorKind::Refused],
                "the runner drops the first submit and refuses the retry"
            );
            assert_eq!(
                *locked(&second.logged.stop_errors),
                [PortErrorKind::Refused],
                "the runner refuses the second task's stop"
            );
            assert_eq!(
                commits.load(Ordering::SeqCst),
                1,
                "the refused repeat writes its wake's entry alone to the second worker's store"
            );
            assert_eq!(
                second.submits(),
                [(run, other); 2],
                "the second worker mints the first's run id, and each submit names its own task"
            );
            assert_eq!(
                second.polls(),
                0,
                "the second worker enters no running phase"
            );
            assert_eq!(
                *locked(&second.logged.stops),
                [run],
                "the end of the wake stops the id once"
            );
            assert_eq!(
                first.runner.log(run),
                before,
                "the runner refused the stop, and nothing changed under the id"
            );
            turn(first.did(), RequestKind::WakeContext);
            let answered = first
                .runner
                .log(run)
                .into_iter()
                .find_map(|event| match event {
                    RunEvent::Answered(2, reply) => Some(reply),
                    _ => None,
                });
            let Some(RunReply::WakeContext(context)) = answered else {
                panic!("request 2 of the first task's run is answered with the wake context");
            };
            assert_eq!(
                context.task.id, owner,
                "request 2 is answered with the first task's wake context"
            );
        }

        #[test]
        fn duplicate_first_submit_ends_the_wake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "duplicate_first_submit_ends_the_wake");
            let page = stream.between(4, 16);
            let asker = |_| Role::looping(vec![Step::Ask(RunRequest::WakeContext)]);
            // A fixture of the same seed that makes the same calls mints the same run id.
            let minted = {
                let mut twin = Fixture::new(limits(200, LONG, page), 0, &[]);
                twin.task("collide");
                twin.play(seed, asker);
                twin.start();
                twin.run()
            };
            let answers = [
                None,
                Some(PortErrorKind::Unavailable),
                Some(PortErrorKind::Refused),
            ];
            let legs = [true, false]
                .into_iter()
                .flat_map(|dropped| answers.map(|failed| (dropped, failed)));
            for (dropped, failed) in legs {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("collide");
                fx.play(seed, asker);
                assert_eq!(fx.runner.submit(minted, task), Ok(Submitted::New));
                assert_eq!(fx.did(), PassKind::Claimed);
                if let Some(kind) = failed {
                    fx.runner.fail_next(FailedCall::SubmitDropped, kind);
                }
                let expiry = fx.expiry(task);
                let before = Arc::new(Mutex::new(None));
                let (seen, observer) = (before.clone(), fx.rig.worker_store());
                *locked(&fx.logged.on_submit) = Some(Box::new(move || {
                    *locked(&seen) = Some(snapshot(&observer));
                }));
                assert_eq!(
                    fx.did(),
                    PassKind::Ended(EndCause::NotStarted),
                    "a first submit answered Duplicate, or failed {failed:?}, starts no run"
                );
                assert_eq!(
                    fx.submits(),
                    [(minted, task)],
                    "the wake submits the seeded id once"
                );
                assert_eq!(
                    *locked(&fx.logged.submitted),
                    [failed.map_or(Ok(Submitted::Duplicate), Err)],
                    "the seeded run answers the wake's submit Duplicate, or the armed failure answers it"
                );
                let before = locked(&before).take().expect("the submit ran");
                let fault = match failed {
                    None => "wake Conflict conflict",
                    Some(PortErrorKind::Unavailable) => "wake Unavailable unavailable",
                    Some(_) => "wake InvalidInput refused",
                };
                let after = snapshot(fx.rig.observer());
                gained(&before, &after, task, None, &[Key::Task(task)], fault);
                assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                let polls = if dropped {
                    drop(fx.worker);
                    0
                } else {
                    fx.listed_past_expiry(task);
                    fx.start();
                    assert_ne!(fx.run(), minted, "the next wake mints another id");
                    turn(fx.did(), RequestKind::WakeContext);
                    1
                };
                assert_eq!(fx.runner.runs()[0], minted);
                assert_eq!(
                    fx.runner.log(minted),
                    [],
                    "the seeded run takes no poll, no answer and no stop: {dropped} {failed:?}"
                );
                assert_eq!(
                    fx.logged.polls.load(Ordering::SeqCst),
                    polls,
                    "each poll names the worker's own run"
                );
                assert_eq!(
                    *locked(&fx.logged.stops),
                    [],
                    "the worker stops no run: {dropped} {failed:?}"
                );
            }
        }

        #[test]
        fn step_past_the_transaction_bound_stores_no_payload() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "step_past_the_transaction_bound_stores_no_payload");
            let page = stream.between(4, 16);
            // A continuing step commits its fence, one operation for each new effect, each event it marks and its
            // task. A leg holds its count of new effects, whether it marks the task's goal event, and whether it
            // rewords an effect that was sent, which adds no entry.
            let legs = [
                (TRANSACTION_BOUND - 2, false, false),
                (TRANSACTION_BOUND - 1, false, false),
                (TRANSACTION_BOUND - 3, true, false),
                (TRANSACTION_BOUND - 2, true, false),
                (TRANSACTION_BOUND - 2, false, true),
            ];
            for (count, marks, rewords) in legs {
                let leg = format!("{count} new effects, marks: {marks}, rewords: {rewords}");
                let fits = count + usize::from(marks) + 2 <= TRANSACTION_BOUND;
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("many-effects");
                let store = fx.rig.observer();
                let entry = IndexEntry::PendingEventTask(task);
                let bound = store.records_with(&entry, None, PageLimit::MAX).unwrap();
                let [Key::Event(goal)] = bound
                    .iter()
                    .map(|row| row.record().key())
                    .collect::<Vec<_>>()[..]
                else {
                    panic!("the task holds its goal event: {bound:?}");
                };
                let payloads: Vec<Vec<u8>> = (1..=count)
                    .map(|place| script::payload(seed, place))
                    .collect();
                let effects = payloads.iter().enumerate().map(|(place, payload)| {
                    let kind = EffectKind::new(&format!("send-{place}")).unwrap();
                    EffectRequest::new(kind, tracker(), payload.clone())
                });
                let mut effects: Vec<EffectRequest> = effects.collect();
                let later = b"a later wording of a sent effect".to_vec();
                let mut steps = vec![];
                if rewords {
                    steps.push(effect("sent"));
                    let kind = EffectKind::new("sent").unwrap();
                    effects.push(EffectRequest::new(kind, tracker(), later.clone()));
                }
                let handled = if marks { vec![goal] } else { vec![] };
                let step = tod_core::verbs::Step::new(handled, vec![], effects, StepEnd::Continue);
                steps.extend([Step::Ask(RunRequest::CommitStep(step)), Step::Hang]);
                fx.play(seed, move |_| Role::once(steps.clone()));
                fx.start();
                if rewords {
                    assert!(turn(fx.did(), RequestKind::RequestEffect).dispatched);
                    let sent =
                        matches!(fx.reply(1), RunReply::Effect(_, OperationState::Confirmed));
                    assert!(sent, "{leg}");
                }
                let seq = 1 + u64::from(rewords);
                let before = snapshot(fx.rig.observer());
                let puts = locked(&fx.blobs.puts).len();
                let relayed = turn(fx.did(), RequestKind::CommitStep);
                let puts = locked(&fx.blobs.puts).len() - puts;
                let blobs = fx.rig.ports.ports().blob_store;
                let compartment = CompartmentId::of(fx.rig.scope);
                let holds = |payload: &Vec<u8>| {
                    let held = blobs.get(compartment, &ContentHash::of(payload));
                    held.unwrap().is_some()
                };
                let stored = payloads.iter().filter(|payload| holds(payload)).count();
                assert!(!holds(&later), "{leg}: the dropped wording stays unstored");
                if fits {
                    assert_eq!(relayed.refused, None, "{leg}");
                    assert_eq!(fx.reply(seq), RunReply::Stepped, "{leg}");
                    assert_eq!((puts, stored), (count, count), "{leg}");
                    let entry = IndexEntry::OperationTask(task);
                    let store = fx.rig.observer();
                    let operations = store.records_with(&entry, None, PageLimit::MAX);
                    let operations = operations.unwrap().len();
                    assert_eq!(operations, count + usize::from(rewords), "{leg}");
                    let marked = fx.rig.event_status(goal) == EventStatus::Handled;
                    assert_eq!(marked, marks, "{leg}");
                } else {
                    assert_eq!(relayed.refused, Some(KernelError::TooLarge), "{leg}");
                    let invalid = RunReply::Refused(RunRefusal::Invalid);
                    assert_eq!(fx.reply(seq), invalid, "{leg}");
                    assert_eq!(
                        snapshot(fx.rig.observer()),
                        before,
                        "{leg}: the refused step writes no record"
                    );
                    assert_eq!(puts, 0, "{leg}: the refused step puts no payload");
                    assert_eq!(
                        stored, 0,
                        "{leg}: the blob store holds no payload of the step"
                    );
                }
            }
        }

        #[test]
        fn step_refuses_a_completion_beside_another_tasks_wait() {
            let seed = tod_seed();
            let mut stream =
                Stream::new(seed, "step_refuses_a_completion_beside_another_tasks_wait");
            let page = stream.between(4, 16);
            let far = START + 10 * LONG;
            let finishing = || {
                Role::once(vec![
                    Step::Ask(RunRequest::WakeContext),
                    Step::Handle(StepEnd::Finish),
                    Step::Hang,
                ])
            };
            for settled in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("actor");
                let owner = fx.rig.leased_task("owner");
                let foreign = fx.rig.correlation();
                let registered = fx.rig.kernel.register_wait(&owner, wait_on(foreign, far));
                assert_eq!(registered, Ok(WaitState::Open));
                let completion = arrival("theirs")
                    .with_task(task)
                    .with_correlation_id(foreign);
                let event = fx.rig.take_in(completion);
                if settled {
                    fx.rig.kernel.cancel_task(owner.task).unwrap();
                    assert_eq!(fx.rig.wait(foreign).state, WaitState::Cancelled);
                }
                fx.play(seed, move |_| finishing());
                fx.start();
                turn(fx.did(), RequestKind::WakeContext);
                let RunReply::WakeContext(context) = fx.reply(1) else {
                    panic!("request 1 is answered with the wake context");
                };
                assert!(
                    context.pending_events.contains(&event),
                    "the step lists the completion: {settled}"
                );
                let before = snapshot(fx.rig.observer());
                let step = turn(fx.did(), RequestKind::CommitStep);
                assert_eq!(
                    step.refused,
                    Some(KernelError::WrongTask),
                    "settled: {settled}"
                );
                assert_eq!(fx.reply(2), RunReply::Refused(RunRefusal::WrongTask));
                assert_eq!(
                    snapshot(fx.rig.observer()),
                    before,
                    "the refused step writes nothing: {settled}"
                );
                assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
                assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
                assert_eq!(fx.stops(), 0, "the refused step keeps the run");
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("actor");
            let deadline = Timestamp::from_millis(START + 1);
            let own = script::wait_at(seed, 0, deadline).correlation_id;
            let steps = vec![
                Step::Wait {
                    deadline,
                    in_step: false,
                },
                Step::Ask(RunRequest::WakeContext),
                Step::Handle(StepEnd::Finish),
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.start();
            turn(fx.did(), RequestKind::RegisterWait);
            assert_eq!(fx.reply(1), RunReply::Wait(WaitState::Open));
            let completion = arrival("ours").with_task(task).with_correlation_id(own);
            let event = fx.rig.take_in(completion);
            fx.at(1);
            let timed_out = fx.rig.kernel.settle_wait(own, Settlement::Timeout);
            assert_eq!(timed_out, Ok(SettleOutcome::Settled));
            assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
            turn(fx.did(), RequestKind::WakeContext);
            assert_eq!(
                fx.did(),
                PassKind::Ended(EndCause::Finished),
                "a completion beside a settled wait of the lease's task is marked"
            );
            assert_eq!(fx.reply(3), RunReply::Stepped);
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Done);
        }

        #[test]
        fn relay_refuses_a_stored_operation_of_another_compartment() {
            relay_refuses_a_row_apart(
                "relay_refuses_a_stored_operation_of_another_compartment",
                false,
            );
        }

        #[test]
        fn relay_refuses_an_operation_of_its_task_in_another_compartment() {
            relay_refuses_a_row_apart(
                "relay_refuses_an_operation_of_its_task_in_another_compartment",
                true,
            );
        }

        fn relay_refuses_a_row_apart(name: &str, keeps_owner: bool) {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, name);
            let page = stream.between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("apart");
            let kind = EffectKind::new("send").unwrap();
            let named = EffectRequest::new(kind.clone(), tracker(), b"step".to_vec());
            let step = tod_core::verbs::Step::new(vec![], vec![], vec![named], StepEnd::Continue);
            let steps = vec![
                effect("send"),
                Step::Ask(RunRequest::CommitStep(step)),
                Step::Hang,
            ];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.start();
            let puts = locked(&fx.blobs.puts).len();
            let at = fx.rig.at();
            let leased = fx.rig.task(task).0;
            let home = leased.compartment;
            let id = OperationId::derive(home, task, leased.serves, &kind, &tracker());
            let hash = ContentHash::of(b"held");
            let mut own = Operation::new(id, task, hash, tracker(), leased.scope, home, at);
            own.state = OperationState::Confirmed;
            own.receipt = Some(Receipt::new("held").unwrap());
            fx.rig.put(Record::Operation(own.clone()));
            let scope = ScopeId::mint(at, fx.rig.draw()).unwrap();
            let elsewhere = CompartmentId::of(scope);
            fx.rig
                .put(Record::Scope(fx.rig.scope_record(scope, None, &[scope])));
            let stranger = TaskId::mint(at, fx.rig.draw()).unwrap();
            let apart = Task::new(stranger, Serves::Goal, scope, elsewhere, at);
            fx.rig.put(Record::Task(apart));
            let mut foreign = own;
            foreign.compartment = elsewhere;
            if !keeps_owner {
                (foreign.task, foreign.scope) = (stranger, scope);
            }
            assert_ne!(foreign.compartment, home);
            assert_eq!(
                (foreign.task == task, foreign.scope == leased.scope),
                (keeps_owner, keeps_owner),
                "the peer's row names the lease's task and its scope"
            );
            // `request_effect` reads the row in the task's compartment, and the relay reads the peer's row.
            let peer = peer_put(&fx.rig, Record::Operation(foreign.clone()));
            fx.store.after_get(Key::Operation(id), peer);
            let attempts = fx.store.commit_attempts().len();
            let relayed = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(fx.store.ran().after_get, 1, "the peer's put ran");
            assert_eq!(
                (relayed.refused, relayed.dispatched),
                (Some(KernelError::WrongTask), false)
            );
            assert_eq!(fx.reply(1), RunReply::Refused(RunRefusal::WrongTask));
            assert_eq!(
                fx.store.reads(&Key::Operation(id)),
                2,
                "the intent reads the operation once and the relay once"
            );
            assert_eq!(fx.rig.operation(id), foreign);
            let before = snapshot(fx.rig.observer());
            let stepped = turn(fx.did(), RequestKind::CommitStep);
            assert_eq!(stepped.refused, Some(KernelError::WrongTask));
            assert_eq!(fx.reply(2), RunReply::Refused(RunRefusal::WrongTask));
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the refused step writes nothing"
            );
            assert_eq!(
                fx.store.commit_attempts().len(),
                attempts,
                "neither request tries a commit"
            );
            assert_eq!(
                locked(&fx.blobs.puts).len(),
                puts,
                "neither request puts a payload"
            );
            assert_eq!(fx.destination.calls(), vec![], "no lookup and no send");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
            assert_eq!(fx.stops(), 0, "both refusals keep the run");
        }

        #[test]
        fn unchanged_effect_asked_again_at_the_stores_bound_is_sent() {
            let seed = tod_seed();
            let name = "unchanged_effect_asked_again_at_the_stores_bound_is_sent";
            let page = Stream::new(seed, name).between(4, 16);
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            fx.clocked.cap.store(4, Ordering::SeqCst);
            let kind = EffectKind::new("send").unwrap();
            let ask = |bytes: &[u8]| {
                let effect = EffectRequest::new(kind.clone(), tracker(), bytes.to_vec());
                Step::Ask(RunRequest::RequestEffect(effect))
            };
            let steps = vec![ask(b"send"), ask(b"sent"), ask(b"send"), Step::Hang];
            fx.play(seed, move |_| Role::once(steps.clone()));
            fx.task("lost-intent-reply");
            fx.start();
            let sends = |fx: &Fixture| fx.rig.ports.destination().sends(&tracker());

            fx.store.lose_commit_reply_after(0);
            let first = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(
                (first.refused, first.dispatched),
                (Some(KernelError::Unavailable), false)
            );
            assert_eq!(fx.reply(1), RunReply::Refused(RunRefusal::OutcomeUnknown));
            let tried = fx.store.commit_attempts();
            assert_eq!(
                tried.last(),
                Some(&Err(CommitError::Unavailable)),
                "the intent's commit lost its reply"
            );
            let rows = fx.rig.observer().scan(RecordKind::Operation).unwrap();
            let [row] = &rows[..] else {
                panic!("the intent's commit applied one operation: {rows:?}");
            };
            let Record::Operation(intent) = row.record().clone() else {
                panic!("{row:?} under an operation kind");
            };
            assert_eq!(
                (row.version(), intent.state, intent.payload_hash),
                (1, OperationState::Intended, ContentHash::of(b"send")),
                "the intent stands three versions below the bound of 4"
            );
            assert_eq!(sends(&fx), vec![], "the lost reply sends nothing");

            let before = snapshot(fx.rig.observer());
            let (puts, attempts) = (locked(&fx.blobs.puts).len(), tried.len());
            let changed = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(
                (changed.refused, changed.dispatched),
                (Some(KernelError::OutOfRange), false),
                "one changed byte is a replacement, which needs four versions"
            );
            assert_eq!(fx.reply(2), RunReply::Refused(RunRefusal::Invalid));
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the refused replacement writes nothing"
            );
            assert_eq!(
                (
                    locked(&fx.blobs.puts).len(),
                    fx.store.commit_attempts().len()
                ),
                (puts, attempts),
                "the refused replacement puts no payload and tries no commit"
            );
            assert_eq!(fx.destination.calls(), vec![], "no lookup and no send");

            fx.rig.ports.destination().lose_next_response();
            let again = turn(fx.did(), RequestKind::RequestEffect);
            assert_eq!(
                (again.refused, again.dispatched),
                (None, true),
                "the same bytes reach dispatch"
            );
            assert_eq!(
                fx.reply(3),
                RunReply::Effect(intent.id, OperationState::Unknown),
                "the reply names the stored operation"
            );
            assert_eq!(
                locked(&fx.blobs.puts).len(),
                puts,
                "the same bytes put no payload"
            );
            assert_eq!(
                fx.store.commit_attempts()[attempts..],
                [Ok(()), Ok(())],
                "the mark and the outcome commit, and no intent"
            );
            let sent = ("deliver", intent.id, b"send".to_vec());
            assert_eq!(fx.destination.calls(), vec![sent], "one send");
            assert_eq!(sends(&fx), vec![intent.id], "one send");
            let key = Key::Operation(intent.id);
            assert_eq!(fx.rig.row(&key).version(), 3);

            let handle = fx.rig.destination.sharing("settling", vec![]);
            let settling = kernel_of(&fx.rig, fx.clocked.clone(), handle);
            let writes = fx.rig.ports.destination().writes(&tracker());
            let receipt = writes[0].receipt().clone();
            assert_eq!(
                settling.record_receipt(intent.id, receipt.clone()),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(
                fx.rig.row(&key).version(),
                4,
                "the receipt takes the last version"
            );
            assert_eq!(fx.rig.operation(intent.id).receipt, Some(receipt));
        }

        #[test]
        fn settlement_inside_a_waking_read_starts_the_run() {
            let seed = tod_seed();
            let name = "settlement_inside_a_waking_read_starts_the_run";
            let page = Stream::new(seed, name).between(4, 16);
            fn counted_pass(fx: &mut Fixture) -> (PassKind, [usize; 4]) {
                let calls = |fx: &Fixture| {
                    let (gets, pages) = (fx.store.gets().len(), fx.store.page_reads().len());
                    let puts = locked(&fx.blobs.puts).len();
                    [gets, pages, fx.store.commit_attempts().len(), puts]
                };
                let before = calls(fx);
                let did = fx.did();
                let after = calls(fx);
                (did, std::array::from_fn(|n| after[n] - before[n]))
            }
            // Each twin provides baseline call counts for a pass with a fixed wait state.
            for (task_read, twin_settled, repeat_gets) in [(1, true, 3), (4, false, 5)] {
                let (mut twin, _, wait) = claimed_with_a_due_wait(seed, page);
                if twin_settled {
                    let timed_out = twin.rig.kernel.settle_wait(wait, Settlement::Timeout);
                    assert_eq!(timed_out, Ok(SettleOutcome::Settled));
                }
                let (did, [gets, pages, commits, puts]) = counted_pass(&mut twin);
                assert_eq!(
                    did,
                    PassKind::Started,
                    "the twin's pass, with no settlement inside it"
                );

                let (mut fx, task, wait) = claimed_with_a_due_wait(seed, page);
                let key = Key::Task(task);
                for _ in 1..task_read {
                    fx.store.after_get(key.clone(), || {});
                }
                let settling = fx.rig.other_worker();
                fx.store.after_get(key.clone(), move || {
                    let timed_out = settling.settle_wait(wait, Settlement::Timeout);
                    assert_eq!(timed_out, Ok(SettleOutcome::Settled));
                });
                let (claimed, _) = fx.rig.task(task);
                let (did, made) = counted_pass(&mut fx);
                assert_eq!(did, PassKind::Started, "behind read {task_read}");
                assert_eq!(fx.store.ran().after_get, task_read, "the hook ran");
                let (row, _) = fx.rig.task(task);
                assert_eq!((row.state, row.woken), (TaskState::Running, true));
                assert_eq!(
                    (row.fencing_token, row.lease_expires_at),
                    (claimed.fencing_token, claimed.lease_expires_at),
                    "the task stays under the claim's token and expiry"
                );
                assert_eq!(fx.rig.wait(wait).state, WaitState::TimedOut);
                assert_eq!(fx.submits().len(), 1, "one run is submitted");
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(
                    made,
                    [gets + repeat_gets, pages + 3, commits, puts],
                    "the twin's port calls and those of one repeat behind read {task_read}"
                );
                assert_eq!(
                    next_draw(&fx),
                    next_draw(&twin),
                    "the pass drew its two ids as its twin did, and none for the repeat"
                );
            }
        }

        #[test]
        fn waking_read_contended_eight_times_ends_the_wake() {
            let seed = tod_seed();
            let name = "waking_read_contended_eight_times_ends_the_wake";
            let page = Stream::new(seed, name).between(4, 16);
            for (call, reads_ahead, reads_a_call, hooks, ids) in
                [("wake_context", 0, 2, 16, 0), ("begin_run", 2, 3, 26, 2)]
            {
                let claimed = || {
                    let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                    let task = fx.task("contended");
                    fx.play(seed, move |_| reader(Key::Task(task)));
                    assert_eq!(fx.did(), PassKind::Claimed);
                    (fx, task)
                };
                let ((mut fx, task), (twin, _)) = (claimed(), claimed());
                let key = Key::Task(task);
                for _ in 0..reads_ahead {
                    fx.store.after_get(key.clone(), || {});
                }
                for _ in 0..8 {
                    for _ in 2..reads_a_call {
                        fx.store.after_get(key.clone(), || {});
                    }
                    let bump = bump_row(fx.rig.worker_store(), key.clone());
                    fx.store.after_get(key.clone(), bump);
                    fx.store.after_get(key.clone(), || {});
                }
                let (row, reads) = (fx.rig.row(&key), fx.store.reads(&key));
                let (attempts, expiry) = (fx.store.commit_attempts().len(), fx.expiry(task));
                let puts = locked(&fx.blobs.puts).len();
                assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted), "{call}");
                assert_eq!(
                    (fx.store.ran().after_get, fx.store.reads(&key) - reads),
                    (hooks, hooks),
                    "each of eight calls of {call} reads the task's row {reads_a_call} times behind \
                     {reads_ahead} earlier reads, and a hook runs behind each read"
                );
                let after = fx.rig.row(&key);
                assert_eq!(after.record(), row.record(), "the task's row is equal");
                assert_eq!(after.version(), row.version() + 8, "eight puts moved it");
                assert_eq!(
                    fx.store.commit_attempts().len(),
                    attempts,
                    "the worker's store saw no commit attempt"
                );
                assert_eq!(locked(&fx.blobs.puts).len(), puts, "no blob is put");
                assert_eq!(fx.submits(), [], "the ended wake submits no run");
                assert_eq!(*locked(&fx.logged.stops), [], "no stop is called");
                assert_eq!(fx.expiry(task), expiry, "the end keeps the expiry");
                for _ in 0..ids {
                    next_draw(&twin);
                }
                assert_eq!(
                    next_draw(&fx),
                    next_draw(&twin),
                    "the ended wake drew {ids} ids behind its claim: the two mints stand between the \
                     calls of wake_context and begin_run, outside both repeats"
                );
                fx.listed_past_expiry(task);
                fx.start();
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("unread");
            fx.play(seed, move |_| reader(Key::Task(task)));
            assert_eq!(fx.did(), PassKind::Claimed);
            let key = Key::Task(task);
            fx.store.after_get(key.clone(), || {});
            let (store, lease_read) = (fx.store.clone(), key.clone());
            fx.store.after_get(key.clone(), move || {
                store.fail_get_of(lease_read, PortErrorKind::Unavailable);
            });
            let (before, reads) = (snapshot(fx.rig.observer()), fx.store.reads(&key));
            assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted));
            assert_eq!(
                (fx.store.ran().read_faults, fx.store.reads(&key) - reads),
                (1, 3),
                "begin_run's failed lease read, its first read of the task's row, ends the wake at that call"
            );
            assert_eq!(fx.submits(), [], "the ended wake submits no run");
            assert_eq!(
                snapshot(fx.rig.observer()),
                before,
                "the end writes nothing"
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            let task = fx.task("held");
            let killed = Hooked::over(fx.rig.worker_store());
            let handle = fx.rig.destination.sharing("earlier", vec![]);
            let earlier = kernel_of(&fx.rig, killed.clone(), handle);
            let lease = earlier.claim(task).unwrap();
            let kind = EffectKind::new("held").unwrap();
            let request = EffectRequest::new(kind, tracker(), b"held".to_vec());
            let held = earlier.request_effect(&lease, request).unwrap();
            let records = killed.records();
            records.kill_after(records.commits() + 1);
            assert_eq!(
                earlier.dispatch(&lease, held),
                Err(KernelError::Unavailable)
            );
            fx.play(seed, move |_| reader(Key::Task(task)));
            fx.at(lease.expires_at.as_millis() + 1 - START);
            assert_eq!(fx.did(), PassKind::Claimed);
            for _ in 0..8 {
                fx.store
                    .before_commit(bump_operations(fx.rig.worker_store()));
            }
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted));
            assert_eq!(
                (
                    fx.store.ran().before_commit,
                    fx.store.commit_attempts().len() - attempts
                ),
                (8, 8),
                "reconcile_task's outcome commit conflicts eight times, and the pass calls it once"
            );
            assert_eq!(fx.rig.operation(held).state, OperationState::Dispatched);
            assert_eq!(fx.submits(), [], "the ended wake submits no run");
        }

        /// The store's clock moves by `step` ms ahead of the pass.
        fn stepped(fx: &mut Fixture, step: u64) -> PassKind {
            fx.at(fx.now() - START + step);
            fx.did()
        }

        /// Each task registers `waits` waits and parks on its first run; its later runs finish. Each first run
        /// uses a distinct peer seed.
        fn parks_first(fx: &Fixture, seed: u64, waits: usize) {
            let far = Timestamp::from_millis(START + 10 * LONG);
            let first = Mutex::new(Vec::new());
            fx.runner.on_submit(Box::new(move |task| {
                let mut first = locked(&first);
                if first.contains(&task) {
                    return script::peer(finisher(), seed);
                }
                first.push(task);
                let mut steps = vec![Step::Ask(RunRequest::WakeContext)];
                for _ in 0..waits {
                    steps.push(Step::Wait {
                        deadline: far,
                        in_step: false,
                    });
                }
                steps.push(Step::Handle(StepEnd::Park));
                script::peer(Role::once(steps), seed.wrapping_add(first.len() as u64))
            }));
        }

        /// `to_park` leaves the first run ready to park on the next pass.
        fn to_park(fx: &mut Fixture, step: u64, waits: usize) -> (TaskId, Vec<CorrelationId>) {
            assert_eq!(stepped(fx, step), PassKind::Claimed);
            assert_eq!(stepped(fx, step), PassKind::Started);
            let task = fx.submits().last().expect("the run's submit").1;
            assert_eq!(
                turn(stepped(fx, step), RequestKind::WakeContext).refused,
                None
            );
            for _ in 0..waits {
                assert_eq!(
                    turn(stepped(fx, step), RequestKind::RegisterWait).refused,
                    None
                );
            }
            let rows = fx
                .rig
                .observer()
                .open_waits_of_task(task, None, PageLimit::MAX);
            let open = rows
                .unwrap()
                .into_iter()
                .map(|row| match row.into_record() {
                    Record::Wait(wait) => wait.correlation_id,
                    other => panic!("{other:?} among a task's open waits"),
                });
            (task, open.collect())
        }

        /// `finish` expects the worker to have claimed the task for a later run.
        fn finish(fx: &mut Fixture, step: u64) {
            assert_eq!(stepped(fx, step), PassKind::Started);
            assert_eq!(
                turn(stepped(fx, step), RequestKind::WakeContext).refused,
                None
            );
            assert_eq!(stepped(fx, step), PassKind::Ended(EndCause::Finished));
        }

        /// A completion of `wait` arrives at the rig's source for the next take-in.
        fn arrive(fx: &Fixture, key: &str, wait: CorrelationId) {
            let done = arrival(key).with_correlation_id(wait);
            fx.rig.ports.intake().push(&fx.rig.source, done);
        }

        fn parked(seed: u64, page: u64, step: u64) -> (Fixture, TaskId, CorrelationId) {
            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            let task = fx.task("parked");
            let (claimed, waits) = to_park(&mut fx, step, 1);
            assert_eq!(claimed, task);
            assert_eq!(stepped(&mut fx, step), PassKind::Ended(EndCause::Parked));
            assert_eq!(fx.rig.task(task).0.state, TaskState::Waiting);
            (fx, task, waits[0])
        }

        /// The rig's kernel settles `wait` directly between worker passes.
        fn settle(fx: &Fixture, key: &str, wait: CorrelationId) {
            let event = fx.rig.take_in(arrival(key).with_correlation_id(wait));
            let kernel = &fx.rig.kernel;
            let settled = kernel.settle_wait(wait, Settlement::Completion(event));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        }

        /// The next get of `task` queues eight writes of its row, one before each of the next eight commits.
        fn contend(fx: &Fixture, task: TaskId) {
            let store = fx.store.clone();
            let handles: Vec<_> = (0..8).map(|_| fx.rig.worker_store()).collect();
            fx.store.before_get(Key::Task(task), move || {
                for handle in handles {
                    store.before_commit(bump_row(handle, Key::Task(task)));
                }
            });
        }

        /// `park_each` returns each parked task and its wait in claim order.
        fn park_each(fx: &mut Fixture, step: u64, count: u64) -> Vec<(TaskId, CorrelationId)> {
            let mut parks = Vec::new();
            for _ in 0..count {
                let (task, waits) = to_park(fx, step, 1);
                assert_eq!(stepped(fx, step), PassKind::Ended(EndCause::Parked));
                parks.push((task, waits[0]));
            }
            parks
        }

        /// The next `ClaimableFrom` read takes the row of `task`.
        fn arm_page(fx: &Fixture, task: TaskId) {
            *locked(&fx.clocked.show_claimable) = Some((0, fx.rig.row(&Key::Task(task))));
        }

        /// The first `paged` call after `arm_page` returns `true` if a `ClaimableFrom` read took the row;
        /// otherwise it clears the row and returns `false`.
        fn paged(fx: &Fixture) -> bool {
            locked(&fx.clocked.show_claimable).take().is_none()
        }

        fn pages(fx: &Fixture) -> usize {
            let reads = fx.store.due_read_indexes();
            let claimable = |index: &&DueIndex| **index == DueIndex::ClaimableFrom;
            reads.iter().filter(claimable).count()
        }

        #[test]
        fn worker_claims_a_task_it_parked_in_the_pass_that_settles_its_wait() {
            let seed = tod_seed();
            let name = "worker_claims_a_task_it_parked_in_the_pass_that_settles_its_wait";
            let mut stream = Stream::new(seed, name);
            let page = stream.between(2, 16);
            let step = stream.between(50, 500);
            let quiet = stream.between(1, 8);

            let (mut fx, task, wait) = parked(seed, page, step);
            let (key, kept) = (Key::Task(task), fx.rig.task(task).0);
            let expiry = fx.expiry(task);
            for n in 0..quiet {
                assert_eq!(stepped(&mut fx, step), PassKind::Idle, "quiet pass {n}");
            }
            assert_eq!(fx.rig.task(task).0, kept, "the open wait keeps the task");
            arrive(&fx, "done", wait);
            arm_page(&fx, task);
            let bound = LEASE_TERM_MS / step + 2;
            let count = (1..=bound).find(|_| stepped(&mut fx, step) == PassKind::Claimed);
            assert_eq!(count, Some(1), "passes from the arrival to the claim");
            assert!(!paged(&fx), "the claim reads no page");
            let claimed = fx.rig.task(task).0;
            assert_eq!(claimed.state, TaskState::Running);
            assert_eq!(claimed.lease_holder, kept.lease_holder, "the same holder");
            assert_eq!(
                claimed.fencing_token.get(),
                kept.fencing_token.get() + 1,
                "one grant"
            );
            assert!(fx.now() <= expiry, "the claim falls inside the kept lease");
            assert_eq!(fx.rig.wait(wait).state, WaitState::Completed);
            finish(&mut fx, step);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Done);
            let reads = fx.store.reads(&key);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads, "the row is read no more");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 2);
            let task = fx.task("settled-in-flight");
            let (_, waits) = to_park(&mut fx, step, 2);
            arrive(&fx, "first-done", waits[0]);
            assert_eq!(fx.worker.take_in().settled, 1, "settled in flight");
            fx.runner
                .fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
            assert_eq!(stepped(&mut fx, step), PassKind::Ended(EndCause::Parked));
            let (run, park) = (fx.run(), waits.len() as u64 + 2);
            let tried = locked(&fx.logged.answers).contains(&(run, park));
            assert!(tried, "the worker tried the park's answer");
            let log = fx.log();
            let answered = log
                .iter()
                .any(|event| matches!(event, RunEvent::Answered(n, _) if *n == park));
            assert!(!answered, "the park's answer failed");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            assert_eq!(fx.rig.wait(waits[1]).state, WaitState::Open);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);

            for moving in [false, true] {
                let (mut fx, task, wait) = parked(seed, page, step);
                let expiry = fx.expiry(task);
                arrive(&fx, "done", wait);
                assert_eq!(fx.worker.take_in().settled, 1, "the caller's take-in");
                assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
                let rival = fx.task("rival");
                fx.at(expiry - START);
                assert!(!fx.listed(task), "the work queue waits for the expiry");
                if moving {
                    *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(expiry + 1));
                }
                assert_eq!(fx.did(), PassKind::Claimed, "live at its expiry");
                let moved = expiry + u64::from(moving);
                assert_eq!(fx.now(), moved, "the clock moves past the pass's reading");
                let state = fx.rig.task(task).0.state;
                assert_eq!(
                    state,
                    TaskState::Running,
                    "the walk judges by the pass's reading"
                );
                assert_eq!(fx.rig.task(rival).0.state, TaskState::Pending);
                let woke = stepped(&mut fx, step);
                assert_eq!(woke, PassKind::Started, "the wake runs under the grant");
                let asked = turn(stepped(&mut fx, step), RequestKind::WakeContext);
                assert_eq!(asked.refused, None);
                assert_eq!(stepped(&mut fx, step), PassKind::Ended(EndCause::Finished));
                assert_eq!(fx.rig.task(task).0.state, TaskState::Done);
            }
        }

        #[test]
        fn worker_keeps_a_task_it_parked_across_a_busy_store() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "worker_keeps_a_task_it_parked_across_a_busy_store");
            let page = stream.between(2, 16);
            let step = stream.between(50, 500);
            let busy = || {
                let (mut fx, kept, wait) = parked(seed, page, step);
                arrive(&fx, "done", wait);
                assert_eq!(fx.worker.take_in().settled, 1, "the caller's take-in");
                assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending);
                let second = fx.task("second");
                let unclaimed = fx.rig.row(&Key::Task(second));
                (fx, kept, second, unclaimed)
            };

            let (mut fx, kept, second, unclaimed) = busy();
            fx.store
                .fail_get_of(Key::Task(kept), PortErrorKind::Unavailable);
            arm_page(&fx, second);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle, "a failed read");
            assert!(!paged(&fx), "a failed read ends the pass ahead of the page");
            assert_eq!(fx.store.ran().read_faults, 1, "the read failed");
            assert_eq!(fx.rig.row(&Key::Task(second)), unclaimed, "no claim");
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Running);
            assert_eq!(fx.rig.task(second).0.state, TaskState::Pending);

            let (mut fx, kept, second, _) = busy();
            fx.play(seed, |_| finisher());
            contend(&fx, kept);
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let ran = fx.store.ran();
            assert_eq!((ran.before_get, ran.before_commit), (1, 8), "each hook ran");
            let tried = &fx.store.commit_attempts()[attempts..];
            let conflict = Err(CommitError::Conflict(Key::Task(kept)));
            let conflicts = tried.iter().filter(|tried| **tried == conflict).count();
            assert_eq!(conflicts, 8, "a Contended claim: {tried:?}");
            let state = fx.rig.task(second).0.state;
            assert_eq!(state, TaskState::Running, "the pass claims the second task");
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending);
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Running);

            let (mut fx, kept, second, _) = busy();
            contend(&fx, kept);
            let (claimed, _) = to_park(&mut fx, step, 1);
            assert_eq!(claimed, second, "the pass claims the second task");
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending, "refused");
            assert_eq!(stepped(&mut fx, step), PassKind::Ended(EndCause::Parked));
            let did = stepped(&mut fx, step);
            assert_eq!(
                did,
                PassKind::Claimed,
                "the refused entry stays across another task's park"
            );
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Running);
            assert_eq!(fx.rig.task(second).0.state, TaskState::Waiting);

            let (mut fx, kept, second, unclaimed) = busy();
            fx.play(seed, |_| finisher());
            let before = fx.rig.task(kept).0;
            let store = fx.store.clone();
            fx.store.before_get(Key::Task(kept), move || {
                store.lose_commit_reply_after(0);
            });
            arm_page(&fx, second);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle, "a lost answer");
            assert!(
                !paged(&fx),
                "an Unavailable claim ends the pass ahead of the page"
            );
            assert_eq!(fx.rig.row(&Key::Task(second)), unclaimed, "no claim");
            let granted = fx.rig.task(kept).0;
            assert_eq!(granted.state, TaskState::Running, "the grant applied");
            assert_eq!(
                granted.fencing_token.get(),
                before.fencing_token.get() + 1,
                "one more grant"
            );
            let fresh = granted.lease_expires_at > before.lease_expires_at;
            assert!(fresh, "the lost grant set a fresh term");
            let term = Timestamp::from_millis(fx.now() + LEASE_TERM_MS);
            assert_eq!(
                granted.lease_expires_at,
                Some(term),
                "one term from the grant's store time"
            );
            let reads = fx.store.reads(&Key::Task(kept));
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(second).0.state, TaskState::Running);
            let token = fx.rig.task(kept).0.fencing_token;
            assert_eq!(token, granted.fencing_token, "no second grant");
            assert_eq!(
                fx.store.reads(&Key::Task(kept)),
                reads + 1,
                "kept once more"
            );
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&Key::Task(kept)), reads + 1, "left the list");
            fx.listed_past_expiry(kept);

            let (mut fx, kept, second, unclaimed) = busy();
            let before = fx.rig.row(&Key::Task(kept));
            let store = fx.store.clone();
            fx.store.after_get(Key::Task(kept), move || {
                store.fail_get_of(Key::Task(kept), PortErrorKind::Unavailable);
            });
            arm_page(&fx, second);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle, "a failed claim");
            assert!(
                !paged(&fx),
                "an Unavailable claim ends the pass ahead of the page"
            );
            let ran = fx.store.ran();
            let failed = (ran.after_get, ran.read_faults);
            assert_eq!(failed, (1, 1), "the claim's own read failed");
            assert_eq!(fx.rig.row(&Key::Task(kept)), before, "no grant applied");
            assert_eq!(fx.rig.row(&Key::Task(second)), unclaimed, "no claim");
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let state = fx.rig.task(kept).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the entry stays behind a claim that granted nothing"
            );
            assert_eq!(fx.rig.task(second).0.state, TaskState::Pending);

            for exit in ["a failed read", "a lost answer"] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                parks_first(&fx, seed, 1);
                fx.task("kept-0");
                fx.task("kept-1");
                let [(first, wait), (later, also)] = park_each(&mut fx, step, 2)[..] else {
                    panic!("two parks")
                };
                settle(&fx, "done", wait);
                settle(&fx, "also", also);
                if exit == "a failed read" {
                    fx.store
                        .fail_get_of(Key::Task(first), PortErrorKind::Unavailable);
                } else {
                    let store = fx.store.clone();
                    fx.store.before_get(Key::Task(first), move || {
                        store.lose_commit_reply_after(0);
                    });
                }
                let (behind, reads) = (Key::Task(later), fx.store.reads(&Key::Task(later)));
                assert_eq!(stepped(&mut fx, step), PassKind::Idle, "{exit}");
                assert_eq!(
                    fx.store.reads(&behind),
                    reads,
                    "the walk ends at {exit} with the later entry unread"
                );
                assert_eq!(fx.rig.task(later).0.state, TaskState::Pending);
                let ends = if exit == "a failed read" {
                    TaskState::Pending
                } else {
                    TaskState::Running
                };
                assert_eq!(fx.rig.task(first).0.state, ends, "{exit}");
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            fx.task("kept-0");
            fx.task("kept-1");
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            contend(&fx, listed[0]);
            let parks = park_each(&mut fx, step, 2);
            for (n, &(_, wait)) in parks.iter().enumerate() {
                arrive(&fx, &format!("done-{n}"), wait);
            }
            assert_eq!(fx.worker.take_in().settled, 2, "the caller's take-in");
            let [(first, _), (behind, _)] = parks[..] else {
                panic!("two parks")
            };
            assert!(behind < first, "the task parked first holds the greater id");
            let queued = fx.task("queued");
            let unclaimed = fx.rig.row(&Key::Task(queued));
            contend(&fx, first);
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let ran = fx.store.ran();
            let tried = (ran.before_get, ran.before_commit);
            assert_eq!(tried, (2, 16), "the walk tries the task parked first");
            let tried = &fx.store.commit_attempts()[attempts..];
            let conflict = Err(CommitError::Conflict(Key::Task(first)));
            let conflicts = tried.iter().filter(|tried| **tried == conflict).count();
            assert_eq!(conflicts, 8, "a Contended claim: {tried:?}");
            let state = fx.rig.task(behind).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the walk goes on past a refused claim"
            );
            assert_eq!(fx.rig.task(first).0.state, TaskState::Pending);
            assert_eq!(
                fx.rig.row(&Key::Task(queued)),
                unclaimed,
                "the queued task waits"
            );
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(first).0.state, TaskState::Running);

            for exit in ["an open wait", "a failed read", "a lost answer", "a grant"] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                parks_first(&fx, seed, 1);
                fx.task("kept");
                let [(kept, wait)] = park_each(&mut fx, step, 1)[..] else {
                    panic!("one park")
                };
                let at = fx.rig.at();
                for n in 0..=page {
                    fx.task(&format!("listed-{n}"));
                }
                let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                let Some((&healthy, refused)) = listed.split_last() else {
                    panic!("a listed task behind the page")
                };
                assert_eq!(refused.len() as u64, page, "one page of refused claims");
                for &task in refused {
                    let mut half = fx.rig.task(task).0;
                    half.lease_holder = Some(WorkerId::mint(at, fx.rig.draw()).unwrap());
                    fx.rig.put(Record::Task(half));
                }
                assert_eq!(stepped(&mut fx, step), PassKind::Idle, "a refused page");
                if exit == "an open wait" {
                    assert_eq!(stepped(&mut fx, step), PassKind::Claimed, "{exit}");
                    let state = fx.rig.task(healthy).0.state;
                    assert_eq!(
                        state,
                        TaskState::Running,
                        "the page read goes on behind its cursor"
                    );
                    assert_eq!(fx.rig.task(kept).0.state, TaskState::Waiting);
                    continue;
                }
                let ends = match exit {
                    "a failed read" => {
                        fx.store
                            .fail_get_of(Key::Task(kept), PortErrorKind::Unavailable);
                        TaskState::Waiting
                    }
                    "a lost answer" => {
                        settle(&fx, "done", wait);
                        let store = fx.store.clone();
                        fx.store.before_get(Key::Task(kept), move || {
                            store.lose_commit_reply_after(0);
                        });
                        TaskState::Running
                    }
                    _ => {
                        settle(&fx, "done", wait);
                        TaskState::Done
                    }
                };
                if ends == TaskState::Done {
                    assert_eq!(stepped(&mut fx, step), PassKind::Claimed, "{exit}");
                    assert_eq!(fx.rig.task(kept).0.state, TaskState::Running);
                    finish(&mut fx, step);
                } else {
                    assert_eq!(stepped(&mut fx, step), PassKind::Idle, "{exit}");
                }
                let mut repaired = fx.rig.task(refused[0]).0;
                repaired.lease_expires_at = Some(Timestamp::from_millis(START - 3));
                fx.rig.put(Record::Task(repaired));
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                let state = fx.rig.task(refused[0]).0.state;
                assert_eq!(
                    state,
                    TaskState::Running,
                    "the pass behind {exit} reads the first page"
                );
                assert_eq!(fx.rig.task(healthy).0.state, TaskState::Pending);
                assert_eq!(fx.rig.task(kept).0.state, ends, "{exit}");
            }

            let mut fx = Fixture::new(limits(200, LONG, page.max(3)), 0, &[]);
            parks_first(&fx, seed, 1);
            for n in 0..3 {
                fx.task(&format!("kept-{n}"));
            }
            let parks = park_each(&mut fx, step, 3);
            for (n, &(_, wait)) in parks.iter().enumerate() {
                settle(&fx, &format!("done-{n}"), wait);
            }
            let [(first, _), (second, _), (third, _)] = parks[..] else {
                panic!("three parks")
            };
            contend(&fx, first);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(first).0.state, TaskState::Pending, "refused");
            assert_eq!(fx.rig.task(second).0.state, TaskState::Running);
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let state = fx.rig.task(first).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the refused entry keeps its place"
            );
            assert_eq!(fx.rig.task(third).0.state, TaskState::Pending);
        }

        #[test]
        fn task_outside_its_workers_kept_list_waits_for_the_expiry() {
            let seed = tod_seed();
            let name = "task_outside_its_workers_kept_list_waits_for_the_expiry";
            let mut stream = Stream::new(seed, name);
            let page = stream.between(2, 4);
            let step = stream.between(20, 200);
            let wide = stream.between(5, 16);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            for n in 0..=page {
                fx.task(&format!("parked-{n}"));
            }
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            contend(&fx, listed[0]);
            let parks = park_each(&mut fx, step, page + 1);
            assert_eq!(parks[1].0, listed[0], "the task listed first parks second");
            assert!(
                parks[1].0 < parks[0].0,
                "the task parked first is not the least id"
            );
            for (n, &(_, wait)) in parks.iter().enumerate().filter(|(n, _)| *n != 1) {
                settle(&fx, &format!("done-{n}"), wait);
            }
            let (waiting, wait) = parks[1];
            for (n, &(task, _)) in parks.iter().enumerate().skip(2) {
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                assert_eq!(fx.rig.task(task).0.state, TaskState::Running, "park {n}");
                finish(&mut fx, step);
                if n == 2 {
                    settle(&fx, "done-1", wait);
                    assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                    let state = fx.rig.task(waiting).0.state;
                    assert_eq!(state, TaskState::Running, "the entry that stood Waiting");
                    finish(&mut fx, step);
                }
            }
            let (first, _) = parks[0];
            assert_eq!(fx.rig.task(first).0.state, TaskState::Pending);
            let expiry = fx.expiry(first);
            fx.at(expiry - START);
            assert_eq!(fx.did(), PassKind::Idle, "the task parked first waits");
            fx.at(expiry + 1 - START);
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(fx.rig.task(first).0.state, TaskState::Running);

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            for n in 0..=page {
                fx.task(&format!("parked-{n}"));
            }
            let parks = park_each(&mut fx, step, page + 1);
            for (n, &(_, wait)) in parks.iter().enumerate() {
                settle(&fx, &format!("done-{n}"), wait);
            }
            for (n, &(task, _)) in parks.iter().enumerate().skip(1) {
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                let state = fx.rig.task(task).0.state;
                assert_eq!(state, TaskState::Running, "settled park {n} in its order");
                finish(&mut fx, step);
            }
            let (first, _) = parks[0];
            assert_eq!(fx.rig.task(first).0.state, TaskState::Pending);
            let expiry = fx.expiry(first);
            fx.at(expiry - START);
            assert_eq!(fx.did(), PassKind::Idle, "the evicted task waits");
            fx.at(expiry + 1 - START);
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(fx.rig.task(first).0.state, TaskState::Running);

            let mut fx = Fixture::new(limits(200, LONG, wide), 0, &[]);
            parks_first(&fx, seed, 1);
            for n in 0..=wide {
                fx.task(&format!("parked-{n}"));
            }
            let parks = park_each(&mut fx, step, wide + 1);
            let read = |fx: &Fixture| -> Vec<usize> {
                let rows = parks.iter().map(|&(task, _)| Key::Task(task));
                rows.map(|key| fx.store.reads(&key)).collect()
            };
            let before = read(&fx);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            let after = read(&fx);
            let walked: Vec<_> = after.iter().zip(&before).map(|(a, b)| a - b).collect();
            let kept: Vec<_> = (0..parks.len()).map(|n| usize::from(n > 0)).collect();
            assert_eq!(walked, kept, "the walk reads one page of kept rows");

            let (mut fx, task, _) = parked(seed, page, step);
            let (key, expiry) = (Key::Task(task), fx.expiry(task));
            let reads = fx.store.reads(&key);
            fx.at(expiry + 1 - START);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads + 1, "one read past the expiry");
            for _ in 0..3 {
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            }
            assert_eq!(fx.store.reads(&key), reads + 1, "no later read");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Waiting);

            let (mut fx, task, wait) = parked(seed, page, step);
            let (key, expiry) = (Key::Task(task), fx.expiry(task));
            let holder = fx.rig.task(task).0.lease_holder;
            settle(&fx, "done", wait);
            let other = fx.rig.other_worker();
            fx.at(expiry - START);
            assert_eq!(other.claim(task), Err(KernelError::LeaseHeld));
            fx.at(expiry + 1 - START);
            let lease = other.claim(task).unwrap();
            let again = fx.rig.correlation();
            let wait = wait_on(again, START + 10 * LONG);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            other.commit_step(&lease, park).unwrap();
            settle(&fx, "again", again);
            let taken = fx.rig.task(task).0;
            assert_eq!(taken.state, TaskState::Pending);
            assert_ne!(taken.lease_holder, holder, "another worker holds the lease");
            let (row, reads) = (fx.rig.row(&key), fx.store.reads(&key));
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert!(fx.now() <= fx.expiry(task), "the other lease is live");
            assert_eq!(fx.store.reads(&key), reads + 1, "one read of the row");
            assert_eq!(fx.rig.row(&key), row, "the row stands equal");
            for _ in 0..3 {
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            }
            assert_eq!(fx.store.reads(&key), reads + 1, "no later read");

            let mut fx = Fixture::new(limits(200, LONG, page.max(4)), 0, &[]);
            parks_first(&fx, seed, 1);
            for n in 0..4 {
                fx.task(&format!("kept-{n}"));
            }
            let parks = park_each(&mut fx, step, 4);
            let [
                (waiting, wait),
                (cancelled, _),
                (ready, done),
                (later, also),
            ] = parks[..]
            else {
                panic!("four parks")
            };
            fx.rig.kernel.cancel_task(cancelled).unwrap();
            arrive(&fx, "done", done);
            arrive(&fx, "also", also);
            assert_eq!(fx.worker.take_in().settled, 2, "the caller's take-in");
            let queued = fx.task("queued");
            let unclaimed = fx.rig.row(&Key::Task(queued));
            let (gone, reads) = (Key::Task(cancelled), fx.store.reads(&Key::Task(cancelled)));
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let state = fx.rig.task(ready).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the walk goes on past a removed entry"
            );
            assert_eq!(
                fx.store.reads(&gone),
                reads + 1,
                "one read of the cancelled row"
            );
            assert_eq!(
                fx.rig.row(&Key::Task(queued)),
                unclaimed,
                "the queued task waits"
            );
            finish(&mut fx, step);
            arrive(&fx, "done-first", wait);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            let state = fx.rig.task(waiting).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the Waiting entry keeps its place"
            );
            assert_eq!(fx.rig.task(later).0.state, TaskState::Pending);
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(later).0.state, TaskState::Running);
            finish(&mut fx, step);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            assert_eq!(fx.rig.task(queued).0.state, TaskState::Running);
            assert_eq!(
                fx.store.reads(&gone),
                reads + 1,
                "the cancelled entry left the list"
            );

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            let task = fx.task("unsettled");
            let (_, waits) = to_park(&mut fx, step, 1);
            fx.store.lose_commit_reply_after(0);
            let ended = stepped(&mut fx, step);
            assert_eq!(ended, PassKind::Ended(EndCause::Unsettled), "a lost park");
            let lost = fx.rig.task(task).0;
            assert_eq!(lost.state, TaskState::Waiting, "the park applied");
            let expiry = fx.expiry(task);
            arrive(&fx, "done", waits[0]);
            let did = stepped(&mut fx, step);
            assert_eq!(did, PassKind::Idle, "an Unsettled park enters no list");
            assert_eq!(fx.rig.wait(waits[0]).state, WaitState::Completed);
            let settled = fx.rig.task(task).0;
            assert_eq!(settled.state, TaskState::Pending);
            assert_eq!(settled.fencing_token, lost.fencing_token, "no grant");
            fx.at(expiry - START);
            assert_eq!(fx.did(), PassKind::Idle, "the task waits for the expiry");
            fx.at(expiry + 1 - START);
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);

            let far = Timestamp::from_millis(START + 10 * LONG);
            let steps = [
                Step::Ask(RunRequest::WakeContext),
                Step::Wait {
                    deadline: far,
                    in_step: false,
                },
            ];
            let ends = [
                (EndCause::PeerGone, 200, 1, 1),
                (EndCause::AnswerFailed, 200, 1, 0),
                (EndCause::TurnCap, 0, 1, 0),
                (EndCause::LeaseLost, 200, 2, 1),
            ];
            for (end, turns, asks, relayed) in ends {
                let mut fx = Fixture::new(limits(turns, LONG, page), 0, &[]);
                let role = steps[..asks].to_vec();
                fx.play(seed, move |_| Role::once(role.clone()));
                let task = fx.task("ended");
                let key = Key::Task(task);
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                assert_eq!(stepped(&mut fx, step), PassKind::Started);
                for _ in 0..relayed {
                    let did = stepped(&mut fx, step);
                    let answered =
                        matches!(&did, PassKind::Relayed(turn) if turn.refused.is_none());
                    assert!(answered, "{did:?}");
                }
                match end {
                    EndCause::AnswerFailed => fx
                        .runner
                        .fail_next(FailedCall::Answer, PortErrorKind::Unavailable),
                    EndCause::LeaseLost => {
                        let mut taken = fx.rig.task(task).0;
                        taken.fencing_token = taken.fencing_token.successor().unwrap();
                        fx.rig.put(Record::Task(taken));
                    }
                    _ => {}
                }
                assert_eq!(stepped(&mut fx, step), PassKind::Ended(end));
                let reads = fx.store.reads(&key);
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
                let once = fx.store.reads(&key) - reads;
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
                let twice = fx.store.reads(&key) - reads;
                assert_eq!(twice, 2 * once, "{end:?} adds no entry");
            }

            let asked = RunRequest::ModelCall(b"asked".to_vec());
            for end in [
                EndCause::Deadline,
                EndCause::Unsettled,
                EndCause::Cancelled,
                EndCause::ModelStop,
                EndCause::ModelRefused,
            ] {
                use tod_core::ports::model_access::{
                    AnswerShape, ModelError, ModelFault, StopReason,
                };
                use tod_core::records::{Budget, Cost, InstructionVersion, ModelVersion};
                let within = if end == EndCause::Deadline {
                    step
                } else {
                    LONG
                };
                let mut fx = Fixture::new(limits(200, within, page), 0, &[]);
                let modelled = matches!(end, EndCause::ModelStop | EndCause::ModelRefused);
                if modelled {
                    let model = ModelVersion::new("model-1").unwrap();
                    let rules = InstructionVersion::new("rules-1").unwrap();
                    let text = b"the host's rules".to_vec();
                    let policy = tod_core::verbs::ModelPolicy::new(model, rules, text, 16);
                    fx.worker = fx.worker.with_model(policy, Cost::from_billionths(0));
                    let row = fx.rig.row(&Key::Scope(fx.rig.scope));
                    let Record::Scope(mut scope) = row.into_record() else {
                        panic!("a scope row under the rig's scope key")
                    };
                    scope.budget = Budget::capped_at(Cost::from_billionths(1 << 50));
                    fx.rig.put(Record::Scope(scope));
                }
                let role = match end {
                    _ if modelled => vec![Step::Ask(asked.clone()), Step::Hang],
                    EndCause::Unsettled => {
                        let park = Step::Handle(StepEnd::Park);
                        vec![steps[0].clone(), steps[1].clone(), park]
                    }
                    _ => steps.to_vec(),
                };
                fx.play(seed, move |_| Role::once(role.clone()));
                let task = fx.task("ended");
                let key = Key::Task(task);
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                assert_eq!(stepped(&mut fx, step), PassKind::Started);
                match end {
                    EndCause::Unsettled => {
                        for _ in 0..2 {
                            let did = stepped(&mut fx, step);
                            let answered =
                                matches!(&did, PassKind::Relayed(turn) if turn.refused.is_none());
                            assert!(answered, "{did:?}");
                        }
                        let records = fx.store.records();
                        records.kill_after(records.commits());
                    }
                    EndCause::Cancelled => {
                        fx.rig.kernel.cancel_task(task).unwrap();
                        fx.at(fx.now() - START + LEASE_TERM_MS / 3);
                    }
                    EndCause::ModelStop => {
                        let fault = ModelError::new(ModelFault::Unauthorized, "an armed fault");
                        fx.rig.ports.model_access().fail_next(fault);
                    }
                    EndCause::ModelRefused => {
                        fx.rig.ports.model_access().shape_next(AnswerShape {
                            stop: Some(StopReason::Refused),
                            ..AnswerShape::default()
                        });
                    }
                    _ => {}
                }
                fx.at(fx.now() - START + step);
                let ended = fx.pass();
                assert_eq!(ended.did, PassKind::Ended(end));
                let by_renewal = end == EndCause::Cancelled;
                assert_eq!(ended.renewed, by_renewal, "{end:?}: the end's path");
                if end == EndCause::Unsettled {
                    let state = fx.rig.task(task).0.state;
                    assert_eq!(state, TaskState::Running, "the park applied nothing");
                }
                fx.worker.take_in();
                let reads = fx.store.reads(&key);
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
                let once = fx.store.reads(&key) - reads;
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
                let twice = fx.store.reads(&key) - reads;
                assert_eq!(twice, 2 * once, "{end:?} adds no entry");
            }

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            fx.task("expired");
            fx.task("ready");
            let [(expired, _), (ready, done)] = park_each(&mut fx, step, 2)[..] else {
                panic!("two parks")
            };
            settle(&fx, "done", done);
            let (key, reads) = (Key::Task(expired), fx.store.reads(&Key::Task(expired)));
            fx.at(fx.expiry(expired) + 1 - START);
            assert!(fx.now() <= fx.expiry(ready), "the later lease is live");
            assert_eq!(fx.did(), PassKind::Claimed);
            let state = fx.rig.task(ready).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the walk goes on past an expired entry"
            );
            assert_eq!(fx.store.reads(&key), reads + 1, "one read past the expiry");
            assert_eq!(fx.rig.task(expired).0.state, TaskState::Waiting);

            for shape in ["absent", "no lease", "no holder", "no expiry"] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                parks_first(&fx, seed, 1);
                fx.task("shaped");
                fx.task("ready");
                let [(shaped, _), (ready, done)] = park_each(&mut fx, step, 2)[..] else {
                    panic!("two parks")
                };
                settle(&fx, "done", done);
                let key = Key::Task(shaped);
                let mut row = fx.rig.task(shaped).0;
                match shape {
                    "absent" => fx.store.answer_absent(Some(key.clone())),
                    "no lease" => (row.lease_holder, row.lease_expires_at) = (None, None),
                    "no holder" => row.lease_holder = None,
                    _ => row.lease_expires_at = None,
                }
                fx.rig.put(Record::Task(row));
                let reads = fx.store.reads(&key);
                let did = stepped(&mut fx, step);
                assert_eq!(
                    did,
                    PassKind::Claimed,
                    "the walk goes on past a row read {shape}"
                );
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Running);
                assert_eq!(fx.store.reads(&key), reads + 1, "one read: {shape}");
                fx.store.answer_absent(None);
                finish(&mut fx, step);
                assert_eq!(stepped(&mut fx, step), PassKind::Idle);
                assert_eq!(
                    fx.store.reads(&key),
                    reads + 1,
                    "the entry of a row read {shape} left"
                );
                assert_eq!(fx.rig.task(shaped).0.state, TaskState::Waiting);
            }

            let (mut fx, task, wait) = parked(seed, page, step);
            parks_first(&fx, seed.wrapping_add(page), 1);
            let (key, expiry) = (Key::Task(task), fx.expiry(task));
            settle(&fx, "done", wait);
            contend(&fx, task);
            fx.at(expiry - START);
            *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(expiry + 1));
            let attempts = fx.store.commit_attempts().len();
            assert_eq!(fx.did(), PassKind::Claimed, "the page's claim");
            let tried = &fx.store.commit_attempts()[attempts..];
            let conflict = Err(CommitError::Conflict(key.clone()));
            let conflicts = tried.iter().filter(|tried| **tried == conflict).count();
            assert_eq!(conflicts, 8, "the walk's claim is Contended: {tried:?}");
            assert_eq!(stepped(&mut fx, step), PassKind::Started);
            let asked = turn(stepped(&mut fx, step), RequestKind::WakeContext);
            assert_eq!(asked.refused, None);
            let asked = turn(stepped(&mut fx, step), RequestKind::RegisterWait);
            assert_eq!(asked.refused, None);
            assert_eq!(stepped(&mut fx, step), PassKind::Ended(EndCause::Parked));
            let reads = fx.store.reads(&key);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads + 2, "the task is kept twice");
            let open = fx
                .rig
                .observer()
                .open_waits_of_task(task, None, PageLimit::MAX);
            let [row] = &open.unwrap()[..] else {
                panic!("one open wait")
            };
            let Record::Wait(again) = row.record() else {
                panic!("{row:?} among a task's open waits")
            };
            settle(&fx, "again", again.correlation_id);
            assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
            finish(&mut fx, step);
            assert_eq!(fx.rig.task(task).0.state, TaskState::Done);
            let reads = fx.store.reads(&key);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads + 1, "the entry left reads Done");
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads + 1, "the Done entry left");

            let (mut fx, task, wait) = parked(seed, page, step);
            let key = Key::Task(task);
            settle(&fx, "done", wait);
            fx.at(fx.expiry(task) + 1 - START);
            let read = pages(&fx);
            assert_eq!(fx.did(), PassKind::Claimed, "the page's claim");
            assert_eq!(pages(&fx), read + 1, "the page read lists the task");
            finish(&mut fx, step);
            let reads = fx.store.reads(&key);
            assert_eq!(stepped(&mut fx, step), PassKind::Idle);
            assert_eq!(fx.store.reads(&key), reads, "the expired entry left");
        }

        fn set_store_pause(fx: &Fixture, paused: bool) {
            let at = fx.rig.observer().now().unwrap();
            let held = fx.rig.kernel.store_scope_row().unwrap();
            let mut store = held.map_or_else(|| Scope::store(at), |(scope, _)| scope);
            store.paused_at = paused.then_some(at);
            fx.rig.put(Record::Scope(store));
        }

        #[test]
        fn seeking_pass_ends_at_the_first_paused_claim() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "seeking_pass_ends_at_the_first_paused_claim");
            let page = stream.between(4, 8);
            let step = stream.between(50, 500);
            let store_row = Key::Scope(ScopeId::STORE);

            for walk_due in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                for n in 0..=page {
                    fx.task(&format!("listed-{n}"));
                }
                let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                assert_eq!(listed.len(), usize::try_from(page + 1).unwrap());
                if !walk_due {
                    fx.worker.take_in();
                }
                set_store_pause(&fx, true);
                let rows = |fx: &Fixture| {
                    listed
                        .iter()
                        .map(|&task| fx.rig.task(task))
                        .collect::<Vec<_>>()
                };
                let before = rows(&fx);
                assert!(
                    before
                        .iter()
                        .all(|(row, _)| row.state == TaskState::Pending)
                );
                let (row_reads, page_reads) = (fx.store.reads(&store_row), claimable_pages(&fx));
                let did = stepped(&mut fx, step);
                assert_eq!(did, PassKind::Idle, "a paused pass over a full page");
                assert_eq!(
                    fx.store.reads(&store_row) - row_reads,
                    1 + usize::from(walk_due),
                    "one claim read and one intake read when the walk is due"
                );
                assert_eq!(
                    claimable_pages(&fx),
                    page_reads + 1,
                    "the paused pass reads one page"
                );
                assert_eq!(rows(&fx), before, "the listed rows stand as they stood");
                set_store_pause(&fx, false);
                let did = stepped(&mut fx, step);
                assert_eq!(did, PassKind::Claimed, "the pass behind the resume");
                let first = fx.rig.task(listed[0]).0.state;
                assert_eq!(first, TaskState::Running, "the first task listed");
            }

            let (mut fx, kept, wait) = parked(seed, page, step);
            arrive(&fx, "done", wait);
            assert_eq!(fx.worker.take_in().settled, 1, "the caller's take-in");
            assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending);
            let second = fx.task("second");
            assert!(fx.listed(second), "a second claimable task");
            set_store_pause(&fx, true);
            let before = [fx.rig.task(kept), fx.rig.task(second)];
            let (row_reads, page_reads) = (fx.store.reads(&store_row), claimable_pages(&fx));
            let did = stepped(&mut fx, step);
            assert_eq!(did, PassKind::Idle, "a paused claim of the kept task");
            assert!(fx.now() <= fx.expiry(kept), "under the kept lease");
            let claims = fx.store.reads(&store_row) - row_reads;
            assert_eq!(claims, 1, "the paused claim of the kept task ends the pass");
            assert_eq!(
                claimable_pages(&fx),
                page_reads,
                "the paused pass reads no page"
            );
            let after = [fx.rig.task(kept), fx.rig.task(second)];
            assert_eq!(after, before, "both rows stand as they stood");
            set_store_pause(&fx, false);
            let did = stepped(&mut fx, step);
            assert_eq!(did, PassKind::Claimed, "the pass behind the resume");
            assert_eq!(
                claimable_pages(&fx),
                page_reads,
                "the pass behind the resume reads no page"
            );
            let state = fx.rig.task(kept).0.state;
            assert_eq!(
                state,
                TaskState::Running,
                "the kept task, ahead of the page"
            );
            let state = fx.rig.task(second).0.state;
            assert_eq!(state, TaskState::Pending, "the second task");

            let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
            parks_first(&fx, seed, 1);
            fx.task("kept-0");
            fx.task("kept-1");
            let parks = park_each(&mut fx, step, 2);
            for (n, &(_, wait)) in parks.iter().enumerate() {
                arrive(&fx, &format!("done-{n}"), wait);
            }
            assert_eq!(fx.worker.take_in().settled, 2, "the caller's take-in");
            let rows = |fx: &Fixture| -> Vec<_> {
                let kept = parks.iter().map(|&(task, _)| fx.rig.task(task));
                kept.collect()
            };
            set_store_pause(&fx, true);
            let before = rows(&fx);
            let pending = before
                .iter()
                .all(|(row, _)| row.state == TaskState::Pending);
            assert!(pending, "two kept tasks stand Pending: {before:?}");
            let (row_reads, page_reads) = (fx.store.reads(&store_row), claimable_pages(&fx));
            let did = stepped(&mut fx, step);
            assert_eq!(did, PassKind::Idle, "a paused claim of two kept tasks");
            let live = parks.iter().all(|&(task, _)| fx.now() <= fx.expiry(task));
            assert!(live, "under both kept leases");
            let claims = fx.store.reads(&store_row) - row_reads;
            assert_eq!(
                claims, 1,
                "the paused claim of the first kept task ends the walk"
            );
            assert_eq!(
                claimable_pages(&fx),
                page_reads,
                "the paused pass over two kept tasks reads no page"
            );
            assert_eq!(rows(&fx), before, "both kept rows stand as they stood");
            set_store_pause(&fx, false);
            for (task, _) in parks {
                assert_eq!(stepped(&mut fx, step), PassKind::Claimed);
                assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
                assert_eq!(
                    claimable_pages(&fx),
                    page_reads,
                    "claimed from the kept list"
                );
                finish(&mut fx, step);
            }
        }

        #[test]
        fn a_kept_walk_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict() {
            let seed = tod_seed();
            let name = "a_kept_walk_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict";
            let mut stream = Stream::new(seed, name);
            let page = stream.between(4, 8);
            let step = stream.between(50, 500);
            let store_row = Key::Scope(ScopeId::STORE);

            let (mut fx, kept, wait) = parked(seed, page, step);
            arrive(&fx, "done", wait);
            assert_eq!(fx.worker.take_in().settled, 1, "the caller's take-in");
            let second = fx.task("second");
            assert!(fx.listed(second), "a second claimable task");
            let rows = |fx: &Fixture| [kept, second].map(|task| fx.rig.task(task).0);
            let before = rows(&fx);
            assert_eq!(before[0].state, TaskState::Pending, "the kept task");
            let mut paused = Scope::store(fx.rig.at());
            paused.paused_at = Some(fx.rig.at());
            let (store, pause) = (fx.store.clone(), peer_put(&fx.rig, Record::Scope(paused)));
            let bumps = [(); 7].map(|()| bump_row(fx.rig.worker_store(), Key::Task(kept)));
            fx.store.before_get(Key::Task(kept), move || {
                store.before_commit(pause);
                for bump in bumps {
                    store.before_commit(bump);
                }
            });
            let attempts = fx.store.commit_attempts().len();
            let (row_reads, page_reads) = (fx.store.reads(&store_row), claimable_pages(&fx));
            let did = stepped(&mut fx, step);
            assert_eq!(
                (
                    did,
                    fx.store.reads(&store_row) - row_reads,
                    claimable_pages(&fx) - page_reads
                ),
                (PassKind::Idle, 9, 0),
                "the pass ends at the kept task's claim, which reads the store's row once a plan and once more, and reads no page"
            );
            let mut refused = fx.store.commit_attempts().split_off(attempts);
            refused.retain(Result::is_err);
            let mut conflicts = vec![Err(CommitError::Conflict(Key::Task(kept))); 7];
            conflicts.push(Err(CommitError::Conflict(store_row)));
            assert_eq!(
                refused, conflicts,
                "the kept task's claim meets the pause at its eighth commit"
            );
            assert_eq!(rows(&fx), before, "nothing granted");
        }

        fn pending_pages(fx: &Fixture) -> usize {
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            let pages = fx.store.page_reads();
            pages.iter().filter(|(read, _)| *read == entry).count()
        }

        fn notes(fx: &Fixture) -> usize {
            fx.rig.observer().scan(RecordKind::Note).unwrap().len()
        }

        fn goal(fx: &Fixture, n: u64) -> (TaskId, EventId) {
            fx.rig.ports.clock().set(Timestamp::from_millis(START + n));
            let event = fx.rig.take_in(arrival(&format!("goal-{n}")));
            let task = fx.rig.kernel.bind(event).unwrap().expect("a new task");
            (task, event)
        }

        fn stand(fx: &Fixture, task: TaskId, token: u32) {
            let (mut row, _) = fx.rig.task(task);
            row.state = TaskState::Running;
            row.lease_holder = Some(WorkerId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            row.lease_expires_at = Some(Timestamp::from_millis(START - 2));
            row.fencing_token = FencingToken::new(u64::from(token)).unwrap();
            row.grants_since_step = RESTART_BOUND;
            fx.rig.put(Record::Task(row));
        }

        fn standing(fx: &Fixture, n: u64) -> (TaskId, EventId) {
            let (task, event) = goal(fx, n);
            stand(fx, task, RESTART_BOUND);
            (task, event)
        }

        fn half_lease(fx: &Fixture) {
            let id = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let (scope, at) = (fx.rig.scope, fx.rig.at());
            let mut half = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            half.lease_expires_at = Some(Timestamp::from_millis(START - 2));
            fx.rig.put(Record::Task(half));
            assert_eq!(fx.rig.kernel.claim(id), Err(KernelError::NotLeased));
        }

        fn push_unmatched(fx: &Fixture, n: usize) {
            let done = arrival(&format!("unmatched-{n}")).with_correlation_id(fx.rig.correlation());
            fx.rig.ports.intake().push(&fx.rig.source, done);
        }

        #[test]
        fn a_later_stand_of_a_task_known_to_rest_gets_its_claim_call_and_its_note() {
            let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
            let (task, _) = standing(&fx, 0);
            contend(&fx, task);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 0, "a claim answered Contended writes no note");
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 1, "the first stand's refusal writes its note");
            stand(&fx, task, 2 * RESTART_BOUND);
            for (calls, listing) in [
                (1, "the later stand's token gets one claim call"),
                (0, "its next listing gets none"),
            ] {
                let read = fx.store.reads(&Key::Task(task));
                assert_eq!(fx.did(), PassKind::Idle);
                let read = fx.store.reads(&Key::Task(task)) - read;
                assert_eq!(read, calls, "{listing}");
                assert_eq!(notes(&fx), 2, "and the later stand its own note");
            }
        }

        #[test]
        fn a_cancelled_task_leaves_the_resting_set_and_its_event_is_retired_at_the_fourth_pass() {
            for walks in 1..=3 {
                let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
                let (task, event) = standing(&fx, 0);
                let calls: Vec<usize> = (0..walks)
                    .map(|_| {
                        let read = fx.store.reads(&Key::Task(task));
                        assert_eq!(fx.did(), PassKind::Idle);
                        fx.store.reads(&Key::Task(task)) - read
                    })
                    .collect();
                assert_eq!(
                    calls,
                    [2, 0, 0][..walks],
                    "the first pass reads the task for its event and its claim, each later one passes both"
                );
                assert_eq!(fx.rig.other_worker().cancel_task(task), Ok(()));
                let read: Vec<EventStatus> = (0..4)
                    .map(|_| {
                        assert_eq!(fx.did(), PassKind::Idle);
                        fx.rig.event_status(event)
                    })
                    .collect();
                let (pending, handled) = (EventStatus::Pending, EventStatus::Handled);
                assert_eq!(
                    read,
                    [pending, pending, pending, handled],
                    "cancelled behind {walks} walks: the take behind the third later walk's start retires the event"
                );
            }

            let (mut fx, _, wait) = parked(tod_seed(), 8, 100);
            let task = fx.task("standing");
            stand(&fx, task, RESTART_BOUND);
            for _ in 0..2 {
                assert_eq!(fx.did(), PassKind::Idle);
            }
            assert_eq!(notes(&fx), 1, "refused, then passed");
            settle(&fx, "done", wait);
            let key = Key::Task(task);
            let (read, pages) = (fx.store.reads(&key), claimable_pages(&fx));
            set_store_pause(&fx, true);
            for _ in 0..2 {
                assert_eq!(fx.did(), PassKind::Idle);
            }
            set_store_pause(&fx, false);
            assert_eq!(fx.did(), PassKind::Claimed);
            finish(&mut fx, 100);
            assert_eq!(
                claimable_pages(&fx),
                pages,
                "three passes end at the parked task's claim and start no walk"
            );
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(claimable_pages(&fx), pages + 1);
            assert_eq!(fx.store.reads(&key), read, "the next walk passes the task");

            let mut fx = Fixture::new(limits(200, LONG, 8), 0, &[]);
            parks_first(&fx, tod_seed(), 1);
            let (task, _) = standing(&fx, 0);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 1, "the task is refused at the bound");
            let end = START - 2 + tod_core::verbs::rest_ms(RESTART_BOUND);
            fx.at(end + 1 - START);
            let (claimed, waits) = to_park(&mut fx, 1, 1);
            assert_eq!(
                claimed, task,
                "behind the rest the walk's claim call is granted"
            );
            let parks = PassKind::Ended(EndCause::Parked);
            assert_eq!(stepped(&mut fx, 1), parks);
            settle(&fx, "done", waits[0]);
            assert_eq!(
                fx.did(),
                PassKind::Claimed,
                "the walk of parked tasks claims a task whose entry the set still holds"
            );
        }

        #[test]
        fn a_take_reads_on_past_the_goal_events_of_resting_tasks_to_the_completion_behind_them() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let goals: Vec<(TaskId, EventId)> = (0..3).map(|n| goal(&fx, n)).collect();
            let first = goals[0].0;
            let lease = fx.rig.kernel.claim(first).unwrap();
            let request = wait_on(fx.rig.correlation(), START + LONG);
            let wait = request.correlation_id;
            fx.rig.kernel.register_wait(&lease, request).unwrap();
            for &(task, _) in &goals {
                stand(&fx, task, RESTART_BOUND);
            }

            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(
                pending_pages(&fx),
                3,
                "three pages, each of a goal event the take leaves as it is"
            );
            assert_eq!(notes(&fx), 3, "each task is refused at the bound");
            assert_eq!(fx.rig.wait(wait).state, WaitState::Open);
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 3));
            let done = fx.rig.take_in(arrival("done").with_correlation_id(wait));
            assert_eq!(fx.rig.kernel.bind(done), Ok(Some(first)));
            let pages = pending_pages(&fx);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(
                pending_pages(&fx) - pages,
                4,
                "three goal events passed, then the completion taken"
            );
            assert_eq!(fx.rig.wait(wait).state, WaitState::Completed);
            assert_eq!(fx.rig.event_status(done), EventStatus::Handled);

            fx.own.clock().set(Timestamp::from_millis(START + 4));
            for key in ["later-0", "later-1"] {
                fx.rig.ports.intake().push(&fx.rig.source, arrival(key));
            }
            let pages = pending_pages(&fx);
            let took = fx.worker.take_in();
            assert_eq!(
                pending_pages(&fx) - pages,
                4,
                "three goal events passed, then the arrival taken"
            );
            assert_eq!(
                (took.stored, took.bound),
                (1, 1),
                "the intake runs once in a take-in of four pages"
            );
            for (_, event) in goals {
                assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
            }

            let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            standing(&fx, 0);
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 1));
            fx.rig
                .take_in(arrival("unmatched").with_correlation_id(fx.rig.correlation()));
            standing(&fx, 2);
            standing(&fx, 3);
            let read: Vec<usize> = (0..3)
                .map(|_| {
                    let pages = pending_pages(&fx);
                    assert_eq!(fx.did(), PassKind::Idle);
                    pending_pages(&fx) - pages
                })
                .collect();
            assert_eq!(
                notes(&fx),
                3,
                "the first pass refuses the three at the bound"
            );
            assert_eq!(
                read,
                [1, 1, 1],
                "the third pass stops at a page of one event passed and one taken"
            );
            assert!(fx.worker.midway(), "with the scan between its two pages");

            let mut fx = Fixture::new(limits(200, LONG, 31), 0, &[]);
            for n in 0..31 {
                standing(&fx, n);
            }
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 31, "one full page is refused at the bound");
            fx.own.clock().set(Timestamp::from_millis(START + 31));
            for n in 0..30 {
                push_unmatched(&fx, n);
            }
            fx.rig.ports.intake().push(&fx.rig.source, arrival("late"));
            let pages = pending_pages(&fx);
            assert_eq!(
                fx.did(),
                PassKind::Claimed,
                "the second round's take passes the page of goal events and binds the arrival its chunk stored"
            );
            assert_eq!(
                pending_pages(&fx) - pages,
                4,
                "a passed page and a taken page in each of two rounds"
            );

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &["ci-2"]);
            let second = SourceId::new("ci-2").unwrap();
            for key in ["second-0", "second-1"] {
                fx.rig.ports.intake().push(&second, arrival(key));
            }
            let bound: usize = (0..3).map(|_| fx.worker.take_in().bound).sum();
            assert_eq!(bound, 2, "two goals of the second source");
            let entry = IndexEntry::PendingSource(second.clone());
            let rows = fx.rig.observer().records_with(&entry, None, PageLimit::MAX);
            for row in rows.unwrap() {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event under a pending source entry");
                };
                stand(&fx, event.task.expect("a bound goal"), RESTART_BOUND);
            }
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 2, "both are refused at the bound");
            assert!(
                !fx.worker.midway(),
                "the second source's scan ends at its last counted page"
            );
            fx.own.clock().set(Timestamp::from_millis(START + 1));
            fx.rig.ports.intake().push(&second, arrival("second-2"));
            let took = fx.worker.take_in();
            assert_eq!(
                (took.stored, took.bound),
                (1, 1),
                "the second source's scan reads on past its two passed pages"
            );
            assert_eq!(
                fx.worker.take_in().bound,
                0,
                "and the next take-in finds the arrival bound"
            );
        }

        #[test]
        fn a_pass_reads_64_pages_of_resting_tasks_and_64_of_their_events_and_midway_ends_at_64() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let tasks: Vec<TaskId> = (0..65).map(|n| standing(&fx, n).0).collect();
            let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert_eq!(listed, tasks[..PageLimit::MAX.get()], "in the tasks' order");
            for n in 1..=17 {
                assert_eq!(fx.did(), PassKind::Idle, "pass {n}");
                assert_eq!(notes(&fx), 65.min(4 * n), "pass {n}: four claims a pass");
                assert!(fx.worker.midway(), "pass {n}");
            }
            fx.worker.take_in();
            let pass = |fx: &mut Fixture| {
                let pending = pending_pages(fx);
                let seen = pass_seen(fx, &Mutex::default());
                assert_eq!(seen.did, PassKind::Idle);
                let pending = pending_pages(fx) - pending;
                (seen.pages, pending, seen.reads.len(), fx.worker.midway())
            };
            assert_eq!(
                pass(&mut fx),
                (64, 64, 0, true),
                "claimable pages, pending pages, reads of a task or a note and midway, at both bounds"
            );
            assert_eq!(
                pass(&mut fx),
                (2, 1, 0, false),
                "the next pass ends the walk at its short page and the scan at its last counted page"
            );
            stand(&fx, tasks[0], 2 * RESTART_BOUND);
            assert_eq!(
                pass(&mut fx),
                (65, 64, 2, true),
                "a page with a claim call, which reads the task and its note, leaves the bound of 64 to the pages with none"
            );

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            for n in 0..66 {
                standing(&fx, n);
            }
            for n in 1..=66 {
                let (claimable, pending, reads, midway) = pass(&mut fx);
                assert_eq!(midway, n != 65, "66 tasks, pass {n}");
                if n > 18 {
                    let laps = [(64, 2, 0), (3, 64, 0)];
                    assert_eq!(
                        (claimable, pending, reads),
                        laps[n % 2],
                        "66 tasks, pass {n}: the walk and the scan end their laps by turns"
                    );
                }
            }

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            for n in 0..65 {
                standing(&fx, n);
            }
            for n in 1..=17 {
                assert_eq!(fx.did(), PassKind::Idle, "pass {n}");
            }
            let eligible = [65, 66].map(|n| goal(&fx, n).0);
            fx.own.clock().set(Timestamp::from_millis(START + 67));
            set_store_pause(&fx, true);
            let scope = Key::Scope(ScopeId::STORE);
            for (claimable, claims, reads, midway) in [(64, 0, 0, true), (2, 1, 0, false)] {
                let read = fx.store.reads(&scope);
                let (pages, _, tasks, between) = pass(&mut fx);
                let claimed = fx.store.reads(&scope) - read;
                assert_eq!(
                    (pages, claimed, tasks, between),
                    (claimable, claims, reads, midway),
                    "a paused pass keeps its cursor behind 64 passed pages, then ends at its first claim; the scan's 64 pages end ahead of that task's event"
                );
            }
            for task in eligible {
                assert_eq!(fx.rig.task(task).0.state, TaskState::Pending);
            }
            set_store_pause(&fx, false);
            assert_eq!(
                pass(&mut fx).0,
                64,
                "the resumed walk starts at its first page"
            );
            assert_eq!(fx.did(), PassKind::Claimed);
            assert_eq!(fx.rig.task(eligible[0]).0.state, TaskState::Running);

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            for _ in 0..66 {
                half_lease(&fx);
            }
            for n in 1..=66 {
                let pages = claimable_pages(&fx);
                assert_eq!(fx.did(), PassKind::Idle, "pass {n}");
                assert_eq!(claimable_pages(&fx) - pages, 1, "pass {n}");
                assert_eq!(fx.worker.midway(), n != 65, "pass {n}");
            }
            goal(&fx, 66);
            fx.own.clock().set(Timestamp::from_millis(START + 67));
            fx.play(tod_seed(), |_| finisher());
            for did in [PassKind::Claimed, PassKind::Started] {
                assert_eq!(
                    (fx.did(), fx.worker.midway()),
                    (did, false),
                    "the 67th page lists an eligible task, and midway reads false behind its grant"
                );
            }
            turn(fx.did(), RequestKind::WakeContext);
            assert!(!fx.worker.midway(), "and behind each pass of its run");
            let ended = PassKind::Ended(EndCause::Finished);
            assert_eq!((fx.did(), fx.worker.midway()), (ended, false));
            for n in 1..=65 {
                assert_eq!(fx.did(), PassKind::Idle, "behind the grant, pass {n}");
                assert_eq!(
                    fx.worker.midway(),
                    n != 65,
                    "behind the grant, pass {n}: the grant started the count again"
                );
            }

            let mut fx = Fixture::new(limits(200, LONG, 31), 0, &[]);
            for n in 0..2_015 {
                standing(&fx, n);
            }
            for n in 1..=17 {
                assert_eq!(fx.did(), PassKind::Idle, "pass {n}");
            }
            assert_eq!(notes(&fx), 2_015, "65 full pages are refused at the bound");
            fx.own.clock().set(Timestamp::from_millis(START + 2_015));
            for n in 0..31 {
                push_unmatched(&fx, n);
            }
            let pages = claimable_pages(&fx);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(
                claimable_pages(&fx) - pages,
                66,
                "the first round's claim reads 64 passed pages and the second round's two more: the bound is a call's"
            );
        }

        #[test]
        fn midway_reads_false_behind_a_failed_page_read_and_behind_a_quiet_pass() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &["ci-2"]);
            for n in 0..6 {
                push_unmatched(&fx, n);
            }
            let stored = fx.rig.kernel.intake(&fx.rig.source, 8).unwrap().stored;
            assert_eq!(stored.len(), 6);
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            let expected = [true, false, true, false, true, false, true];
            for (n, midway) in (1..).zip(expected) {
                match n {
                    2 => fx
                        .store
                        .fail_read_of(entry.clone(), PortErrorKind::Unavailable),
                    4 => *locked(&fx.clocked.fail_due) = Some(1),
                    6 => fx.clocked.fail_now.store(true, Ordering::SeqCst),
                    _ => {}
                }
                let pages = claimable_pages(&fx);
                let did = match n {
                    6 => PassKind::Quiet,
                    _ => PassKind::Idle,
                };
                assert_eq!((fx.did(), fx.worker.midway()), (did, midway), "pass {n}");
                let answered = usize::from(n != 4 && n != 6);
                assert_eq!(claimable_pages(&fx) - pages, answered, "pass {n}");
            }
            let failed = [(entry.clone(), PortErrorKind::Unavailable)];
            assert_eq!(fx.store.faults_at(), failed, "the pending page read failed");
            let armed = *locked(&fx.clocked.fail_due);
            assert_eq!(armed, None, "the claimable page read failed");
            let read = |fx: &mut Fixture| (fx.did(), fx.worker.midway());
            assert_eq!(
                read(&mut fx),
                (PassKind::Idle, false),
                "pass 8: the scan ends at its last counted page"
            );
            fx.clocked.fail_summary.store(true, Ordering::SeqCst);
            assert_eq!(
                read(&mut fx),
                (PassKind::Idle, true),
                "pass 9: a failed read of the pending count leaves midway to the pages"
            );
            assert!(!fx.clocked.fail_summary.load(Ordering::SeqCst));
            fx.store.fail_read_of(entry, PortErrorKind::Unavailable);
            fx.worker.take_in();
            assert_eq!(fx.store.faults_at().len(), 2, "a take-in's page read fails");
            assert_eq!(
                read(&mut fx),
                (PassKind::Idle, true),
                "pass 10: the take-in's failed read is not carried into the pass"
            );
            fx.store.repeat_pages();
            assert_eq!(
                read(&mut fx),
                (PassKind::Idle, false),
                "pass 11: a pending page out of contract"
            );
            assert_eq!(
                fx.store.ran().repeated,
                1,
                "the page behind the cursor repeats"
            );

            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &["ci-2"]);
            let second = SourceId::new("ci-2").unwrap();
            standing(&fx, 0);
            standing(&fx, 1);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 2, "both tasks are refused at the bound");
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 2));
            let tail = fx.rig.take_in(arrival("tail"));
            fx.rig.ports.intake().push(&second, arrival("second"));
            let entry = IndexEntry::PendingSource(fx.rig.source.clone());
            let (store, fault) = (fx.store.clone(), entry.clone());
            fx.store
                .after_read(move || store.fail_read_of(fault, PortErrorKind::Unavailable));
            for _ in 0..2 {
                fx.store.after_read(|| {});
            }
            let pages = pending_pages(&fx);
            let took = fx.worker.take_in();
            assert_eq!(
                pending_pages(&fx) - pages,
                3,
                "two pages passed, then the page whose read fails"
            );
            let failed = [(entry, PortErrorKind::Unavailable)];
            assert_eq!(fx.store.faults_at(), failed, "behind the passed page");
            assert_eq!(took.stored, 1, "the second source's intake runs");
            assert_eq!(fx.rig.event(tail).task, None);
            let pages = pending_pages(&fx);
            assert_eq!(fx.worker.take_in().bound, 1);
            assert_eq!(pending_pages(&fx) - pages, 1, "the failed page alone");
            assert!(fx.rig.event(tail).task.is_some(), "is read again");
            fx.rig.ports.intake().push(&second, arrival("third"));
            assert_eq!(
                fx.worker.take_in().stored,
                1,
                "behind three pages of the first source, the last one taken, the second source's intake runs"
            );

            for (failing, midway) in [(1, false), (2, false), (3, true)] {
                let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
                let unmatched = |fx: &Fixture, n: usize| {
                    arrival(&format!("unmatched-{n}")).with_correlation_id(fx.rig.correlation())
                };
                for n in 0..129 {
                    fx.rig.take_in(unmatched(&fx, n));
                }
                for n in 129..160 {
                    let source = &fx.rig.source;
                    fx.rig.ports.intake().push(source, unmatched(&fx, n));
                }
                let entry = IndexEntry::PendingSource(fx.rig.source.clone());
                let (store, mut chunks) = (fx.store.clone(), 0);
                fx.store.record_commits(move |applied| {
                    if applied
                        .puts()
                        .iter()
                        .any(|put| matches!(put.key(), Key::Event(_)))
                    {
                        chunks += 1;
                        if chunks == failing {
                            store.fail_read_of(entry.clone(), PortErrorKind::Unavailable);
                        }
                    }
                });
                assert_eq!(fx.did(), PassKind::Idle);
                assert_eq!(pending_pages(&fx), 2, "one page read in each of two rounds");
                assert_eq!(
                    fx.store.faults_at().len(),
                    usize::from(!midway),
                    "round {failing}"
                );
                assert_eq!(
                    fx.worker.midway(),
                    midway,
                    "the read of round {failing} fails"
                );
            }

            for (paused, midway) in [(false, true), (true, false)] {
                let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
                for _ in 0..128 {
                    half_lease(&fx);
                }
                for n in 0..31 {
                    push_unmatched(&fx, n);
                }
                let mut pause = Scope::store(fx.rig.at());
                pause.paused_at = Some(fx.rig.at());
                let pause = Transaction::new().put(Record::Scope(pause), Expect::Absent);
                let (handle, mut pause, mut chunks) =
                    (fx.rig.worker_store(), paused.then_some(pause), 0);
                fx.store.record_commits(move |applied| {
                    let puts = applied.puts();
                    chunks +=
                        usize::from(puts.iter().any(|put| matches!(put.key(), Key::Event(_))));
                    if chunks == 2
                        && let Some(pause) = pause.take()
                    {
                        assert_eq!(handle.commit(pause), Ok(()));
                    }
                });
                let pages = claimable_pages(&fx);
                assert_eq!(fx.did(), PassKind::Idle);
                assert_eq!(
                    claimable_pages(&fx) - pages,
                    2,
                    "one page of half leases in each of two rounds"
                );
                assert_eq!(
                    fx.worker.midway(),
                    midway,
                    "paused {paused}: the second round's claim ends the pass at the pause"
                );
            }

            let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
            for n in 0..65 {
                let stored = arrival(&format!("stored-{n}"));
                fx.rig
                    .take_in(stored.with_correlation_id(fx.rig.correlation()));
            }
            for n in 0..31 {
                push_unmatched(&fx, n);
            }
            let bound = Timestamp::from_millis(START + LEASE_TERM_MS / 6);
            *locked(&fx.clocked.after_now) = Some(bound);
            assert_eq!(
                (fx.did(), fx.worker.midway()),
                (PassKind::Idle, true),
                "a pass whose rounds the clock's bound ends reads mid-way as any other"
            );
            let events = fx.rig.observer().scan(RecordKind::Event).unwrap().len();
            assert_eq!(
                (events, pending_pages(&fx)),
                (95, 1),
                "the bound ends the pass behind its first chunk, with the scan between two pages"
            );

            let causes = [
                "a failed pending page read",
                "a failed claimable page read",
                "a quiet pass",
            ];
            for (cause, name) in causes.into_iter().enumerate() {
                let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
                for _ in 0..67 {
                    half_lease(&fx);
                }
                assert_eq!((fx.did(), fx.worker.midway()), (PassKind::Idle, true));
                let entry = IndexEntry::PendingSource(fx.rig.source.clone());
                match cause {
                    0 => fx.store.fail_read_of(entry, PortErrorKind::Unavailable),
                    1 => *locked(&fx.clocked.fail_due) = Some(1),
                    _ => fx.clocked.fail_now.store(true, Ordering::SeqCst),
                }
                let pages = claimable_pages(&fx);
                let did = match cause {
                    2 => PassKind::Quiet,
                    _ => PassKind::Idle,
                };
                assert_eq!((fx.did(), fx.worker.midway()), (did, false), "{name}");
                let (read, failed) = (claimable_pages(&fx) - pages, fx.store.faults_at().len());
                assert_eq!((read, failed), [(1, 1), (0, 0), (0, 0)][cause], "{name}");
                for n in 1..=65 {
                    assert_eq!(fx.did(), PassKind::Idle, "{name}, pass {n} behind it");
                    assert_eq!(
                        fx.worker.midway(),
                        n != 65,
                        "{name}, pass {n} behind it: the pass that read false started the count again"
                    );
                }
            }
        }

        fn held(fx: &Fixture, source: &SourceId, n: u64) -> (TaskId, EventId) {
            fx.rig.ports.clock().set(Timestamp::from_millis(START + n));
            let key = format!("held-{n}");
            fx.rig.ports.intake().push(source, arrival(&key));
            let stored = fx.rig.kernel.intake(source, 8).unwrap().stored;
            let task = fx.rig.kernel.bind(stored[0]).unwrap().expect("a new task");
            fx.rig.other_worker().claim(task).unwrap();
            (task, stored[0])
        }

        fn event_reads(fx: &Fixture) -> usize {
            let gets = fx.store.gets();
            gets.iter()
                .filter(|key| matches!(key, Key::Event(_)))
                .count()
        }

        fn scan_pass<const N: usize>(
            fx: &mut Fixture,
            sources: [&SourceId; N],
        ) -> (PassKind, [usize; N], bool) {
            let entries = sources.map(|source| IndexEntry::PendingSource(source.clone()));
            let before = fx.store.page_reads().len();
            let did = fx.did();
            let reads = fx.store.page_reads().split_off(before);
            let pages = |entry| reads.iter().filter(|(read, _)| *read == entry).count();
            (did, entries.map(pages), fx.worker.midway())
        }

        #[test]
        fn a_pass_lists_64_pages_of_held_goal_events_and_the_next_claims_the_arrival_behind_them() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let source = fx.rig.source.clone();
            for n in 0..65 {
                held(&fx, &source, n);
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 65));
            let lone = fx.rig.take_in(arrival("lone"));
            let pass = |fx: &mut Fixture| {
                let read = event_reads(fx);
                let (did, [pages], midway) = scan_pass(fx, [&source]);
                (did, (pages, event_reads(fx) - read), midway)
            };
            assert_eq!(
                pass(&mut fx),
                (PassKind::Idle, (64, 0), true),
                "64 listings, no read of an event, and the scan between two pages"
            );
            assert_eq!(fx.rig.event(lone).task, None);
            assert_eq!(
                pass(&mut fx),
                (PassKind::Claimed, (2, 1), false),
                "the last held event's page, then the arrival's, whose event the bind reads"
            );
            let task = fx.rig.event(lone).task.expect("a bound arrival");
            assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
        }

        #[test]
        fn a_scan_past_goal_events_lists_its_pages_and_reads_no_event_s_record() {
            for resting in [3, 1] {
                let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
                let source = fx.rig.source.clone();
                for n in 0..3 {
                    if n < resting {
                        standing(&fx, n);
                    } else {
                        held(&fx, &source, n);
                    }
                }
                let counts = |fx: &Fixture| {
                    [
                        fx.clocked.pending_of_calls.load(Ordering::SeqCst),
                        fx.clocked.pending_record_reads.load(Ordering::SeqCst),
                        pending_pages(fx),
                        event_reads(fx),
                    ]
                };
                assert_eq!(fx.did(), PassKind::Idle);
                assert_eq!(notes(&fx) as u64, resting, "refused at the bound");
                let before = counts(&fx);
                assert_eq!(fx.did(), PassKind::Idle);
                let after = counts(&fx);
                let read: [usize; 4] = std::array::from_fn(|at| after[at] - before[at]);
                assert_eq!(
                    read,
                    [2, 0, 2, 0],
                    "{resting} of 3 passed by: the worker's listings, its record pages, the pages of the store beneath and the reads of an event"
                );
            }
        }

        #[test]
        fn a_page_with_an_arrival_ends_the_read_on_of_its_source_alone() {
            for (ahead, paused, expected) in [
                (3, false, (PassKind::Claimed, [2, 2], true)),
                (3, true, (PassKind::Idle, [2, 2], false)),
                (2, false, (PassKind::Claimed, [2, 2], true)),
                (2, true, (PassKind::Idle, [2, 2], false)),
            ] {
                let mut fx = Fixture::new(limits(200, LONG, 2), 0, &["ci-2"]);
                let (first, second) = (fx.rig.source.clone(), SourceId::new("ci-2").unwrap());
                for n in 0..3 {
                    held(&fx, &second, n);
                }
                for n in 0..ahead {
                    held(&fx, &first, n);
                }
                fx.rig.ports.clock().set(Timestamp::from_millis(START + 3));
                let lone = fx.rig.take_in(arrival("lone"));
                for n in 4..7 {
                    held(&fx, &first, n);
                }
                set_store_pause(&fx, paused);
                let (did, pages, _) = scan_pass(&mut fx, [&first, &second]);
                let bound = fx.rig.event(lone).task.is_some();
                assert_eq!(
                    (did, pages, bound),
                    expected,
                    "{ahead} held events ahead, paused {paused}: the first source ends at the arrival's page, the second at its last"
                );
            }
        }

        #[test]
        fn a_pass_reads_mid_way_by_the_scan_of_its_second_source_alone() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &["ci-2"]);
            let (first, second) = (fx.rig.source.clone(), SourceId::new("ci-2").unwrap());
            for n in 0..65 {
                held(&fx, &second, n);
            }
            for n in 0..2 {
                held(&fx, &first, n);
            }
            let read = [(); 3].map(|()| {
                let (did, pages, midway) = scan_pass(&mut fx, [&first, &second]);
                assert_eq!(did, PassKind::Idle);
                (pages, midway)
            });
            assert_eq!(
                read,
                [([2, 64], true), ([2, 1], false), ([2, 64], true)],
                "the first source's scan ends each pass at its last counted page, the second's at its 64th and then at its last"
            );
        }

        #[test]
        fn a_page_that_retires_an_event_ends_the_read_on() {
            let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            let source = fx.rig.source.clone();
            let rows: Vec<(TaskId, EventId)> = (0..7).map(|n| held(&fx, &source, n)).collect();
            let (task, event) = rows[2];
            fx.rig.other_worker().cancel_task(task).unwrap();
            let read = [(); 2].map(|()| {
                let (did, [pages], midway) = scan_pass(&mut fx, [&source]);
                assert_eq!(did, PassKind::Idle);
                (pages, fx.rig.event_status(event), midway)
            });
            assert_eq!(
                read,
                [
                    (2, EventStatus::Handled, true),
                    (2, EventStatus::Handled, false)
                ],
                "the first pass ends at the retired event's page and the second reads the two behind it"
            );
        }

        #[test]
        fn a_retire_leaves_an_event_whose_task_or_correlation_id_a_peer_changed() {
            for correlated in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
                let (task, event) = goal(&fx, 0);
                fx.rig.kernel.cancel_task(task).unwrap();
                let mut moved = fx.rig.event(event);
                if correlated {
                    moved.correlation_id = Some(fx.rig.correlation());
                } else {
                    moved.task = Some(goal(&fx, 1).0);
                }
                let put = peer_put(&fx.rig, Record::Event(moved.clone()));
                fx.store.after_get(Key::Task(task), put);
                assert_eq!(fx.worker.take_in().retired, 0, "correlated {correlated}");
                assert_eq!(
                    [Key::Task(task), Key::Event(event)].map(|key| fx.store.reads(&key)),
                    [1, 1],
                    "one read of the task, then one of the event behind the peer's put"
                );
                assert_eq!(fx.rig.event(event), moved);
            }
        }

        #[test]
        fn a_retire_that_answers_an_error_ends_the_read_on_at_its_page() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let source = fx.rig.source.clone();
            let tasks = [0, 1, 2].map(|n| held(&fx, &source, n).0);
            fx.store
                .fail_get_of(Key::Task(tasks[0]), PortErrorKind::Unavailable);
            assert_eq!(
                [(); 2].map(|()| scan_pass(&mut fx, [&source])),
                [(PassKind::Idle, [1], true), (PassKind::Idle, [2], false)],
                "the first pass ends at the page of the failed task read and keeps its cursor behind it"
            );
            assert_eq!(fx.store.ran().read_faults, 1, "the read failed");
            fx.store
                .fail_get_of(Key::Task(tasks[0]), PortErrorKind::Unavailable);
            let pages = pending_pages(&fx);
            fx.worker.take_in();
            assert_eq!(pending_pages(&fx) - pages, 1, "a take-in ends there too");
            assert_eq!(fx.store.ran().read_faults, 2, "the read failed again");

            for contended in [false, true] {
                let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
                let rows = [0, 1, 2, 3, 4].map(|n| held(&fx, &source, n));
                let (task, event) = rows[0];
                fx.rig.other_worker().cancel_task(task).unwrap();
                if contended {
                    contend(&fx, task);
                } else {
                    fx.store
                        .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
                }
                let attempts = fx.store.commit_attempts().len();
                let first = scan_pass(&mut fx, [&source]);
                let ran = fx.store.ran();
                if contended {
                    assert_eq!((ran.before_get, ran.before_commit), (1, 8), "each hook ran");
                    let conflict = Err(CommitError::Conflict(Key::Task(task)));
                    let tried = &fx.store.commit_attempts()[attempts..];
                    let conflicts = tried.iter().filter(|tried| **tried == conflict).count();
                    assert_eq!(conflicts, 8, "a Contended retire: {tried:?}");
                } else {
                    assert_eq!(ran.read_faults, 1, "the event's read failed");
                }
                assert_eq!(
                    (first, fx.store.reads(&Key::Task(rows[1].0))),
                    ((PassKind::Idle, [1], true), 1),
                    "contended {contended}: the pass ends at the failed retire's page and takes that page's other row"
                );
                assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
                assert_eq!(
                    scan_pass(&mut fx, [&source]),
                    (PassKind::Idle, [2], false),
                    "contended {contended}: the next pass lists the two pages behind it"
                );
            }
        }

        #[test]
        fn a_page_with_a_claimable_task_s_goal_event_ends_the_read_on_and_the_pass_claims() {
            use PassKind::{Claimed, Idle};
            let none: &[u64] = &[];
            for (standing, paused, expected) in [
                (none, false, [(Claimed, [1], false), (Claimed, [1], false)]),
                (
                    &[0, 1, 3],
                    false,
                    [(Claimed, [2], false), (Claimed, [1], false)],
                ),
                (none, true, [(Idle, [1], false), (Idle, [1], false)]),
            ] {
                let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
                let source = fx.rig.source.clone();
                for n in 0..5 {
                    if standing.contains(&n) {
                        held(&fx, &source, n);
                    } else {
                        goal(&fx, n);
                    }
                }
                fx.play(tod_seed(), |_| finisher());
                set_store_pause(&fx, paused);
                for pass in expected {
                    let claims = pass.0 == Claimed;
                    assert_eq!(
                        scan_pass(&mut fx, [&source]),
                        pass,
                        "{standing:?} of 5 held, paused {paused}: the pass ends at the page of the first pending task it reads"
                    );
                    if claims {
                        let [.., last] = [(); 3].map(|()| fx.did());
                        assert_eq!(last, PassKind::Ended(EndCause::Finished));
                    }
                }
            }
        }

        #[test]
        fn a_pending_task_under_a_live_lease_ends_the_read_on_and_the_pass_reads_mid_way() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let source = fx.rig.source.clone();
            let lease = fx.rig.leased_task("parked");
            let awaited = fx.rig.correlation();
            let wait = wait_on(awaited, START + 10 * LONG);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            fx.rig.kernel.commit_step(&lease, park).unwrap();
            settle(&fx, "done", awaited);
            for n in 1..3 {
                held(&fx, &source, n);
            }
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
            assert!(!fx.listed(lease.task), "its last holder's lease still runs");
            assert_eq!(
                [(); 2].map(|()| scan_pass(&mut fx, [&source])),
                [(PassKind::Idle, [1], true), (PassKind::Idle, [2], false)],
                "a pass with no claim ends at the pending task's page, and the next reads the two behind it"
            );
        }

        #[test]
        fn a_take_in_beside_a_held_run_reads_on_past_pending_tasks_goal_events_to_the_completion() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            fx.task("run");
            fx.play(tod_seed(), |_| Role::once(vec![Step::Hang]));
            fx.start();
            for n in 1..=65 {
                goal(&fx, n);
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 66));
            let lease = fx.rig.leased_task("parked");
            let awaited = fx.rig.correlation();
            let wait = wait_on(awaited, START + 10 * LONG);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            fx.rig.kernel.commit_step(&lease, park).unwrap();
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 67));
            fx.rig.take_in(arrival("done").with_correlation_id(awaited));
            let read = [1_000, 2_000].map(|at| {
                fx.at(at);
                let pages = pending_pages(&fx);
                assert_eq!(fx.did(), PassKind::Quiet, "the run is held at {at}");
                (pending_pages(&fx) - pages, fx.rig.wait(awaited).state)
            });
            assert_eq!(
                read,
                [(64, WaitState::Open), (4, WaitState::Completed)],
                "the run's own event and 63 pending tasks' ones, then two more, the waiting task's and the completion"
            );
        }

        #[test]
        fn a_later_round_s_take_ends_its_read_on_at_a_pending_task_s_goal_event() {
            let mut fx = Fixture::new(limits(200, LONG, 31), 0, &[]);
            let source = fx.rig.source.clone();
            for n in 0..62 {
                if n % 31 > 0 {
                    held(&fx, &source, n);
                    continue;
                }
                fx.rig.ports.clock().set(Timestamp::from_millis(START + n));
                let lease = fx.rig.leased_task(&format!("parked-{n}"));
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                settle(&fx, &format!("done-{n}"), awaited);
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 62));
            for n in 0..31 {
                push_unmatched(&fx, n);
            }
            let stored = |fx: &Fixture| fx.rig.observer().scan(RecordKind::Event).unwrap().len();
            let events = stored(&fx);
            let first = scan_pass(&mut fx, [&source]);
            assert_eq!(
                (first, stored(&fx) - events),
                ((PassKind::Idle, [2], true), 31),
                "two rounds store 30 arrivals and one, and each round's take ends at its page of a pending task's goal event and 30 held ones"
            );
            assert_eq!(
                scan_pass(&mut fx, [&source]),
                (PassKind::Idle, [1], false),
                "the next pass lists the page of the 31 arrivals"
            );
        }

        fn store_calls(fx: &Fixture) -> [usize; 2] {
            let store = &fx.store;
            let rows = store.gets().len() + store.lookups().len() + store.commit_attempts().len();
            let pages = store.page_reads().len() + store.due_read_indexes().len();
            let summaries = fx.clocked.summary_reads.load(Ordering::Relaxed);
            let clock = store.clock_reads();
            let waits = fx.clocked.wait_index_reads.load(Ordering::Relaxed);
            [clock, clock + rows + pages + summaries + waits]
        }

        #[test]
        fn store_calls_counts_completion_and_open_wait_listings() {
            let fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            let (task, _) = goal(&fx, 0);
            let id = fx.rig.correlation();
            let before = store_calls(&fx)[1];
            fx.clocked
                .pending_events_by_correlation(id, None, PageLimit::MAX)
                .unwrap();
            let after = store_calls(&fx)[1];
            fx.clocked
                .open_waits_of_task(task, None, PageLimit::MAX)
                .unwrap();
            assert_eq!((after - before, store_calls(&fx)[1] - after), (1, 1));
        }

        fn leased_goal(fx: &Fixture, n: u64, lease: impl Fn(&mut Task)) -> TaskId {
            let (task, _) = standing(fx, n);
            let (mut row, _) = fx.rig.task(task);
            row.grants_since_step = RESTART_BOUND - 1;
            lease(&mut row);
            fx.rig.put(Record::Task(row));
            task
        }

        #[test]
        fn a_page_with_a_run_out_task_s_goal_event_ends_the_read_on_and_the_pass_claims() {
            use PassKind::{Claimed, Idle};
            type Lease<'a> = &'a dyn Fn(&mut Task);
            type Read = ((PassKind, [usize; 1], bool), [usize; 2]);
            const ENDS: Read = ((Claimed, [1], false), [7, 20]);
            const PAUSED: Read = ((Idle, [1], false), [6, 16]);
            const READS_ON: Read = ((Claimed, [3], false), [7, 25]);
            let rest = tod_core::verbs::rest_ms(RESTART_BOUND);
            let now = START + rest + LEASE_TERM_MS;
            let until = |at: u64| Some(Timestamp::from_millis(at));
            let at_the_bound = |row: &mut Task, expiry: u64| {
                row.grants_since_step = RESTART_BOUND;
                row.lease_expires_at = until(expiry);
            };
            let legs: [(&str, Lease<'_>, Read); 8] = [
                ("ran out", &|_| {}, ENDS),
                ("ran out, the store paused", &|_| {}, PAUSED),
                ("rested", &|row| at_the_bound(row, now - rest - 1), ENDS),
                ("rests", &|row| at_the_bound(row, now - rest), READS_ON),
                (
                    "at its expiry",
                    &|row| row.lease_expires_at = until(now),
                    READS_ON,
                ),
                (
                    "runs",
                    &|row| row.lease_expires_at = until(now + 1),
                    READS_ON,
                ),
                ("no holder", &|row| row.lease_holder = None, READS_ON),
                ("waits", &|row| row.state = TaskState::Waiting, READS_ON),
            ];
            for (what, lease, expected) in legs {
                let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
                let source = fx.rig.source.clone();
                for n in 0..4 {
                    leased_goal(&fx, n, |row| {
                        row.lease_expires_at = until(now - 1);
                        lease(row);
                    });
                }
                let (behind, _) = goal(&fx, 4);
                fx.at(now - START);
                let claims = expected.0.0 == Claimed;
                set_store_pause(&fx, !claims);
                let before = store_calls(&fx);
                let pass = scan_pass(&mut fx, [&source]);
                let after = store_calls(&fx);
                let made: [usize; 2] = std::array::from_fn(|at| after[at] - before[at]);
                assert_eq!(
                    (pass, made),
                    expected,
                    "{what}: a pass beside two pages of such tasks and a claimable one behind them, its clock readings and its record store calls"
                );
                let claimed = fx.rig.task(behind).0.state == TaskState::Running;
                assert_eq!(claimed, claims, "{what}: the claim takes the task behind");
            }
        }

        #[test]
        fn a_later_round_s_take_ends_its_read_on_at_a_run_out_task_s_goal_event() {
            let mut fx = Fixture::new(limits(200, LONG, 31), 0, &[]);
            let source = fx.rig.source.clone();
            for n in 0..62 {
                if n % 31 > 0 {
                    held(&fx, &source, n);
                } else {
                    let task = leased_goal(&fx, n, |_| {});
                    contend(&fx, task);
                }
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 62));
            for n in 0..31 {
                push_unmatched(&fx, n);
            }
            let stored = |fx: &Fixture| fx.rig.observer().scan(RecordKind::Event).unwrap().len();
            let events = stored(&fx);
            let first = scan_pass(&mut fx, [&source]);
            assert_eq!(
                fx.store.ran().before_commit,
                16,
                "both claims are contended"
            );
            assert_eq!(
                (first, stored(&fx) - events),
                ((PassKind::Idle, [2], true), 31),
                "two rounds store 30 arrivals and one, and each round's take ends at its page of a run-out task's goal event and 30 held ones"
            );
            assert_eq!(
                scan_pass(&mut fx, [&source]),
                (PassKind::Claimed, [1], false),
                "the next pass lists the page of the 31 arrivals and claims a run-out task"
            );
        }

        #[test]
        fn a_take_in_beside_a_held_run_reads_on_past_run_out_tasks_goal_events() {
            let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            fx.task("run");
            fx.play(tod_seed(), |_| Role::once(vec![Step::Hang]));
            fx.start();
            for n in 1..5 {
                leased_goal(&fx, n, |_| {});
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 5));
            let lone = fx.rig.take_in(arrival("lone"));
            fx.at(1_000);
            let pages = pending_pages(&fx);
            assert_eq!(fx.did(), PassKind::Quiet, "the run is held");
            assert_eq!(
                (
                    pending_pages(&fx) - pages,
                    fx.rig.event(lone).task.is_some()
                ),
                (3, true),
                "the run's own event and four run-out tasks' ones, then the arrival, which the take-in binds"
            );
        }

        #[test]
        fn a_worker_whose_submits_are_refused_claims_each_run_out_task_once_and_then_waits() {
            let mut fx = Fixture::new(limits(200, LONG, 2), 0, &[]);
            let source = fx.rig.source.clone();
            for n in 0..4 {
                leased_goal(&fx, n, |row| row.grants_since_step = 1);
            }
            let claiming = [(); 4].map(|()| {
                let (did, [pages], _) = scan_pass(&mut fx, [&source]);
                assert_eq!(did, PassKind::Claimed);
                fx.runner
                    .fail_next(FailedCall::SubmitDropped, PortErrorKind::Refused);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::NotStarted));
                pages
            });
            assert_eq!(
                (claiming, scan_pass(&mut fx, [&source])),
                ([1, 1, 2, 2], (PassKind::Idle, [2], false)),
                "each claim's take ends at the first page of a task still to claim, and behind the fourth the pass ends idle and not mid-way, where the service takes an idle wait"
            );
        }

        #[test]
        fn a_pass_reads_on_past_goal_events_of_tasks_gone_finished_or_cancelled_at_half_a_lease() {
            for what in ["no row", "finished", "cancelled with half a lease"] {
                let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
                let source = fx.rig.source.clone();
                let (task, event) = goal(&fx, 0);
                let (mut row, _) = fx.rig.task(task);
                match what {
                    "no row" => {
                        let mut orphan = fx.rig.event(event);
                        orphan.task = Some(TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
                        fx.rig.put(Record::Event(orphan));
                        row.state = TaskState::Done;
                    }
                    "finished" => row.state = TaskState::Done,
                    _ => {
                        row.state = TaskState::Cancelled;
                        row.lease_expires_at = Some(Timestamp::from_millis(START - 2));
                    }
                }
                fx.rig.put(Record::Task(row));
                for n in 1..3 {
                    held(&fx, &source, n);
                }
                assert_eq!(
                    [(); 2].map(|()| scan_pass(&mut fx, [&source])),
                    [(PassKind::Idle, [3], false), (PassKind::Idle, [3], false)],
                    "{what}: the retire leaves the event, and each pass lists the two pages behind it"
                );
                assert_eq!(fx.rig.event_status(event), EventStatus::Pending, "{what}");
            }
        }

        #[test]
        fn a_later_round_s_take_reads_on_past_held_tasks_goal_events_to_the_arrivals_behind_them() {
            let mut fx = Fixture::new(limits(200, LONG, 31), 0, &[]);
            let source = fx.rig.source.clone();
            fx.rig.ports.clock().set(Timestamp::from_millis(START));
            let lease = fx.rig.leased_task("parked");
            let awaited = fx.rig.correlation();
            let wait = wait_on(awaited, START + 10 * LONG);
            let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            fx.rig.kernel.commit_step(&lease, park).unwrap();
            settle(&fx, "done", awaited);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
            for n in 1..62 {
                held(&fx, &source, n);
            }
            fx.rig.ports.clock().set(Timestamp::from_millis(START + 62));
            for n in 0..31 {
                push_unmatched(&fx, n);
            }
            let stored = |fx: &Fixture| fx.rig.observer().scan(RecordKind::Event).unwrap().len();
            let events = stored(&fx);
            let first = scan_pass(&mut fx, [&source]);
            assert_eq!(
                (first, stored(&fx) - events),
                ((PassKind::Idle, [3], false), 31),
                "the first round's take ends at the pending task's page, and the second round's lists the page of 31 held events and the page of the 31 arrivals behind it"
            );
        }

        #[test]
        fn a_seeking_pass_reads_on_past_a_cancelled_task_s_event_that_a_peer_handled() {
            let mut fx = Fixture::new(limits(200, LONG, 1), 0, &[]);
            let source = fx.rig.source.clone();
            let (task, event) = goal(&fx, 0);
            fx.rig.kernel.cancel_task(task).unwrap();
            for n in 1..3 {
                held(&fx, &source, n);
            }
            let mut handled = fx.rig.event(event);
            handled.status = EventStatus::Handled;
            let put = peer_put(&fx.rig, Record::Event(handled.clone()));
            fx.store.after_get(Key::Task(task), put);
            assert_eq!(
                scan_pass(&mut fx, [&source]),
                (PassKind::Idle, [3], false),
                "the retire leaves the event as the peer put it, and the pass lists the two pages behind it"
            );
            assert_eq!(fx.rig.event(event), handled);
        }

        #[test]
        fn an_end_of_one_source_s_read_on_leaves_the_next_source_its_listings() {
            use PassKind::{Claimed, Idle};
            for (end, expected) in [
                ("a pending task", (Claimed, [1, 2], false)),
                ("a failed retire", (Idle, [1, 2], false)),
                ("the 64th page", (Idle, [64, 2], true)),
            ] {
                let mut fx = Fixture::new(limits(200, LONG, 1), 0, &["ci-2"]);
                let (first, second) = (fx.rig.source.clone(), SourceId::new("ci-2").unwrap());
                for n in 0..2 {
                    held(&fx, &second, n);
                }
                match end {
                    "a pending task" => {
                        goal(&fx, 2);
                    }
                    "a failed retire" => {
                        let (task, _) = held(&fx, &first, 2);
                        fx.store
                            .fail_get_of(Key::Task(task), PortErrorKind::Unavailable);
                    }
                    _ => {
                        for n in 2..67 {
                            held(&fx, &first, n);
                        }
                    }
                }
                assert_eq!(
                    scan_pass(&mut fx, [&first, &second]),
                    expected,
                    "{end} ends the first source's read-on, and the pass lists the second source's two pages"
                );
            }
        }

        #[test]
        fn a_rest_that_ends_between_two_rounds_is_judged_by_the_reading_of_the_round_that_claims() {
            let mut fx = Fixture::new(limits(200, LONG, 64), 0, &[]);
            let (task, _) = standing(&fx, 0);
            assert_eq!(fx.did(), PassKind::Idle);
            assert_eq!(notes(&fx), 1, "the task is refused at the bound");
            fx.own.clock().set(Timestamp::from_millis(START + 1));
            for n in 0..30 {
                push_unmatched(&fx, n);
            }
            fx.rig.ports.intake().push(&fx.rig.source, arrival("late"));
            let end = START - 2 + tod_core::verbs::rest_ms(RESTART_BOUND);
            fx.at(end - START);
            *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(end + 1));
            assert_eq!(fx.did(), PassKind::Claimed);
            let tasks = fx.rig.observer().scan(RecordKind::Task).unwrap().len();
            assert_eq!(
                (fx.rig.task(task).0.grants_since_step, tasks),
                (RESTART_BOUND + 1, 2),
                "the first round passes the task at the pass's reading, the rest's last millisecond; the second round, whose chunk stored the late arrival, claims the task at its own reading"
            );
        }

        mod claim_behind_each_chunk {
            use super::super::super::*;
            use super::pending_pages as rests;
            use tod_core::ports::compute::Compute;
            use tod_core::ports::intake::{Arrival, Batch, Intake};
            use tod_core::ports::sandbox::COMMAND_V1;
            use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN, Position, SubjectId};
            use tod_core::verbs::ToolRequest;

            struct CountedReads {
                inner: Arc<dyn Intake>,
                reads: AtomicUsize,
                from: Mutex<Vec<SourceId>>,
                maxes: Mutex<Vec<usize>>,
                short: AtomicUsize,
                later: Mutex<Option<(InMemoryRecordStore, Timestamp)>>,
                acks: AtomicUsize,
                fail_ack: AtomicUsize,
                lasts: AtomicUsize,
                fail_lasts: AtomicUsize,
                at_last: Mutex<Option<Box<dyn FnOnce() + Send>>>,
            }

            impl Intake for CountedReads {
                fn read(
                    &self,
                    source: &SourceId,
                    after: Position,
                    max: usize,
                ) -> Result<Batch, PortError> {
                    let read = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
                    locked(&self.from).push(source.clone());
                    locked(&self.maxes).push(max);
                    let short = read == self.short.load(Ordering::SeqCst);
                    if short && let Some((clock, at)) = locked(&self.later).take() {
                        clock.set(at);
                    }
                    self.inner.read(source, after, if short { 1 } else { max })
                }

                fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
                    let ack = self.acks.fetch_add(1, Ordering::SeqCst) + 1;
                    if ack == self.fail_ack.load(Ordering::SeqCst) {
                        let kind = PortErrorKind::Unavailable;
                        return Err(PortError::new(kind, "an armed ack failure"));
                    }
                    self.inner.ack(source, through)
                }

                fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                    self.lasts.fetch_add(1, Ordering::SeqCst);
                    let left = self.fail_lasts.load(Ordering::SeqCst);
                    let read = if left > 0 {
                        self.fail_lasts.store(left - 1, Ordering::SeqCst);
                        let kind = PortErrorKind::Unavailable;
                        Err(PortError::new(kind, "an armed last failure"))
                    } else {
                        self.inner.last(source)
                    };
                    if let Some(hook) = locked(&self.at_last).take() {
                        hook();
                    }
                    read
                }
            }

            struct Missed {
                inner: Arc<dyn BlobStore>,
                missing: Mutex<Vec<(ContentHash, usize)>>,
            }

            impl BlobStore for Missed {
                fn put(
                    &self,
                    compartment: CompartmentId,
                    bytes: &[u8],
                ) -> Result<ContentHash, PortError> {
                    self.inner.put(compartment, bytes)
                }

                fn get(
                    &self,
                    compartment: CompartmentId,
                    hash: &ContentHash,
                ) -> Result<Option<Vec<u8>>, PortError> {
                    let mut missing = locked(&self.missing);
                    let armed =
                        |(named, left): &&mut (ContentHash, usize)| named == hash && *left > 0;
                    match missing.iter_mut().find(armed) {
                        Some((_, left)) => {
                            *left -= 1;
                            Ok(None)
                        }
                        None => self.inner.get(compartment, hash),
                    }
                }
            }

            fn counted() -> (Fixture, Arc<CountedReads>) {
                counted_over(&[])
            }

            fn counted_over(extra: &[&str]) -> (Fixture, Arc<CountedReads>) {
                let (fx, intake, _) = counted_missing(extra);
                (fx, intake)
            }

            fn counted_missing(extra: &[&str]) -> (Fixture, Arc<CountedReads>, Arc<Missed>) {
                let mut fx = Fixture::new(limits(200, LONG, 64), 0, extra);
                let mut ports = fx.own.ports();
                ports.record_store = fx.clocked.clone();
                ports.destination = fx.destination.clone();
                let blobs = Arc::new(Missed {
                    inner: fx.blobs.clone(),
                    missing: Mutex::new(Vec::new()),
                });
                ports.blob_store = blobs.clone();
                let intake = Arc::new(CountedReads {
                    inner: ports.intake.clone(),
                    reads: AtomicUsize::new(0),
                    from: Mutex::new(Vec::new()),
                    maxes: Mutex::new(Vec::new()),
                    short: AtomicUsize::new(0),
                    later: Mutex::new(None),
                    acks: AtomicUsize::new(0),
                    fail_ack: AtomicUsize::new(0),
                    lasts: AtomicUsize::new(0),
                    fail_lasts: AtomicUsize::new(0),
                    at_last: Mutex::new(None),
                });
                ports.intake = intake.clone();
                let mut sources: Vec<_> = extra.iter().map(|n| SourceId::new(n).unwrap()).collect();
                sources.push(fx.rig.source.clone());
                let limits = limits(200, LONG, 64);
                fx.worker = Worker::new(ports, fx.logged.clone(), sources, limits).unwrap();
                fx.play(tod_seed(), |_| finisher());
                (fx, intake, blobs)
            }

            fn short_read(fx: &Fixture, intake: &CountedReads, nth: usize, later: u64) {
                let at = intake.reads.load(Ordering::SeqCst) + nth;
                intake.short.store(at, Ordering::SeqCst);
                let moved = Timestamp::from_millis(fx.now() + later);
                *locked(&intake.later) = Some((fx.rig.worker_store(), moved));
            }

            fn oversized(fx: &Fixture, key: &str) -> Arrival {
                let count = u128::try_from(MAX_BODY_LEN / 16 + 1).unwrap();
                let subjects = (0..count).map(|draw| SubjectId::mint(fx.rig.at(), draw).unwrap());
                let kind = EventKind::new("build").unwrap();
                let key = DeliveryKey::new(key).unwrap();
                Arrival::new(key, kind, subjects.collect(), b"oversized".to_vec())
            }

            /// `CountedReads::ack` returns `Unavailable` on its `nth` call after `fail_ack`.
            fn fail_ack(intake: &CountedReads, nth: usize) {
                let at = intake.acks.load(Ordering::SeqCst) + nth;
                intake.fail_ack.store(at, Ordering::SeqCst);
            }

            fn position(fx: &Fixture) -> u64 {
                cursor(fx, &fx.rig.source)
            }

            fn cursor(fx: &Fixture, source: &SourceId) -> u64 {
                match fx.rig.row(&Key::SourceCursor(source.clone())).into_record() {
                    Record::SourceCursor(cursor) => cursor.position.get(),
                    other => panic!("{other:?} under a cursor key"),
                }
            }

            fn handled(fx: &mut Fixture, key: &str) {
                let event = fx.rig.take_in(arrival(key));
                let task = fx.rig.kernel.bind(event).unwrap().expect("a new task");
                assert_eq!(fx.did(), PassKind::Claimed, "the claim of {key}");
                assert_eq!(fx.did(), PassKind::Started, "the start of {key}");
                let read = turn(fx.did(), RequestKind::WakeContext);
                assert_eq!(read.refused, None, "the wake context of {key}");
                let finished = PassKind::Ended(EndCause::Finished);
                assert_eq!(fx.did(), finished, "the finish of {key}");
                assert_eq!(fx.rig.task(task).0.state, TaskState::Done, "{key}");
                let status = fx.rig.event_status(event);
                assert_eq!(status, EventStatus::Handled, "the event of {key}");
            }

            fn push(fx: &Fixture, key: &str, count: usize) -> u64 {
                let mut last = 0;
                for _ in 0..count {
                    last = fx
                        .rig
                        .ports
                        .intake()
                        .push(&fx.rig.source, arrival(key))
                        .get();
                }
                last
            }

            fn seeking_pass(
                fx: &mut Fixture,
                intake: &CountedReads,
            ) -> (usize, u64, PassKind, usize, usize) {
                let reads = intake.reads.load(Ordering::SeqCst);
                let (at, pages) = (position(fx), rests(fx));
                let claims = super::claimable_pages(fx);
                let did = fx.did();
                let reads = intake.reads.load(Ordering::SeqCst) - reads;
                let claims = super::claimable_pages(fx) - claims;
                (reads, position(fx) - at, did, rests(fx) - pages, claims)
            }

            #[test]
            fn a_seeking_pass_claims_behind_each_chunk_and_stops_at_64_deliveries() {
                use PassKind::{Claimed, Idle};
                let (mut fx, intake) = counted();
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(
                    read,
                    (1, 0, Idle, 1, 1),
                    "an empty spool, no task claimable"
                );

                let (mut fx, intake) = counted();
                let ready = fx.task("ready");
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(
                    read,
                    (1, 0, Claimed, 1, 1),
                    "an empty spool, a task claimable"
                );
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Running);

                let (mut fx, intake) = counted();
                push(&fx, "new", 1);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (1, 1, Claimed, 1, 1), "one new key");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 10);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (2, 10, Idle, 1, 1), "10 repeats, no task claimable");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 100);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (3, 64, Idle, 1, 1), "100 repeats, no task claimable");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 40);
                push(&fx, "new", 1);
                push(&fx, "seen", 60);
                let read = seeking_pass(&mut fx, &intake);
                let what = "40 repeats, one new key, 60 repeats";
                assert_eq!(read, (2, 60, Claimed, 2, 2), "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let ready = fx.task("ready");
                push(&fx, "seen", 100);
                let read = seeking_pass(&mut fx, &intake);
                let what = "100 repeats while a task is claimable";
                assert_eq!(read, (1, 30, Claimed, 1, 1), "{what}");
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Running, "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 10);
                fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a read of the intake that fails, no task claimable";
                assert_eq!(read, (1, 0, Idle, 1, 1), "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let ready = fx.task("ready");
                push(&fx, "seen", 10);
                fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a read of the intake that fails, a task claimable";
                assert_eq!(read, (1, 0, Claimed, 1, 1), "{what}");
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Running, "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let ready = fx.task("ready");
                super::set_store_pause(&fx, true);
                push(&fx, "seen", 100);
                let read = seeking_pass(&mut fx, &intake);
                let what = "100 repeats while a task is claimable under a pause";
                assert_eq!(read, (1, 30, Idle, 1, 1), "{what}");
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Pending, "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 30);
                push(&fx, "new", 1);
                fail_ack(&intake, 2);
                let read = seeking_pass(&mut fx, &intake);
                let what = "30 repeats, then one new key whose acknowledgement fails";
                assert_eq!(read, (2, 31, Claimed, 2, 2), "{what}");
                let acks = intake.acks.load(Ordering::SeqCst);
                assert_eq!(
                    acks,
                    intake.fail_ack.load(Ordering::SeqCst),
                    "{what}: the last ack"
                );

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 70);
                fail_ack(&intake, 2);
                let read = seeking_pass(&mut fx, &intake);
                let what = "70 repeats, the second chunk's acknowledgement fails";
                assert_eq!(read, (2, 60, Idle, 1, 1), "{what}");
                let acks = intake.acks.load(Ordering::SeqCst);
                assert_eq!(
                    acks,
                    intake.fail_ack.load(Ordering::SeqCst),
                    "{what}: the last ack"
                );
            }

            #[test]
            fn a_round_takes_a_chunk_of_each_open_source() {
                let (mut fx, intake) = counted_over(&["side"]);
                let side = SourceId::new("side").unwrap();
                handled(&mut fx, "seen");
                push(&fx, "seen", 100);
                let (side_at, from) = (cursor(&fx, &side), locked(&intake.from).len());
                let read = seeking_pass(&mut fx, &intake);
                let what = "an empty source ahead of 100 repeats";
                assert_eq!(read, (4, 64, PassKind::Idle, 1, 1), "{what}");
                let rig = fx.rig.source.clone();
                let order = [side.clone(), rig.clone(), rig.clone(), rig];
                assert_eq!(locked(&intake.from)[from..], order, "{what}");
                assert_eq!(cursor(&fx, &side), side_at, "{what}");

                fx.rig.ports.intake().push(&side, arrival("side-seen"));
                assert_eq!(fx.did(), PassKind::Claimed);
                super::finish(&mut fx, 1);
                for _ in 0..100 {
                    fx.rig.ports.intake().push(&side, arrival("side-seen"));
                }
                push(&fx, "seen", 100);
                let side_at = cursor(&fx, &side);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (6, 64, PassKind::Idle, 1, 1));
                assert_eq!(cursor(&fx, &side) - side_at, 64);
            }

            #[test]
            fn a_due_wait_is_held_at_the_first_rest_and_ends_completed_by_its_completion_in_the_next_chunk()
             {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let ahead = fx.now() - START + 1_000;
                let wait = wait_on(awaited, START + ahead);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                push(&fx, "seen", 30);
                let done = arrival("done").with_correlation_id(awaited);
                let last = fx.rig.ports.intake().push(&fx.rig.source, done).get();
                fx.at(ahead);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a due wait behind 30 repeats and its completion";
                let state = fx.rig.wait(awaited).state;
                let expected = ((3, 31, PassKind::Idle, 2, 2), WaitState::Completed);
                assert_eq!((read, state), expected, "{what}");
                assert_eq!(position(&fx), last, "the pass took the completion in");
            }

            fn waiting(fx: &Fixture, key: &str, ahead: u64) -> (TaskId, CorrelationId) {
                let lease = fx.rig.leased_task(key);
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, fx.now() + ahead);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                (lease.task, awaited)
            }

            fn due_wait(fx: &Fixture) -> CorrelationId {
                let (_, awaited) = waiting(fx, "parked", 1_000);
                fx.at(fx.now() - START + 1_000);
                awaited
            }

            fn repeats(fx: &Fixture, source: &SourceId, count: u64) {
                for _ in 0..count {
                    fx.rig.ports.intake().push(source, arrival("seen"));
                }
            }

            fn first_seen(fx: &mut Fixture, source: &SourceId) {
                repeats(fx, source, 1);
                assert_eq!(fx.did(), PassKind::Claimed);
                super::finish(fx, 1);
            }

            #[test]
            fn a_failed_last_holds_the_timeout_and_is_told_by_the_source_s_health() {
                let (mut fx, intake) = counted();
                let (_, first) = waiting(&fx, "first", 1_000);
                let awaited = [first, due_wait(&fx)];
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let mut read = Vec::new();
                for _ in 0..2 {
                    fx.did();
                    let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                    let failure = health.last_failure.map(|failure| failure.reason().clone());
                    let unreadable = health.state == HealthState::Unreadable;
                    let states = awaited.map(|awaited| fx.rig.wait(awaited).state);
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    read.push((states, asked, unreadable, failure));
                }
                let failed = PortError::new(PortErrorKind::Unavailable, "an armed last failure");
                let expected = [
                    ([WaitState::Open; 2], 1, true, Some(failed)),
                    ([WaitState::TimedOut; 2], 2, false, None),
                ];
                assert_eq!(read, expected);

                let (mut fx, intake) = counted();
                let awaited = due_wait(&fx);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let cursor = Key::SourceCursor(fx.rig.source.clone());
                let moved = bump_row(fx.rig.worker_store(), cursor);
                *locked(&intake.at_last) = Some(Box::new(moved));
                fx.did();
                let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                let read = (fx.rig.wait(awaited).state, health.state);
                let what = "a cursor that moves inside the failed call";
                assert_eq!(read, (WaitState::Open, HealthState::Unreadable), "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                push(&fx, "seen", 100);
                super::arrive(&fx, "answer", awaited);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                for expected in [WaitState::Open, WaitState::Completed] {
                    fx.did();
                    let state = fx.rig.wait(awaited).state;
                    assert_eq!(state, expected, "a failed call makes no note");
                }

                let (mut fx, intake) = counted_over(&["side"]);
                let side = SourceId::new("side").unwrap();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                let end = push(&fx, "seen", 64);
                fx.did();
                assert_eq!(position(&fx), end, "the pass reaches the note it made");
                let read = |fx: &Fixture| {
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    (fx.rig.wait(awaited).state, asked)
                };
                assert_eq!(read(&fx), (WaitState::Open, 2));
                intake.fail_lasts.store(2, Ordering::SeqCst);
                fx.did();
                assert_eq!(read(&fx), (WaitState::Open, 4), "the note is reached");
                for source in [&fx.rig.source, &side] {
                    let health = fx.rig.kernel.intake_health(source).unwrap();
                    assert_eq!(health.state, HealthState::Unreadable, "{source:?}");
                }
                let tail = push(&fx, "seen", 100);
                fx.did();
                assert!(position(&fx) < tail, "the pass ends ahead of the new end");
                assert_eq!(read(&fx), (WaitState::TimedOut, 6));

                for failing in [0, 1] {
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    let awaited = due_wait(&fx);
                    push(&fx, "seen", 30);
                    push(&fx, "new", 1);
                    intake.fail_lasts.store(failing, Ordering::SeqCst);
                    fx.did();
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    let read = (fx.rig.wait(awaited).state, asked);
                    let what = "two reads of the due page in one pass, failing calls";
                    assert_eq!(read, (WaitState::TimedOut, 2), "{what}: {failing}");
                }

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                due_wait(&fx);
                push(&fx, "seen", 2);
                push(&fx, "edge", 1);
                let refused = oversized(&fx, "refused");
                fx.rig.ports.intake().push(&fx.rig.source, refused);
                let (from, dated) = (locked(&intake.maxes).len(), fx.now());
                short_read(&fx, &intake, 2, 1_000);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                fx.did();
                let maxes = locked(&intake.maxes)[from..].to_vec();
                assert_eq!(maxes, [30, 3, 30, 2], "the kept prefix is dropped");
                let edge = DeliveryKey::new("edge").unwrap();
                let edge = DeliveryId::new(fx.rig.source.clone(), edge);
                let row = fx.rig.observer().event_by_delivery(&edge).unwrap();
                let Some(Record::Event(edge)) = row.map(Versioned::into_record) else {
                    panic!("the pass stores the new key");
                };
                assert_eq!(edge.created_at.as_millis(), dated + 1_000);
            }

            #[test]
            fn a_due_wait_beside_an_unread_source_times_out_with_no_call_of_last() {
                use WaitState::{Open, TimedOut};
                let ends = ["a failed read", "a refused head", "an invalid commit"];
                for (noted, end) in ends.map(|end| [(false, end), (true, end)]).concat() {
                    let what = format!("noted ahead: {noted}, {end}");
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    let awaited = due_wait(&fx);
                    if noted {
                        push(&fx, "seen", 64);
                        fx.did();
                        assert_eq!(fx.rig.wait(awaited).state, WaitState::Open, "{what}");
                    }
                    let (source, spool) = (&fx.rig.source, fx.rig.ports.intake());
                    match end {
                        "a failed read" => spool.fail_next_reads(source, 3),
                        "a refused head" => {
                            spool.push(source, oversized(&fx, "refused"));
                        }
                        "an invalid commit" => {}
                        other => panic!("no plant stands for {other}"),
                    }
                    super::arrive(&fx, "answer", awaited);
                    let due = fx.now() - START;
                    for (past, state) in [(1, Open), (29_999, Open), (30_000, TimedOut)] {
                        fx.at(due + past);
                        fx.clocked
                            .refuse_commit
                            .store(end == ends[2], Ordering::SeqCst);
                        fx.did();
                        let asked = intake.lasts.load(Ordering::SeqCst);
                        let read = (fx.rig.wait(awaited).state, asked);
                        assert_eq!(read, (state, usize::from(noted)), "{what}, {past} ms past");
                    }
                }
            }

            #[test]
            fn a_chunk_whose_acknowledgement_fails_counts_as_reached() {
                let unanswered = [WaitState::TimedOut].as_slice();
                let answered = [WaitState::Open, WaitState::Completed].as_slice();
                for (is_answered, states) in [(false, unanswered), (true, answered)] {
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    let awaited = due_wait(&fx);
                    push(&fx, "seen", 30);
                    if is_answered {
                        super::arrive(&fx, "answer", awaited);
                    }
                    fail_ack(&intake, 1);
                    for expected in states {
                        fx.did();
                        let state = fx.rig.wait(awaited).state;
                        assert_eq!(state, *expected, "an answer behind: {is_answered}");
                    }
                }

                for seeking in [true, false] {
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    let awaited = due_wait(&fx);
                    push(&fx, "seen", 30);
                    super::arrive(&fx, "answer", awaited);
                    let at = position(&fx);
                    for _ in 0..8 {
                        let cursor = Key::SourceCursor(fx.rig.source.clone());
                        let handle = fx.rig.worker_store();
                        fx.store.before_commit(bump_row(handle, cursor));
                    }
                    let mut read = Vec::new();
                    for _ in 0..2 {
                        if seeking {
                            fx.did();
                        } else {
                            fx.worker.take_in();
                        }
                        let asked = intake.lasts.load(Ordering::SeqCst);
                        read.push((fx.rig.wait(awaited).state, position(&fx), asked));
                    }
                    let asked = 1 + usize::from(seeking);
                    let expected = [
                        (WaitState::Open, at, 1),
                        (WaitState::Completed, at + 31, asked),
                    ];
                    let what = "a take that ends ahead of its commit, in a seeking pass";
                    assert_eq!(read, expected, "{what}: {seeking}");
                    assert_eq!(fx.store.ran().before_commit, 8, "{what}");
                }

                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                super::contend(&fx, fx.rig.wait(awaited).task);
                let mut read = Vec::new();
                for pass in 0..3 {
                    for _ in 0..8 * usize::from(pass == 1) {
                        let cursor = Key::SourceCursor(fx.rig.source.clone());
                        fx.store
                            .before_commit(bump_row(fx.rig.worker_store(), cursor));
                    }
                    fx.worker.take_in();
                    read.push(fx.rig.wait(awaited).state);
                }
                let what = "a take that loses its commit behind a take that reached the note";
                let states = [WaitState::Open, WaitState::Open, WaitState::TimedOut];
                assert_eq!(read, states, "{what}");
            }

            #[test]
            fn a_due_wait_times_out_once_the_take_reaches_the_position_of_its_first_due_sight() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let (_, awaited) = waiting(&fx, "parked", 1_000);
                let mut read = Vec::new();
                for (count, moved) in [(0, 0), (100, 1_000), (100, 0), (100, 0)] {
                    push(&fx, "seen", count);
                    super::stepped(&mut fx, moved);
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    read.push((fx.rig.wait(awaited).state, asked));
                }
                let open = |asked| (WaitState::Open, asked);
                let expected = [open(0), open(1), open(2), (WaitState::TimedOut, 3)];
                assert_eq!(read, expected);

                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                push(&fx, "seen", 100);
                for expected in [WaitState::Open, WaitState::TimedOut] {
                    fx.worker.take_in();
                    let state = fx.rig.wait(awaited).state;
                    assert_eq!(state, expected, "take-ins of 64 deliveries");
                }

                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                let task = fx.rig.wait(awaited).task;
                super::contend(&fx, task);
                fx.worker.take_in();
                let conflict = Err(CommitError::Conflict(Key::Task(task)));
                let attempts = fx.store.commit_attempts();
                let refused = attempts.iter().filter(|tried| **tried == conflict).count();
                assert_eq!((refused, fx.rig.wait(awaited).state), (8, WaitState::Open));
                let end = push(&fx, "seen", 100);
                fx.worker.take_in();
                assert!(position(&fx) < end, "the take ends ahead of the new end");
                let state = fx.rig.wait(awaited).state;
                assert_eq!(
                    state,
                    WaitState::TimedOut,
                    "a refused timeout keeps the note"
                );

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let (_, awaited) = waiting(&fx, "parked", 1_000);
                push(&fx, "seen", 30);
                push(&fx, "new", 1);
                let ahead = push(&fx, "seen", 34);
                super::arrive(&fx, "answer", awaited);
                short_read(&fx, &intake, 2, 1_000);
                fx.did();
                assert!(position(&fx) < ahead, "the pass leaves the answer unread");
                let asked = intake.lasts.load(Ordering::SeqCst);
                let read = (fx.rig.wait(awaited).state, asked);
                assert_eq!(read, (WaitState::Open, 1), "due at the second read");
                fx.worker.take_in();
                assert_eq!(fx.rig.wait(awaited).state, WaitState::Completed);

                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                for nth in 0..64 {
                    waiting(&fx, &format!("page-{nth}"), 1_000);
                }
                let (_, awaited) = waiting(&fx, "parked", 1_001);
                fx.at(fx.now() - START + 1_001);
                push(&fx, "seen", 130);
                super::arrive(&fx, "answer", awaited);
                let mut read = Vec::new();
                for _ in 0..3 {
                    fx.worker.take_in();
                    read.push(fx.rig.wait(awaited).state);
                }
                let states = [WaitState::Open, WaitState::Open, WaitState::Completed];
                assert_eq!(read, states, "on the due walk's second page");

                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                let (other, _) = waiting(&fx, "other", LONG);
                let awaited = due_wait(&fx);
                let side = SourceId::new("side").unwrap();
                let (compartment, at) = (CompartmentId::of(fx.rig.scope), fx.rig.at());
                let cursor =
                    SourceCursor::new(side.clone(), STALE_AFTER_MS, fx.rig.scope, compartment, at);
                fx.rig.put(Record::SourceCursor(cursor));
                let done = arrival("done").with_correlation_id(awaited);
                fx.rig.ports.intake().push(&side, done);
                let offered = fx.rig.kernel.intake(&side, 8).unwrap().stored[0];
                let mut moved = fx.rig.event(offered);
                moved.task = Some(other);
                let rebound = peer_put(&fx.rig, Record::Event(moved));
                fx.store.before_get(Key::Wait(awaited), rebound);
                push(&fx, "seen", 100);
                super::arrive(&fx, "answer", awaited);
                for expected in [WaitState::Open, WaitState::Completed] {
                    fx.worker.take_in();
                    let state = fx.rig.wait(awaited).state;
                    assert_eq!(state, expected, "behind a refused offer");
                }
            }

            #[test]
            fn a_due_wait_is_held_for_the_one_source_of_two_that_holds_its_answer() {
                for (name, other) in [("side", "ci"), ("ci", "side")] {
                    for failing in [0, 1] {
                        let (mut fx, _) = counted_over(&["side"]);
                        let source = SourceId::new(name).unwrap();
                        first_seen(&mut fx, &source);
                        let awaited = due_wait(&fx);
                        repeats(&fx, &source, 30);
                        let done = arrival("answer").with_correlation_id(awaited);
                        fx.rig.ports.intake().push(&source, done);
                        let other = SourceId::new(other).unwrap();
                        fx.rig.ports.intake().fail_next_reads(&other, failing);
                        fx.did();
                        let what =
                            format!("the answer at {name}, failing reads beside it: {failing}");
                        assert_eq!(fx.rig.wait(awaited).state, WaitState::Completed, "{what}");
                    }
                }

                let (mut fx, _) = counted_over(&["side"]);
                let side = SourceId::new("side").unwrap();
                first_seen(&mut fx, &side);
                handled(&mut fx, "seen");
                repeats(&fx, &side, 100);
                fx.worker.take_in();
                fx.worker.take_in();
                let awaited = due_wait(&fx);
                push(&fx, "seen", 70);
                super::arrive(&fx, "answer", awaited);
                for expected in [WaitState::Open, WaitState::Completed] {
                    fx.worker.take_in();
                    let state = fx.rig.wait(awaited).state;
                    assert_eq!(state, expected, "beside a source at a higher position");
                }
            }

            #[test]
            fn a_later_round_settles_a_wait_by_the_answer_at_its_second_source() {
                let (mut fx, intake) = counted_over(&["side"]);
                let side = SourceId::new("side").unwrap();
                first_seen(&mut fx, &side);
                handled(&mut fx, "seen");
                let (_, awaited) = waiting(&fx, "parked", LONG);
                repeats(&fx, &side, 40);
                push(&fx, "seen", 30);
                super::arrive(&fx, "answer", awaited);
                let read = seeking_pass(&mut fx, &intake);
                let expected = ((6, 31, PassKind::Idle, 2, 2), WaitState::Completed);
                assert_eq!((read, fx.rig.wait(awaited).state), expected);
            }

            fn parked_call(fx: &Fixture, key: &str) -> (TaskId, CorrelationId) {
                let lease = fx.rig.leased_task(key);
                let request = ToolRequest::new(vec![COMMAND_V1, 7]);
                let job = fx.rig.kernel.run_tool(&lease, request).unwrap();
                let park = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                (lease.task, job)
            }

            fn lost_call(
                extra: &[&str],
                ahead: u64,
            ) -> (Fixture, Arc<CountedReads>, TaskId, CorrelationId) {
                let (mut fx, intake) = counted_over(extra);
                for name in extra {
                    let source = SourceId::new(name).unwrap();
                    first_seen(&mut fx, &source);
                    repeats(&fx, &source, 100);
                    fx.worker.take_in();
                    fx.worker.take_in();
                }
                let (task, job) = lose_call(&mut fx, ahead);
                (fx, intake, task, job)
            }

            fn lose_call(fx: &mut Fixture, ahead: u64) -> (TaskId, CorrelationId) {
                handled(fx, "seen");
                let (task, job) = parked_call(fx, "call");
                let deadline = fx.rig.wait(job).deadline;
                let due = deadline.as_millis() - START;
                fx.at(due - ahead - 31_000);
                fx.worker.take_in();
                fx.at(due - ahead);
                let compute = fx.rig.ports.compute();
                compute.reap(deadline);
                assert_eq!(compute.live(), [], "the instance ended at its limit");
                (task, job)
            }

            fn lost_beside(fx: &Fixture, first: CorrelationId, minted: u64) -> CorrelationId {
                fx.rig.ports.clock().set(Timestamp::from_millis(minted));
                let (_, job) = parked_call(fx, "second");
                assert_eq!(job > first, minted > START, "the order of the two notes");
                fx.rig.ports.compute().reap(fx.rig.wait(job).deadline);
                job
            }

            fn taken<const N: usize>(
                fx: &mut Fixture,
                jobs: [CorrelationId; N],
                takes: usize,
            ) -> Vec<[WaitState; N]> {
                let mut read = Vec::new();
                for _ in 0..takes {
                    fx.worker.take_in();
                    read.push(jobs.map(|job| fx.rig.wait(job).state));
                }
                read
            }

            fn gone_call(ahead: u64) -> (Fixture, TaskId, CorrelationId) {
                let (fx, _, task, job) = lost_call(&[], ahead);
                push(&fx, "seen", 64);
                super::arrive(&fx, "answer", job);
                (fx, task, job)
            }

            fn walking_pass(fx: &mut Fixture, job: CorrelationId) -> (WaitState, [usize; 4]) {
                let counts = |fx: &Fixture| {
                    let waits = fx.store.reads(&Key::Wait(job));
                    let walks = fx.store.due_reads(DueIndex::OpenWaitDeadline);
                    let claims = super::claimable_pages(fx);
                    [waits, walks, claims, fx.store.clock_reads()]
                };
                let before = counts(fx);
                fx.did();
                let after = counts(fx);
                let read = std::array::from_fn(|at| after[at] - before[at]);
                (fx.rig.wait(job).state, read)
            }

            #[test]
            fn a_held_wait_of_a_gone_call_is_left_open_by_the_walk_of_open_calls() {
                let (mut fx, _, job) = gone_call(0);
                let mut ended = fx.rig.wait(job);
                ended.state = WaitState::Cancelled;
                fx.rig.put(Record::Wait(ended));
                let (_, [waits, walks, claims, base]) = walking_pass(&mut fx, job);
                assert_eq!([waits, walks, claims], [0, 2, 1], "the walk lists no row");
                let attempts = |count: usize| [1 + count, 2, 1, base + count];

                for past in [0, 1] {
                    let (mut fx, _, job) = gone_call(0);
                    fx.at(fx.now() - START + past);
                    let read = walking_pass(&mut fx, job);
                    let what = "one attempt of the cancel, ms past the deadline";
                    assert_eq!(read, (WaitState::Open, attempts(1)), "{what}: {past}");
                    fx.did();
                    let key = DeliveryKey::new("answer").unwrap();
                    let delivery = DeliveryId::new(fx.rig.source.clone(), key);
                    let row = fx.rig.observer().event_by_delivery(&delivery).unwrap();
                    let Some(Record::Event(answer)) = row.map(Versioned::into_record) else {
                        panic!("the second pass stores the answer");
                    };
                    let ended = (fx.rig.wait(job).state, answer.status);
                    let expected = (WaitState::Completed, EventStatus::Handled);
                    assert_eq!(ended, expected, "{what}: {past}");
                }

                let (mut fx, _, _, job) = lost_call(&[], 1);
                let (state, [waits, walks, claims, _]) = walking_pass(&mut fx, job);
                let read = (state, [waits, walks, claims]);
                let what = "a still clock 1 ms ahead of the deadline, nothing unread";
                assert_eq!(read, (WaitState::Cancelled, [2, 2, 1]), "{what}");

                let (fx, _, _, job) = lost_call(&[], 1);
                let base = unlisted(fx, job);
                let attempts = |count: usize| [1 + count, 2, 1, base + count];
                for moved in ["behind the walk's reading", "behind a conflict", "never"] {
                    let (mut fx, _, task, job) = lost_call(&[], 1);
                    let deadline = fx.rig.wait(job).deadline;
                    let (records, store) = (fx.rig.worker_store(), fx.store.clone());
                    let bump = bump_row(fx.rig.worker_store(), Key::Task(task));
                    let pass = move || records.set(deadline);
                    let (hook, conflicts): (Box<dyn FnOnce() + Send>, usize) = match moved {
                        "behind the walk's reading" => (Box::new(pass), 0),
                        "behind a conflict" => {
                            let conflict = move || {
                                bump();
                                pass();
                            };
                            (Box::new(move || store.before_commit(conflict)), 1)
                        }
                        "never" => {
                            let fail = move || store.fail_next_clock(PortErrorKind::Unavailable);
                            (Box::new(fail), 0)
                        }
                        other => panic!("no plant stands for {other}"),
                    };
                    fx.store.before_get(Key::Wait(job), hook);
                    let read = walking_pass(&mut fx, job);
                    let what =
                        format!("a walk begun 1 ms ahead of the deadline, which passes {moved}");
                    let expected = (WaitState::Open, attempts(1 + conflicts));
                    assert_eq!(read, expected, "{what}");
                    let lost = Err(CommitError::Conflict(Key::Task(task)));
                    let attempts = fx.store.commit_attempts();
                    let refused = attempts.iter().filter(|tried| **tried == lost).count();
                    let ran = fx.store.ran();
                    let ran = (ran.before_get, ran.before_commit, refused);
                    assert_eq!(ran, (1, conflicts, conflicts), "{what}");
                    super::arrive(&fx, "answer", job);
                    fx.did();
                    assert_eq!(fx.rig.wait(job).state, WaitState::Completed, "{what}");
                }
            }

            fn unlisted(mut fx: Fixture, job: CorrelationId) -> usize {
                let mut ended = fx.rig.wait(job);
                ended.state = WaitState::Cancelled;
                fx.rig.put(Record::Wait(ended));
                let (_, [waits, walks, claims, base]) = walking_pass(&mut fx, job);
                assert_eq!([waits, walks, claims], [0, 2, 1], "the walk lists no row");
                base
            }

            fn answer(fx: &Fixture) -> Option<EventStatus> {
                let key = DeliveryKey::new("answer").unwrap();
                let delivery = DeliveryId::new(fx.rig.source.clone(), key);
                let row = fx.rig.observer().event_by_delivery(&delivery).unwrap()?;
                match row.into_record() {
                    Record::Event(event) => Some(event.status),
                    other => panic!("{other:?} under a delivery id"),
                }
            }

            fn states(fx: &mut Fixture, job: CorrelationId, passes: usize) -> Vec<WaitState> {
                let mut read = Vec::new();
                for _ in 0..passes {
                    fx.did();
                    read.push(fx.rig.wait(job).state);
                }
                read
            }

            fn kept_call() -> (Fixture, CorrelationId) {
                let (fx, _, _, job) = kept_missing(1);
                (fx, job)
            }

            fn kept_missing(ahead: u64) -> (Fixture, Arc<Missed>, TaskId, CorrelationId) {
                let (mut fx, _, blobs) = counted_missing(&[]);
                let (task, job) = lose_call(&mut fx, ahead);
                push(&fx, "seen", 40);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open]);
                (fx, blobs, task, job)
            }

            fn two_kept() -> (Fixture, [CorrelationId; 2]) {
                let (mut fx, _, _, first) = lost_call(&[], 1);
                let jobs = [first, lost_beside(&fx, first, START + 1)];
                push(&fx, "seen", 100);
                assert_eq!(taken(&mut fx, jobs, 1), [[WaitState::Open; 2]]);
                (fx, jobs)
            }

            fn scope_reads(fx: &Fixture) -> usize {
                fx.store.reads(&Key::Scope(ScopeId::STORE))
            }

            #[test]
            fn a_gone_call_s_wait_stays_open_for_its_answer_behind_two_chunks() {
                let (fx, _, job) = gone_call(1);
                let base = unlisted(fx, job);
                let (mut fx, _, job) = gone_call(1);
                let read = walking_pass(&mut fx, job);
                assert_eq!(read, (WaitState::Open, [1, 2, 1, base]));
                assert_eq!(answer(&fx), None, "the first pass leaves the answer unread");
                assert_eq!(states(&mut fx, job, 1), [WaitState::Completed]);
                assert_eq!(answer(&fx), Some(EventStatus::Handled));
                let before = scope_reads(&fx);
                fx.worker.take_in();
                let what = "the note of the answered wait is gone";
                assert_eq!(scope_reads(&fx) - before, 0, "{what}");
            }

            #[test]
            fn a_gone_call_with_no_answer_is_cancelled_once_the_take_reaches_its_note() {
                let (mut fx, _, _, job) = lost_call(&[], 1);
                push(&fx, "seen", 40);
                let mut read = Vec::new();
                for _ in 0..2 {
                    let (state, [waits, walks, claims, _]) = walking_pass(&mut fx, job);
                    read.push((state, [waits, walks, claims]));
                }
                let first = (WaitState::Open, [1, 2, 1]);
                assert_eq!(read, [first, (WaitState::Cancelled, [3, 1, 1])]);

                let (mut fx, intake, _, job) = lost_call(&[], 1);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let read = states(&mut fx, job, 1);
                let asked = intake.lasts.load(Ordering::SeqCst);
                let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                let what = "nothing unread, the one call of `last` failing";
                let expected = (vec![WaitState::Open], 1, HealthState::Unreadable);
                assert_eq!((read, asked, health.state), expected, "{what}");
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open], "{what}");
                let asked = intake.lasts.load(Ordering::SeqCst);
                assert_eq!(asked, 1, "the failed call left no note");

                let (mut fx, _, _, job) = lost_call(&[], 1);
                push(&fx, "seen", 100);
                let read = taken(&mut fx, [job], 2);
                let expected = [[WaitState::Open], [WaitState::Cancelled]];
                assert_eq!(read, expected, "take-ins of 64");

                let (mut fx, intake, _, first) = lost_call(&[], 1);
                let second = lost_beside(&fx, first, START + 1);
                push(&fx, "seen", 40);
                let mut read = Vec::new();
                for _ in 0..2 {
                    fx.did();
                    let ended = [first, second].map(|job| fx.rig.wait(job).state);
                    read.push((ended, intake.lasts.load(Ordering::SeqCst)));
                }
                let open = ([WaitState::Open; 2], 2);
                assert_eq!(read, [open, ([WaitState::Cancelled; 2], 3)], "two calls");
            }

            #[test]
            fn an_answer_appended_behind_the_ask_for_another_row_is_waited_for() {
                let (mut fx, intake, _, first) = lost_call(&[], 1);
                let second = lost_beside(&fx, first, START + 1);
                let (peer, source) = (fx.rig.ports.worker(), fx.rig.source.clone());
                let done = arrival("answer").with_correlation_id(second);
                let append = move || {
                    peer.intake().push(&source, done);
                };
                *locked(&intake.at_last) = Some(Box::new(append));
                let read = taken(&mut fx, [first, second], 2);
                use WaitState::{Cancelled, Completed, Open};
                assert_eq!(read, [[Cancelled, Open], [Cancelled, Completed]]);
            }

            #[test]
            fn a_kept_wait_keeps_the_positions_of_its_first_sight_across_a_period_of_the_walk() {
                let (mut fx, intake, _, job) = lost_call(&[], 40_000);
                push(&fx, "seen", 100);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open]);
                fx.at(fx.now() - START + 30_000);
                push(&fx, "seen", 64);
                let (state, [_, walks, ..]) = walking_pass(&mut fx, job);
                let read = (state, walks, intake.lasts.load(Ordering::SeqCst));
                let what = "a second walk, whose row of the kept wait asks no `last`";
                assert_eq!(read, (WaitState::Open, 2, 2), "{what}");
                assert_eq!(states(&mut fx, job, 1), [WaitState::Cancelled]);

                let (mut fx, intake, _, job) = lost_call(&[], 40_000);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open]);
                fx.at(fx.now() - START + 30_000);
                let what = "the walk behind a failed call of `last`";
                assert_eq!(states(&mut fx, job, 1), [WaitState::Cancelled], "{what}");
            }

            #[test]
            fn a_kept_wait_is_cancelled_behind_the_store_s_pause_and_its_note_leaves() {
                let (mut fx, job) = kept_call();
                super::set_store_pause(&fx, true);
                let before = scope_reads(&fx);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open], "paused");
                assert_eq!(scope_reads(&fx) - before, 1, "in the paused pass");
                super::set_store_pause(&fx, false);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Cancelled], "resumed");
                super::set_store_pause(&fx, true);
                let before = scope_reads(&fx);
                fx.worker.take_in();
                let what = "the walk at rest with no wait kept";
                assert_eq!(scope_reads(&fx) - before, 0, "{what}");
            }

            #[test]
            fn a_failed_read_ahead_of_the_kept_waits_serves_none_and_keeps_each_note() {
                let index = DueIndex::OpenWaitDeadline;
                for (failing, scope) in [("the scope row", 1), ("the clock", 0)] {
                    let (mut fx, job) = kept_call();
                    let counts = |fx: &Fixture| {
                        let loads = fx.store.reads(&Key::Wait(job));
                        let ran = fx.store.ran();
                        let faults = ran.clock_faults;
                        [scope_reads(fx), loads, fx.store.due_reads(index), faults]
                    };
                    if scope == 1 {
                        let row = Key::Scope(ScopeId::STORE);
                        fx.store.fail_get_of(row, PortErrorKind::Unavailable);
                    } else {
                        let [first, second, third] = [(); 3].map(|()| fx.store.clone());
                        let fail = move || third.fail_next_clock(PortErrorKind::Unavailable);
                        let behind_due_page = move || second.after_read(fail);
                        fx.store
                            .after_read(move || first.after_read(behind_due_page));
                    }
                    let mut read = Vec::new();
                    for _ in 0..2 {
                        let before = counts(&fx);
                        let state = taken(&mut fx, [job], 1)[0][0];
                        let after = counts(&fx);
                        let calls: [usize; 4] = std::array::from_fn(|at| after[at] - before[at]);
                        read.push((state, calls[0], calls[1] > 0, calls[2], calls[3]));
                    }
                    let failed = (WaitState::Open, scope, false, 1, 1 - scope);
                    let served = (WaitState::Cancelled, 1, true, 1, 0);
                    let what = "scope reads, a load of the wait, due pages, clock faults";
                    assert_eq!(read, [failed, served], "{failing} fails: {what}");
                }
            }

            #[test]
            fn a_row_that_is_clear_deferred_or_due_leaves_no_note_of_the_walk() {
                use WaitState::{Cancelled, Completed, Open};
                let calls = |fx: &Fixture, intake: &CountedReads| {
                    [scope_reads(fx), intake.lasts.load(Ordering::SeqCst)]
                };
                let step = |fx: &mut Fixture, intake: &CountedReads, job| {
                    let before = calls(fx, intake);
                    let state = taken(fx, [job], 1)[0][0];
                    let after = calls(fx, intake);
                    (state, after[0] - before[0], after[1] - before[1])
                };

                let (mut fx, intake, _, job) = lost_call(&[], 1);
                let read = [(); 2].map(|()| step(&mut fx, &intake, job));
                let what = "a clear pass that cancels: states, scope reads, calls of `last`";
                assert_eq!(read, [(Cancelled, 1, 1), (Cancelled, 0, 0)], "{what}");

                let (mut fx, intake, _, job) = lost_call(&[], 1);
                let store = fx.store.clone();
                let fail = move || store.fail_next_clock(PortErrorKind::Unavailable);
                fx.store.before_get(Key::Wait(job), fail);
                let read = step(&mut fx, &intake, job);
                let what = "a clear pass whose cancel fails";
                assert_eq!(
                    (read, fx.store.ran().before_get),
                    ((Open, 1, 1), 1),
                    "{what}"
                );
                push(&fx, "seen", 64);
                super::arrive(&fx, "answer", job);
                let read = [(); 2].map(|()| step(&mut fx, &intake, job));
                assert_eq!(read, [(Open, 0, 0), (Completed, 0, 0)], "{what}");

                let (mut fx, intake, _, job) = lost_call(&[], 1);
                let (other, _) = waiting(&fx, "other", LONG);
                let done = arrival("answer").with_correlation_id(job);
                let event = fx.rig.take_in(done);
                let mut moved = fx.rig.event(event);
                moved.task = Some(other);
                let rebound = peer_put(&fx.rig, Record::Event(moved));
                fx.store.before_get(Key::Wait(job), rebound);
                fx.store
                    .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
                push(&fx, "seen", 200);
                let read = [(); 2].map(|()| step(&mut fx, &intake, job));
                let what = "a page row whose completion the take deferred";
                assert_eq!(read, [(Open, 1, 0), (Open, 0, 0)], "{what}");
                assert_eq!(fx.rig.event(event).task, Some(other), "{what}");

                let (mut fx, intake, _, job) = lost_call(&[], 0);
                push(&fx, "seen", 100);
                super::arrive(&fx, "answer", job);
                let read = [(); 2].map(|()| step(&mut fx, &intake, job));
                let what = "a page row at its deadline, whose one ask is the due walk's";
                assert_eq!(read, [(Open, 1, 1), (Completed, 0, 0)], "{what}");
            }

            #[test]
            fn a_note_taken_with_no_source_read_fills_once_the_source_reads() {
                use WaitState::{Cancelled, Open};
                let (mut fx, intake, _, job) = lost_call(&[], 1);
                push(&fx, "seen", 100);
                fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                let read = taken(&mut fx, [job], 1);
                let asked = intake.lasts.load(Ordering::SeqCst);
                let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                let expected = (vec![[Open]], 0, HealthState::Unreadable);
                let what = "the one source unread, so no source is asked";
                assert_eq!((read, asked, health.state), expected, "{what}");
                assert_eq!(taken(&mut fx, [job], 2), [[Open], [Cancelled]], "{what}");
            }

            #[test]
            fn a_gone_call_s_wait_stays_open_for_each_source_of_two() {
                use WaitState::{Cancelled, Completed, Open};
                let (mut fx, _, _, job) = lost_call(&["side"], 1);
                push(&fx, "seen", 95);
                let done = arrival("answer").with_correlation_id(job);
                let at = fx.rig.ports.intake().push(&fx.rig.source, done).get();
                let side = cursor(&fx, &SourceId::new("side").unwrap());
                assert!(side >= at, "the other source stands higher");
                let read = states(&mut fx, job, 2);
                assert_eq!(read, [Open, Completed], "behind 95 repeats");

                for name in ["side", "ci"] {
                    let source = SourceId::new(name).unwrap();
                    let (mut fx, _, _, job) = lost_call(&["side"], 1);
                    let done = arrival("answer").with_correlation_id(job);
                    fx.rig.ports.intake().push(&source, done);
                    fx.rig.ports.intake().fail_next_reads(&source, 2);
                    let read = states(&mut fx, job, 3);
                    let what = "the answer where two reads fail";
                    assert_eq!(read, [Open, Open, Completed], "{what}: {name}");

                    let (mut fx, _, _, job) = lost_call(&["side"], 1);
                    repeats(&fx, &source, 40);
                    fx.rig.ports.intake().fail_next_reads(&source, 1);
                    let read = states(&mut fx, job, 3);
                    let what = "no answer, 40 repeats where one read fails";
                    assert_eq!(read, [Open, Open, Cancelled], "{what}: {name}");

                    let (mut fx, _, _, job) = lost_call(&["side"], 1);
                    repeats(&fx, &source, 64);
                    let done = arrival("answer").with_correlation_id(job);
                    fx.rig.ports.intake().push(&source, done);
                    assert_eq!(states(&mut fx, job, 1), [Open], "{name}");
                    fx.rig.ports.intake().fail_next_reads(&source, 1);
                    let read = states(&mut fx, job, 2);
                    let what = "the answer where the read behind the note fails";
                    assert_eq!(read, [Open, Completed], "{what}: {name}");
                }
            }

            #[test]
            fn a_kept_wait_that_falls_due_is_held_from_its_due_sight() {
                use WaitState::{Completed, Open, TimedOut};
                for (is_answered, expected) in
                    [(false, [TimedOut].as_slice()), (true, &[Open, Completed])]
                {
                    let (mut fx, job) = kept_call();
                    if is_answered {
                        push(&fx, "seen", 64);
                        super::arrive(&fx, "answer", job);
                    }
                    fx.at(fx.now() - START + 1);
                    let read = states(&mut fx, job, expected.len());
                    let what = "at the deadline, an answer pushed ahead of it";
                    assert_eq!(read, expected, "{what}: {is_answered}");
                }
            }

            #[test]
            fn an_answer_pushed_behind_the_first_sight_does_not_hold_the_cancel() {
                let (mut fx, job) = kept_call();
                push(&fx, "seen", 64);
                super::arrive(&fx, "answer", job);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Cancelled]);
                assert_eq!(answer(&fx), None, "the answer stands unread");
            }

            #[test]
            fn a_later_round_that_reaches_the_note_leaves_the_cancel_to_the_next_pass() {
                let (mut fx, _, _, job) = lost_call(&[], 1);
                let doomed = fx.task("doomed");
                fx.rig.kernel.cancel_task(doomed).unwrap();
                push(&fx, "seen", 40);
                let late = arrival("late").with_task(doomed);
                fx.rig.ports.intake().push(&fx.rig.source, late);
                let pages = rests(&fx);
                assert_eq!(states(&mut fx, job, 1), [WaitState::Open]);
                assert_eq!(rests(&fx) - pages, 2, "the second round stores an event");
                assert_eq!(states(&mut fx, job, 1), [WaitState::Cancelled]);
            }

            #[test]
            fn a_kept_wait_outlasts_a_failed_read_of_its_row_and_a_deferred_completion() {
                let (mut fx, job) = kept_call();
                fx.store
                    .fail_get_of(Key::Wait(job), PortErrorKind::Unavailable);
                let read = states(&mut fx, job, 2);
                assert_eq!(read, [WaitState::Open, WaitState::Cancelled]);

                let (mut fx, job) = kept_call();
                let (other, _) = waiting(&fx, "other", LONG);
                let done = arrival("answer").with_correlation_id(job);
                let event = fx.rig.take_in(done);
                let mut moved = fx.rig.event(event);
                moved.task = Some(other);
                let rebound = peer_put(&fx.rig, Record::Event(moved));
                fx.store.before_get(Key::Wait(job), rebound);
                fx.store
                    .fail_get_of(Key::Event(event), PortErrorKind::Unavailable);
                let read = states(&mut fx, job, 1);
                let what = "a peer moves the deferred completion ahead of the search";
                assert_eq!(read, [WaitState::Open], "{what}");
                assert_eq!(fx.rig.event(event).task, Some(other), "{what}");
            }

            /// The fixture uses `fx.rig.put` to simulate a peer changing a wait's `deadline` after `settle_due_page` notes the
            /// wait. The kernel's own verbs leave the `deadline` of a stored wait unchanged.
            fn moved_past_its_due_note(
                is_answered: bool,
            ) -> (Fixture, Arc<CountedReads>, CorrelationId) {
                use WaitState::Open;
                let (mut fx, intake, _, job) = lost_call(&[], 1);
                push(&fx, "seen", 100);
                fx.at(fx.now() - START + 1);
                assert_eq!(taken(&mut fx, [job], 1), [[Open]], "due and held");
                let mut moved = fx.rig.wait(job);
                moved.deadline = Timestamp::from_millis(fx.now() + 60_000);
                fx.rig.put(Record::Wait(moved));
                push(&fx, "seen", 128);
                if is_answered {
                    super::arrive(&fx, "answer", job);
                }
                fx.at(fx.now() - START + 30_000);
                intake.lasts.store(0, Ordering::SeqCst);
                (fx, intake, job)
            }

            #[test]
            fn a_failed_last_at_the_first_sight_flags_no_note_of_the_hold() {
                use WaitState::{Completed, Open};
                let (mut fx, intake, job) = moved_past_its_due_note(true);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let mut read = taken(&mut fx, [job], 1);
                let what = "a peer moves the deadline and the walk's one call of `last` fails";
                let asks = [&intake.lasts, &intake.fail_lasts];
                let asked = asks.map(|count| count.load(Ordering::SeqCst));
                assert_eq!(asked, [1, 0], "{what}: asked, and left to fail");
                read.extend(taken(&mut fx, [job], 2));
                assert_eq!(read, [[Open], [Open], [Completed]], "{what}");
                let asked = intake.lasts.load(Ordering::SeqCst);
                assert_eq!(asked, 1, "{what}: no note is served");
            }

            #[test]
            fn the_walk_notes_anew_a_wait_that_the_hold_has_noted() {
                use WaitState::{Cancelled, Completed, Open};
                for (is_answered, ended) in [(true, Completed), (false, Cancelled)] {
                    let (mut fx, intake, job) = moved_past_its_due_note(is_answered);
                    let mut read = taken(&mut fx, [job], 1);
                    let what = "a peer moves the deadline and the walk's call of `last` answers";
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    assert_eq!(asked, 1, "{what}: {is_answered}");
                    read.extend(taken(&mut fx, [job], 2));
                    assert_eq!(read, [[Open], [Open], [ended]], "{what}: {is_answered}");
                }
            }

            #[test]
            fn a_wait_whose_deadline_moved_is_held_from_its_new_due_sight() {
                use WaitState::{Completed, Open, TimedOut};
                for (is_answered, ended) in [(true, Completed), (false, TimedOut)] {
                    let (mut fx, _, job) = moved_past_its_due_note(is_answered);
                    fx.at(fx.now() - START + 30_000);
                    let read = taken(&mut fx, [job], 3);
                    let what = "the clock moves straight to the new deadline";
                    assert_eq!(read, [[Open], [Open], [ended]], "{what}: {is_answered}");
                }

                let (mut fx, intake, job) = moved_past_its_due_note(true);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let mut read = taken(&mut fx, [job], 1);
                let left = intake.fail_lasts.load(Ordering::SeqCst);
                let what = "the walk's one call of `last` ahead of the new deadline fails";
                assert_eq!(left, 0, "{what}");
                fx.at(fx.now() - START + 30_000);
                read.extend(taken(&mut fx, [job], 2));
                assert_eq!(read, [[Open], [Open], [Completed]], "{what}");
            }

            #[test]
            fn each_kept_wait_is_served_by_its_own_note() {
                use WaitState::{Cancelled, Completed, Open, TimedOut};
                for minted in [START - 1, START + 1] {
                    let (mut fx, intake, _, first) = lost_call(&[], 1);
                    let second = lost_beside(&fx, first, minted);
                    push(&fx, "seen", 100);
                    let (peer, source) = (fx.rig.ports.worker(), fx.rig.source.clone());
                    let done = arrival("answer").with_correlation_id(second);
                    let append = move || {
                        for _ in 0..63 {
                            peer.intake().push(&source, arrival("seen"));
                        }
                        peer.intake().push(&source, done);
                    };
                    *locked(&intake.at_last) = Some(Box::new(append));
                    let read = taken(&mut fx, [first, second], 3);
                    let expected = [[Open, Open], [Cancelled, Open], [Cancelled, Completed]];
                    assert_eq!(
                        read, expected,
                        "64 deliveries between the two notes: {minted}"
                    );
                }

                let (mut fx, jobs) = two_kept();
                fx.at(fx.now() - START + 1);
                push(&fx, "seen", 64);
                let read = taken(&mut fx, jobs, 2);
                let expected = [[Open, Cancelled], [TimedOut, Cancelled]];
                assert_eq!(read, expected, "the first falls due ahead of the second");

                let (mut fx, jobs) = two_kept();
                fx.store
                    .fail_get_of(Key::Wait(jobs[0]), PortErrorKind::Unavailable);
                let read = taken(&mut fx, jobs, 2);
                let expected = [[Open, Cancelled], [Cancelled, Cancelled]];
                assert_eq!(read, expected, "the load of the first fails once");
            }

            #[test]
            fn a_failed_last_holds_the_row_or_the_service_that_asked() {
                use WaitState::{Cancelled, Completed, Open};
                for (failures, expected) in [(1, [Open, Cancelled]), (2, [Open, Open])] {
                    let (mut fx, intake, _, first) = lost_call(&[], 1);
                    let second = lost_beside(&fx, first, START + 1);
                    intake.fail_lasts.store(failures, Ordering::SeqCst);
                    let cursor = Key::SourceCursor(fx.rig.source.clone());
                    let before = fx.rig.row(&cursor).version();
                    let read = taken(&mut fx, [first, second], 1);
                    let moves = fx.rig.row(&cursor).version() - before;
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    let expected = (vec![expected], 2, 1 + failures as u64);
                    let what = "the take moves the cursor, and each failed call moves it";
                    assert_eq!((read, asked, moves), expected, "{what}: {failures}");
                }

                let (mut fx, intake, _, job) = lost_call(&["side"], 1);
                let side = SourceId::new("side").unwrap();
                repeats(&fx, &side, 95);
                let done = arrival("answer").with_correlation_id(job);
                fx.rig.ports.intake().push(&side, done);
                fx.rig.ports.intake().fail_next_reads(&side, 1);
                assert_eq!(taken(&mut fx, [job], 1), [[Open]], "one source unread");
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let read = taken(&mut fx, [job], 1);
                let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                let left = intake.fail_lasts.load(Ordering::SeqCst);
                let expected = (vec![[Open]], 0, HealthState::Unreadable);
                let what = "the service of a note that lacks the answer's source";
                assert_eq!((read, left, health.state), expected, "{what}");
                assert_eq!(taken(&mut fx, [job], 1), [[Completed]], "{what}");
            }

            #[test]
            fn a_kept_wait_whose_serve_fails_is_met_anew_by_the_walk_s_next_period() {
                use WaitState::{Cancelled, Open};
                let (mut fx, blobs, task, job) = kept_missing(1);
                let compute = fx.rig.ports.compute();
                let instance = compute.provision(task, fx.rig.wait(job).deadline);
                assert!(instance.is_ok(), "{instance:?}");
                let command = ContentHash::of(&[COMMAND_V1, 7]);
                locked(&blobs.missing).push((command, 1));
                let index = DueIndex::OpenWaitDeadline;
                let before = fx.store.due_reads(index);
                let lost = fx.worker.take_in().lost;
                let read = (lost, fx.store.due_reads(index) - before);
                let what = "an instance stands again and its command reads absent";
                assert_eq!(read, (vec![Key::Wait(job)], 1), "{what}, the walk at rest");
                assert_eq!(fx.rig.wait(job).state, Open, "{what}");
                assert_eq!(locked(&blobs.missing)[..], [(command, 0)], "{what}");

                let (mut fx, blobs, task, job) = kept_missing(40_000);
                let compute = fx.rig.ports.compute();
                let instance = compute.provision(task, fx.rig.wait(job).deadline);
                assert!(instance.is_ok(), "{instance:?}");
                locked(&blobs.missing).push((command, 2));
                fx.at(fx.now() - START + 30_000);
                let read = (fx.worker.take_in().lost, fx.rig.wait(job).state);
                let what = "the page of the same take-in serves the wait again";
                assert_eq!(read, (vec![Key::Wait(job)], Open), "{what}");
                assert_eq!(locked(&blobs.missing)[..], [(command, 0)], "{what}");

                let (mut fx, _, task, job) = kept_missing(40_000);
                let store = fx.store.clone();
                let fail = move || store.fail_get_of(Key::Task(task), PortErrorKind::Unavailable);
                fx.store.after_get(Key::Wait(job), fail);
                let mut reads = Vec::new();
                for _ in 0..2 {
                    let before = scope_reads(&fx);
                    let read = taken(&mut fx, [job], 1);
                    reads.push((read, scope_reads(&fx) - before));
                }
                let what = "the read of the task fails behind the load of the wait";
                assert_eq!(reads, [(vec![[Open]], 1), (vec![[Open]], 0)], "{what}");
                fx.at(fx.now() - START + 30_000);
                assert_eq!(taken(&mut fx, [job], 1), [[Cancelled]], "{what}");
            }

            #[test]
            fn the_note_of_an_answered_wait_stays_until_every_source_has_read() {
                let (mut fx, intake, _, job) = lost_call(&["side"], 1);
                push(&fx, "seen", 64);
                super::arrive(&fx, "answer", job);
                let side = SourceId::new("side").unwrap();
                fx.rig.ports.intake().fail_next_reads(&side, 3);
                use WaitState::{Completed, Open};
                assert_eq!(taken(&mut fx, [job], 2), [[Open], [Completed]]);
                let mut calls = Vec::new();
                for _ in 0..3 {
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    let before = scope_reads(&fx);
                    fx.worker.take_in();
                    let asked = intake.lasts.load(Ordering::SeqCst) - asked;
                    calls.push((scope_reads(&fx) - before, asked));
                }
                let what = "one source unread, then both read, then no note";
                assert_eq!(calls, [(1, 1), (1, 2), (0, 0)], "{what}");
            }

            #[test]
            fn one_take_in_serves_every_reached_wait_past_a_page_and_past_a_later_pause() {
                let (mut fx, _, _, first) = lost_call(&[], 1);
                let mut jobs = vec![first];
                for n in 0..64 {
                    let (_, job) = parked_call(&fx, &format!("beside-{n}"));
                    jobs.push(job);
                }
                for job in &jobs {
                    fx.rig.ports.compute().reap(fx.rig.wait(*job).deadline);
                }
                push(&fx, "seen", 200);
                let count = |fx: &Fixture, state: WaitState| {
                    let stands = |job: &&CorrelationId| fx.rig.wait(**job).state == state;
                    jobs.iter().filter(stands).count()
                };
                for _ in 0..3 {
                    fx.worker.take_in();
                }
                assert_eq!(count(&fx, WaitState::Open), 65, "each wait is kept");
                let at = fx.rig.observer().now().unwrap();
                let mut store = Scope::store(at);
                store.paused_at = Some(at);
                let pause = peer_put(&fx.rig, Record::Scope(store));
                fx.store.after_get(Key::Scope(ScopeId::STORE), pause);
                fx.worker.take_in();
                assert_eq!(count(&fx, WaitState::Cancelled), 65, "in one take-in");
                let store = fx.rig.kernel.store_scope_row().unwrap();
                let paused_at = store.and_then(|(scope, _)| scope.paused_at);
                assert_eq!(paused_at, Some(at), "the pause stands behind the read");
            }

            #[test]
            fn a_kept_wait_that_falls_due_behind_its_note_is_held_from_its_due_sight() {
                use WaitState::{Completed, Open, TimedOut};
                let asks = ["no ask", "the walk's ask", "the due walk's ask"];
                let legs = asks.into_iter().flat_map(|ask| [(ask, true), (ask, false)]);
                for (failing, is_answered) in legs {
                    let ended = if is_answered { Completed } else { TimedOut };
                    let fail = |intake: &CountedReads, ask: &str| {
                        let failures = usize::from(failing == ask);
                        intake.fail_lasts.store(failures, Ordering::SeqCst);
                    };
                    let falls_due = |fx: &mut Fixture, intake: &CountedReads, job| {
                        fail(intake, "the walk's ask");
                        assert_eq!(taken(fx, [job], 1), [[Open]], "{failing}");
                        push(fx, "seen", 70);
                        if is_answered {
                            super::arrive(fx, "answer", job);
                        }
                        fx.at(fx.now() - START + 1);
                        fail(intake, "the due walk's ask");
                    };

                    let (mut fx, intake, _, job) = lost_call(&[], 1);
                    push(&fx, "seen", 200);
                    falls_due(&mut fx, &intake, job);
                    let read = taken(&mut fx, [job], 4);
                    let what = "the take reaches the walk's note one take-in ahead of the end";
                    let expected = [[Open], [Open], [Open], [ended]];
                    assert_eq!(read, expected, "{what}: {failing}, {is_answered}");

                    let (mut fx, intake, _, job) = lost_call(&["side"], 1);
                    let side = SourceId::new("side").unwrap();
                    push(&fx, "seen", 40);
                    fx.rig.ports.intake().fail_next_reads(&side, 1);
                    falls_due(&mut fx, &intake, job);
                    let read = taken(&mut fx, [job], 2);
                    let what = "the walk's note lacks the source that was unread at its sight";
                    assert_eq!(read, [[Open], [ended]], "{what}: {failing}, {is_answered}");
                }
            }

            #[test]
            fn a_note_of_the_hold_that_the_take_has_not_reached_leaves_where_the_deadline_moved() {
                use WaitState::{Cancelled, Completed, Open, TimedOut};
                let roads = [
                    ("the walk", 30_000, [Cancelled, Open]),
                    ("the due walk", 60_000, [TimedOut, TimedOut]),
                ];
                let legs = roads.into_iter().flat_map(|road| [(road, 0), (road, 1)]);
                for ((road, later, unanswered), failures) in legs {
                    for is_answered in [true, false] {
                        let (mut fx, intake, _, job) = lost_call(&[], 1);
                        push(&fx, "seen", 300);
                        fx.at(fx.now() - START + 1);
                        assert_eq!(taken(&mut fx, [job], 1), [[Open]], "due and held");
                        let mut moved = fx.rig.wait(job);
                        moved.deadline = Timestamp::from_millis(fx.now() + 60_000);
                        fx.rig.put(Record::Wait(moved));
                        push(&fx, "seen", 70);
                        if is_answered {
                            super::arrive(&fx, "answer", job);
                        }
                        fx.at(fx.now() - START + later);
                        intake.fail_lasts.store(failures, Ordering::SeqCst);
                        let read = taken(&mut fx, [job], 5);
                        let unanswered = unanswered[failures];
                        let ended = if is_answered { Completed } else { unanswered };
                        let what =
                            "a peer's write moves the deadline, as no verb of the kernel does";
                        let expected = [[Open], [Open], [Open], [Open], [ended]];
                        let leg =
                            format!("{road}, {failures} failed calls of `last`, {is_answered}");
                        assert_eq!(read, expected, "{what}: {leg}");
                    }
                }
            }

            fn abandoned_call() -> (Fixture, Arc<CountedReads>, CorrelationId) {
                abandoned_call_over(&[])
            }

            fn abandoned_call_over(extra: &[&str]) -> (Fixture, Arc<CountedReads>, CorrelationId) {
                let (mut fx, intake) = counted_over(extra);
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("call");
                let request = ToolRequest::new(vec![COMMAND_V1, 7]);
                let job = fx.rig.kernel.run_tool(&lease, request).unwrap();
                let compute = fx.rig.ports.compute();
                compute.reap(fx.rig.wait(job).deadline);
                assert_eq!(compute.live(), [], "the call's instance ended");
                fx.at(lease.expires_at.as_millis() + 1 - START);
                push(&fx, "seen", tod_core::ports::intake::COMMIT_BOUND);
                (fx, intake, job)
            }

            fn waking_pass(
                fx: &mut Fixture,
                intake: &CountedReads,
                job: CorrelationId,
            ) -> (PassKind, WaitState, usize) {
                let asked = intake.lasts.load(Ordering::SeqCst);
                let did = fx.did();
                let asked = intake.lasts.load(Ordering::SeqCst) - asked;
                (did, fx.rig.wait(job).state, asked)
            }

            #[test]
            fn a_waking_pass_leaves_a_gone_call_s_wait_open_for_its_answer_behind_one_chunk() {
                use WaitState::{Completed, Open};
                for past in [None, Some(0), Some(1)] {
                    let (mut fx, intake, job) = abandoned_call();
                    super::arrive(&fx, "answer", job);
                    if let Some(past) = past {
                        fx.at(fx.rig.wait(job).deadline.as_millis() + past - START);
                    }
                    assert_eq!(fx.did(), PassKind::Claimed);
                    let read = waking_pass(&mut fx, &intake, job);
                    let what = "ms past the wait's deadline";
                    assert_eq!(read, (PassKind::Started, Open, 1), "{what}: {past:?}");
                    assert_eq!(answer(&fx), None, "the wake leaves the answer unread");
                    assert_eq!(taken(&mut fx, [job], 1), [[Completed]], "{what}: {past:?}");
                }
            }

            #[test]
            fn a_failed_last_at_the_wake_holds_the_cancel_and_is_told_by_the_source_s_health() {
                let (mut fx, intake, job) = abandoned_call();
                assert_eq!(fx.did(), PassKind::Claimed);
                intake.fail_lasts.store(1, Ordering::SeqCst);
                let read = waking_pass(&mut fx, &intake, job);
                assert_eq!(read, (PassKind::Started, WaitState::Open, 1));
                let left = intake.fail_lasts.load(Ordering::SeqCst);
                let health = fx.rig.kernel.intake_health(&fx.rig.source).unwrap();
                assert_eq!((left, health.state), (0, HealthState::Unreadable));
            }

            #[test]
            fn a_clear_wake_cancels_without_a_second_check_of_the_source() {
                let (mut fx, intake, job) = abandoned_call();
                assert_eq!(fx.did(), PassKind::Claimed);
                let armed = Arc::clone(&intake);
                *locked(&intake.at_last) = Some(Box::new(move || {
                    armed.fail_lasts.store(1, Ordering::SeqCst);
                }));
                let read = waking_pass(&mut fx, &intake, job);
                assert_eq!(read, (PassKind::Started, WaitState::Cancelled, 1));
                assert_eq!(intake.fail_lasts.load(Ordering::SeqCst), 1);
            }

            #[test]
            fn a_waking_pass_whose_one_source_is_not_yet_read_holds_the_cancel() {
                let (mut fx, intake, job) = abandoned_call();
                fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                assert_eq!(fx.did(), PassKind::Claimed);
                let read = waking_pass(&mut fx, &intake, job);
                assert_eq!(read, (PassKind::Started, WaitState::Open, 0));
            }

            #[test]
            fn a_stored_completion_ends_the_wake_s_judgment_with_no_call_of_last() {
                let (mut fx, intake, job) = abandoned_call();
                assert_eq!(fx.did(), PassKind::Claimed);
                fx.rig.take_in(arrival("answer").with_correlation_id(job));
                let read = waking_pass(&mut fx, &intake, job);
                assert_eq!(read, (PassKind::Started, WaitState::Open, 0));
            }

            #[test]
            fn a_held_call_leaves_the_second_gone_call_to_its_repeat() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("call");
                let request = |byte| ToolRequest::new(vec![COMMAND_V1, byte]);
                let held = fx.rig.kernel.run_tool(&lease, request(7)).unwrap();
                fx.rig.ports.compute().reap(fx.rig.wait(held).deadline);
                fx.at(1);
                fx.rig.ports.clock().set(Timestamp::from_millis(START + 1));
                let sandbox = fx.rig.ports.sandbox();
                sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
                let repeated = fx.rig.kernel.run_tool(&lease, request(8)).unwrap();
                assert!(held < repeated);
                fx.at(lease.expires_at.as_millis() + 1 - START);
                push(&fx, "seen", 30);
                super::arrive(&fx, "answer", held);
                assert_eq!(fx.did(), PassKind::Claimed);
                let read = waking_pass(&mut fx, &intake, held);
                let submits = fx.rig.ports.sandbox().submitted();
                let submits = submits.iter().filter(|s| s.correlation == repeated).count();
                let puts = locked(&fx.blobs.puts).clone();
                let text = puts.iter().rev().find_map(|put| {
                    let text = String::from_utf8(put.clone()).ok()?;
                    text.contains("\njob ").then_some(text)
                });
                let text = text.expect("a checkpoint");
                let jobs: Vec<_> = text.lines().filter(|l| l.starts_with("job ")).collect();
                let expected = [format!("job {held} Gone"), format!("job {repeated} Live")];
                assert_eq!(
                    (read, submits),
                    ((PassKind::Started, WaitState::Open, 1), 2)
                );
                assert_eq!(jobs, expected);
            }

            #[test]
            fn a_waking_pass_beside_a_second_source_not_yet_read_holds_the_cancel() {
                let (mut fx, intake, job) = abandoned_call_over(&["side"]);
                let side = SourceId::new("side").unwrap();
                let done = arrival("answer").with_correlation_id(job);
                fx.rig.ports.intake().push(&side, done);
                fx.rig.ports.intake().fail_next_reads(&side, 1);
                assert_eq!(fx.did(), PassKind::Claimed);
                let (did, state, _) = waking_pass(&mut fx, &intake, job);
                assert_eq!((did, state), (PassKind::Started, WaitState::Open));
                assert_eq!(taken(&mut fx, [job], 1), [[WaitState::Completed]]);
            }

            #[test]
            fn a_wait_first_due_beside_its_unread_source_is_held_once_that_source_reads() {
                let (mut fx, _) = counted();
                handled(&mut fx, "seen");
                let awaited = due_wait(&fx);
                push(&fx, "seen", 100);
                super::arrive(&fx, "answer", awaited);
                // `settle_due_page` attempts a timeout beside a failed read from `LEASE_TERM_MS` past the deadline on.
                fx.at(fx.now() - START + LEASE_TERM_MS);
                fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                super::contend(&fx, fx.rig.wait(awaited).task);
                let mut read = Vec::new();
                for _ in 0..3 {
                    fx.did();
                    let firings = fx.store.ran().before_commit;
                    read.push((fx.rig.wait(awaited).state, firings));
                }
                let states = [WaitState::Open, WaitState::Open, WaitState::Completed];
                assert_eq!(read, states.map(|state| (state, 8)));
                let refused = Err(CommitError::Conflict(Key::Task(fx.rig.wait(awaited).task)));
                let tried = fx.store.commit_attempts();
                assert_eq!(tried.iter().filter(|tried| **tried == refused).count(), 8);
            }

            #[test]
            fn a_wait_is_held_for_the_source_of_two_that_was_unread_at_its_first_due_sight() {
                for (name, other) in [("side", "ci"), ("ci", "side")] {
                    let (mut fx, _) = counted_over(&["side"]);
                    let [source, other] = [name, other].map(|name| SourceId::new(name).unwrap());
                    first_seen(&mut fx, &source);
                    first_seen(&mut fx, &other);
                    let awaited = due_wait(&fx);
                    repeats(&fx, &other, 40);
                    repeats(&fx, &source, 100);
                    let done = arrival("answer").with_correlation_id(awaited);
                    fx.rig.ports.intake().push(&source, done);
                    fx.rig.ports.intake().fail_next_reads(&source, 1);
                    for expected in [WaitState::Open, WaitState::Open, WaitState::Completed] {
                        fx.did();
                        let state = fx.rig.wait(awaited).state;
                        assert_eq!(state, expected, "the answer at {name}");
                    }

                    use WaitState::{Open, TimedOut};
                    for (at_source, at_other, late, states) in [
                        (10, 40, &other, [Open, TimedOut].as_slice()),
                        (40, 120, &source, &[Open, Open, TimedOut]),
                    ] {
                        let (mut fx, _) = counted_over(&["side"]);
                        first_seen(&mut fx, &source);
                        first_seen(&mut fx, &other);
                        let awaited = due_wait(&fx);
                        repeats(&fx, &source, at_source);
                        repeats(&fx, &other, at_other);
                        for (pass, expected) in states.iter().enumerate() {
                            let unread = u64::from(pass + 2 == states.len());
                            fx.rig.ports.intake().fail_next_reads(&source, unread);
                            repeats(&fx, late, 100 * u64::from(pass + 1 == states.len()));
                            fx.did();
                            let state = fx.rig.wait(awaited).state;
                            let what = "no answer, later repeats at";
                            assert_eq!(state, *expected, "{what} {late:?}, pass {pass}");
                        }
                    }
                }
            }

            #[test]
            fn an_answer_pushed_ahead_of_the_deadline_outlasts_one_failed_read() {
                let read = [false, true].map(|noted| {
                    let (mut fx, _) = counted();
                    handled(&mut fx, "seen");
                    let (_, awaited) = waiting(&fx, "parked", 1_000);
                    push(&fx, "seen", 64 * usize::from(noted));
                    super::arrive(&fx, "answer", awaited);
                    fx.at(fx.now() - START + 1_000);
                    let held = states(&mut fx, awaited, usize::from(noted));
                    assert!(held.iter().all(|state| *state == WaitState::Open));
                    fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                    states(&mut fx, awaited, 2)
                });
                let expected = [WaitState::Open, WaitState::Completed];
                assert_eq!(read, [expected; 2], "first due there, noted ahead");
            }

            #[test]
            fn an_answer_outlasts_a_read_that_fails_behind_the_first_due_page_of_its_pass() {
                let (mut fx, intake) = counted_over(&["side"]);
                let (source, side) = (fx.rig.source.clone(), SourceId::new("side").unwrap());
                first_seen(&mut fx, &source);
                first_seen(&mut fx, &side);
                let awaited = due_wait(&fx);
                repeats(&fx, &source, 30);
                super::arrive(&fx, "answer", awaited);
                repeats(&fx, &side, 30);
                fx.rig.ports.intake().push(&side, arrival("new"));
                let (peer, failing) = (fx.rig.ports.worker(), source.clone());
                let fail = move || peer.intake().fail_next_reads(&failing, 1);
                *locked(&intake.at_last) = Some(Box::new(fail));
                fx.clocked.wait_index_reads.store(0, Ordering::SeqCst);
                fx.did();
                let pages = fx.clocked.wait_index_reads.load(Ordering::SeqCst);
                let health = fx.rig.kernel.intake_health(&source).unwrap().state;
                let read = (fx.rig.wait(awaited).state, pages, health);
                assert_eq!(read, (WaitState::Open, 2, HealthState::Unreadable));
                fx.worker.take_in();
                assert_eq!(fx.rig.wait(awaited).state, WaitState::Completed);
            }

            #[test]
            fn a_wait_beside_an_unread_source_is_timed_out_by_the_note_of_the_read_one() {
                use WaitState::{Open, TimedOut};
                let legs = [(30, 0, TimedOut), (200, 0, Open), (30, 1, Open)];
                for (backlog, failing, at_the_end) in legs {
                    let (mut fx, intake) = counted_over(&["side"]);
                    let side = SourceId::new("side").unwrap();
                    handled(&mut fx, "seen");
                    let awaited = due_wait(&fx);
                    let due = fx.now() - START;
                    let pasts = [1, LEASE_TERM_MS - 1, LEASE_TERM_MS, LEASE_TERM_MS + 1];
                    let read = pasts.map(|past| {
                        push(&fx, "seen", if past == 1 { backlog } else { 200 });
                        fx.at(due + past);
                        fx.rig.ports.intake().fail_next_reads(&side, 1);
                        let failing = if past == LEASE_TERM_MS { failing } else { 0 };
                        intake.fail_lasts.store(failing, Ordering::SeqCst);
                        fx.did();
                        assert_eq!(intake.fail_lasts.load(Ordering::SeqCst), 0);
                        fx.rig.wait(awaited).state
                    });
                    let expected = [Open, Open, at_the_end, TimedOut];
                    let what = "unread at the start of the first due pass";
                    assert_eq!(read, expected, "{backlog} {what}, failed calls: {failing}");
                }
            }

            #[test]
            fn each_due_page_beside_an_unread_source_holds_a_wait_to_its_own_end_and_walks_on() {
                let mut fx = Fixture::new(limits(200, LONG, 31), 0, &["side"]);
                let parked = |due: u64| waiting(&fx, &due.to_string(), due).1;
                let first = parked(1_000);
                let later: Vec<_> = (20_000..20_031).map(parked).collect();
                (0..31).for_each(|n| super::push_unmatched(&fx, n));
                fx.at(1_000 + LEASE_TERM_MS);
                let side = SourceId::new("side").unwrap();
                fx.rig.ports.intake().fail_next_reads(&side, 3);
                fx.did();
                fx.clocked.wait_index_reads.store(0, Ordering::SeqCst);
                let rows = [(); 2].map(|()| {
                    fx.worker.take_in();
                    fx.clocked.wait_index_reads.swap(0, Ordering::SeqCst)
                });
                let open = |id: &&CorrelationId| fx.rig.wait(**id).state == WaitState::Open;
                let read = (fx.rig.wait(first).state, later.iter().filter(open).count());
                assert_eq!((read, rows), ((WaitState::TimedOut, 31), [31, 1]));
            }

            #[test]
            fn a_stored_completion_settles_its_wait_behind_a_row_that_an_unread_source_bars() {
                use WaitState::{Completed, Open};
                for (page, first) in [(64, [Open, Completed]), (1, [Open; 2])] {
                    let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                    let other = fx.rig.leased_task("other").task;
                    let (_, barred) = waiting(&fx, "barred", 1_000);
                    let (_, answered) = waiting(&fx, "answered", 1_001);
                    let side = SourceId::new("side").unwrap();
                    let (home, at) = (CompartmentId::of(fx.rig.scope), fx.rig.at());
                    let cursor =
                        SourceCursor::new(side.clone(), STALE_AFTER_MS, fx.rig.scope, home, at);
                    fx.rig.put(Record::SourceCursor(cursor));
                    let done = |key, wait| arrival(key).with_correlation_id(wait);
                    fx.rig.ports.intake().push(&side, done("refused", barred));
                    fx.rig.ports.intake().push(&side, done("done", answered));
                    let stored = fx.rig.kernel.intake(&side, 8).unwrap().stored;
                    let mut moved = fx.rig.event(stored[0]);
                    moved.task = Some(other);
                    fx.store
                        .before_get(Key::Wait(barred), peer_put(&fx.rig, Record::Event(moved)));
                    super::arrive(&fx, "answer", barred);
                    fx.at(1_001);
                    fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 2);
                    let (mut offered, mut read) = (0, Vec::new());
                    for _ in 0..3 {
                        offered += fx.worker.take_in().offered;
                        read.push([barred, answered].map(|awaited| fx.rig.wait(awaited).state));
                    }
                    assert_eq!(read, [first, [Open, Completed], [Completed; 2]], "{page}");
                    assert_eq!((offered, fx.store.ran().before_get), (3, 1), "{page}");
                }
            }

            #[test]
            fn a_deadline_moved_behind_its_listing_keeps_its_own_term_beside_an_unread_source() {
                let read = [false, true].map(|at_commit| {
                    let (mut fx, _) = counted();
                    let awaited = due_wait(&fx);
                    super::arrive(&fx, "answer", awaited);
                    fx.at(fx.now() - START + LEASE_TERM_MS);
                    let mut moved = fx.rig.wait(awaited);
                    moved.deadline = Timestamp::from_millis(fx.now());
                    let (store, moves) = (fx.store.clone(), peer_put(&fx.rig, Record::Wait(moved)));
                    fx.store.before_get(Key::Wait(awaited), move || {
                        if at_commit {
                            store.before_commit(moves);
                        } else {
                            moves();
                        }
                    });
                    fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                    states(&mut fx, awaited, 2)
                });
                let expected = [WaitState::Open, WaitState::Completed];
                assert_eq!(read, [expected; 2], "behind the listing, at the commit");
            }

            #[test]
            fn the_bar_ends_by_the_due_page_s_one_reading_and_inside_the_range_of_a_time() {
                let last = u64::MAX - START;
                for (deadline, end) in [(1_000, 1_000 + LEASE_TERM_MS), (last - 1, last)] {
                    let (mut fx, _) = counted();
                    let parked = ["one", "two"].map(|key| waiting(&fx, key, deadline).1);
                    let read = [end - 1, end].map(|now| {
                        fx.at(now);
                        fx.rig.ports.intake().fail_next_reads(&fx.rig.source, 1);
                        let (records, end) = (fx.rig.worker_store(), START + end);
                        let [first, second, third] = [(); 3].map(|()| fx.store.clone());
                        let reads = third.clock_reads();
                        let pass = move || {
                            let reads = third.clock_reads() - reads;
                            assert_eq!(reads, 2, "the stored failure's and the due page's");
                            records.set(Timestamp::from_millis(end));
                        };
                        let behind_due_page = move || second.after_read(pass);
                        fx.store
                            .after_read(move || first.after_read(behind_due_page));
                        fx.worker.take_in();
                        assert_eq!(fx.now(), end, "the clock passes the end in each take-in");
                        parked.map(|awaited| fx.rig.wait(awaited).state)
                    });
                    let expected = [[WaitState::Open; 2], [WaitState::TimedOut; 2]];
                    assert_eq!(read, expected, "a deadline {deadline} ms on");
                }
            }

            struct Draws(u64);

            impl Draws {
                fn below(&mut self, bound: u64) -> u64 {
                    self.0 ^= self.0 << 13;
                    self.0 ^= self.0 >> 7;
                    self.0 ^= self.0 << 17;
                    self.0 % bound
                }
            }

            struct Swept {
                task: TaskId,
                awaited: CorrelationId,
                deadline: u64,
                owed: bool,
                early: bool,
                answer: u64,
            }

            fn swept(seed: u64) -> (Vec<(u64, CorrelationId)>, [usize; 2]) {
                let (mut fx, intake, _) = counted_missing(&[]);
                let mut draws = Draws((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                let source = fx.rig.source.clone();
                handled(&mut fx, "seen");
                let mut waits = Vec::new();
                for nth in 0..3 + draws.below(4) {
                    let ahead = 600 + draws.below(4_001);
                    let (task, awaited) = waiting(&fx, &format!("parked-{nth}"), ahead);
                    waits.push(Swept {
                        task,
                        awaited,
                        deadline: fx.now() + ahead,
                        owed: draws.below(5) > 0,
                        early: false,
                        answer: 0,
                    });
                }
                let (mut lost, mut keys, mut idle, mut pushed) = (Vec::new(), Vec::new(), 0, 0);
                let (mut held, mut barred) = (0, 0);
                for pass in 0.. {
                    assert!(pass < 5_000, "seed {seed}: the worker comes to rest");
                    fx.at(fx.now() - START + draws.below(500));
                    let mut unread = false;
                    if pass < 80 {
                        repeats(&fx, &source, draws.below(20));
                        for _ in 0..=draws.below(3) {
                            keys.push(format!("new-{}", keys.len()));
                            push(&fx, &keys[keys.len() - 1], 1);
                        }
                        pushed = fx.now();
                        for wait in &mut waits {
                            if wait.owed && pushed + 700 >= wait.deadline {
                                repeats(&fx, &source, draws.below(91));
                                super::arrive(&fx, &format!("{:?}", wait.awaited), wait.awaited);
                                (wait.owed, wait.early) = (false, pushed < wait.deadline);
                                wait.answer = fx.rig.ports.intake().last(&source).unwrap().get();
                            }
                        }
                        match draws.below(12) {
                            0 => {
                                let ends = waits.iter().map(|wait| wait.deadline + LEASE_TERM_MS);
                                assert!(ends.min() > Some(fx.now()), "seed {seed}: in each term");
                                fx.rig.ports.intake().fail_next_reads(&source, 1);
                                unread = true;
                            }
                            1 => fail_ack(&intake, 1),
                            2 => *locked(&fx.clocked.fail_due) = Some(0),
                            _ => {}
                        }
                    }
                    let asked = intake.lasts.load(Ordering::SeqCst);
                    let reads = intake.reads.load(Ordering::SeqCst);
                    let at_rest = fx.did() == PassKind::Idle && fx.now() >= pushed + 65_000;
                    let asked = intake.lasts.load(Ordering::SeqCst) > asked;
                    let failed = unread && intake.reads.load(Ordering::SeqCst) > reads;
                    fx.rig.ports.intake().fail_next_reads(&source, 0);
                    for wait in waits.iter_mut().filter(|wait| wait.early) {
                        let state = fx.rig.wait(wait.awaited).state;
                        let due = fx.now() >= wait.deadline && position(&fx) < wait.answer;
                        held += usize::from(asked && !unread && due && state == WaitState::Open);
                        barred += usize::from(failed && due && state == WaitState::Open);
                        if state == WaitState::TimedOut {
                            wait.early = false;
                            lost.push((seed, wait.awaited));
                        }
                    }
                    idle = if at_rest { idle + 1 } else { 0 };
                    if idle == 6 {
                        break;
                    }
                }
                for key in keys {
                    let delivery = DeliveryId::new(source.clone(), DeliveryKey::new(&key).unwrap());
                    let row = fx.rig.observer().event_by_delivery(&delivery).unwrap();
                    let Some(Record::Event(event)) = row.map(Versioned::into_record) else {
                        panic!("seed {seed}: the arrival {key} is not stored");
                    };
                    let state = event.task.map(|task| fx.rig.task(task).0.state);
                    let handled = (EventStatus::Handled, Some(TaskState::Done));
                    assert_eq!((event.status, state), handled, "seed {seed}: {key}");
                }
                for wait in waits {
                    let ended = (wait.owed, fx.rig.task(wait.task).0.state);
                    assert_eq!(
                        ended,
                        (false, TaskState::Done),
                        "seed {seed}: {:?}",
                        wait.awaited
                    );
                }
                (lost, [held, barred])
            }

            #[test]
            fn a_sweep_under_faults_times_out_no_wait_whose_answer_came_ahead_of_its_deadline() {
                let (lost, held): (Vec<_>, Vec<_>) = (0..16).map(swept).unzip();
                let lost = lost.concat();
                assert_eq!(lost, [], "{} waits lost, each with its seed", lost.len());
                let [held, barred] =
                    [0, 1].map(|at| held.iter().map(|held| held[at]).sum::<usize>());
                assert!(held > 0, "a due wait is held for its unread answer");
                assert!(barred > 0, "a due wait is held behind a failed read");
            }

            #[test]
            fn a_claim_that_ends_with_no_grant_ends_the_pass_behind_its_first_chunk() {
                use PassKind::Idle;
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let ready = fx.task("ready");
                push(&fx, "seen", 100);
                *locked(&fx.clocked.fail_due) = Some(1);
                let read = seeking_pass(&mut fx, &intake);
                let what = "100 repeats, a task claimable, a failed read of the claimable page";
                assert_eq!(read, (1, 30, Idle, 1, 0), "{what}");
                let armed = *locked(&fx.clocked.fail_due);
                assert_eq!(armed, None, "{what}: the failure fired");
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Pending, "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let what = "the next pass, whose read of the claimable page answers";
                assert_eq!(read, (1, 30, PassKind::Claimed, 1, 1), "{what}");
                assert_eq!(fx.rig.task(ready).0.state, TaskState::Running, "{what}");

                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                super::parks_first(&fx, tod_seed(), 1);
                let kept = fx.task("kept");
                let (parked, waits) = super::to_park(&mut fx, 1, 1);
                assert_eq!(parked, kept, "the worker runs the task it keeps");
                let parks = PassKind::Ended(EndCause::Parked);
                assert_eq!(super::stepped(&mut fx, 1), parks, "the run parks");
                super::arrive(&fx, "done", waits[0]);
                assert_eq!(fx.worker.take_in().settled, 1, "the kept task's wait");
                assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending);
                super::set_store_pause(&fx, true);
                push(&fx, "seen", 100);
                let read = seeking_pass(&mut fx, &intake);
                let what = "100 repeats, a kept task whose claim meets a pause";
                assert_eq!(read, (1, 30, Idle, 1, 0), "{what}");
                assert_eq!(fx.rig.task(kept).0.state, TaskState::Pending, "{what}");
                super::set_store_pause(&fx, false);
                let read = seeking_pass(&mut fx, &intake);
                let what = "the next pass, with the pause lifted";
                assert_eq!(read, (1, 30, PassKind::Claimed, 1, 0), "{what}");
                assert_eq!(fx.rig.task(kept).0.state, TaskState::Running, "{what}");
            }

            #[test]
            fn a_later_round_s_claim_starts_at_the_cursor_the_round_before_it_left() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let (at, scope) = (fx.rig.at(), fx.rig.scope);
                let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
                let expired = Timestamp::from_millis(START - 1);
                let row = |fx: &Fixture| {
                    let id = TaskId::mint(at, fx.rig.draw()).unwrap();
                    Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at)
                };
                for _ in 0..4 * 64 {
                    let mut resting = row(&fx);
                    resting.state = TaskState::Running;
                    resting.lease_holder = Some(other);
                    resting.lease_expires_at = Some(expired);
                    resting.fencing_token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
                    resting.grants_since_step = RESTART_BOUND;
                    fx.rig.put(Record::Task(resting));
                }
                let eligible = row(&fx);
                let behind = eligible.id;
                fx.rig.put(Record::Task(eligible));
                push(&fx, "seen", 40);
                let read = seeking_pass(&mut fx, &intake);
                let what = "40 repeats, a task claimable behind four pages at the restart bound";
                assert_eq!(read, (2, 40, PassKind::Claimed, 1, 5), "{what}");
                assert_eq!(fx.rig.task(behind).0.state, TaskState::Running, "{what}");
            }

            #[test]
            fn the_lost_list_behind_a_pass_of_two_rests_holds_each_round_s_keys_once() {
                let (mut fx, intake, blobs) = counted_missing(&[]);
                handled(&mut fx, "seen");
                let mut lost = Vec::new();
                let mut waits = Vec::new();
                for (key, misses) in [("each", usize::MAX), ("first", 1)] {
                    let lease = fx.rig.leased_task(key);
                    let awaited = fx.rig.correlation();
                    let wait = wait_on(awaited, START + 10 * LONG);
                    let park =
                        tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                    fx.rig.kernel.commit_step(&lease, park).unwrap();
                    let done = arrival(&format!("done-{key}")).with_correlation_id(awaited);
                    let event = fx.rig.take_in(done);
                    let hash = fx.rig.event(event).payload_hash;
                    locked(&blobs.missing).push((hash, misses));
                    lost.push(Key::Event(event));
                    waits.push(awaited);
                }
                let lease = fx.rig.leased_task("second");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                push(&fx, "seen", 30);
                let done = arrival("done-second").with_correlation_id(awaited);
                let delivery = DeliveryId::new(fx.rig.source.clone(), done.key().clone());
                locked(&blobs.missing).push((ContentHash::of(done.payload()), 1));
                fx.rig.ports.intake().push(&fx.rig.source, done);
                push(&fx, "seen", 9);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a lost completion first stored in the second round";
                assert_eq!(read, (3, 40, PassKind::Idle, 2, 2), "{what}");
                let event = fx
                    .rig
                    .observer()
                    .event_by_delivery(&delivery)
                    .unwrap()
                    .unwrap();
                lost.push(event.record().key());
                let mut listed = fx.worker.take_lost();
                listed.sort();
                lost.sort();
                assert_eq!(listed, lost, "{what}: the keys of both rests, each once");
                let left: Vec<usize> = locked(&blobs.missing).iter().map(|(_, n)| *n).collect();
                assert_eq!(
                    left,
                    [usize::MAX - 2, 0, 0],
                    "{what}: the pass encountered all three missing payloads"
                );
                let states: Vec<_> = waits.iter().map(|wait| fx.rig.wait(*wait).state).collect();
                let expected = [WaitState::Open, WaitState::Completed];
                assert_eq!(states, expected, "{what}: the second rest settles one wait");
                assert_eq!(fx.rig.wait(awaited).state, WaitState::Open);
            }

            #[test]
            fn a_round_s_chunk_keeps_the_dated_prefix_that_the_round_before_it_left() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 2);
                push(&fx, "edge", 1);
                let refused = oversized(&fx, "refused");
                fx.rig.ports.intake().push(&fx.rig.source, refused);
                let (from, dated) = (locked(&intake.maxes).len(), fx.now());
                short_read(&fx, &intake, 2, 1_000);
                let read = seeking_pass(&mut fx, &intake);
                let what =
                    "2 repeats and a new key ahead of a refused arrival, a short narrowed read";
                assert_eq!(read, (3, 3, PassKind::Claimed, 2, 2), "{what}");
                assert_eq!(locked(&intake.maxes)[from..], [30, 3, 2], "{what}");
                assert_eq!(
                    fx.now(),
                    dated + 1_000,
                    "{what}: the clock moved at that read"
                );
                let edge = DeliveryKey::new("edge").unwrap();
                let edge = DeliveryId::new(fx.rig.source.clone(), edge);
                let stored = fx.rig.observer().event_by_delivery(&edge).unwrap();
                let Some(Record::Event(stored)) = stored.map(Versioned::into_record) else {
                    panic!("{what}: no event of the new key");
                };
                let created = stored.created_at.as_millis();
                assert_eq!(created, dated, "{what}: the new key keeps the prefix date");
            }

            #[test]
            fn a_repeat_beside_a_lost_payload_runs_the_pages_and_the_claim_of_its_round() {
                use WaitState::{Completed, Open};
                for (misses, expected) in [
                    (2, ((3, 31, PassKind::Idle, 2, 2), Completed)),
                    (3, ((3, 31, PassKind::Idle, 2, 1), Open)),
                ] {
                    let (mut fx, intake, blobs) = counted_missing(&[]);
                    handled(&mut fx, "seen");
                    let lease = fx.rig.leased_task("parked");
                    let awaited = fx.rig.correlation();
                    let wait = wait_on(awaited, START + 10 * LONG);
                    let park =
                        tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                    fx.rig.kernel.commit_step(&lease, park).unwrap();
                    let done = arrival("done").with_correlation_id(awaited);
                    let event = fx.rig.take_in(done.clone());
                    let hash = fx.rig.event(event).payload_hash;
                    locked(&blobs.missing).push((hash, misses));
                    push(&fx, "seen", 30);
                    fx.rig.ports.intake().push(&fx.rig.source, done);
                    let read = seeking_pass(&mut fx, &intake);
                    let what = format!(
                        "30 repeats and a repeat of a completion whose payload reads absent {misses} times"
                    );
                    let state = fx.rig.wait(awaited).state;
                    assert_eq!((read, state), expected, "{what}");
                    let left: Vec<usize> = locked(&blobs.missing).iter().map(|(_, n)| *n).collect();
                    assert_eq!(left, [0], "{what}: the pass met each armed read");
                }
            }

            #[test]
            fn a_later_round_ends_the_pass_once_a_sixth_of_a_lease_term_has_passed() {
                use PassKind::{Claimed, Idle};
                let bound = LEASE_TERM_MS / 6;
                let new = DeliveryKey::new("new").unwrap();
                for (moved, expected) in [
                    (bound, (1, 1, Idle, 1, 1)),
                    (bound - 1, (2, 2, Claimed, 2, 2)),
                ] {
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    push(&fx, "seen", 1);
                    push(&fx, "new", 1);
                    short_read(&fx, &intake, 1, moved);
                    let read = seeking_pass(&mut fx, &intake);
                    let what = format!(
                        "a repeat and a new key, the clock moved by {moved} ms at the first read"
                    );
                    assert_eq!(read, expected, "{what}");
                    if moved < bound {
                        continue;
                    }
                    let delivery = DeliveryId::new(fx.rig.source.clone(), new.clone());
                    let events = |fx: &Fixture| {
                        let rows = fx.rig.observer().scan(RecordKind::Event).unwrap();
                        let of_key = |row: &&Versioned| matches!(row.record(), Record::Event(event) if event.delivery_id == delivery);
                        rows.iter().filter(of_key).count()
                    };
                    assert_eq!(events(&fx), 0, "{what}: the new key holds no event");
                    let read = seeking_pass(&mut fx, &intake);
                    assert_eq!(read, (1, 1, Claimed, 1, 1), "{what}: the next pass");
                    assert_eq!(
                        events(&fx),
                        1,
                        "{what}: the next pass stores the new key's event"
                    );
                }
            }

            #[test]
            fn a_later_round_s_claim_judges_a_kept_lease_by_the_round_s_reading() {
                for (nth, repeats, expected) in [
                    (1, 1, (2, 2, PassKind::Claimed, 2, 2)),
                    (2, 30, (2, 31, PassKind::Claimed, 2, 1)),
                ] {
                    let (mut fx, intake) = counted();
                    handled(&mut fx, "seen");
                    super::parks_first(&fx, tod_seed(), 1);
                    let kept = fx.task("kept");
                    let (parked, waits) = super::to_park(&mut fx, 1, 1);
                    assert_eq!(parked, kept, "the worker runs the task it keeps");
                    let parks = PassKind::Ended(EndCause::Parked);
                    assert_eq!(super::stepped(&mut fx, 1), parks, "the run parks");
                    let expiry = fx.rig.task(kept).0.lease_expires_at.unwrap().as_millis();
                    fx.at(expiry - START - 10);
                    push(&fx, "seen", repeats);
                    super::arrive(&fx, "done", waits[0]);
                    short_read(&fx, &intake, nth, 20);
                    let read = seeking_pass(&mut fx, &intake);
                    let what = format!(
                        "{repeats} repeats and a kept task's completion, the clock moved past its lease's expiry at read {nth}"
                    );
                    assert_eq!(read, expected, "{what}");
                    let (task, now) = (fx.rig.task(kept).0, fx.now());
                    assert_eq!(task.state, TaskState::Running, "{what}");
                    let term = Some(Timestamp::from_millis(now + LEASE_TERM_MS));
                    assert_eq!(
                        task.lease_expires_at, term,
                        "{what}: a full term by the store's clock"
                    );
                }
            }

            #[test]
            fn a_later_round_runs_no_walk_of_open_calls() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                fx.at(29_000);
                push(&fx, "seen", 30);
                push(&fx, "new", 1);
                short_read(&fx, &intake, 2, 2_000);
                let open = DueIndex::OpenWaitDeadline;
                let walks = fx.store.due_reads(open);
                let read = seeking_pass(&mut fx, &intake);
                let walks = fx.store.due_reads(open) - walks;
                let what = "30 repeats and a new key, the clock moved past the walk's period at the second read";
                assert_eq!(
                    (read, walks),
                    ((2, 31, PassKind::Claimed, 2, 2), 2),
                    "{what}"
                );
                let walks = fx.store.due_reads(open);
                fx.worker.take_in();
                let walks = fx.store.due_reads(open) - walks;
                assert_eq!(
                    walks, 2,
                    "{what}: the next take-in reads its due page and a page of the walk"
                );
            }

            #[test]
            fn a_pass_over_an_empty_spool_reads_the_store_s_clock_in_its_first_round_alone() {
                let (mut fx, intake) = counted();
                let clocks = fx.store.clock_reads();
                let read = seeking_pass(&mut fx, &intake);
                let clocks = fx.store.clock_reads() - clocks;
                let what = "an empty spool, no task claimable";
                assert_eq!((read, clocks), ((1, 0, PassKind::Idle, 1, 1), 6), "{what}");
            }

            fn fail_clock_behind_claim(store: &Arc<Hooked>, claims: usize) {
                let hooked = store.clone();
                store.after_read(move || {
                    if hooked.due_reads(DueIndex::ClaimableFrom) > claims {
                        hooked.fail_next_clock(PortErrorKind::Unavailable);
                    } else {
                        fail_clock_behind_claim(&hooked, claims);
                    }
                });
            }

            #[test]
            fn a_later_round_whose_clock_read_fails_ends_the_pass() {
                use PassKind::{Claimed, Idle};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 30);
                push(&fx, "new", 1);
                fail_clock_behind_claim(&fx.store, super::claimable_pages(&fx));
                let faults = fx.store.ran().clock_faults;
                let read = seeking_pass(&mut fx, &intake);
                let what =
                    "30 repeats and a new key, the clock read behind the first round's claim fails";
                let fired = fx.store.ran().clock_faults - faults;
                assert_eq!((read, fired), ((1, 30, Idle, 1, 1), 1), "{what}");
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (1, 1, Claimed, 1, 1), "{what}: the next pass");
            }

            #[test]
            fn a_later_round_s_claim_that_ends_with_no_grant_ends_the_pass() {
                use PassKind::{Claimed, Idle};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 30);
                push(&fx, "new", 1);
                push(&fx, "seen", 40);
                *locked(&fx.clocked.fail_due) = Some(3);
                let read = seeking_pass(&mut fx, &intake);
                let what = "30 repeats, a new key and 40 repeats, a failed read of the second round's claimable page";
                assert_eq!(read, (2, 60, Idle, 2, 1), "{what}");
                let armed = *locked(&fx.clocked.fail_due);
                assert_eq!(armed, None, "{what}: the failure fired");
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (1, 11, Claimed, 1, 1), "{what}: the next pass");
            }

            #[test]
            fn a_pass_counts_the_bound_from_its_own_reading_across_two_moves_of_the_clock() {
                use PassKind::{Claimed, Idle};
                let bound = LEASE_TERM_MS / 6;
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                push(&fx, "seen", 31);
                push(&fx, "new", 1);
                short_read(&fx, &intake, 2, bound);
                let first = Timestamp::from_millis(fx.now() + bound - 1);
                *locked(&fx.clocked.after_now) = Some(first);
                let read = seeking_pass(&mut fx, &intake);
                let what = "31 repeats and a new key, the clock moved by 1 ms less than the bound behind the pass's reading and to the bound at the second read";
                assert_eq!(read, (2, 31, Idle, 1, 1), "{what}");
                assert_eq!(fx.now(), START + bound, "{what}: both moves");
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (1, 1, Claimed, 1, 1), "{what}: the next pass");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_its_claim_cursor_for_the_next_pass() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let (at, scope) = (fx.rig.at(), fx.rig.scope);
                let other = WorkerId::mint(at, fx.rig.draw()).unwrap();
                let expired = Timestamp::from_millis(START - 1);
                let row = |fx: &Fixture| {
                    let id = TaskId::mint(at, fx.rig.draw()).unwrap();
                    Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at)
                };
                for _ in 0..4 * 64 {
                    let mut resting = row(&fx);
                    resting.state = TaskState::Running;
                    resting.lease_holder = Some(other);
                    resting.lease_expires_at = Some(expired);
                    resting.fencing_token = FencingToken::new(u64::from(RESTART_BOUND)).unwrap();
                    resting.grants_since_step = RESTART_BOUND;
                    fx.rig.put(Record::Task(resting));
                }
                let eligible = row(&fx);
                let behind = eligible.id;
                fx.rig.put(Record::Task(eligible));
                push(&fx, "seen", 40);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "40 repeats, a task claimable behind four pages at the restart bound, the clock moved by the bound at the first read";
                assert_eq!(read, (1, 1, PassKind::Idle, 1, 4), "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let next = (1, 30, PassKind::Claimed, 1, 1);
                assert_eq!(read, next, "{what}: the next pass reads the fifth page");
                assert_eq!(fx.rig.task(behind).0.state, TaskState::Running, "{what}");
            }

            #[test]
            fn a_lost_call_s_wait_gives_a_later_round_no_ground_for_its_pages() {
                let (mut fx, intake, blobs) = counted_missing(&[]);
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("call");
                let sandbox = fx.rig.ports.sandbox();
                sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
                let command = vec![COMMAND_V1, 7];
                let request = ToolRequest::new(command.clone());
                let job = fx.rig.kernel.run_tool(&lease, request).unwrap();
                let park = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                locked(&blobs.missing).push((ContentHash::of(&command), usize::MAX));
                fx.at(LEASE_TERM_MS);
                push(&fx, "seen", 40);
                let read = seeking_pass(&mut fx, &intake);
                let what = "40 repeats beside a parked call whose command reads absent";
                assert_eq!(read, (3, 40, PassKind::Idle, 1, 1), "{what}");
                assert_eq!(fx.worker.take_lost(), [Key::Wait(job)], "{what}");
            }

            #[test]
            fn a_later_round_whose_one_act_retires_an_event_runs_its_claim() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let doomed = fx.task("doomed");
                fx.rig.kernel.cancel_task(doomed).unwrap();
                push(&fx, "seen", 30);
                let late = arrival("late").with_task(doomed);
                let delivery = DeliveryId::new(fx.rig.source.clone(), late.key().clone());
                fx.rig.ports.intake().push(&fx.rig.source, late);
                let read = seeking_pass(&mut fx, &intake);
                let what = "30 repeats, then a new key that names a cancelled task";
                let stored = fx.rig.observer().event_by_delivery(&delivery).unwrap();
                let Some(Record::Event(stored)) = stored.map(Versioned::into_record) else {
                    panic!("{what}: no event of the new key");
                };
                let expected = ((3, 31, PassKind::Idle, 2, 2), EventStatus::Handled);
                assert_eq!((read, stored.status), expected, "{what}");
            }

            #[test]
            fn a_round_behind_one_that_stored_and_bound_an_event_has_no_ground_of_its_own() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                push(&fx, "seen", 30);
                super::arrive(&fx, "done", awaited);
                push(&fx, "seen", 40);
                let read = seeking_pass(&mut fx, &intake);
                let what =
                    "30 repeats, a completion of a task under another worker's lease, 40 repeats";
                let state = fx.rig.wait(awaited).state;
                let expected = ((3, 64, PassKind::Idle, 2, 2), WaitState::Completed);
                assert_eq!((read, state), expected, "{what}");
            }

            #[test]
            fn a_round_that_passes_the_bound_runs_whole_and_is_the_pass_s_last() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                push(&fx, "seen", 30);
                super::arrive(&fx, "done", awaited);
                push(&fx, "seen", 40);
                short_read(&fx, &intake, 2, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "30 repeats, a completion and 40 repeats, the clock moved by the bound at the second read";
                let state = fx.rig.wait(awaited).state;
                let expected = ((2, 31, PassKind::Idle, 2, 2), WaitState::Completed);
                assert_eq!((read, state), expected, "{what}");
            }

            #[test]
            fn a_wait_that_falls_due_in_a_round_of_repeats_is_completed_by_a_later_chunk() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 1_000);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                push(&fx, "seen", 31);
                super::arrive(&fx, "done", awaited);
                short_read(&fx, &intake, 2, 1_000);
                let read = seeking_pass(&mut fx, &intake);
                let what = "31 repeats and a wait's completion, the clock moved to the wait's deadline at the second read";
                let state = fx.rig.wait(awaited).state;
                let expected = ((4, 32, PassKind::Idle, 2, 2), WaitState::Completed);
                assert_eq!((read, state), expected, "{what}");
            }

            #[test]
            fn a_gone_call_s_wait_times_out_where_a_later_round_s_walk_would_cancel_it() {
                use WaitState::{Open, TimedOut};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let doomed = fx.task("doomed");
                fx.rig.kernel.cancel_task(doomed).unwrap();
                let lease = fx.rig.leased_task("call");
                let request = ToolRequest::new(vec![COMMAND_V1, 7]);
                let job = fx.rig.kernel.run_tool(&lease, request).unwrap();
                let park = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                let due = fx.rig.wait(job).deadline.as_millis() - START;
                fx.at(due - 31_000);
                fx.worker.take_in();
                let compute = fx.rig.ports.compute();
                let [(_, live)] = compute.live()[..] else {
                    panic!("one live instance, the call's");
                };
                compute.release(live.instance).unwrap();
                push(&fx, "seen", 30);
                let late = arrival("late").with_task(doomed);
                fx.rig.ports.intake().push(&fx.rig.source, late);
                fx.at(due - 2_000);
                short_read(&fx, &intake, 2, 1_500);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a parked call whose job is gone, the walk's period over at the second read, 500 ms ahead of the wait's deadline";
                let state = fx.rig.wait(job).state;
                let expected = ((3, 31, PassKind::Idle, 2, 2), Open);
                assert_eq!((read, state), expected, "{what}");
                fx.at(due);
                let read = seeking_pass(&mut fx, &intake);
                let state = fx.rig.wait(job).state;
                let expected = ((1, 0, PassKind::Claimed, 1, 1), TimedOut);
                assert_eq!(
                    (read, state),
                    expected,
                    "{what}: the next pass, at the deadline"
                );
            }

            #[test]
            fn a_later_round_over_repeats_adds_one_clock_read_to_its_chunk_s_store_calls() {
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let calls = |fx: &Fixture| {
                    let store = &fx.store;
                    [
                        store.clock_reads(),
                        store.gets().len(),
                        store.page_reads().len(),
                        store.due_read_indexes().len(),
                        store.lookups().len(),
                        store.commit_attempts().len(),
                        fx.clocked.summary_reads.load(Ordering::Relaxed),
                    ]
                };
                let since = |fx: &Fixture, from: [usize; 7]| -> [usize; 7] {
                    let to = calls(fx);
                    std::array::from_fn(|kind| to[kind] - from[kind])
                };
                push(&fx, "seen", 30);
                let from = calls(&fx);
                let other = kernel_of(&fx.rig, fx.clocked.clone(), fx.destination.clone());
                let taken = other.intake(&fx.rig.source, 30).unwrap();
                assert_eq!((taken.stored.len(), taken.duplicates), (0, 30), "one chunk");
                let mut chunk = since(&fx, from);
                chunk[0] += 1;
                push(&fx, "seen", 30);
                let from = calls(&fx);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (2, 30, PassKind::Idle, 1, 1), "30 repeats");
                let short = since(&fx, from);
                assert_eq!(short[6], 1, "the first round reads the pending summary");
                push(&fx, "seen", 60);
                let from = calls(&fx);
                let read = seeking_pass(&mut fx, &intake);
                assert_eq!(read, (3, 60, PassKind::Idle, 1, 1), "60 repeats");
                let long = since(&fx, from);
                let round: [usize; 7] = std::array::from_fn(|kind| long[kind] - short[kind]);
                let what = "the pass over 60 repeats beside the pass over 30, as clock reads, gets, page reads, due reads, lookups, commits and pending summaries";
                assert_eq!(round, chunk, "{what}: one chunk's calls and one clock read");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_its_kept_list_for_the_next_pass() {
                use PassKind::{Claimed, Idle};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                super::parks_first(&fx, tod_seed(), 1);
                let kept = fx.task("kept");
                let (parked, waits) = super::to_park(&mut fx, 1, 1);
                assert_eq!(parked, kept, "the worker runs the task it keeps");
                let parks = PassKind::Ended(EndCause::Parked);
                assert_eq!(super::stepped(&mut fx, 1), parks, "the run parks");
                push(&fx, "seen", 1);
                super::arrive(&fx, "done", waits[0]);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a repeat and a kept task's completion, the clock moved by the bound at the first read";
                assert_eq!(read, (1, 1, Idle, 1, 1), "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let state = fx.rig.task(kept).0.state;
                let next = ((1, 1, Claimed, 1, 0), TaskState::Running);
                assert_eq!((read, state), next, "{what}: the next pass's kept walk");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_its_lost_list() {
                let (mut fx, intake, blobs) = counted_missing(&[]);
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                let done = arrival("done").with_correlation_id(awaited);
                let event = fx.rig.take_in(done);
                let hash = fx.rig.event(event).payload_hash;
                locked(&blobs.missing).push((hash, usize::MAX));
                push(&fx, "seen", 2);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "two repeats beside a completion whose payload reads absent, the clock moved by the bound at the first read";
                let expected = ((1, 1, PassKind::Idle, 1, 1), vec![Key::Event(event)]);
                assert_eq!((read, fx.worker.take_lost()), expected, "{what}");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_the_place_of_its_pending_scan() {
                use WaitState::{Completed, Open};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let held = fx.rig.leased_task("held").task;
                for n in 0..62 {
                    fx.rig
                        .take_in(arrival(&format!("note-{n}")).with_task(held));
                }
                fx.rig
                    .take_in(arrival("unmatched").with_correlation_id(fx.rig.correlation()));
                fx.rig.ports.clock().set(Timestamp::from_millis(START + 1));
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                fx.rig.take_in(arrival("done").with_correlation_id(awaited));
                push(&fx, "seen", 2);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a completion behind a full page of pending events, the clock moved by the bound at the first read";
                let state = fx.rig.wait(awaited).state;
                let expected = ((1, 1, PassKind::Idle, 1, 1), Open);
                assert_eq!((read, state), expected, "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let state = fx.rig.wait(awaited).state;
                let next = ((2, 1, PassKind::Idle, 1, 1), Completed);
                assert_eq!((read, state), next, "{what}: the next pass's pending page");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_the_place_of_its_due_page() {
                use WaitState::{Open, TimedOut};
                let (mut fx, intake, blobs) = counted_missing(&[]);
                handled(&mut fx, "seen");
                let parked = |fx: &Fixture, key: &str, deadline: u64| {
                    let lease = fx.rig.leased_task(key);
                    let awaited = fx.rig.correlation();
                    let wait = wait_on(awaited, START + deadline);
                    let park =
                        tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                    fx.rig.kernel.commit_step(&lease, park).unwrap();
                    awaited
                };
                for n in 0..64 {
                    let awaited = parked(&fx, &format!("lost-{n}"), 1_000);
                    let done = arrival(&format!("done-{n}")).with_correlation_id(awaited);
                    let event = fx.rig.take_in(done);
                    let hash = fx.rig.event(event).payload_hash;
                    locked(&blobs.missing).push((hash, usize::MAX));
                }
                let last = parked(&fx, "last", 2_000);
                push(&fx, "seen", 2);
                fx.at(2_000);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a due wait behind a full page of due waits whose completions read absent, the clock moved by the bound at the first read";
                let state = fx.rig.wait(last).state;
                let expected = ((1, 1, PassKind::Idle, 1, 1), Open);
                assert_eq!((read, state), expected, "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let state = fx.rig.wait(last).state;
                let next = ((2, 1, PassKind::Idle, 1, 1), TimedOut);
                assert_eq!((read, state), next, "{what}: the next pass's due page");
            }

            #[test]
            fn a_pass_that_ends_at_the_bound_keeps_the_place_of_its_walk_of_open_calls() {
                use WaitState::{Cancelled, Open};
                let (mut fx, intake) = counted();
                handled(&mut fx, "seen");
                let lease = fx.rig.leased_task("call");
                let request = ToolRequest::new(vec![COMMAND_V1, 7]);
                let job = fx.rig.kernel.run_tool(&lease, request).unwrap();
                let park = tod_core::verbs::Step::new(vec![], vec![], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                let due = fx.rig.wait(job).deadline.as_millis() - START;
                fx.at(due - 31_000);
                fx.worker.take_in();
                let compute = fx.rig.ports.compute();
                let [(_, live)] = compute.live()[..] else {
                    panic!("one live instance, the call's");
                };
                compute.release(live.instance).unwrap();
                for n in 0..64 {
                    let lease = fx.rig.leased_task(&format!("parked-{n}"));
                    let wait = wait_on(fx.rig.correlation(), START + due - 400);
                    let park =
                        tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                    fx.rig.kernel.commit_step(&lease, park).unwrap();
                }
                push(&fx, "seen", 2);
                fx.at(due - 5_800);
                short_read(&fx, &intake, 1, LEASE_TERM_MS / 6);
                let read = seeking_pass(&mut fx, &intake);
                let what = "a gone call's wait behind a full page of open waits, the walk's period over and the clock moved by the bound at the first read";
                let state = fx.rig.wait(job).state;
                let expected = ((1, 1, PassKind::Idle, 2, 1), Open);
                assert_eq!((read, state), expected, "{what}");
                let read = seeking_pass(&mut fx, &intake);
                let state = fx.rig.wait(job).state;
                let next = ((1, 1, PassKind::Claimed, 2, 1), Cancelled);
                assert_eq!((read, state), next, "{what}: the next pass's walk");
            }

            fn feed(fx: &Fixture, keys: &mut Vec<String>, count: usize) -> u64 {
                let mut last = 0;
                for n in 0..count {
                    if n % 30 == 0 {
                        let key = format!("fed-{}", keys.len());
                        last = push(fx, &key, 1);
                        keys.push(key);
                    } else {
                        last = push(fx, "repeat", 1);
                    }
                }
                last
            }

            #[test]
            fn a_fed_backlog_is_bound_once_while_each_claim_waits_for_one_chunk() {
                let (mut fx, _) = counted();
                handled(&mut fx, "repeat");
                let mut keys = Vec::new();
                let mut pushes = [90, 90, 90, 90, 90, 90, 60].into_iter();
                let mut last = feed(&fx, &mut keys, pushes.next().unwrap());
                let mut seeks = Vec::new();
                for _ in 0..200 {
                    let at = position(&fx);
                    let did = fx.did();
                    match &did {
                        PassKind::Claimed | PassKind::Idle => {
                            let (unread, took) = (last - at, position(&fx) - at);
                            if unread >= 30 {
                                let what =
                                    format!("seeking pass {} with {unread} unread", seeks.len());
                                assert_eq!((took, &did), (30, &PassKind::Claimed), "{what}");
                            }
                            seeks.push((unread, took, did.clone()));
                        }
                        PassKind::Ended(EndCause::Finished) => {
                            if let Some(count) = pushes.next() {
                                last = feed(&fx, &mut keys, count);
                            }
                        }
                        _ => {}
                    }
                    if did == PassKind::Idle {
                        break;
                    }
                }
                assert_eq!(keys.len(), 20, "the feed holds 20 new keys");
                let full = seeks.iter().filter(|(unread, ..)| *unread >= 30).count();
                assert_eq!(full, 20, "20 passes began with 30 unread: {seeks:?}");
                let rest = seeks.last();
                assert_eq!(rest, Some(&(0, 0, PassKind::Idle)), "the pass at rest");
                assert_eq!(
                    position(&fx),
                    last,
                    "the cursor at the spool's last position"
                );
                let events = fx.rig.observer().scan(RecordKind::Event).unwrap();
                let mut tasks = Vec::new();
                for key in &keys {
                    let delivery = DeliveryKey::new(key).unwrap();
                    let delivery = DeliveryId::new(fx.rig.source.clone(), delivery);
                    let of_key: Vec<_> = events
                        .iter()
                        .filter_map(|row| match row.record() {
                            Record::Event(event) if event.delivery_id == delivery => Some(event),
                            _ => None,
                        })
                        .collect();
                    let [event] = of_key[..] else {
                        panic!("one event of {key}: {of_key:?}");
                    };
                    let task = event.task.expect("an event bound to a task");
                    assert_eq!(fx.rig.task(task).0.state, TaskState::Done, "{key}");
                    tasks.push(task);
                }
                tasks.sort();
                tasks.dedup();
                assert_eq!(tasks.len(), 20, "each new key binds a task of its own");
                assert_eq!(
                    seeks.len(),
                    21,
                    "20 seeking passes that claim and one at rest"
                );
                let all_tasks = fx.rig.observer().scan(RecordKind::Task).unwrap().len();
                let totals = (events.len(), all_tasks);
                assert_eq!(totals, (21, 21), "the handled key and the 20 new keys");
            }
        }

        mod take_in_beside_a_run {
            use super::super::super::*;
            use tod_core::ports::compute::Compute;
            use tod_core::ports::sandbox::COMMAND_V1;
            use tod_core::records::DeliveryKey;
            use tod_core::verbs::ToolRequest;
            use tod_kernel::SourceState;

            const TAKE_IN_MS: u64 = 1_000;

            fn cursor(fx: &Fixture) -> Versioned {
                fx.rig.row(&Key::SourceCursor(fx.rig.source.clone()))
            }

            fn checked(fx: &Fixture) -> Option<u64> {
                match cursor(fx).into_record() {
                    Record::SourceCursor(cursor) => cursor.checked_at.map(|at| at.as_millis()),
                    other => panic!("{other:?} under a cursor key"),
                }
            }

            fn stale_after(fx: &Fixture, bound: u64) {
                let Record::SourceCursor(mut row) = cursor(fx).into_record() else {
                    panic!("a cursor row under the cursor key");
                };
                row.stale_after_ms = bound;
                fx.rig.put(Record::SourceCursor(row));
            }

            /// `None` means the delivery is missing; `Some(None)` means its event has no task.
            fn stored(fx: &Fixture, key: &str) -> Option<Option<TaskId>> {
                let key = DeliveryKey::new(key).unwrap();
                let delivery = DeliveryId::new(fx.rig.source.clone(), key);
                let row = fx.rig.observer().event_by_delivery(&delivery).unwrap()?;
                match row.into_record() {
                    Record::Event(event) => Some(event.task),
                    other => panic!("{other:?} under a delivery"),
                }
            }

            fn fresh(fx: &Fixture) {
                let status = fx.rig.kernel.status().unwrap();
                let at = status.at.as_millis();
                let source = status.sources.as_slice();
                assert!(
                    matches!(source, [row] if row.source == fx.rig.source
                        && matches!(row.state, SourceState::Busy | SourceState::Quiet)),
                    "expected the healthy fixture source at {at}, got {source:?}"
                );
                assert!(
                    status.alerts.is_empty(),
                    "alerts at {at}: {:?}",
                    status.alerts
                );
                let raised = fx.rig.kernel.raise_alerts(&fx.rig.source);
                assert_eq!(raised, Ok(vec![]), "a note at {at}");
            }

            fn held_pass(fx: &mut Fixture, step: u64, kept: &mut u64) -> PassKind {
                fx.at(fx.now() - START + step);
                fresh(fx);
                let now = fx.now();
                let due = now - *kept >= TAKE_IN_MS;
                let did = fx.did();
                let took = checked(fx) == Some(now);
                assert_eq!(took, due, "a take-in at {now} behind the take-in at {kept}");
                if due {
                    *kept = now;
                }
                did
            }

            fn holder(asking: bool, task: TaskId) -> (Role, impl Fn(&PassKind) -> bool) {
                let held = move |did: &PassKind| match did {
                    PassKind::Quiet => !asking,
                    PassKind::Relayed(turn) => {
                        asking && turn.request == RequestKind::Read && turn.refused.is_none()
                    }
                    _ => false,
                };
                let role = if asking {
                    reader(Key::Task(task))
                } else {
                    Role::once(vec![Step::Hang])
                };
                (role, held)
            }
            #[test]
            fn held_run_stores_a_delivery_within_its_take_in_bound() {
                let seed = tod_seed();
                let name = "held_run_stores_a_delivery_within_its_take_in_bound";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(2, 16);
                let step = stream.between(50, 500);
                let stale = stream.between(1_600, 3_000);
                for asking in [false, true] {
                    let mut fx = Fixture::new(limits(u32::MAX, LONG, page), 0, &[]);
                    stale_after(&fx, stale);
                    let task = fx.task("held");
                    fx.clear_check();
                    let (role, held) = holder(asking, task);
                    fx.play(seed, move |_| role.clone());
                    fresh(&fx);
                    let version = cursor(&fx).version();
                    assert_eq!(fx.did(), PassKind::Claimed, "{asking}");
                    let (granted, mut kept) = (fx.now(), fx.now());
                    let leased = fx.rig.task(task).0.lease_holder;
                    assert_eq!(
                        checked(&fx),
                        Some(kept),
                        "{asking}: the claiming pass takes in"
                    );
                    let moved = cursor(&fx).version();
                    assert_eq!(moved, version + 1, "{asking}: the claiming pass's commit");
                    fx.at(fx.now() - START + step);
                    fresh(&fx);
                    assert_eq!(fx.did(), PassKind::Started, "{asking}");
                    assert_eq!(checked(&fx), Some(kept), "{asking}: the waking pass");
                    while fx.now() - granted <= 4 * stale {
                        let did = held_pass(&mut fx, step, &mut kept);
                        assert!(held(&did), "{asking}: the run is held: {did:?}");
                    }

                    let pushed = fx.now();

                    let at = fx
                        .rig
                        .ports
                        .intake()
                        .push(&fx.rig.source, arrival("pushed"));
                    let want = (kept + TAKE_IN_MS - pushed).div_ceil(step);
                    let mut passes = 0;
                    while stored(&fx, "pushed").is_none() {
                        assert!(passes < want, "{asking}: stored within {want} passes");
                        passes += 1;
                        let did = held_pass(&mut fx, step, &mut kept);
                        assert!(held(&did), "{asking}: the run is held: {did:?}");
                    }
                    assert_eq!(passes, want, "{asking}: passes from the push to the event");
                    let behind = fx.now() - pushed;
                    assert!(
                        behind < TAKE_IN_MS + step,
                        "{asking}: stored {behind} ms behind"
                    );
                    let bound = stored(&fx, "pushed").flatten().expect("a bound event");
                    assert_ne!(bound, task, "{asking}: a new task");
                    assert_eq!(fx.rig.task(bound).0.state, TaskState::Pending, "{asking}");
                    let acked = fx.rig.ports.intake().acked(&fx.rig.source);
                    assert_eq!(acked, at, "{asking}: acknowledged");
                    let row = fx.rig.task(task).0;
                    assert_eq!(row.state, TaskState::Running, "{asking}");
                    assert_eq!(row.lease_holder, leased, "{asking}");
                    let did = held_pass(&mut fx, step, &mut kept);
                    assert!(held(&did), "{asking}: the run goes on: {did:?}");
                    assert_eq!((fx.stops(), fx.runner.runs().len()), (0, 1), "{asking}");
                }
            }
            #[test]
            fn held_run_takes_in_at_its_bound_and_in_no_pass_before() {
                let seed = tod_seed();
                let name = "held_run_takes_in_at_its_bound_and_in_no_pass_before";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(2, 16);
                let late = stream.between(1, 5_000);
                let ahead = stream.between(1, 5_000);
                let renew = LEASE_TERM_MS / 3;
                let mut fx = Fixture::new(limits(200, renew + late, page), 0, &[]);
                let task = fx.task("edges");
                fx.clear_check();
                fx.play(seed, move |_| reader(Key::Task(task)));
                let version = cursor(&fx).version();
                assert_eq!(fx.did(), PassKind::Claimed);
                assert_eq!(checked(&fx), Some(START), "the claiming pass takes in");
                let moved = cursor(&fx).version();
                assert_eq!(moved, version + 1, "the claiming pass's commit");
                fx.at(TAKE_IN_MS);
                let before = cursor(&fx);
                assert_eq!(fx.did(), PassKind::Started);
                assert_eq!(cursor(&fx), before, "the waking pass takes nothing in");
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let first = Some(START + TAKE_IN_MS);
                assert_eq!(checked(&fx), first, "the run's first pass takes in");

                fx.at(2 * TAKE_IN_MS - 1);
                let (attempts, reads) = (fx.store.commit_attempts().len(), fx.store.clock_reads());
                let (gets, pages) = (fx.store.gets().len(), fx.store.page_reads().len());
                let (dues, lookups) = (fx.store.due_read_indexes().len(), fx.store.lookups().len());
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let tried = fx.store.commit_attempts().len() - attempts;
                assert_eq!(
                    tried, 0,
                    "one millisecond short of the bound commits nothing"
                );
                let read = fx.store.clock_reads() - reads;
                assert_eq!(read, 1, "a pass below the bound reads the clock once");
                let relayed = |key: &Key| matches!(key, Key::Task(_) | Key::Scope(_));
                let observed = fx.store.gets();
                assert_eq!(observed[gets..].len(), 6, "row reads of one relay");
                assert!(
                    observed[gets..].iter().all(relayed),
                    "a pass below the bound gets the rows of its relayed read alone"
                );
                let indexed = (
                    fx.store.page_reads().len(),
                    fx.store.due_read_indexes().len(),
                );
                assert_eq!(
                    (indexed, fx.store.lookups().len()),
                    ((pages, dues), lookups),
                    "a pass below the bound makes no indexed read and no lookup"
                );
                fx.at(2 * TAKE_IN_MS);
                let (attempts, version) = (fx.store.commit_attempts().len(), cursor(&fx).version());
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(
                    fx.store.commit_attempts()[attempts..],
                    [Ok(())],
                    "one commit"
                );
                let moved = (cursor(&fx).version(), checked(&fx));
                assert_eq!(
                    moved,
                    (version + 1, Some(START + 2 * TAKE_IN_MS)),
                    "the cursor's"
                );

                fx.at(renew);
                let (expiry, before) = (fx.expiry(task), cursor(&fx));
                for _ in 0..8 {
                    fx.store
                        .before_commit(bump_row(fx.rig.worker_store(), Key::Task(task)));
                }
                let pass = fx.pass();
                assert!(pass.renewed, "the renewal is due");
                assert_eq!(turn(pass.did, RequestKind::Read).refused, None);
                assert_eq!(
                    fx.expiry(task),
                    expiry,
                    "the refused renewal moved no expiry"
                );
                assert_eq!(
                    cursor(&fx),
                    before,
                    "a pass of a refused renewal takes nothing in"
                );
                fx.at(renew + 1);
                let pass = fx.pass();
                assert!(pass.renewed, "the renewal is due again");
                assert_eq!(turn(pass.did, RequestKind::Read).refused, None);
                assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS, "renewed");
                assert_eq!(
                    checked(&fx),
                    Some(fx.now()),
                    "the pass that renews takes in"
                );

                fx.at(TAKE_IN_MS + renew + late);
                let before = cursor(&fx);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Deadline));
                assert_eq!(
                    cursor(&fx),
                    before,
                    "the pass at the deadline takes nothing in"
                );

                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                assert_eq!(fx.did(), PassKind::Idle, "a seeking pass with no task");
                fx.at(ahead);
                let task = fx.task("first");
                fx.play(seed, move |_| reader(Key::Task(task)));
                fx.start();
                fx.at(ahead + TAKE_IN_MS - 1);
                let before = cursor(&fx);
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(
                    cursor(&fx),
                    before,
                    "the run's first pass 1 ms short of the bound takes nothing in"
                );
                fx.at(ahead + TAKE_IN_MS);
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(
                    checked(&fx),
                    Some(START + ahead + TAKE_IN_MS),
                    "the bound runs from the claiming pass's reading"
                );
            }

            #[test]
            fn held_run_s_pass_that_takes_in_judges_the_deadline_by_a_second_reading() {
                let seed = tod_seed();
                let name = "held_run_s_pass_that_takes_in_judges_the_deadline_by_a_second_reading";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(2, 16);
                let late = stream.between(1, 5_000);
                let shift = stream.between(1, TAKE_IN_MS - 1);
                let renew = LEASE_TERM_MS / 3;
                let mut fx = Fixture::new(limits(200, renew + late, page), 0, &[]);
                let task = fx.task("deadline");
                fx.play(seed, move |_| reader(Key::Task(task)));
                fx.start();
                let (polls, deadline) = (fx.polls(), START + renew + late);
                fx.at(TAKE_IN_MS);
                *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(deadline));
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Deadline));
                assert_eq!(fx.polls(), polls, "no poll at the deadline");
                assert_eq!(locked(&fx.logged.stops).len(), 1, "one stop");
                assert_eq!(checked(&fx), Some(deadline), "the take-in's commit stands");

                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("failing");
                fx.play(seed, move |_| reader(Key::Task(task)));
                fx.start();
                let polls = fx.polls();
                fx.at(renew);
                let clocked = fx.clocked.clone();
                fx.store.before_commit(move || {
                    clocked.clock_down.store(true, Ordering::SeqCst);
                });
                fx.store.before_commit(|| {});
                let pass = fx.pass();
                fx.clocked.clock_down.store(false, Ordering::SeqCst);
                assert_eq!((pass.renewed, pass.did), (true, PassKind::Quiet));
                assert_eq!(fx.polls(), polls, "a failed second reading polls nothing");
                assert_eq!(fx.expiry(task), fx.now() + LEASE_TERM_MS, "renewed");
                assert_eq!(checked(&fx), Some(fx.now()), "the take-in's commit stands");
                fx.at(renew + TAKE_IN_MS - 1);
                let before = cursor(&fx);
                let pass = fx.pass();
                assert!(!pass.renewed, "the renewed lease stands");
                assert_eq!(turn(pass.did, RequestKind::Read).refused, None);
                assert_eq!(cursor(&fx), before, "the take-in's reading stands");

                let moved = START + renew + TAKE_IN_MS + shift;
                fx.at(renew + TAKE_IN_MS);
                *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(moved));
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(
                    checked(&fx),
                    Some(moved),
                    "the take-in reads the moved clock"
                );
                fx.at(renew + 2 * TAKE_IN_MS);
                let version = cursor(&fx).version();
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let next = (cursor(&fx).version(), checked(&fx));
                let at = Some(fx.now());
                assert_eq!(
                    next,
                    (version + 1, at),
                    "the bound runs from the top reading"
                );

                let mut fx = Fixture::new(limits(200, renew + late, page), 0, &[]);
                let task = fx.task("short");
                fx.play(seed, move |_| reader(Key::Task(task)));
                fx.start();
                let polls = fx.polls();
                fx.at(TAKE_IN_MS);
                *locked(&fx.clocked.after_now) = Some(Timestamp::from_millis(deadline - 1));
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert_eq!(fx.polls(), polls + 1, "one poll 1 ms short of the deadline");
                assert_eq!(
                    checked(&fx),
                    Some(deadline - 1),
                    "the take-in reads the clock 1 ms short of the deadline"
                );
                assert_eq!(fx.stops(), 0, "the run is kept 1 ms short of the deadline");
            }

            #[test]
            fn held_run_s_own_job_wait_times_out_at_its_take_in_ahead_of_the_relay() {
                let seed = tod_seed();
                let name = "held_run_s_own_job_wait_times_out_at_its_take_in_ahead_of_the_relay";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(2, 16);
                let late = stream.between(0, 5_000);
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("job");
                let until = Timestamp::from_millis(START + TAKE_IN_MS + late);
                let _ = fx.rig.ports.compute().provision(task, until).unwrap();
                let input = ToolRequest::new(vec![COMMAND_V1]);
                fx.play(seed, move |_| {
                    Role::once(vec![
                        Step::Ask(RunRequest::RunTool(input.clone())),
                        Step::Ask(RunRequest::WakeContext),
                        Step::Handle(StepEnd::Park),
                    ])
                });
                fx.start();
                let before = cursor(&fx);
                assert_eq!(turn(fx.did(), RequestKind::RunTool).refused, None);
                assert_eq!(
                    cursor(&fx),
                    before,
                    "the run's first pass stands inside the bound"
                );
                let RunReply::Correlation(job) = fx.reply(1) else {
                    panic!("the call's job: {:?}", fx.reply(1));
                };
                let wait = fx.rig.wait(job);
                assert_eq!((wait.state, wait.deadline), (WaitState::Open, until));

                fx.at(TAKE_IN_MS + late);
                assert_eq!(turn(fx.did(), RequestKind::WakeContext).refused, None);
                let settled = fx.rig.wait(job).state;
                assert_eq!(
                    settled,
                    WaitState::TimedOut,
                    "the take-in ahead of the relay"
                );
                let RunReply::WakeContext(context) = fx.reply(2) else {
                    panic!("the wake context: {:?}", fx.reply(2));
                };
                let open = context.waits.iter().filter(|w| w.state == WaitState::Open);
                assert_eq!(
                    open.count(),
                    0,
                    "the relayed wake context holds no open wait"
                );
                let listed = context.waits.iter().find(|w| w.correlation_id == job);
                let listed = listed.map(|w| w.state);
                assert_eq!(
                    listed,
                    Some(WaitState::TimedOut),
                    "the context lists the job wait"
                );
                let parked = turn(fx.did(), RequestKind::CommitStep);
                assert_eq!(parked.refused, Some(KernelError::IllegalTransition));
                assert_eq!(fx.reply(3), RunReply::Refused(RunRefusal::Invalid));
                assert_eq!(fx.rig.task(task).0.state, TaskState::Running);
            }

            #[test]
            fn held_run_s_park_behind_its_take_in_stores_pending_and_is_claimed_from_the_kept_list()
            {
                let seed = tod_seed();
                let name = "held_run_s_park_behind_its_take_in_stores_pending_and_is_claimed_from_the_kept_list";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(2, 16);
                let late = stream.between(0, 5_000);
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let task = fx.task("kept");
                let soon = Timestamp::from_millis(START + TAKE_IN_MS + late);
                let far = Timestamp::from_millis(START + 10 * LONG);
                fx.play(seed, move |_| {
                    let wait = |deadline| Step::Wait {
                        deadline,
                        in_step: false,
                    };
                    Role::once(vec![
                        Step::Ask(RunRequest::WakeContext),
                        wait(soon),
                        wait(far),
                        Step::Handle(StepEnd::Park),
                    ])
                });
                fx.start();
                assert_eq!(turn(fx.did(), RequestKind::WakeContext).refused, None);
                for _ in 0..2 {
                    assert_eq!(turn(fx.did(), RequestKind::RegisterWait).refused, None);
                }
                let rows = fx
                    .rig
                    .observer()
                    .open_waits_of_task(task, None, PageLimit::MAX);
                let due = |row: Versioned| match row.into_record() {
                    Record::Wait(wait) => (wait.deadline, wait.correlation_id),
                    other => panic!("{other:?} among a task's open waits"),
                };
                let mut waits: Vec<_> = rows.unwrap().into_iter().map(due).collect();
                waits.sort();
                let [(first, due), (second, open)] = waits[..] else {
                    panic!("two open waits: {waits:?}");
                };
                assert_eq!((first, second), (soon, far));
                let (expiry, leased) = (fx.expiry(task), fx.rig.task(task).0);

                fx.at(TAKE_IN_MS + late);
                assert_eq!(fx.did(), PassKind::Ended(EndCause::Parked));
                let settled = fx.rig.wait(due).state;
                assert_eq!(
                    settled,
                    WaitState::TimedOut,
                    "the take-in ahead of the park"
                );
                assert_eq!(fx.rig.wait(open).state, WaitState::Open);
                let parked = fx.rig.task(task).0.state;
                assert_eq!(parked, TaskState::Pending, "the park behind the settlement");
                assert!(!fx.listed(task), "the work queue waits for the expiry");
                assert_eq!(fx.did(), PassKind::Claimed, "the kept task is claimed");
                let claimed = fx.rig.task(task).0;
                assert_eq!(claimed.state, TaskState::Running);
                assert_eq!(claimed.lease_holder, leased.lease_holder, "the same holder");
                let grants = claimed.fencing_token.get() - leased.fencing_token.get();
                assert_eq!(grants, 1, "one grant");
                assert!(fx.now() <= expiry, "the claim falls inside the kept lease");
            }

            struct Gone {
                inner: Arc<dyn BlobStore>,
                hash: ContentHash,
            }

            impl BlobStore for Gone {
                fn put(
                    &self,
                    compartment: CompartmentId,
                    bytes: &[u8],
                ) -> Result<ContentHash, PortError> {
                    self.inner.put(compartment, bytes)
                }

                fn get(
                    &self,
                    compartment: CompartmentId,
                    hash: &ContentHash,
                ) -> Result<Option<Vec<u8>>, PortError> {
                    if *hash == self.hash {
                        return Ok(None);
                    }
                    self.inner.get(compartment, hash)
                }
            }

            #[test]
            fn held_run_s_take_in_replaces_the_list_of_take_lost() {
                let seed = tod_seed();
                let name = "held_run_s_take_in_replaces_the_list_of_take_lost";
                let mut stream = Stream::new(seed, name);
                let page = stream.between(4, 16);
                let late = stream.between(0, 5_000);
                let mut fx = Fixture::new(limits(200, LONG, page), 0, &[]);
                let lease = fx.rig.leased_task("parked");
                let awaited = fx.rig.correlation();
                let wait = wait_on(awaited, START + 10 * LONG);
                let park = tod_core::verbs::Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                fx.rig.kernel.commit_step(&lease, park).unwrap();
                let done = arrival("done").with_correlation_id(awaited);
                let delivery = DeliveryId::new(fx.rig.source.clone(), done.key().clone());
                let mut ports = fx.own.ports();
                ports.record_store = fx.clocked.clone();
                ports.destination = fx.destination.clone();
                ports.blob_store = Arc::new(Gone {
                    inner: fx.blobs.clone(),
                    hash: ContentHash::of(done.payload()),
                });
                let sources = vec![fx.rig.source.clone()];
                let limits = limits(200, LONG, page);
                fx.worker = Worker::new(ports, fx.logged.clone(), sources, limits).unwrap();
                let task = fx.task("held");
                fx.play(seed, move |_| reader(Key::Task(task)));
                fx.start();
                assert_eq!(fx.worker.take_lost(), [], "the claiming pass loses nothing");
                fx.rig.ports.intake().push(&fx.rig.source, done);
                fx.at(TAKE_IN_MS + late);
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                let event = fx.rig.observer().event_by_delivery(&delivery).unwrap();
                let Key::Event(id) = event.expect("the completion's event").record().key() else {
                    panic!("expected the completion event");
                };
                assert_eq!(
                    fx.worker.take_lost(),
                    [Key::Event(id)],
                    "the take-in beside the run lists its lost key"
                );
                assert_eq!(fx.worker.take_lost(), [], "the list is read once");
                assert_eq!(fx.worker.take_in().lost, [Key::Event(id)]);
                let settled = fx
                    .rig
                    .kernel
                    .settle_wait(awaited, Settlement::Completion(id));
                assert_eq!(settled, Ok(SettleOutcome::Settled));
                fx.at(2 * TAKE_IN_MS + late);
                assert_eq!(turn(fx.did(), RequestKind::Read).refused, None);
                assert!(
                    fx.worker.take_lost().is_empty(),
                    "the next take-in replaces the unread lost key"
                );
            }
        }
    }
}
