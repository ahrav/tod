//! A fresh session finishes the interrupted task after a worker's death.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::compute::LiveInstance;
use tod_core::ports::model_access::{
    AnswerShape, ModelAccess, ModelError, ModelFault, ModelRecovery, StopReason,
};
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::ports::runner::{FailedCall, InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::ports::sandbox::{COMMAND_V1, Presence, Submission, Submitted};
use tod_core::records::{
    Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EffectKind, EventId,
    InstructionVersion, Key, ModelVersion, PayloadRef, ScopeId, Serves, SourceId, Spend, Task,
    TaskId, TaskState, Timestamp, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest, render_tool_result};
use tod_core::trace::TraceLabel;
use tod_core::verbs::{ModelPolicy, Step as Committed, StepEnd, ToolRequest};
use tod_kernel::{
    DenialKind, EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, Worker,
};

#[path = "support/script.rs"]
mod script;
mod support;

use script::{Role, Step};
use support::*;

/// A run's deadline in store time, longer than every run a case makes.
const LONG: u64 = 600_000;
/// A cap with room for every model call a case makes.
const ROOMY: u64 = 1 << 50;

struct World {
    rig: Rig,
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
        Self { rig: Rig::new() }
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
        ports.record_store = wrap(store.clone());
        let puts = Arc::new(PutLog {
            inner: ports.blob_store.clone(),
            puts: Mutex::new(Vec::new()),
        });
        ports.blob_store = puts.clone();
        let runner = Arc::new(InMemoryRunner::default());
        let page = PageLimit::new(16).unwrap();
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
        let event = self.rig.take_in(arrival(key));
        self.rig.kernel.bind(event).unwrap().expect("a new task")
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
        let puts = Arc::new(PutLog {
            inner: ports.blob_store.clone(),
            puts: Mutex::new(Vec::new()),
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

/// `puts` keeps the bytes of each put that reached the wrapper.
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

/// The armed hook runs once, before the next `get` of its key reaches the hooked store.
struct BeforeGet {
    inner: Arc<Hooked>,
    armed: Mutex<Option<(Key, Hook)>>,
}

impl BeforeGet {
    fn over(inner: Arc<Hooked>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            armed: Mutex::new(None),
        })
    }

    fn arm(&self, key: Key, hook: impl FnOnce() + Send + 'static) {
        *locked(&self.armed) = Some((key, Box::new(hook)));
    }
}

impl RecordStore for BeforeGet {
    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let hook = locked(&self.armed).take_if(|(named, _)| named == key);
        if let Some((_, hook)) = hook {
            hook();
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
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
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
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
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

/// The reply that a job read with a positive `max` gets for the log bytes `bytes` read up to offset `next`.
fn log_reply(job: CorrelationId, bytes: &[u8], next: u64) -> RunReply {
    RunReply::JobLog {
        bytes: render_tool_result(job, bytes),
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
    fresh.start();
    let line = format!("job {job} Gone\n");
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
    assert_eq!(world.submitted(), submitted, "the fresh peer calls nothing");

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
    assert_eq!(answers, [(job, unavailable), (again, Ok(Submitted::New))]);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Parked));

    world.push(world.rig.ports.sandbox().finish(again, b"the job's result"));
    assert_eq!(
        fresh.did(),
        PassKind::Idle,
        "the parked run's lease still stands"
    );
    assert_eq!(world.rig.wait(again).state, WaitState::Completed);
    assert_eq!(world.rig.task(task).0.state, TaskState::Pending);
    world.at(world.expiry(task) + 1);
    assert_eq!(fresh.did(), PassKind::Claimed);
    assert_eq!(fresh.did(), PassKind::Started);
    assert_eq!(turn(fresh.did(), RequestKind::WakeContext).refused, None);
    assert_eq!(fresh.did(), PassKind::Ended(EndCause::Finished));
    assert_eq!(world.rig.task(task).0.state, TaskState::Done);
    assert_eq!(world.submitted().len(), 2, "two submits in all");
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
    let world = World::new();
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
    if delivery_fails {
        assert_eq!(hand.reply(1), None, "the failed delivery left no answer");
    } else {
        let reply = Some(RunReply::Model(outputs[0].clone()));
        assert_eq!(hand.reply(1), reply, "the runner had the stored output");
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

/// A model call after the scope's read grant of the task's compartment is revoked sends nothing and is denied,
/// on the same lease, and a call after the grant returns is sent.
fn revoked_read_leg(seed: u64) {
    let mut draws = Stream::new(seed, "turn_cap_ends_a_loop_on_tool_calls/revoked");
    let policy = policy(&mut draws);
    let bytes = drawn_bytes(&mut draws, 1, 16);
    let world = World::new();
    world.set_cap(ROOMY);
    world.task("revoked");
    let mut hand = world.hand(64, Some(&policy), |store| store);
    let mut steps = vec![Step::Ask(RunRequest::ModelCall(bytes)); 3];
    steps.push(Step::Hang);
    let asked = Role::once(steps);
    hand.play(seed, move |_| asked.clone());
    hand.start();
    let stand_in = world.rig.ports.model_access();
    assert_eq!(turn(hand.did(), RequestKind::ModelCall).refused, None);
    let grant = |reads: &[ScopeId]| {
        let rig = &world.rig;
        let mut scope = rig.scope_record(rig.scope, None, reads);
        scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
        rig.put(Record::Scope(scope));
    };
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
    let appended = drawn_bytes(&mut draws, 1, 16);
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

mod acceptance {
    mod p5 {
        use super::super::*;

        #[test]
        fn fresh_session_finishes_after_a_worker_kill() {
            let seed = tod_seed();
            tool_wait_leg(seed);
            let measured = dead_hold_leg(seed, None);
            assert_eq!(dead_hold_leg(seed, Some(measured)), measured);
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
            asks.extend([
                Ask::Own { from: 0, max: 0 },
                read(none, 0),
                Ask::Own { from, max },
            ]);
            asks.extend([Ask::Own { from: 0, max: 0 }, Ask::Own { from, max }]);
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
            seq += 1;
            assert_eq!(turn(hand.did(), RequestKind::JobRead).refused, None);
            assert_eq!(hand.answered(seq), RunReply::Presence(Presence::Live));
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
            let end = own_log.len().min(start + max as usize);
            let next = end as u64;
            let result = log_reply(own, &own_log[start..end], next);
            assert_eq!(hand.answered(seq), result);
            for event in hand.log() {
                if let RunEvent::Answered(n, reply @ RunReply::JobLog { .. }) = event {
                    assert_eq!(n, seq, "the run's own read alone carries log bytes");
                    assert_eq!(reply, result);
                }
            }
            let rig = &world.rig;
            rig.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
            for _ in 0..2 {
                seq += 1;
                let denied = turn(hand.did(), RequestKind::JobRead).refused;
                assert_eq!(denied, Some(KernelError::Denied(DenialKind::Read)));
                let reply = RunReply::Refused(RunRefusal::Denied);
                assert_eq!(hand.answered(seq), reply, "a revoked grant, request {seq}");
            }
        }

        #[test]
        fn stale_session_changes_nothing_after_a_takeover() {
            let seed = tod_seed();
            for verb in [RequestKind::RunTool, RequestKind::RequestEffect] {
                takeover_leg(seed, verb);
            }
        }
    }
}
