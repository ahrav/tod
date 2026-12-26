mod support;

use std::sync::{Arc, Mutex};

use support::{Hooked, Rig, START, arrival, locked, wait_on};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::model_access::{ModelError, ModelFault, ModelRecovery};
use tod_core::ports::record_store::{PageLimit, Record, RecordStore};
use tod_core::ports::runner::{FailedCall, InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::records::{
    Budget, CompartmentId, ContentHash, Cost, EvidenceRef, InstructionVersion, Key, ModelVersion,
    PayloadRef, RunId, TaskId, WaitState,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Harm {
    Lost,
    Damaged,
    Swapped,
    Grown,
    Unread,
}

struct Blobs {
    inner: Arc<dyn BlobStore>,
    calls: Mutex<Vec<BlobCall>>,
    refused: Mutex<Option<ContentHash>>,
    harmed: Mutex<Option<(ContentHash, Harm)>>,
}

impl Blobs {
    fn judge(&self, hash: ContentHash) -> Result<(), PortError> {
        match locked(&self.refused).take_if(|chosen| *chosen == hash) {
            Some(_) => Err(PortError::new(PortErrorKind::Refused, "an armed refusal")),
            None => {
                let mended = |harm| harm != Harm::Unread;
                let armed = &mut locked(&self.harmed);
                armed.take_if(|(chosen, harm)| *chosen == hash && mended(*harm));
                Ok(())
            }
        }
    }
}

impl BlobStore for Blobs {
    fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        locked(&self.calls).push(BlobCall::Put(hash));
        self.judge(hash)?;
        self.inner.put(home, bytes)
    }

    fn put_batch(
        &self,
        home: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        let hashes = payloads.iter().map(|bytes| ContentHash::of(bytes));
        let hashes: Vec<_> = hashes.collect();
        locked(&self.calls).push(BlobCall::Batch(hashes.clone()));
        hashes.into_iter().try_for_each(|hash| self.judge(hash))?;
        self.inner.put_batch(home, payloads)
    }

    fn get(&self, home: CompartmentId, hash: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.calls).push(BlobCall::Get(*hash));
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
            Some(Harm::Unread) => failed(PortErrorKind::Unavailable),
        }
    }
}

struct Relay {
    rig: Rig,
    store: Arc<Hooked>,
    blobs: Arc<Blobs>,
    runner: Arc<InMemoryRunner>,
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
        let blobs = Arc::new(Blobs {
            inner: ports.blob_store.clone(),
            calls: Mutex::default(),
            refused: Mutex::default(),
            harmed: Mutex::default(),
        });
        ports.record_store = store.clone();
        ports.blob_store = blobs.clone();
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
fn a_run_that_is_offered_again_keeps_its_walk() {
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
    *locked(&relay.blobs.refused) = Some(ContentHash::of(&body(1)));
    let refused = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, refused);
    relay.answered(0);
    relay.holds(&[0, 2].map(body));
}

#[test]
fn a_call_behind_a_request_whose_commit_lost_its_reply_passes_it_over() {
    let mut relay = Relay::started((0..3).map(asks).collect());
    relay.answered(0);
    relay.store.lose_commit_reply_after(1);
    let refused = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, refused);
    let sent = relay.rig.ports.model_access().forwards().len();
    assert_eq!(sent, 1, "the request whose commit lost its reply is unsent");
    relay.answered(1);
    relay.holds(&[0, 1, 2].map(body));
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

fn read_back(parts: &[ContentHash]) -> impl Iterator<Item = BlobCall> {
    parts.iter().copied().map(BlobCall::Get)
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
    let tail = ContentHash::of(b"another tail");
    let bodies = [&first, &second, &second, &shorter].map(Clone::clone);
    let listed = [
        (parts.clone(), parts.clone()),
        (vec![tail], vec![parts[0], parts[1], tail]),
        (vec![], vec![parts[0], parts[1], tail]),
        (vec![parts[1], tail], vec![parts[1], tail]),
    ];
    let mut relay = Relay::started(bodies.clone().map(RunRequest::ProviderCall).to_vec());
    for (body, (put, read)) in bodies.iter().zip(listed) {
        let calls = relay.blob_calls();
        let mut want = vec![batch(&put, body)];
        want.extend(read_back(&read));
        assert_eq!(calls[..want.len()], want);
        puts_the_answer(&calls[want.len()..]);
    }
    relay.holds(&bodies);
}

#[test]
fn a_shared_part_that_the_store_lost_or_damaged_is_put_again() {
    for harm in [Harm::Lost, Harm::Damaged, Harm::Swapped, Harm::Grown] {
        let (body, parts) = long_body();
        let request = RunRequest::ProviderCall(body.clone());
        let mut relay = Relay::started(vec![request.clone(), request]);
        relay.answered(0);
        *locked(&relay.blobs.harmed) = Some((parts[1], harm));
        let calls = relay.blob_calls();
        let mut want = vec![batch(&[], &body)];
        want.extend(read_back(&parts[..2]));
        want.push(BlobCall::Put(parts[1]));
        want.extend(read_back(&parts[1..]));
        assert_eq!(calls[..want.len()], want, "{harm:?}");
        puts_the_answer(&calls[want.len()..]);
        relay.holds(&[body.clone(), body]);
    }
}

#[test]
fn a_shared_part_whose_read_fails_refuses_the_call_ahead_of_its_send() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request.clone(), request]);
    relay.answered(0);
    *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread));
    let from = locked(&relay.blobs.calls).len();
    let refused = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, refused);
    let calls = locked(&relay.blobs.calls)[from..].to_vec();
    let mut want = vec![batch(&[], &body)];
    want.extend(read_back(&parts[..2]));
    assert_eq!(calls, want);
    assert_eq!(relay.rig.ports.model_access().forwards().len(), 1);
    *locked(&relay.blobs.harmed) = None;
    relay.answered(0);
    relay.holds(&[body.clone(), body]);
}

#[test]
fn a_refused_batch_of_parts_sends_nothing_and_leaves_no_hold() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request]);
    *locked(&relay.blobs.refused) = Some(parts[1]);
    let from = locked(&relay.blobs.calls).len();
    let answer = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(relay.relayed().1, answer);
    let calls = locked(&relay.blobs.calls)[from..].to_vec();
    assert_eq!(calls, [batch(&parts, &body)]);
    assert!(relay.rig.ports.model_access().forwards().is_empty());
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
    for (position, body) in (0..).zip(&bodies) {
        let id = run_entry_id(relay.run(), TraceLabel::Request, position);
        let prompt = relay.rig.kernel.rebuild_prompt(id).unwrap();
        assert_eq!(prompt.bytes(), body, "position {position}");
    }
}

fn port_error(kind: PortErrorKind) -> KernelError {
    KernelError::Trace(TraceError::Port(PortError::new(kind, "")))
}

#[test]
fn a_failed_batch_answers_ahead_of_a_read_back_that_would_fail() {
    let (body, parts) = long_body();
    let mut relay = Relay::started(vec![RunRequest::ProviderCall(body.clone())]);
    *locked(&relay.blobs.refused) = Some(listing(&body));
    *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread));
    let from = locked(&relay.blobs.calls).len();
    let put = port_error(PortErrorKind::Refused);
    assert_eq!(relay.refused(), put, "the put's kind, and not the read's");
    let calls = locked(&relay.blobs.calls)[from..].to_vec();
    assert_eq!(calls, [batch(&parts, &body)]);
    assert!(relay.rig.ports.model_access().forwards().is_empty());
    assert_eq!(relay.spent(), (0, 0));
    relay.holds(&[]);
}

#[test]
fn a_manifest_ahead_of_a_failed_read_back_is_named_by_no_entry() {
    let (body, parts) = long_body();
    let request = RunRequest::ProviderCall(body.clone());
    let mut relay = Relay::started(vec![request.clone(), request]);
    *locked(&relay.blobs.harmed) = Some((parts[1], Harm::Unread));
    assert_eq!(relay.refused(), port_error(PortErrorKind::Unavailable));
    let home = CompartmentId::of(relay.rig.scope);
    let blobs = relay.rig.ports.ports().blob_store;
    let stands = blobs.get(home, &listing(&body)).unwrap().is_some();
    assert!(stands, "the batch stored the manifest behind its parts");
    assert!(relay.rig.ports.model_access().forwards().is_empty());
    assert_eq!(relay.spent(), (0, 0));
    relay.holds(&[]);
    *locked(&relay.blobs.harmed) = None;
    let calls = relay.blob_calls();
    let mut want = vec![batch(&parts, &body)];
    want.extend(read_back(&parts));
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
        want.extend(read_back(&parts));
        assert_eq!(calls[..want.len()], want, "{} bytes", body.len());
        puts_the_answer(&calls[want.len()..]);
        last = parts;
    }
    relay.holds(&bodies);
    for (position, body) in (0..).zip(&bodies) {
        let id = run_entry_id(relay.run(), TraceLabel::Request, position);
        let prompt = relay.rig.kernel.rebuild_prompt(id).unwrap();
        assert_eq!(prompt.bytes(), body, "position {position}");
    }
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
    let from = locked(&relay.blobs.calls).len();
    let did = relay.did();
    assert!(matches!(did, PassKind::Relayed(_)), "{did:?}");
    let calls = locked(&relay.blobs.calls)[from..].to_vec();
    let mut want = vec![batch(&parts, &body)];
    want.extend(read_back(&parts));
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
