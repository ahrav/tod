#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use support::{Hooked, Rig, START, arrival, locked, wait_on};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::model_access::{ModelError, ModelFault, ModelRecovery};
use tod_core::ports::record_store::{PageLimit, Record, RecordStore};
use tod_core::ports::runner::{FailedCall, InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::records::{
    Budget, CompartmentId, ContentHash, CorrelationId, Cost, EvidenceRef, InstructionVersion, Key,
    ModelVersion, PayloadRef, RunId, ScopeId, TaskId, Timestamp, WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::trace::{Manifest, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ProviderPolicy};
use tod_kernel::{KernelError, PassKind, RunLimits, Worker};

const ROOMY: u64 = 1 << 50;

struct Asks(std::vec::IntoIter<RunRequest>);

impl ScriptedPeer for Asks {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.0.next().map_or(PeerMove::Hang, PeerMove::Ask)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BlobCall {
    Put(ContentHash),
    Batch(Vec<ContentHash>),
    Get(ContentHash),
    Within(ContentHash, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Harm {
    Lost,
    Damaged,
    Swapped,
    Grown,
    Unread(PortErrorKind),
}

struct Blobs {
    inner: Arc<dyn BlobStore>,
    calls: Mutex<Vec<BlobCall>>,
    refused: Mutex<Option<ContentHash>>,
    harmed: Mutex<Option<(ContentHash, Harm)>>,
    lasting: Mutex<bool>,
}

impl Blobs {
    fn over(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            calls: Mutex::default(),
            refused: Mutex::default(),
            harmed: Mutex::default(),
            lasting: Mutex::default(),
        })
    }

    fn refuse(&self, hashes: &[ContentHash]) -> Result<(), PortError> {
        match locked(&self.refused).take_if(|chosen| hashes.contains(chosen)) {
            Some(_) => Err(PortError::new(PortErrorKind::Refused, "an armed refusal")),
            None => Ok(()),
        }
    }

    fn mend(&self, hashes: &[ContentHash]) {
        if !*locked(&self.lasting) {
            locked(&self.harmed).take_if(|(chosen, harm)| {
                hashes.contains(chosen) && !matches!(harm, Harm::Unread(_))
            });
        }
    }

    fn harmed_read(
        &self,
        home: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let harm = locked(&self.harmed).filter(|(chosen, _)| chosen == hash);
        let failed = |kind| Err(PortError::new(kind, "an armed read"));
        match harm.map(|(_, harm)| harm) {
            None => self.inner.get(home, hash),
            Some(Harm::Lost) => Ok(None),
            Some(Harm::Damaged) => failed(PortErrorKind::Refused),
            Some(Harm::Swapped) => {
                let stored = self.inner.get(home, hash)?;
                Ok(stored.map(|bytes| bytes.into_iter().rev().collect()))
            }
            Some(Harm::Grown) => Ok(Some(vec![0; 100_000])),
            Some(Harm::Unread(kind)) => failed(kind),
        }
    }
}

impl BlobStore for Blobs {
    fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        locked(&self.calls).push(BlobCall::Put(hash));
        self.refuse(&[hash])?;
        let stored = self.inner.put(home, bytes)?;
        self.mend(&[stored]);
        Ok(stored)
    }

    fn put_batch(
        &self,
        home: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        let hashes = payloads.iter().map(|bytes| ContentHash::of(bytes));
        let hashes: Vec<_> = hashes.collect();
        locked(&self.calls).push(BlobCall::Batch(hashes.clone()));
        self.refuse(&hashes)?;
        let stored = self.inner.put_batch(home, payloads)?;
        self.mend(&stored);
        Ok(stored)
    }

    fn get(&self, home: CompartmentId, hash: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.calls).push(BlobCall::Get(*hash));
        self.harmed_read(home, hash)
    }

    fn get_within(
        &self,
        home: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        locked(&self.calls).push(BlobCall::Within(*hash, bound));
        Ok(match self.harmed_read(home, hash)? {
            None => BoundedBlob::Absent,
            Some(bytes) if bytes.len() as u64 > bound => BoundedBlob::Longer(bytes.len() as u64),
            Some(bytes) => BoundedBlob::Within(bytes),
        })
    }
}

struct Relay {
    rig: Rig,
    store: Arc<Hooked>,
    blobs: Arc<Blobs>,
    runner: Arc<InMemoryRunner>,
    quotes: Arc<p5_model::Quotes>,
    worker: Worker,
    task: TaskId,
    first_reads: Option<usize>,
}

fn policy() -> ProviderPolicy {
    let model = ModelVersion::new("model-1").unwrap();
    ProviderPolicy::new(model, InstructionVersion::new("rules-1").unwrap(), 64)
}

fn body(call: usize) -> Vec<u8> {
    format!("the provider body of call {call}").into_bytes()
}

fn asks(call: usize) -> RunRequest {
    RunRequest::ProviderCall(body(call))
}

impl Relay {
    fn new(requests: Vec<RunRequest>) -> Self {
        let rig = Rig::new();
        let Record::Scope(mut scope) = rig.row(&Key::Scope(rig.scope)).into_record() else {
            panic!("a scope row")
        };
        scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
        rig.put(Record::Scope(scope));
        let event = rig.take_in(arrival("goal"));
        let task = rig.kernel.bind(event).unwrap().unwrap();
        let store = Hooked::over(rig.worker_store());
        let host = rig.ports.worker();
        host.clock().set(rig.at());
        let mut ports = host.ports();
        let blobs = Blobs::over(ports.blob_store.clone());
        ports.record_store = store.clone();
        ports.blob_store = blobs.clone();
        let quotes = p5_model::Quotes::over(ports.model_access);
        ports.model_access = quotes.clone();
        let runner = Arc::new(InMemoryRunner::default());
        runner.on_submit(Box::new(move |_| {
            Box::new(Asks(requests.clone().into_iter()))
        }));
        let limits = RunLimits::new(200, 600_000, PageLimit::new(4).unwrap());
        let worker = Worker::new(ports, runner.clone(), vec![], limits)
            .unwrap()
            .with_provider(policy(), Cost::from_billionths(0));
        let mut relay = Self {
            rig,
            store,
            blobs,
            runner,
            quotes,
            worker,
            task,
            first_reads: None,
        };
        assert_eq!(relay.did(), PassKind::Claimed);
        relay
    }

    fn started(requests: Vec<RunRequest>) -> Self {
        let mut relay = Self::new(requests);
        assert_eq!(relay.did(), PassKind::Started);
        relay
    }

    fn did(&mut self) -> PassKind {
        self.worker.pass().did
    }

    #[track_caller]
    fn relayed(&mut self) -> (usize, RunReply) {
        let from = self.store.gets().len();
        let did = self.did();
        assert!(matches!(did, PassKind::Relayed(_)), "{did:?}");
        let log = self.runner.log(self.runner.runs()[0]);
        let Some(RunEvent::Answered(_, reply)) = log.last() else {
            panic!("{log:?}")
        };
        (self.store.gets().len() - from, reply.clone())
    }

    #[track_caller]
    fn answered(&mut self, more: usize) {
        let (read, reply) = self.relayed();
        assert!(matches!(reply, RunReply::Model(_)), "{reply:?}");
        let first = *self.first_reads.get_or_insert(read);
        assert_eq!(
            read,
            first + more,
            "rows read by key, against the first call"
        );
    }

    #[track_caller]
    fn blob_calls(&mut self) -> Vec<BlobCall> {
        let from = locked(&self.blobs.calls).len();
        self.answered(0);
        locked(&self.blobs.calls)[from..].to_vec()
    }

    fn during<T>(&mut self, pass: impl FnOnce(&mut Self) -> T) -> (T, Vec<BlobCall>) {
        let from = locked(&self.blobs.calls).len();
        let result = pass(self);
        (result, locked(&self.blobs.calls)[from..].to_vec())
    }

    fn sent(&self) -> (usize, usize) {
        let model = self.rig.ports.model_access();
        (model.calls().len(), model.forwards().len())
    }

    #[track_caller]
    fn refused(&mut self) -> KernelError {
        let did = self.did();
        let PassKind::Relayed(turn) = did else {
            panic!("{did:?}")
        };
        turn.refused.expect("a verb refused the request")
    }

    fn spent(&self) -> (usize, u64) {
        let row = self.rig.row(&Key::Spend(self.rig.scope)).into_record();
        let Record::Spend(spend) = row else {
            panic!("a spend row")
        };
        (spend.holds.len(), spend.settled.billionths())
    }

    fn run(&self) -> RunId {
        let entries = self.rig.trace_entries();
        let begun = |label: TraceLabel| entries.iter().find(|entry| entry.kind == label.kind());
        begun(TraceLabel::Checkpoint).expect("a begun run").run
    }

    fn requests(&self) -> Vec<ContentHash> {
        let blobs = self.rig.ports.ports().blob_store;
        let entry = |position| {
            let id = run_entry_id(self.run(), TraceLabel::Request, position);
            let row = self.rig.observer().get(&Key::TraceEntry(id)).unwrap()?;
            let Record::TraceEntry(entry) = row.into_record() else {
                panic!("a trace entry")
            };
            let PayloadRef::Stored(hash) = entry.payload_ref else {
                panic!("a stored manifest")
            };
            let bytes = blobs.get(entry.compartment, &hash).unwrap().unwrap();
            Some(Manifest::from_blob(&bytes, &hash).unwrap().prompt_hash())
        };
        (0..).map_while(entry).collect()
    }

    #[track_caller]
    fn holds(&self, bodies: &[Vec<u8>]) {
        let want: Vec<_> = bodies.iter().map(|body| ContentHash::of(body)).collect();
        assert_eq!(self.requests(), want, "the run's requests in their order");
        let requests = self.rig.trace_entries().into_iter();
        let stored = requests.filter(|entry| entry.kind == TraceLabel::Request.kind());
        assert_eq!(stored.count(), want.len(), "no request stands past a gap");
    }

    #[track_caller]
    fn rebuilds(&self, bodies: &[Vec<u8>]) {
        for (position, body) in (0..).zip(bodies) {
            let id = run_entry_id(self.run(), TraceLabel::Request, position);
            let prompt = self.rig.kernel.rebuild_prompt(id).unwrap();
            assert_eq!(prompt.bytes(), body, "position {position}");
        }
    }
}

#[test]
fn a_late_provider_call_of_a_run_reads_as_many_rows_as_its_first() {
    let calls = 48;
    let mut relay = Relay::started((0..calls).map(asks).collect());
    for _ in 0..calls {
        relay.answered(0);
    }
    relay.holds(&(0..calls).map(body).collect::<Vec<_>>());
}

#[test]
fn a_first_body_at_the_turn_cap_weighs_in_the_next_claim() {
    let requests = [vec![RunRequest::WakeContext; 200], vec![asks(0)]].concat();
    let (send, asked) = std::sync::mpsc::channel();
    let look = Arc::new(move |len: u64, _: Option<&mut Option<u64>>| send.send(len).is_err());
    let worker = Relay::new(requests).worker;
    let mut worker = worker.with_room(policy(), Cost::from_billionths(0), Some(look));
    let did = [(); 202].map(|()| worker.pass().did);
    assert_eq!(did[201], PassKind::Ended(tod_kernel::EndCause::TurnCap));
    worker.pass();
    assert_eq!(asked.try_iter().last(), Some(body(0).len() as u64));
}

/// A run whose one call waits for room, and the flag that its look reads.
fn waiting() -> (Relay, Arc<AtomicBool>) {
    let (mut relay, full) = (Relay::new(vec![asks(0)]), Arc::new(AtomicBool::new(true)));
    let read = full.clone();
    let look = Arc::new(move |_: u64, _: Option<&mut Option<u64>>| read.load(Ordering::SeqCst));
    let worker = relay.worker;
    relay.worker = worker.with_room(policy(), Cost::from_billionths(0), Some(look));
    let did = [relay.did(), relay.did()];
    assert_eq!(did, [PassKind::Started, PassKind::Quiet]);
    (relay, full)
}

#[test]
fn a_call_whose_task_moves_while_it_waits_is_refused_with_nothing_stored_or_sent() {
    let moves = [(true, false), (true, true), (false, true)];
    let rows = moves
        .into_iter()
        .flat_map(|moved| [(moved, true), (moved, false)]);
    for ((moves_scope, moves_home), is_full) in rows {
        let (mut relay, full) = waiting();
        let (rig, (mut task, _)) = (&relay.rig, relay.rig.task(relay.task));
        let other = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        let home = if moves_scope { other } else { rig.scope };
        let mut scope = rig.scope_record(home, None, &[other, rig.scope]);
        scope.budget = Budget::capped_at(Cost::from_billionths(ROOMY));
        rig.put(Record::Scope(scope));
        task.scope = home;
        if moves_home {
            task.compartment = CompartmentId::of(other);
        }
        rig.put(Record::Task(task));
        full.store(is_full, Ordering::SeqCst);
        let quoted = relay.quotes.seen().len();
        let (refused, blobs) = relay.during(Relay::refused);
        let row = format!("{moves_scope} {moves_home} {is_full}");
        assert_eq!(refused, KernelError::Unavailable, "{row}");
        assert_eq!(relay.quotes.seen().len(), quoted, "{row}: no quote");
        assert_eq!((blobs, relay.sent()), (vec![], (0, 0)));
        assert_eq!(relay.requests(), []);
        for scope in [other, relay.rig.scope] {
            let spend = relay.rig.observer().get(&Key::Spend(scope));
            assert_eq!(spend, Ok(None), "no hold");
        }
    }
}

/// A read of the run's open wait fails at the second look of the first call, so its answer comes ahead of that look.
#[test]
fn the_moment_of_a_call_s_wait_ends_with_its_answer() {
    let wait = CorrelationId::mint(Timestamp::from_millis(START), 9).unwrap();
    let opens = RunRequest::RegisterWait(wait_on(wait, START + 600_000));
    let mut relay = Relay::new(vec![opens, asks(0), asks(1)]);
    let moments = Arc::new(Mutex::new(Vec::new()));
    let seen = moments.clone();
    let look = Arc::new(move |_: u64, since: Option<&mut Option<u64>>| {
        since.is_some_and(|since| {
            locked(&seen).push(*since);
            since.get_or_insert(7) == &7
        })
    });
    let worker = relay.worker;
    relay.worker = worker.with_room(policy(), Cost::from_billionths(ROOMY), Some(look));
    assert_eq!(relay.did(), PassKind::Started);
    relay.relayed();
    assert_eq!([relay.did(), relay.did()], [const { PassKind::Quiet }; 2]);
    let fault = PortErrorKind::Unavailable;
    relay.store.fail_get_of(Key::Wait(wait), fault);
    assert_eq!(relay.relayed().1, RunReply::Refused(RunRefusal::Busy));
    assert_eq!(relay.did(), PassKind::Quiet);
    assert_eq!(*locked(&moments), [None, Some(7), None]);
}

#[test]
fn a_call_that_waits_over_a_renewal_is_made_once_and_charged_once() {
    let (mut relay, full) = waiting();
    let due = Timestamp::from_millis(START + 10_000);
    relay.rig.observer().set(due);
    let pass = relay.worker.pass();
    assert_eq!((pass.renewed, pass.did), (true, PassKind::Quiet));
    full.store(false, Ordering::SeqCst);
    relay.answered(0);
    assert_eq!((relay.did(), relay.sent()), (PassKind::Quiet, (0, 1)));
    relay.holds(&[body(0)]);
    let (holds, settled) = relay.spent();
    assert!(holds == 0 && settled > 0, "{holds} {settled}");
}

#[test]
fn a_request_of_another_handle_between_two_calls_is_passed_over() {
    let mut relay = Relay::started((0..4).map(asks).collect());
    relay.answered(0);
    relay.answered(0);
    let other = relay.rig.other_worker();
    let row = relay.rig.task(relay.task).0;
    let lease = Lease::new(row.id, row.fencing_token, row.lease_expires_at.unwrap());
    let limit = Cost::from_billionths(u64::MAX);
    for call in [10, 11] {
        let outcome = other.provider_call(&lease, relay.run(), &policy(), &body(call), limit);
        assert!(
            matches!(outcome, Ok(ModelOutcome::Answered { .. })),
            "{outcome:?}"
        );
    }
    relay.answered(2);
    relay.answered(0);
    relay.holds(&[0, 1, 10, 11, 2, 3].map(body));
}

#[test]
fn a_run_whose_submit_is_repeated_takes_its_first_positions_with_equal_reads() {
    for call in [FailedCall::SubmitDropped, FailedCall::SubmitApplied] {
        let mut relay = Relay::new((0..3).map(asks).collect());
        relay.runner.fail_next(call, PortErrorKind::OutcomeUnknown);
        assert_eq!(relay.did(), PassKind::Quiet, "{call:?}");
        assert_eq!(relay.did(), PassKind::Started, "{call:?}");
        for _ in 0..3 {
            relay.answered(0);
        }
        relay.holds(&[0, 1, 2].map(body));
    }
}

#[test]
fn a_call_behind_a_fault_takes_the_next_position() {
    let mut relay = Relay::started((0..3).map(asks).collect());
    relay.answered(0);
    let model = relay.rig.ports.model_access();
    model.fail_next(ModelError::new(ModelFault::Overloaded, "an armed fault"));
    let refused = RunReply::Refused(RunRefusal::Recover(ModelRecovery::BackOff));
    let first = relay.first_reads.unwrap();
    assert_eq!(relay.relayed(), (first, refused));
    relay.answered(0);
    relay.holds(&[0, 1, 2].map(body));
}

#[test]
fn a_call_behind_a_refusal_takes_the_position_that_stayed_free() {
    let wait = wait_on(Rig::new().correlation(), START + 600_000);
    let id = wait.correlation_id;
    let requests = vec![asks(0), RunRequest::RegisterWait(wait), asks(1), asks(2)];
    let mut relay = Relay::started(requests);
    relay.answered(0);
    assert_eq!(relay.relayed().1, RunReply::Wait(WaitState::Open));
    let quiet = RunReply::Refused(RunRefusal::Quiet);
    assert_eq!(relay.relayed().1, quiet, "the quote passes the wait budget");
    let mut row = relay.rig.wait(id);
    row.state = WaitState::Cancelled;
    relay.rig.put(Record::Wait(row));
    relay.answered(1);
    relay.holds(&[0, 2].map(body));
}

#[test]
fn a_call_behind_an_unstored_body_takes_the_position_that_stayed_free() {
    let mut relay = Relay::started((0..3).map(asks).collect());
    relay.answered(0);
    let spent = relay.spent();
    *locked(&relay.blobs.refused) = Some(ContentHash::of(&body(1)));
    let refused = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, refused);
    assert_eq!(relay.sent(), (0, 1));
    assert_eq!((spent.0, relay.spent()), (0, spent));
    relay.answered(0);
    relay.holds(&[0, 2].map(body));
}

#[test]
fn a_call_behind_a_request_whose_commit_lost_its_reply_passes_it_over() {
    let mut relay = Relay::started((0..3).map(asks).collect());
    relay.answered(0);
    let spent = relay.spent();
    relay.store.lose_commit_reply_after(1);
    let refused = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, refused);
    assert_eq!(
        relay.sent(),
        (0, 1),
        "the request whose commit lost its reply is unsent"
    );
    assert_eq!((spent.0, relay.spent()), (0, spent));
    relay.answered(1);
    relay.holds(&[0, 1, 2].map(body));
}

#[test]
fn an_answered_call_reads_the_spend_row_three_times_and_a_failed_first_read_refuses_it() {
    let mut relay = Relay::started((0..3).map(asks).collect());
    let row = Key::Spend(relay.rig.scope);
    let port_calls = |relay: &Relay| {
        let store = &relay.store;
        let commits = store.commit_attempts().len();
        let (blobs, gets) = (locked(&relay.blobs.calls).len(), store.gets().len());
        [store.reads(&row), gets, commits, store.clock_reads(), blobs]
    };
    for call in 0..2 {
        let before = port_calls(&relay);
        relay.answered(0);
        let made = port_calls(&relay);
        let made = [0, 1, 2, 3, 4].map(|at| made[at] - before[at]);
        let rule = "the row's reads, all reads by key, the commits, the store's clock reads, the blob calls";
        assert_eq!(made, [3, 15, 4, 4, 3], "call {call}: {rule}");
    }
    let (spent, sent, before) = (relay.spent(), relay.sent(), port_calls(&relay));
    let store = relay.store.clone();
    store.fail_get_of(row.clone(), PortErrorKind::Unavailable);
    assert_eq!(relay.refused(), KernelError::Unavailable);
    assert_eq!((relay.spent(), relay.sent()), (spent, sent));
    let after = port_calls(&relay);
    let made = [0, 2, 4].map(|at| after[at] - before[at]);
    assert_eq!(made, [1, 0, 0], "the row, the commits, the blob calls");
    relay.holds(&[0, 1].map(body));
}

/// A hold that names no call is of no run, so it leaves the run's first position free.
#[test]
fn a_hold_that_names_no_call_leaves_the_first_position_free() {
    let mut relay = Relay::started(vec![asks(0)]);
    let row = relay.rig.task(relay.task).0;
    let lease = Lease::new(row.id, row.fencing_token, row.lease_expires_at.unwrap());
    let (other, id) = (relay.rig.other_worker(), relay.rig.correlation());
    let placed = other.reserve_spend(&lease, id, Cost::from_billionths(7));
    assert_eq!(placed, Ok(()));
    relay.answered(0);
    relay.holds(&[body(0)]);
}

fn long_body() -> (Vec<u8>, Vec<ContentHash>) {
    let body: Vec<u8> = (0..=250).cycle().take(20_000).collect();
    let parts = body.chunks(8_192).map(ContentHash::of).collect();
    (body, parts)
}

fn listing(body: &[u8]) -> ContentHash {
    let parts = body.chunks(8_192).map(ContentHash::of);
    let parts = parts.map(EvidenceRef::Blob).collect();
    let manifest = Manifest::new(parts, vec![], body.len() as u64, ContentHash::of(body));
    ContentHash::of(&manifest.unwrap().to_bytes().unwrap())
}

fn batch(parts: &[ContentHash], body: &[u8]) -> BlobCall {
    BlobCall::Batch([parts, &[listing(body)]].concat())
}

fn read_back(body: &[u8]) -> Vec<BlobCall> {
    let parts = body.chunks(8_192).enumerate();
    let within =
        |(at, part)| BlobCall::Within(ContentHash::of(part), (body.len() - at * 8_192) as u64);
    parts.map(within).collect()
}

fn repeated_and_changed_in_its_first_part(first: &[u8]) -> [(Vec<u8>, Vec<ContentHash>); 2] {
    let mut changed = first.to_vec();
    changed[0] ^= 1;
    let head = ContentHash::of(&changed[..8_192]);
    [(first.to_vec(), vec![]), (changed, vec![head])]
}

#[track_caller]
fn puts_the_answer(calls: &[BlobCall]) {
    let one = matches!(calls, [BlobCall::Put(_)]);
    assert!(one, "the answer alone is put behind the send: {calls:?}");
}

#[test]
fn a_body_puts_as_one_batch_the_parts_that_the_run_s_last_body_lacks() {
    let (first, parts) = long_body();
    let second = [&first[..16_384], b"another tail"].concat();
    let shorter = second[8_192..].to_vec();
    let mut changed = shorter.clone();
    changed[0] ^= 1;
    let head = ContentHash::of(&changed[..8_192]);
    let tail = ContentHash::of(b"another tail");
    let bodies = [&first, &second, &second, &shorter, &changed].map(Clone::clone);
    let listed = [
        parts.clone(),
        vec![tail],
        vec![],
        vec![parts[1], tail],
        vec![head],
    ];
    let mut relay = Relay::started(bodies.clone().map(RunRequest::ProviderCall).to_vec());
    for (body, put) in bodies.iter().zip(listed) {
        let calls = relay.blob_calls();
        let mut want = vec![batch(&put, body)];
        want.extend(read_back(body));
        assert_eq!(calls[..want.len()], want);
        puts_the_answer(&calls[want.len()..]);
    }
    relay.holds(&bodies);
}

#[test]
fn a_shared_part_that_the_store_lost_or_damaged_is_put_again() {
    let (first, parts) = long_body();
    for (second, fresh) in repeated_and_changed_in_its_first_part(&first) {
        for harm in [Harm::Lost, Harm::Damaged, Harm::Swapped, Harm::Grown] {
            let bodies = [first.clone(), second.clone()];
            let requests = bodies.clone().map(RunRequest::ProviderCall);
            let mut relay = Relay::started(requests.to_vec());
            relay.answered(0);
            *locked(&relay.blobs.harmed) = Some((parts[1], harm));
            let calls = relay.blob_calls();
            let want = [
                batch(&fresh, &second),
                BlobCall::Within(ContentHash::of(&second[..8_192]), 20_000),
                BlobCall::Within(parts[1], 11_808),
                BlobCall::Put(parts[1]),
                BlobCall::Within(parts[1], 11_808),
                BlobCall::Within(parts[2], 3_616),
            ];
            assert_eq!(calls[..want.len()], want, "{harm:?}, {fresh:?}");
            puts_the_answer(&calls[want.len()..]);
            assert_eq!(relay.sent(), (0, 2), "{harm:?}, {fresh:?}");
            relay.holds(&bodies);
            relay.rebuilds(&bodies);
        }
    }
}

#[test]
fn a_shared_part_that_its_second_put_leaves_unmended_refuses_the_call_ahead_of_its_send() {
    let (body, parts) = long_body();
    let (last, grown) = (parts[2], 16_384 + 100_000);
    let refused = port_error(PortErrorKind::Refused);
    let length = TraceError::LengthMismatch {
        stated: 20_000,
        actual: grown,
    };
    let legs = [
        (
            Harm::Lost,
            false,
            KernelError::Trace(TraceError::MissingPart(2)),
        ),
        (Harm::Damaged, false, refused.clone()),
        (
            Harm::Swapped,
            false,
            KernelError::Trace(TraceError::PartMismatch(2)),
        ),
        (Harm::Grown, false, KernelError::Trace(length)),
        (Harm::Lost, true, refused),
    ];
    for (second, fresh) in repeated_and_changed_in_its_first_part(&body) {
        for (harm, put_refused, error) in legs.clone() {
            let leg = format!("{harm:?}, a refused put {put_refused}, {fresh:?}");
            let bodies = [&body, &second, &second].map(Clone::clone);
            let requests = bodies.map(RunRequest::ProviderCall);
            let mut relay = Relay::started(requests.to_vec());
            relay.answered(0);
            let spent = relay.spent();
            *locked(&relay.blobs.harmed) = Some((last, harm));
            *locked(&relay.blobs.lasting) = true;
            *locked(&relay.blobs.refused) = put_refused.then_some(last);
            let (answer, calls) = relay.during(|relay| relay.refused());
            assert_eq!(answer, error, "{leg}");
            let mut want = vec![batch(&fresh, &second)];
            want.extend(read_back(&second));
            want.push(BlobCall::Put(last));
            if !put_refused {
                want.push(BlobCall::Within(last, 3_616));
            }
            assert_eq!(calls, want, "{leg}");
            assert_eq!(relay.sent(), (0, 1), "{leg}");
            assert_eq!((spent.0, relay.spent()), (0, spent), "{leg}");
            relay.holds(std::slice::from_ref(&body));
            *locked(&relay.blobs.harmed) = None;
            relay.answered(0);
            relay.holds(&[body.clone(), second.clone()]);
        }
    }
}

#[test]
fn a_refused_batch_leaves_the_blobs_harms_and_rows_as_they_stood() {
    let inner = Rig::new().ports.ports().blob_store;
    let home = CompartmentId::of(Rig::new().scope);
    let blobs = Blobs::over(inner.clone());
    let [kept, fresh, refused] = [&b"kept"[..], b"fresh", b"refused"];
    let hash = blobs.put(home, kept).unwrap();
    *locked(&blobs.harmed) = Some((hash, Harm::Lost));
    *locked(&blobs.refused) = Some(ContentHash::of(refused));
    let batch = [kept, fresh, refused];
    let error = blobs.put_batch(home, &batch).unwrap_err();
    assert_eq!(error.kind(), PortErrorKind::Refused);
    assert_eq!(blobs.get(home, &hash), Ok(None), "the harm stays armed");
    assert_eq!(inner.get(home, &ContentHash::of(fresh)), Ok(None));
    blobs.put_batch(home, &batch).unwrap();
    assert_eq!(blobs.get(home, &hash), Ok(Some(kept.to_vec())));
}

#[test]
fn a_shared_part_whose_read_fails_refuses_the_call_ahead_of_its_send() {
    for kind in [PortErrorKind::Unavailable, PortErrorKind::OutcomeUnknown] {
        let (body, parts) = long_body();
        let request = RunRequest::ProviderCall(body.clone());
        let mut relay = Relay::started(vec![request.clone(), request.clone(), request]);
        relay.answered(0);
        let spent = relay.spent();
        *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread(kind)));
        let refused = RunReply::Refused(RunRefusal::Invalid);
        let (answer, calls) = relay.during(|relay| relay.relayed().1);
        assert_eq!(answer, refused, "{kind:?}");
        let mut want = vec![batch(&[], &body)];
        want.extend_from_slice(&read_back(&body)[..2]);
        assert_eq!(calls, want, "{kind:?}");
        assert_eq!(relay.sent(), (0, 1), "{kind:?}");
        assert_eq!((spent.0, relay.spent()), (0, spent), "{kind:?}");
        *locked(&relay.blobs.harmed) = None;
        relay.answered(0);
        relay.holds(&[body.clone(), body]);
    }
}

#[test]
fn a_refused_batch_of_parts_sends_nothing_and_leaves_no_hold() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request]);
    *locked(&relay.blobs.refused) = Some(parts[1]);
    let answer = RunReply::Refused(RunRefusal::Invalid);
    let (reply, calls) = relay.during(|relay| relay.relayed().1);
    assert_eq!(reply, answer);
    assert_eq!(calls, [batch(&parts, &body)]);
    assert_eq!(relay.sent(), (0, 0));
    assert_eq!(relay.spent(), (0, 0));
    relay.holds(&[]);
    relay.answered(0);
    relay.holds(&[body]);
}

#[test]
fn a_body_s_whole_hash_holds_as_bodies_grow_shrink_and_change() {
    let part = 8_192;
    let whole: Vec<u8> = (0..=250).cycle().take(5 * part + 100).collect();
    let changed = |at: usize, len: usize| {
        let mut body = whole[..len].to_vec();
        body[at] ^= 1;
        body
    };
    let bodies = vec![
        whole[..2 * part + 700].to_vec(),
        changed(2 * part + 699, 2 * part + 701),
        whole[..4 * part].to_vec(),
        whole[..4 * part + 1].to_vec(),
        whole[..3 * part].to_vec(),
        whole[..2 * part].to_vec(),
        whole.clone(),
        changed(0, whole.len()),
        changed(4 * part, whole.len()),
        vec![],
        whole[..1].to_vec(),
        whole.clone(),
        whole.clone(),
    ];
    let requests = bodies.iter().cloned().map(RunRequest::ProviderCall);
    let mut relay = Relay::started(requests.collect());
    for _ in &bodies {
        relay.answered(0);
    }
    relay.holds(&bodies);
    relay.rebuilds(&bodies);
}

fn port_error(kind: PortErrorKind) -> KernelError {
    KernelError::Trace(TraceError::Port(PortError::new(kind, "")))
}

#[test]
fn a_failed_batch_answers_ahead_of_a_read_back_that_would_fail() {
    let (body, parts) = long_body();
    let mut relay = Relay::started(vec![RunRequest::ProviderCall(body.clone())]);
    *locked(&relay.blobs.refused) = Some(listing(&body));
    *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread(PortErrorKind::Unavailable)));
    let put = port_error(PortErrorKind::Refused);
    let (answer, calls) = relay.during(|relay| relay.refused());
    assert_eq!(answer, put, "the put's kind, and not the read's");
    assert_eq!(calls, [batch(&parts, &body)]);
    assert_eq!(relay.sent(), (0, 0));
    assert_eq!(relay.spent(), (0, 0));
    relay.holds(&[]);
}

#[test]
fn a_manifest_ahead_of_a_failed_read_back_is_named_by_no_entry() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request]);
    *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread(PortErrorKind::Unavailable)));
    assert_eq!(relay.refused(), port_error(PortErrorKind::Unavailable));
    let home = CompartmentId::of(relay.rig.scope);
    let blobs = relay.rig.ports.ports().blob_store;
    let stands = blobs.get(home, &listing(&body)).unwrap().is_some();
    assert!(stands, "the batch stored the manifest behind its parts");
    assert_eq!(relay.sent(), (0, 0));
    assert_eq!(relay.spent(), (0, 0));
    relay.holds(&[]);
    *locked(&relay.blobs.harmed) = None;
    let calls = relay.blob_calls();
    let mut want = vec![batch(&parts, &body)];
    want.extend(read_back(&body));
    assert_eq!(calls[..4], want, "the next call puts and reads each part");
    puts_the_answer(&calls[4..]);
    let (holds, settled) = relay.spent();
    assert_eq!((holds, settled > 0), (0, true));
    relay.holds(&[body]);
}

#[test]
fn a_body_that_ends_inside_a_part_of_the_run_s_last_body_is_recorded_whole() {
    let (whole, _) = long_body();
    let lengths = [20_000, 10_000, 8_192, 100, 16_384, 16_383, 0, 8_193];
    let bodies = lengths.map(|len| whole[..len].to_vec());
    let requests = bodies.iter().cloned().map(RunRequest::ProviderCall);
    let mut relay = Relay::started(requests.collect());
    let mut last: Vec<ContentHash> = vec![];
    for body in &bodies {
        let parts: Vec<_> = body.chunks(8_192).map(ContentHash::of).collect();
        let lacks = |index: &usize| last.get(*index) != Some(&parts[*index]);
        let put: Vec<_> = (0..parts.len()).filter(lacks).collect();
        let put: Vec<_> = put.into_iter().map(|index| parts[index]).collect();
        let calls = relay.blob_calls();
        let mut want = vec![batch(&put, body)];
        want.extend(read_back(body));
        assert_eq!(calls[..want.len()], want, "{} bytes", body.len());
        puts_the_answer(&calls[want.len()..]);
        last = parts;
    }
    relay.holds(&bodies);
    relay.rebuilds(&bodies);
}

#[test]
fn the_next_run_of_a_worker_starts_at_its_first_position_with_nothing_kept() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request.clone(), request]);
    relay.answered(0);
    relay.answered(0);
    relay
        .runner
        .fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
    let ended = relay.did();
    assert!(matches!(ended, PassKind::Ended(_)), "{ended:?}");
    let first = relay.run();
    let event = relay.rig.take_in(arrival("a second goal"));
    relay.rig.kernel.bind(event).unwrap().unwrap();
    assert_eq!(relay.did(), PassKind::Claimed);
    assert_eq!(relay.did(), PassKind::Started);
    let (did, calls) = relay.during(Relay::did);
    assert!(matches!(did, PassKind::Relayed(_)), "{did:?}");
    let mut want = vec![batch(&parts, &body)];
    want.extend(read_back(&body));
    assert_eq!(calls[..want.len()], want, "the first call puts each part");
    let requests = relay.rig.trace_entries().into_iter();
    let requests = requests.filter(|entry| entry.kind == TraceLabel::Request.kind());
    let later: Vec<_> = requests.filter(|entry| entry.run != first).collect();
    let [entry] = &later[..] else {
        panic!("one request of the next run: {later:?}")
    };
    let id = run_entry_id(entry.run, TraceLabel::Request, 0);
    assert_eq!(entry.id, id, "the next run's first position");
}
