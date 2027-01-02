//! The cases of `Kernel::model_call` and `Kernel::begin_run`. Each case seeds its choice stream with `TOD_SEED`
//! and its label, and draws its workload before its first write.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::Forwarded;
use tod_core::ports::model_access::{
    AnswerShape, InMemoryModelAccess, ModelAccess, ModelError, ModelFault, ModelRecovery,
    StopReason,
};
use tod_core::ports::record_store::{
    CommitError, Expect, InMemoryRecordStore, Record, RecordStore, TRANSACTION_BOUND, Transaction,
};
use tod_core::ports::sandbox::Presence;
use tod_core::ports::secrets::{InMemorySecrets, Secret, Secrets};
use tod_core::records::Authority;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, InstructionVersion, Key, Locator, ModelVersion,
    Operation, OperationId, OperationState, PayloadRef, Receipt, RunId, ScopeId, Serves,
    SourceCursor, SourceId, Spend, TaskId, TaskState, TraceEntry, TraceId, Wait, WaitState,
    WorkerId, encode,
};
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, TraceContext, TraceError, TraceLabel, TracePayload,
    run_entry_id,
};
use tod_core::verbs::ProviderPolicy;
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

#[path = "support/p5.rs"]
#[allow(dead_code, reason = "the spend-cap support serves its own cases too")]
mod p5;

#[path = "support/p5_model.rs"]
mod p5_model;

use p5::{Logged, Observer, Worker, budget_note, new_scope, set_cap, spend_of};
use p5_model::{Blobs, Draws, LostReply, Quotes, entry_at, payload_of};
use support::{
    Handoff, Hooked, Rig, STALE_AFTER_MS, Stream, arrival, assert_refused,
    assert_refused_after_hook, peer_put, snapshot, tod_seed, tracker, wait_on,
};

const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const NOTHING: Cost = Cost::from_billionths(0);
/// A cap with room for every turn a case makes.
const ROOMY: u64 = 1 << 50;

fn stream(label: &str) -> Stream {
    Stream::new(tod_seed(), label)
}

/// Drawn text of 4 to 40 lowercase letters behind `tag`.
fn text(draws: &mut Stream, tag: &str) -> Vec<u8> {
    let len = draws.between(4, 40);
    let letters = (0..len).map(|_| char::from(b'a' + (draws.draw() % 26) as u8));
    format!("{tag} {}", letters.collect::<String>()).into_bytes()
}

fn policy(draws: &mut Stream) -> ModelPolicy {
    let model = ModelVersion::new(&format!("model-{}", draws.between(1, 9))).unwrap();
    let rules = InstructionVersion::new(&format!("rules-{}", draws.between(1, 9))).unwrap();
    let max_output = u32::try_from(draws.between(8, 48)).unwrap();
    ModelPolicy::new(model, rules, text(draws, "the host's rules:"), max_output)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Drawn(u128);

impl Entropy for Drawn {
    fn next_u128(&self) -> u128 {
        self.0
    }
}

/// One task's run over the rig, in a scope of its own, with the case's policy.
struct Case {
    rig: Rig,
    observer: Observer,
    scope: ScopeId,
    run: RunId,
    policy: ModelPolicy,
}

/// One kernel handle: a worker over the hooked store, with the blob wrapper in front of the shared blobs.
struct Handle {
    worker: Worker,
    blobs: Arc<Blobs>,
    quotes: Arc<Quotes>,
    replies: Arc<LostReply<Logged<Hooked>>>,
    draws: Arc<Draws>,
}

impl Handle {
    fn kernel(&self) -> &Kernel {
        &self.worker.kernel
    }

    fn call(&self, case: &Case, lease: &Lease, append: &[u8]) -> Result<ModelOutcome, KernelError> {
        let policy = &case.policy;
        self.kernel()
            .model_call(lease, case.run, policy, append, NO_LIMIT)
    }

    fn records(&self) -> &InMemoryRecordStore {
        self.worker.hooked().records()
    }
}

impl Case {
    fn new(policy: ModelPolicy, cap: u64) -> Self {
        let rig = Rig::new();
        let observer = Observer::default();
        let scope = new_scope(&rig, &observer, cap);
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        Self {
            rig,
            observer,
            scope,
            run,
            policy,
        }
    }

    fn handle(&self) -> Handle {
        let (rig, ports) = (&self.rig, self.rig.ports.worker());
        let store = Logged::over(Hooked::over(rig.worker_store()));
        self.observer.watch(store.inner());
        let mut wired = ports.ports();
        let blobs = Blobs::over(wired.blob_store);
        let quotes = Quotes::over(wired.model_access);
        let replies = LostReply::over(store.clone());
        let draws = Draws::over(wired.entropy);
        wired.record_store = replies.clone();
        wired.blob_store = blobs.clone();
        wired.model_access = quotes.clone();
        wired.entropy = draws.clone();
        wired.destination = rig.destination.sharing("worker", vec![]);
        let id = WorkerId::mint(rig.at(), rig.draw()).unwrap();
        let kernel = Arc::new(Kernel::new(wired, id));
        let worker = Worker {
            ports,
            store,
            kernel,
        };
        Handle {
            worker,
            blobs,
            quotes,
            replies,
            draws,
        }
    }

    fn compartment(&self) -> CompartmentId {
        CompartmentId::of(self.scope)
    }

    fn stand_in(&self) -> &Arc<InMemoryModelAccess> {
        self.rig.ports.model_access()
    }

    fn entry(&self, label: TraceLabel, position: u64) -> Option<TraceEntry> {
        entry_at(self.rig.observer(), run_entry_id(self.run, label, position))
    }

    fn payload(&self, entry: &TraceEntry) -> Vec<u8> {
        payload_of(&*self.rig.ports.ports().blob_store, entry)
    }

    /// The bytes and the breakpoint offsets the rig's kernel rebuilds from the request entry at `position`.
    fn rebuilt(&self, position: u64) -> (Vec<u8>, Vec<u64>) {
        let id = run_entry_id(self.run, TraceLabel::Request, position);
        let prompt = self.rig.kernel.rebuild_prompt(id).unwrap();
        (
            prompt.bytes().to_vec(),
            prompt.breakpoint_offsets().to_vec(),
        )
    }

    fn spend(&self) -> Spend {
        spend_of(&self.rig, self.scope)
            .expect("the scope's spend row stands")
            .0
    }

    fn quote(&self, len: usize) -> Cost {
        let policy = &self.policy;
        self.stand_in()
            .quote(&policy.model, len as u64, policy.max_output)
    }

    /// The instruction text and the stored checkpoint: the prefix of the run's first request.
    fn first_prefix(&self) -> Vec<u8> {
        let checkpoint = self.entry(TraceLabel::Checkpoint, 0).expect("a checkpoint");
        [
            self.policy.instruction_text.clone(),
            self.payload(&checkpoint),
        ]
        .concat()
    }

    fn parts(&self, position: u64, outputless: &[u64]) -> Vec<EvidenceRef> {
        let at = |label, position| EvidenceRef::Trace(run_entry_id(self.run, label, position));
        let mut parts = vec![
            EvidenceRef::Blob(ContentHash::of(&self.policy.instruction_text)),
            at(TraceLabel::Checkpoint, 0),
        ];
        for earlier in 0..position {
            parts.push(at(TraceLabel::Input, earlier));
            if !outputless.contains(&earlier) {
                parts.push(at(TraceLabel::Output, earlier));
            }
        }
        parts.push(at(TraceLabel::Input, position));
        parts
    }

    #[track_caller]
    fn stores(&self, position: u64, outputless: &[u64]) {
        let request = self.entry(TraceLabel::Request, position);
        let request = request.expect("the request entry stands");
        let PayloadRef::Stored(hash) = request.payload_ref else {
            panic!("a stored manifest")
        };
        let manifest = Manifest::from_blob(&self.payload(&request), &hash).unwrap();
        let parts = self.parts(position, outputless);
        let stored = (manifest.parts(), manifest.breakpoints());
        let want = [1, parts.len() as u64];
        let rule = "names its parts by blob and trace id and cuts at part counts";
        assert_eq!(stored, (&parts[..], &want[..]), "request {position} {rule}");
    }

    fn reads_also(&self, compartment: CompartmentId) {
        let (mut scope, version) = p5::scope_of(&self.rig, self.scope);
        scope.authority = scope.authority.with_read(compartment);
        let cap = scope.budget.cap();
        self.rig.put(Record::Scope(scope));
        self.observer.cap(self.scope, version + 1, cap);
    }

    /// Asserts the fields a turn's entry at `position` holds beside its payload.
    #[track_caller]
    fn holds(
        &self,
        label: TraceLabel,
        position: u64,
        task: TaskId,
        cost: Cost,
        model: &ModelVersion,
    ) {
        let entry = self
            .entry(label, position)
            .expect("the turn's entry stands");
        let id = run_entry_id(self.run, label, position);
        let want = (
            id,
            task,
            self.run,
            label.as_str(),
            cost,
            self.scope,
            self.compartment(),
        );
        let got = (
            entry.id,
            entry.task,
            entry.run,
            entry.kind.as_str(),
            entry.cost,
            entry.scope,
            entry.compartment,
        );
        assert_eq!(got, want, "{label:?}: the entry's fields");
        let versions = (
            entry.model_version.as_ref(),
            entry.instruction_version.as_ref(),
        );
        let rule = "the entry holds its model and the policy's instruction version";
        assert_eq!(
            versions,
            (Some(model), Some(&self.policy.instructions)),
            "{label:?}: {rule}"
        );
    }
}

const INPUT_COMMIT: usize = 2;
const REQUEST_COMMIT: usize = 3;

/// Queues `hook` to run before the `n`-th commit, counted from 1, that `store`'s handle makes from now on:
/// each queued hook queues the next until the `n`-th.
fn before_commit(store: &Arc<Logged<Hooked>>, n: usize, hook: impl FnOnce() + Send + 'static) {
    if n <= 1 {
        store.inner().before_commit(hook);
        return;
    }
    let next = store.clone();
    store
        .inner()
        .before_commit(move || before_commit(&next, n - 1, hook));
}

fn refuse_the_row(replies: &LostReply<Logged<Hooked>>, scope: ScopeId) {
    let fault = PortError::new(PortErrorKind::Unavailable, "a placed fault");
    replies.refuse_get_of(Key::Spend(scope), fault);
}

fn fail_the_end_read(case: &Case, handle: &Handle, request: usize) {
    let (replies, scope) = (handle.replies.clone(), case.scope);
    before_commit(&handle.worker.store, request, move || {
        refuse_the_row(&replies, scope);
    });
}

fn hold_ahead_of_the_end(
    case: &Case,
    handle: &Handle,
    peer: &Handle,
    then: impl FnOnce() + Send + 'static,
) {
    let rival = peer.worker.lease(&case.rig, case.scope);
    let (kernel, id) = (peer.worker.kernel.clone(), case.rig.correlation());
    before_commit(&handle.worker.store, 3, move || {
        let held = kernel.reserve_spend(&rival, id, Cost::from_billionths(400_000));
        assert_eq!(held, Ok(()), "the peer's hold lands");
        then();
    });
}

/// The model path's refusal for a port failure of `kind`: the kind with an empty detail.
fn kind_alone(kind: PortErrorKind) -> KernelError {
    KernelError::Trace(TraceError::Port(PortError::new(kind, "")))
}

/// The outcome's charge.
fn charge_of(outcome: &ModelOutcome) -> Cost {
    match outcome {
        ModelOutcome::Answered { charge, .. } | ModelOutcome::Faulted { charge, .. } => *charge,
        ModelOutcome::OverLimit => panic!("a turn under no limit is quoted within it"),
    }
}

/// `InMemoryModelAccess` prices `prompt` and `output` by their byte counts.
fn price(prompt: usize, output: usize) -> Cost {
    let (prompt, output) = (prompt as u64, output as u64);
    Cost::from_billionths(
        InMemoryModelAccess::PRICE_IN * prompt + InMemoryModelAccess::PRICE_OUT * output,
    )
}

/// The fixture's records of the leased task: an operation in `state`, a pending event bound to the task, and an
/// open wait under `correlation`, each committed through the observer handle.
impl Case {
    fn operation(&self, task: TaskId, tag: &str, state: OperationState) -> OperationId {
        let (kind, to) = (EffectKind::new(tag).unwrap(), tracker());
        let compartment = self.compartment();
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
        let hash = ContentHash::of(tag.as_bytes());
        let at = self.rig.at();
        let mut operation = Operation::new(id, task, hash, to, self.scope, compartment, at);
        operation.state = state;
        self.rig.put(Record::Operation(operation));
        id
    }

    fn pending_event(&self, task: TaskId, key: &str) -> EventId {
        let id = EventId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let source = SourceId::new("ci").unwrap();
        let delivery = DeliveryId::new(source, DeliveryKey::new(key).unwrap());
        let kind = EventKind::new("build").unwrap();
        let hash = ContentHash::of(key.as_bytes());
        let (scope, at) = (self.scope, self.rig.at());
        let mut event = Event::new(id, delivery, kind, hash, scope, self.compartment(), at);
        event.task = Some(task);
        self.rig.put(Record::Event(event));
        id
    }

    fn open_wait(&self, task: TaskId, correlation: CorrelationId) {
        let request = wait_on(correlation, self.rig.at().as_millis() + 60_000);
        let (scope, at) = (self.scope, self.rig.at());
        let wait = Wait::new(
            correlation,
            task,
            request.trigger,
            request.deadline,
            request.cancel_rule,
            scope,
            self.compartment(),
            at,
        );
        self.rig.put(Record::Wait(wait));
    }
}

/// A correlation id whose 16 bytes are drawn lowercase letters, so its raw bytes read as text.
fn printable_id(draws: &mut Stream) -> (CorrelationId, String) {
    let bytes: Vec<u8> = (0..16).map(|_| b'a' + (draws.draw() % 26) as u8).collect();
    let id = hex(&bytes)
        .parse()
        .expect("32 lowercase hexadecimal digits");
    (id, String::from_utf8(bytes).unwrap())
}

/// The earlier turns' appends, the killed turn's append and the successor's append.
type KillPlan = (Vec<Vec<u8>>, Vec<u8>, Vec<u8>);

/// A turn's request: `prefix`, the bytes the run's earlier entries give, then `append`.
fn next_prompt(prefix: &[u8], append: &[u8]) -> Vec<u8> {
    [prefix, append].concat()
}

/// A peer's write that puts the request row at `id` again with `change` applied.
fn rewrite_request(
    case: &Case,
    id: TraceId,
    change: impl FnOnce(&mut TraceEntry) + Send + 'static,
) -> impl FnOnce() + Send + 'static {
    let store = case.rig.worker_store();
    move || {
        let row = store
            .get(&Key::TraceEntry(id))
            .unwrap()
            .expect("the request entry stands");
        let version = row.version();
        let Record::TraceEntry(mut entry) = row.into_record() else {
            unreachable!("a trace entry under a trace key")
        };
        change(&mut entry);
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Version(version));
        assert_eq!(store.commit(put), Ok(()), "the replacement commits");
    }
}

fn replace_request(
    case: &Case,
    id: TraceId,
    parts: Vec<EvidenceRef>,
    breakpoints: Vec<u64>,
    bytes: &[u8],
) -> impl FnOnce() + Send + 'static {
    let blobs = case.rig.ports.ports().blob_store;
    let (compartment, len, hash) = (
        case.compartment(),
        bytes.len() as u64,
        ContentHash::of(bytes),
    );
    rewrite_request(case, id, move |entry| {
        let manifest = Manifest::new(parts, breakpoints, len, hash).unwrap();
        let stored = blobs
            .put(compartment, &manifest.to_bytes().unwrap())
            .unwrap();
        entry.payload_ref = PayloadRef::Stored(stored);
    })
}

fn plant_output(case: &Case, position: u64) -> impl FnOnce() + Send + 'static {
    plant(case, TraceLabel::Output, position)
}

/// A direct store commit of a copy of the input row at `position` under `label` at that position.
fn plant(case: &Case, label: TraceLabel, position: u64) -> impl FnOnce() + Send + 'static {
    let mut entry = case
        .entry(TraceLabel::Input, position)
        .expect("the input stands");
    entry.id = run_entry_id(case.run, label, position);
    entry.kind = label.kind();
    let store = case.rig.worker_store();
    move || {
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        assert_eq!(store.commit(put), Ok(()), "the planted {label:?} commits");
    }
}

fn plant_then(case: &Case, label: TraceLabel, position: u64) -> impl Fn() + Send + Sync + 'static {
    let (store, run) = (case.rig.worker_store(), case.run);
    move || {
        let key = Key::TraceEntry(run_entry_id(run, TraceLabel::Input, position));
        let row = store.get(&key).unwrap().expect("the input stands");
        let Record::TraceEntry(mut entry) = row.into_record() else {
            unreachable!("a trace entry under a trace key")
        };
        entry.id = run_entry_id(run, label, position);
        entry.kind = label.kind();
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        assert_eq!(store.commit(put), Ok(()), "the planted {label:?} commits");
    }
}

fn planted_row(case: &Case, label: TraceLabel, position: u64) -> TraceEntry {
    let mut entry = case
        .entry(TraceLabel::Input, position)
        .expect("the input stands");
    entry.id = run_entry_id(case.run, label, position);
    entry.kind = label.kind();
    entry
}

fn renewal(peer: &Handle, lease: &Lease) -> (Arc<dyn Fn() + Send + Sync>, Arc<AtomicUsize>) {
    let (kernel, lease) = (peer.worker.kernel.clone(), lease.clone());
    let granted = Arc::new(AtomicUsize::new(0));
    let count = granted.clone();
    let step = move || {
        let renewed = kernel.renew(&lease);
        let token = renewed.map(|renewed| renewed.token);
        assert_eq!(
            token,
            Ok(lease.token),
            "the renewal is granted under its token"
        );
        count.fetch_add(1, Ordering::SeqCst);
    };
    (Arc::new(step), granted)
}

fn after_each_get(
    store: &Arc<Logged<Hooked>>,
    key: Key,
    left: usize,
    step: Arc<dyn Fn() + Send + Sync>,
) {
    if left == 0 {
        return;
    }
    let (next, again) = (store.clone(), key.clone());
    store.inner().after_get(key, move || {
        step();
        after_each_get(&next, again, left - 1, step);
    });
}

fn before_each_commit(store: &Arc<Logged<Hooked>>, left: usize, step: Arc<dyn Fn() + Send + Sync>) {
    if left == 0 {
        return;
    }
    let next = store.clone();
    store.inner().before_commit(move || {
        step();
        before_each_commit(&next, left - 1, step);
    });
}

fn then_fail_read(
    step: Arc<dyn Fn() + Send + Sync>,
    count: &Arc<AtomicUsize>,
    last: usize,
    handle: &Handle,
    key: Key,
) -> Arc<dyn Fn() + Send + Sync> {
    let (count, replies) = (count.clone(), handle.replies.clone());
    Arc::new(move || {
        step();
        if count.load(Ordering::SeqCst) == last {
            let fault = PortError::new(PortErrorKind::Unavailable, "a placed fault");
            replies.refuse_get_of(key.clone(), fault);
        }
    })
}

fn deepen(case: &Case, mut root: ScopeId, from: usize, depth: usize) -> ScopeId {
    let rig = &case.rig;
    for _ in from..depth {
        let parent = new_scope(rig, &case.observer, ROOMY);
        let (mut row, _) = p5::scope_of(rig, parent);
        row.authority = row.authority.with_read(case.compartment());
        rig.put(Record::Scope(row));
        let (mut row, version) = p5::scope_of(rig, root);
        row.parent = Some(parent);
        let cap = row.budget.cap();
        rig.put(Record::Scope(row));
        case.observer.cap(root, version + 1, cap);
        root = parent;
    }
    root
}

fn put_history(case: &Case, task: TaskId, open: [u64; 2], answered: u64, bytes: &[u8]) {
    let rig = &case.rig;
    let stored = rig.ports.ports().blob_store.put(case.compartment(), bytes);
    let stored = PayloadRef::Stored(stored.unwrap());
    let row = |label: TraceLabel, position: u64| {
        let id = run_entry_id(case.run, label, position);
        let (kind, payload, scope) = (label.kind(), stored.clone(), case.scope);
        let (compartment, at) = (case.compartment(), rig.at());
        let entry = TraceEntry::new(
            id,
            task,
            case.run,
            kind,
            payload,
            NOTHING,
            scope,
            compartment,
            at,
        );
        Record::TraceEntry(entry)
    };
    let mut batch = Transaction::new();
    let positions = open[0] + answered + open[1];
    for position in 0..positions {
        batch = batch.put(row(TraceLabel::Input, position), Expect::Absent);
        if (open[0]..open[0] + answered).contains(&position) {
            batch = batch.put(row(TraceLabel::Output, position), Expect::Absent);
        }
        if batch.len() + 2 > TRANSACTION_BOUND || position + 1 == positions {
            let full = std::mem::take(&mut batch);
            assert_eq!(rig.observer().commit(full), Ok(()), "the rows commit");
        }
    }
}

fn policy_at_64(draws: &mut Stream) -> ModelPolicy {
    let model = ModelVersion::new(&format!("model-{}", draws.between(1, 9))).unwrap();
    let rules = InstructionVersion::new(&format!("rules-{}", draws.between(1, 9))).unwrap();
    ModelPolicy::new(model, rules, vec![], 64)
}

fn no_text(draws: &mut Stream, len: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len).map(|_| draws.draw() as u8).collect();
    bytes[0] = 0xff;
    bytes
}

fn spend_in(store: &InMemoryRecordStore, scope: ScopeId) -> Spend {
    let row = store.get(&Key::Spend(scope)).unwrap();
    match row.expect("the spend row stands").into_record() {
        Record::Spend(spend) => spend,
        other => panic!("{other:?} under a spend key"),
    }
}

impl Handle {
    fn provide(
        &self,
        case: &Case,
        lease: &Lease,
        run: RunId,
        body: &[u8],
    ) -> Result<ModelOutcome, KernelError> {
        self.kernel()
            .provider_call(lease, run, &case.provider(), body, NO_LIMIT)
    }
}

impl Case {
    fn provider(&self) -> ProviderPolicy {
        let policy = self.policy.clone();
        ProviderPolicy::new(policy.model, policy.instructions, policy.max_output)
    }

    fn inside_the_send(&self, hook: impl FnOnce() + Send + 'static) -> Arc<AtomicUsize> {
        let (ran, hook) = (Arc::new(AtomicUsize::new(0)), Mutex::new(Some(hook)));
        let count = ran.clone();
        self.stand_in().on_call(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let hook = hook.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }));
        ran
    }

    fn manifest(&self, position: u64) -> Manifest {
        let request = self.entry(TraceLabel::Request, position);
        let request = request.expect("the request entry stands");
        let PayloadRef::Stored(hash) = request.payload_ref else {
            panic!("a stored manifest")
        };
        Manifest::from_blob(&self.payload(&request), &hash).unwrap()
    }

    #[track_caller]
    fn stores_body(&self, position: u64, parts: &[&[u8]], body: &[u8]) {
        let manifest = self.manifest(position);
        let blobs = parts
            .iter()
            .map(|part| EvidenceRef::Blob(ContentHash::of(part)));
        assert_eq!(
            manifest.parts(),
            blobs.collect::<Vec<_>>(),
            "request {position} lists the body's parts in order"
        );
        assert_eq!(
            (
                manifest.breakpoints(),
                manifest.total_len(),
                manifest.prompt_hash()
            ),
            (&[][..], body.len() as u64, ContentHash::of(body)),
            "request {position} holds no breakpoint and the body's length and hash"
        );
        assert_eq!(
            self.rebuilt(position),
            (body.to_vec(), vec![]),
            "request {position} rebuilds the body"
        );
    }

    #[track_caller]
    fn spent(&self, holds: &[u64], settled: u64) {
        let row = spend_of(&self.rig, self.scope);
        let held = row.iter().flat_map(|(row, _)| &row.holds);
        let held: Vec<u64> = held.map(|hold| hold.amount.billionths()).collect();
        let stood = row.as_ref().map_or(0, |(row, _)| row.settled.billionths());
        let rule = "the scope's holds and its settled spend";
        assert_eq!((&held[..], stood), (holds, settled), "{rule}");
        let version = row.map_or(0, |(_, version)| version);
        assert_eq!(
            self.observer.runs() as u64,
            version,
            "the observer judged each put of the spend row"
        );
    }

    #[track_caller]
    fn forwarded_alone(&self, sent: usize) {
        let stand_in = self.stand_in();
        let logs = (stand_in.forwards().len(), stand_in.calls().len());
        assert_eq!(logs, (sent, 0), "the stand-in's forwards and calls");
        let barred = [TraceLabel::Input, TraceLabel::LateOutput].map(TraceLabel::kind);
        let entries = self.rig.trace_entries();
        let stray = entries.iter().find(|entry| barred.contains(&entry.kind));
        assert_eq!(stray, None, "no input and no late output stands");
    }
}

#[derive(Clone, Copy, Debug)]
enum Verb {
    Model,
    Provider,
}

impl Verb {
    fn ask(
        self,
        handle: &Handle,
        case: &Case,
        lease: &Lease,
        bytes: &[u8],
    ) -> Result<ModelOutcome, KernelError> {
        match self {
            Self::Model => handle.call(case, lease, bytes),
            Self::Provider => handle.provide(case, lease, case.run, bytes),
        }
    }

    #[track_caller]
    fn sent_alone(self, case: &Case, sent: usize) {
        let logs = (case.stand_in().calls(), case.stand_in().forwards());
        let want = match self {
            Self::Model => (sent, 0),
            Self::Provider => (0, sent),
        };
        let rule = "the stand-in's calls and forwards";
        assert_eq!((logs.0.len(), logs.1.len()), want, "{self:?}: {rule}");
    }

    #[track_caller]
    fn served(self, handle: &Handle, case: &Case, lease: &Lease, bytes: &[u8]) {
        let gets = store_gets(handle);
        let outcome = self.ask(handle, case, lease, bytes);
        assert!(
            matches!(&outcome, Ok(ModelOutcome::Answered { output, .. }) if output.len() == 32),
            "{self:?} is served: {outcome:?}"
        );
        let rule = "one get of the store's row";
        assert_eq!(store_gets(handle), gets + 1, "{self:?}: {rule}");
        self.sent_alone(case, 1);
    }
}

fn store_gets(handle: &Handle) -> usize {
    let store = Key::Scope(ScopeId::STORE);
    handle.worker.hooked().reads(&store)
}

mod judge_controls {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::records::{Hold, Settle};

    use super::*;

    #[test]
    fn the_judge_accepts_the_position_named_by_a_provider_hold() {
        for position in [65_536, u64::MAX] {
            let mut draws = stream("the_judge_accepts_the_position_named_by_a_provider_hold");
            let case = Case::new(policy_at_64(&mut draws), ROOMY);
            let (rig, handle, run) = (&case.rig, case.handle(), case.run);
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, run, &[]).unwrap();
            let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
            let mut held = Hold::new(rig.correlation(), Cost::from_billionths(1), rig.at());
            held.call = Some((run, position));
            let empty = Spend::new(case.scope, entry.compartment, rig.at());
            let mut row = empty.clone();
            row.holds.push(held);
            let reserve = Transaction::new()
                .fence(lease.task, lease.token)
                .check(Key::Scope(case.scope), Expect::Version(1))
                .put(Record::Spend(row), Expect::Absent);
            let store = &handle.worker.store;
            store.commit(reserve).unwrap();
            let id = |label, pos| run_entry_id(run, label, pos);
            entry.id = id(TraceLabel::Output, position);
            entry.kind = TraceLabel::Output.kind();
            entry.cost = NOTHING;
            let mut tx = Transaction::new().put(Record::Spend(empty), Expect::Version(1));
            for label in [TraceLabel::Fault, TraceLabel::LateOutput] {
                tx = tx.check(Key::TraceEntry(id(label, position)), Expect::Absent);
            }
            if let Some(next) = position.checked_add(1) {
                tx = tx.check(Key::TraceEntry(id(TraceLabel::Input, next)), Expect::Absent);
            }
            store
                .commit(tx.put(Record::TraceEntry(entry), Expect::Absent))
                .unwrap();
        }
    }

    #[test]
    fn the_judge_refuses_each_end_commit_out_of_its_shape() {
        let mut draws = stream("the_judge_refuses_each_end_commit_out_of_its_shape");
        let policy = policy_at_64(&mut draws);
        let body = no_text(&mut draws, 100);
        let guards = "and holds no other guard";
        let shapes = [
            ("nothing", ""),
            ("a fence", guards),
            ("a missing check", guards),
            ("a check of another key", guards),
            (
                "a third put",
                "a transaction that puts a Spend row puts nothing else",
            ),
            (
                "another charge",
                "an end commit settles one hold at its entry's cost",
            ),
            (
                "another task",
                "an end commit settles a hold placed under its entry's task",
            ),
            (
                "another position",
                "a hold that names its call names its end entry's run and position",
            ),
            ("a hold more", "a put adds or removes one hold"),
            (
                "no version",
                "an end commit puts its entry under Absent and the Spend row at a version",
            ),
            ("a guard and no entry", "a settle carries no guard"),
        ];
        for (breaks, rule) in shapes {
            let case = Case::new(policy.clone(), ROOMY);
            let (rig, run) = (&case.rig, case.run);
            let (first, second) = (case.handle(), case.handle());
            let lease = first.worker.lease(rig, case.scope);
            first.kernel().begin_run(&lease, run, &[]).unwrap();
            first.records().kill_after(first.records().commits() + 2);
            let answer = first.provide(&case, &lease, run, &body);
            assert_eq!(answer, Err(kind_alone(PortErrorKind::OutcomeUnknown)));
            let (held, version) = spend_of(rig, case.scope).expect("the dead call's hold");
            let hold = held.holds[0].clone();
            assert_eq!(hold.call, Some((run, 0)));

            let Settle::Settled(mut row) = held.settle(hold.correlation, hold.amount) else {
                panic!("the hold settles at its amount")
            };
            if breaks == "a hold more" {
                row = held.clone();
                let more = Hold::new(rig.correlation(), hold.amount, hold.reserved_at);
                row.holds.push(more);
            }
            let position = u64::from(breaks == "another position");
            let id = |label| run_entry_id(run, label, position);
            let mut entry = case.entry(TraceLabel::Request, 0).unwrap();
            (entry.id, entry.kind) = (id(TraceLabel::Fault), TraceLabel::Fault.kind());
            entry.cost = hold.amount;
            match breaks {
                "another charge" => entry.cost = NOTHING,
                "another task" => entry.task = second.worker.lease(rig, case.scope).task,
                _ => {}
            }
            let mut absent = vec![id(TraceLabel::Output), id(TraceLabel::LateOutput)];
            match breaks {
                "a missing check" => drop(absent.pop()),
                "a check of another key" => absent[1] = id(TraceLabel::Input),
                _ => {}
            }
            let expect = if breaks == "no version" {
                Expect::Absent
            } else {
                Expect::Version(version)
            };
            let mut end = Transaction::new().put(Record::Spend(row), expect);
            for id in absent {
                end = end.check(Key::TraceEntry(id), Expect::Absent);
            }
            if breaks == "a fence" {
                end = end.fence(lease.task, lease.token);
            }
            if breaks == "a third put" {
                let mut third = entry.clone();
                third.id = id(TraceLabel::Input);
                end = end.put(Record::TraceEntry(third), Expect::Absent);
            }
            if breaks != "a guard and no entry" {
                end = end.put(Record::TraceEntry(entry), Expect::Absent);
            }

            match catch_unwind(AssertUnwindSafe(|| second.worker.store.commit(end))) {
                Ok(applied) => assert_eq!((breaks, applied), ("nothing", Ok(()))),
                Err(said) => {
                    let said = said.downcast_ref::<String>().expect("the rule's message");
                    assert!(
                        breaks != "nothing" && said.contains(rule),
                        "{breaks}: {said}"
                    );
                }
            }
        }
    }
}

mod acceptance {
    mod p5 {
        use super::super::*;

        #[test]
        fn context_rebuild_keeps_prompt_cache() {
            let mut draws = stream("context_rebuild_keeps_prompt_cache");
            let policy = policy(&mut draws);
            let turns = draws.between(4, 7) as usize;
            let appends: Vec<Vec<u8>> = (0..turns)
                .map(|n| text(&mut draws, &format!("turn {n}:")))
                .collect();
            let fault_at = draws.between(1, turns as u64 - 2) as usize;
            let fault = ModelFault::ALL[draws.index(ModelFault::ALL.len())];
            let confirm_at = draws.between(1, turns as u64 - 1) as usize;
            let bind_at = draws.between(1, turns as u64 - 1) as usize;
            let switch_at = draws.between(1, turns as u64 - 1) as usize;
            let (wait, printable) = printable_id(&mut draws);
            let mut probes = [
                Presence::Live,
                Presence::Unknown,
                Presence::Gone,
                Presence::Live,
            ];
            draws.shuffle(&mut probes);

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let (first, second) = (case.handle(), case.handle());
            let lease = first.worker.lease(rig, case.scope);
            let task = lease.task;
            let rows = [
                ("unknown-a", OperationState::Unknown),
                ("confirmed-a", OperationState::Confirmed),
                ("dispatched", OperationState::Dispatched),
                ("failed", OperationState::Failed),
                ("unknown-b", OperationState::Unknown),
                ("intended", OperationState::Intended),
                ("confirmed-b", OperationState::Confirmed),
            ];
            let operations: Vec<(OperationId, OperationState)> = rows
                .iter()
                .map(|&(tag, state)| (case.operation(task, tag, state), state))
                .collect();
            let dispatched = operations[2].0;
            let events = [
                case.pending_event(task, "pending-a"),
                case.pending_event(task, "pending-b"),
            ];
            case.open_wait(task, wait);
            let mut shut: Vec<CorrelationId> = (0..3).map(|_| rig.correlation()).collect();
            shut.sort_unstable();
            let states = [
                (WaitState::Completed, "Completed"),
                (WaitState::Cancelled, "Cancelled"),
                (WaitState::TimedOut, "TimedOut"),
            ];
            for (&id, (state, _)) in shut.iter().zip(states) {
                case.open_wait(task, id);
                let mut closed = rig.wait(id);
                closed.state = state;
                rig.put(Record::Wait(closed));
                assert!(id < wait, "a closed wait's id sorts below the open one");
            }
            let mut ids: Vec<CorrelationId> = probes.iter().map(|_| rig.correlation()).collect();
            ids.reverse();
            let jobs: Vec<(CorrelationId, Presence)> = ids.into_iter().zip(probes).collect();

            let mut want = Vec::new();
            let groups: [&[OperationState]; 2] = [
                &[OperationState::Unknown, OperationState::Dispatched],
                &[
                    OperationState::Intended,
                    OperationState::Failed,
                    OperationState::Confirmed,
                ],
            ];
            let grouped = |want: &mut Vec<String>, states: &[OperationState], names: &[&str]| {
                for (state, name) in states.iter().zip(names) {
                    let mut ids: Vec<[u8; 32]> = operations
                        .iter()
                        .filter(|(_, at)| at == state)
                        .map(|(id, _)| *id.as_bytes())
                        .collect();
                    ids.sort_unstable();
                    want.extend(ids.iter().map(|id| format!("operation {} {name}", hex(id))));
                }
            };
            let jobs_of = |want: &mut Vec<String>, probe: Presence, name: &str| {
                let held = jobs.iter().filter(|(_, at)| *at == probe);
                want.extend(held.map(|(id, _)| format!("job {} {name}", hex(&id.to_bytes()))));
            };
            grouped(&mut want, groups[0], &["Unknown", "Dispatched"]);
            jobs_of(&mut want, Presence::Unknown, "Unknown");
            jobs_of(&mut want, Presence::Gone, "Gone");
            grouped(&mut want, groups[1], &["Intended", "Failed", "Confirmed"]);
            jobs_of(&mut want, Presence::Live, "Live");
            want.push(format!("wait {} Open", hex(printable.as_bytes())));
            for (id, (_, name)) in shut.iter().zip(states) {
                want.push(format!("wait {} {name}", hex(&id.to_bytes())));
            }
            let mut pending = events.map(|id| id.to_bytes());
            pending.sort_unstable();
            want.extend(
                pending
                    .iter()
                    .map(|id| format!("event {} Pending", hex(id))),
            );
            let want: String = want.iter().map(|line| format!("{line}\n")).collect();

            let raced = Arc::new(AtomicUsize::new(0));
            let (racer, raced_lease, run) = (second.worker.kernel.clone(), lease.clone(), case.run);
            let (raced_jobs, ran) = (jobs.clone(), raced.clone());
            first.worker.hooked().before_commit(move || {
                let id = racer.begin_run(&raced_lease, run, &raced_jobs);
                assert!(id.is_ok(), "the racing begin_run commits first: {id:?}");
                ran.fetch_add(1, Ordering::SeqCst);
            });
            let id = first.kernel().begin_run(&lease, case.run, &[]).unwrap();
            assert_eq!(
                raced.load(Ordering::SeqCst),
                1,
                "the racing begin_run ran inside the first"
            );
            assert_eq!(
                id,
                run_entry_id(case.run, TraceLabel::Checkpoint, 0),
                "the taken id is returned"
            );
            let stored = case.entry(TraceLabel::Checkpoint, 0).unwrap();
            let row = rig.row(&tod_core::records::Key::TraceEntry(id));
            assert_eq!(row.version(), 1, "the racer's checkpoint stands unchanged");
            let fields = (
                stored.id,
                stored.task,
                stored.run,
                stored.kind.as_str(),
                stored.scope,
                stored.compartment,
            );
            let want_fields = (
                id,
                task,
                case.run,
                TraceLabel::Checkpoint.as_str(),
                case.scope,
                case.compartment(),
            );
            assert_eq!(fields, want_fields, "the checkpoint entry's fields");
            let checkpoint = String::from_utf8(case.payload(&stored)).unwrap();
            assert_eq!(
                checkpoint, want,
                "the checkpoint lists the uncertain rows first"
            );
            assert!(
                !checkpoint.contains(&printable),
                "no raw id byte stands in it"
            );
            let versions = (
                stored.cost,
                &stored.model_version,
                &stored.instruction_version,
            );
            assert_eq!(versions, (NOTHING, &None, &None));
            for handle in [&first, &second] {
                let (commits, puts) = (handle.records().commits(), handle.blobs.puts().len());
                assert_eq!(handle.kernel().begin_run(&lease, case.run, &[]), Ok(id));
                let rule = "a second begin_run commits nothing and puts nothing";
                assert_eq!(
                    (handle.records().commits(), handle.blobs.puts().len()),
                    (commits, puts),
                    "{rule}"
                );
            }
            assert_eq!(case.entry(TraceLabel::Checkpoint, 0), Some(stored));

            let instructions = case.policy.instruction_text.len() as u64;
            let mut prefix = case.first_prefix();
            let mut previous: Option<Vec<u8>> = None;
            for (at, append) in appends.iter().enumerate() {
                let position = at as u64;
                if at == confirm_at {
                    let receipt = Receipt::new("r-1").unwrap();
                    let confirmed = first.kernel().record_receipt(dispatched, receipt);
                    assert_eq!(confirmed, Ok(OperationState::Confirmed));
                }
                if at == bind_at {
                    let _ = case.pending_event(task, "bound between two requests");
                }
                if at == fault_at {
                    case.stand_in()
                        .fail_next(ModelError::new(fault, "a placed fault"));
                }
                let handle = if at < switch_at { &first } else { &second };
                let (logged, put) = (case.stand_in().calls().len(), handle.blobs.puts().len());
                let invoked = handle.quotes.invoked();
                let outcome = handle.call(&case, &lease, append).unwrap();
                assert_eq!(
                    handle.quotes.invoked(),
                    invoked + 1,
                    "turn {at} invokes the port's call once"
                );
                let calls = case.stand_in().calls();
                assert_eq!(calls.len(), logged + 1, "turn {at} sends once");
                let sent = calls.last().unwrap();
                let (bytes, offsets) = case.rebuilt(position);
                assert_eq!((&bytes, &offsets), (&sent.prompt, &sent.breakpoints));
                assert_eq!(offsets, [instructions, bytes.len() as u64]);
                assert_eq!(
                    bytes,
                    next_prompt(&prefix, append),
                    "turn {at} extends the stored prefix"
                );
                case.stores(position, &[fault_at as u64]);
                assert!(
                    !handle.blobs.puts()[put..].contains(&bytes),
                    "turn {at} puts no copy of its whole request"
                );
                if let Some(previous) = &previous {
                    assert!(
                        bytes.starts_with(previous),
                        "request {at} keeps request {} whole",
                        at - 1
                    );
                }
                let output = case.entry(TraceLabel::Output, position);
                let faulted = case.entry(TraceLabel::Fault, position);
                prefix = bytes.clone();
                match outcome {
                    ModelOutcome::Answered {
                        output: answer,
                        stop,
                        ..
                    } => {
                        assert_ne!(at, fault_at, "the placed fault fired at its turn");
                        let stored = output.expect("the output entry stands");
                        let adapter = handle.quotes.last_answer();
                        assert_eq!(answer, adapter.output);
                        assert_eq!(case.payload(&stored), adapter.output);
                        // The stand-in's answer holds 32 bytes, and a lower output limit cuts it.
                        let want = if case.policy.max_output < 32 {
                            StopReason::OutputLimit
                        } else {
                            StopReason::End
                        };
                        assert_eq!(stop, want, "turn {at} returns the port's stop reason");
                        assert_eq!(faulted, None);
                        prefix.extend_from_slice(&adapter.output);
                    }
                    ModelOutcome::Faulted { recovery, .. } => {
                        assert_eq!((at, recovery), (fault_at, fault.recovery()));
                        let stored = faulted.expect("the fault entry stands");
                        assert_eq!(case.payload(&stored), fault.as_str().as_bytes());
                        assert_eq!(output, None, "a faulted turn has no output");
                    }
                    ModelOutcome::OverLimit => panic!("a turn under no limit is sent"),
                }
                previous = Some(bytes);
            }
            assert!(case.entry(TraceLabel::Fault, fault_at as u64).is_some());

            let contested = Case::new(case.policy.clone(), ROOMY);
            let (first, second) = (contested.handle(), contested.handle());
            let lease = first.worker.lease(&contested.rig, contested.scope);
            let rival = second.worker.lease(&contested.rig, contested.scope);
            let raced = Arc::new(AtomicUsize::new(0));
            let (racer, raced_lease, run) =
                (second.worker.kernel.clone(), rival.clone(), contested.run);
            let ran = raced.clone();
            first.worker.hooked().before_commit(move || {
                let id = racer.begin_run(&raced_lease, run, &[]);
                assert!(
                    id.is_ok(),
                    "the rival task's begin_run commits first: {id:?}"
                );
                ran.fetch_add(1, Ordering::SeqCst);
            });
            let begun = first.kernel().begin_run(&lease, contested.run, &[]);
            assert_eq!(
                raced.load(Ordering::SeqCst),
                1,
                "the rival's begin_run ran inside the first"
            );
            assert_eq!(
                begun,
                Err(KernelError::WrongTask),
                "another task's checkpoint took the run's id"
            );
            let id = run_entry_id(contested.run, TraceLabel::Checkpoint, 0);
            let stored = contested.entry(TraceLabel::Checkpoint, 0).unwrap();
            let version = contested.rig.row(&Key::TraceEntry(id)).version();
            assert_eq!(
                (stored.task, version),
                (rival.task, 1),
                "the rival's checkpoint stands unchanged"
            );
        }

        #[test]
        fn model_call_is_charged_to_its_task() {
            let mut draws = stream("model_call_is_charged_to_its_task");
            let mut policy = policy(&mut draws);
            // An output limit past the stand-in's 32-byte answer makes an answer's cost fall below its quote.
            policy.max_output = u32::try_from(draws.between(33, 48)).unwrap();
            let turns = draws.between(2, 5) as usize;
            let appends: Vec<Vec<u8>> = (0..turns)
                .map(|n| text(&mut draws, &format!("turn {n}:")))
                .collect();
            let refused_at = draws.index(turns);
            let cached = draws.between(0, 64);
            let served = ModelVersion::new(&format!("served-{}", draws.between(1, 9))).unwrap();
            let (lost, winner) = (text(&mut draws, "lost:"), text(&mut draws, "winner:"));

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let other = new_scope(rig, &case.observer, ROOMY);
            assert_ne!(other, case.scope);
            assert_ne!(rig.scope, case.scope, "the task's scope is its own");
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            let token = lease.token.successor().unwrap();
            let stale = Lease::new(lease.task, token, lease.expires_at);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &rig.destination;
            let (run, policy) = (case.run, &case.policy);
            let checkpoint = Key::TraceEntry(run_entry_id(run, TraceLabel::Checkpoint, 0));
            let refusals = [
                (&stale, KernelError::LeaseLost),
                (&lease, KernelError::NotFound(checkpoint.clone())),
            ];
            let minted = handle.draws.drawn();
            for (held, want) in refusals {
                assert_refused(rig.observer(), caller, destination, want, || {
                    kernel.model_call(held, run, policy, &appends[0], NO_LIMIT)
                });
            }
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::LeaseLost,
                || kernel.begin_run(&stale, run, &[]),
            );
            kernel.begin_run(&lease, case.run, &[]).unwrap();
            let reads = handle.worker.hooked().reads(&checkpoint);
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::LeaseLost,
                || kernel.begin_run(&stale, run, &[]),
            );
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::LeaseLost,
                || kernel.model_call(&stale, run, policy, &appends[0], NO_LIMIT),
            );
            assert_eq!(
                handle.worker.hooked().reads(&checkpoint),
                reads,
                "a stale lease is refused ahead of the standing checkpoint's read"
            );
            assert_eq!(
                handle.draws.drawn(),
                minted,
                "begin_run and the refused calls mint no id"
            );
            let intruder = handle.worker.lease(rig, case.scope);
            let minted = handle.draws.drawn();
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::WrongTask,
                || kernel.begin_run(&intruder, run, &[]),
            );
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::WrongTask,
                || kernel.model_call(&intruder, run, policy, &appends[0], NO_LIMIT),
            );
            let first_len = case.first_prefix().len() + appends[0].len();
            let first = case.quote(first_len);
            let (before, puts) = (snapshot(rig.observer()), handle.blobs.puts().len());
            let below = Cost::from_billionths(first.billionths() - 1);
            let answer = kernel.model_call(&lease, run, policy, &appends[0], below);
            assert_eq!(
                answer,
                Ok(ModelOutcome::OverLimit),
                "a quote above the limit sends nothing"
            );
            assert_eq!(
                (snapshot(rig.observer()), handle.blobs.puts().len()),
                (before, puts)
            );
            assert_eq!(
                handle.draws.drawn(),
                minted,
                "an over-limit turn and a refusal for another task's entry mint no id"
            );
            assert!(
                case.stand_in().calls().is_empty(),
                "an over-limit turn sends nothing"
            );
            let over = (first_len as u64, first);
            let quoted = |at: usize| {
                let (model, len, max_output, bound) = handle.quotes.seen()[at].clone();
                assert_eq!(
                    (&model, max_output),
                    (&case.policy.model, case.policy.max_output),
                    "quote {at} names the policy's model and output limit"
                );
                (len, bound)
            };
            assert_eq!(handle.quotes.seen().len(), 1, "one quote stands so far");
            assert_eq!(quoted(0), over, "the over-limit turn's quote");
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (kept, store) = (seen.clone(), rig.worker_store());
            let reader = case.handle();
            let reader = Arc::downgrade(&reader.worker.kernel);
            let stand_in = Arc::downgrade(case.stand_in());
            let scope = case.scope;
            case.stand_in().on_call(Box::new(move || {
                let sent = stand_in.upgrade().unwrap().calls().pop().unwrap();
                let position = kept.lock().unwrap().len() as u64;
                let request = run_entry_id(run, TraceLabel::Request, position);
                let prompt = reader.upgrade().unwrap().rebuild_prompt(request).unwrap();
                assert_eq!(prompt.bytes(), sent.prompt);
                assert_eq!(prompt.breakpoint_offsets(), sent.breakpoints);
                let row = store.get(&tod_core::records::Key::Spend(scope)).unwrap();
                let Some(Record::Spend(spend)) = row.map(|row| row.into_record()) else {
                    panic!("the spend row stands inside the call")
                };
                kept.lock().unwrap().push((sent, spend.holds));
            }));
            let mut settled = 0;
            for (at, append) in appends.iter().enumerate() {
                let stop = (at == refused_at).then_some(StopReason::Refused);
                let shape = AnswerShape {
                    stop,
                    served_by: Some(served.clone()),
                    cached: Some(cached),
                };
                case.stand_in().shape_next(shape);
                let discounted = Cost::from_billionths(1);
                if at == refused_at {
                    handle.quotes.price_next_answer(discounted);
                }
                let version = spend_of(rig, case.scope).map_or(0, |(_, version)| version);
                let limit = if at == 0 { first } else { NO_LIMIT };
                let (put, minted) = (handle.blobs.puts().len(), handle.draws.drawn());
                let outcome = kernel
                    .model_call(&lease, run, policy, append, limit)
                    .unwrap();
                assert_eq!(
                    handle.quotes.invoked(),
                    at + 1,
                    "turn {at} invokes the port's call once, and the refused turns before it never"
                );
                let moved = spend_of(rig, case.scope).unwrap().1 - version;
                assert_eq!(moved, 2, "turn {at} reserves once and settles once");
                assert_eq!(
                    handle.draws.drawn(),
                    minted + 1,
                    "turn {at} mints one id, its hold's"
                );
                let ModelOutcome::Answered {
                    output: returned,
                    stop: got,
                    charge,
                } = outcome
                else {
                    panic!("turn {at} is answered: {outcome:?}")
                };
                let want = if at == refused_at {
                    StopReason::Refused
                } else {
                    StopReason::End
                };
                assert_eq!(got, want, "turn {at} returns the port's stop reason");
                let position = at as u64;
                case.holds(
                    TraceLabel::Input,
                    position,
                    lease.task,
                    NOTHING,
                    &case.policy.model,
                );
                case.holds(
                    TraceLabel::Request,
                    position,
                    lease.task,
                    NOTHING,
                    &case.policy.model,
                );
                case.holds(TraceLabel::Output, position, lease.task, charge, &served);
                let input = case.entry(TraceLabel::Input, position).unwrap();
                assert_eq!(&case.payload(&input), append);
                let sent = case.stand_in().calls().pop().unwrap();
                case.stores(position, &[]);
                assert!(
                    !handle.blobs.puts()[put..].contains(&sent.prompt),
                    "turn {at} puts no copy of its whole request"
                );
                let output = case.payload(&case.entry(TraceLabel::Output, position).unwrap());
                let adapter = handle.quotes.last_answer();
                assert_eq!(returned, adapter.output);
                assert_eq!(output, adapter.output);
                let byte_price = price(sent.prompt.len(), adapter.output.len());
                if at == refused_at {
                    assert_ne!(discounted, byte_price);
                    assert_eq!(adapter.cost, discounted);
                } else {
                    assert_eq!(adapter.cost, byte_price);
                }
                assert_eq!(charge, adapter.cost, "turn {at} charges the adapter price");
                assert!(
                    charge < case.quote(sent.prompt.len()),
                    "the answer's cost is below its hold"
                );
                settled += adapter.cost.billionths();
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled.billionths()),
                    (0, settled)
                );
            }
            let seen = seen.lock().unwrap().clone();
            let calls = case.stand_in().calls();
            assert_eq!(seen.len(), turns, "the hook ran inside each call");
            assert_eq!(handle.quotes.seen().len(), turns + 1, "one quote a turn");
            for (at, (sent, holds)) in seen.iter().enumerate() {
                assert_eq!(sent, &calls[at], "the hook saw call {at} as logged");
                let asked = (&sent.model, &sent.instructions, sent.max_output);
                let policy = &case.policy;
                let want = (&policy.model, &policy.instructions, policy.max_output);
                assert_eq!(
                    asked, want,
                    "call {at} asks for the policy's model and limits"
                );
                let (bytes, offsets) = case.rebuilt(at as u64);
                assert_eq!(
                    (bytes, offsets),
                    (sent.prompt.clone(), sent.breakpoints.clone())
                );
                let hold = case.quote(sent.prompt.len());
                assert_eq!(
                    quoted(at + 1),
                    (sent.prompt.len() as u64, hold),
                    "the kernel quoted call {at} at the length it sent"
                );
                let want = [(sent.correlation, hold)];
                let held: Vec<(CorrelationId, Cost)> = holds
                    .iter()
                    .map(|hold| (hold.correlation, hold.amount))
                    .collect();
                assert_eq!(
                    held, want,
                    "one hold, the quote of the request sent, stands in call {at}"
                );
            }
            assert_eq!(case.entry(TraceLabel::Input, turns as u64), None);

            case.stand_in().on_call(Box::new(|| {}));
            let position = turns as u64;
            let racer = case.handle();
            let (kernel, raced_lease) = (racer.worker.kernel.clone(), lease.clone());
            let (run, raced_policy, append) = (case.run, case.policy.clone(), winner.clone());
            let winner_store = rig.worker_store();
            let output_key = Key::TraceEntry(run_entry_id(run, TraceLabel::Output, position));
            let raced_key = output_key.clone();
            let raced = Arc::new(Mutex::new(Vec::new()));
            let ran = raced.clone();
            before_commit(&handle.worker.store, INPUT_COMMIT, move || {
                let outcome =
                    kernel.model_call(&raced_lease, run, &raced_policy, &append, NO_LIMIT);
                let Ok(ModelOutcome::Answered { charge, output, .. }) = outcome else {
                    panic!("the racing turn is answered: {outcome:?}")
                };
                let row = winner_store.get(&raced_key).unwrap().unwrap();
                ran.lock().unwrap().push((charge, output, row));
            });
            let (row, version) = spend_of(rig, case.scope).unwrap();
            let logged = case.stand_in().calls().len();
            let answer = handle.call(&case, &lease, &lost);
            assert_eq!(
                answer,
                Err(KernelError::Contended),
                "the turn lost its position"
            );
            let raced = raced.lock().unwrap().clone();
            assert_eq!(
                raced.len(),
                1,
                "the racing turn ran before the input commit"
            );
            assert_eq!(
                case.stand_in().calls().len(),
                logged + 1,
                "the lost turn sent nothing"
            );
            let (charge, output, winner_row) = &raced[0];
            let settled = row.settled.billionths() + charge.billionths();
            let rule = "settled rose by the racing turn's charge alone";
            assert_eq!(case.spend().settled.billionths(), settled, "{rule}");
            let (spend, now) = spend_of(rig, case.scope).unwrap();
            assert!(
                spend.holds.is_empty(),
                "the lost turn settled its hold at nothing"
            );
            assert_eq!(
                now,
                version + 4,
                "the racing turn and the lost one each moved the row twice"
            );
            let input = case.entry(TraceLabel::Input, position).unwrap();
            assert_eq!(
                case.payload(&input),
                winner,
                "the position holds the racing turn's input"
            );
            let (bytes, _) = case.rebuilt(position);
            let last = case.stand_in().calls().pop().unwrap();
            assert_eq!(
                bytes, last.prompt,
                "the position's request is the racing turn's"
            );
            case.stores(position, &[]);
            assert!(bytes.ends_with(&winner) && !bytes.ends_with(&lost));
            assert_eq!(&rig.row(&output_key), winner_row);
            assert_eq!(output, &racer.quotes.last_answer().output);
            assert_eq!(
                case.payload(&case.entry(TraceLabel::Output, position).unwrap()),
                *output
            );
            assert_eq!(case.entry(TraceLabel::Input, position + 1), None);

            // An output limit below the stand-in's 32-byte answer cuts it.
            let mut short = case.policy.clone();
            short.max_output = 8;
            let cut = Case::new(short, ROOMY);
            let handle = cut.handle();
            let lease = handle.worker.lease(&cut.rig, cut.scope);
            handle.kernel().begin_run(&lease, cut.run, &[]).unwrap();
            let outcome = handle.call(&cut, &lease, &appends[0]).unwrap();
            let ModelOutcome::Answered { output, stop, .. } = outcome else {
                panic!("the cut turn is answered: {outcome:?}")
            };
            assert_eq!(
                (output.len(), stop),
                (8, StopReason::OutputLimit),
                "an answer cut at the output limit returns that stop reason"
            );
            let adapter = handle.quotes.last_answer().output;
            assert_eq!(output, adapter, "the cut turn returns the adapter's bytes");
            let stored = cut.payload(&cut.entry(TraceLabel::Output, 0).unwrap());
            assert_eq!(stored, adapter, "the cut turn stores the adapter's bytes");

            let moved = Case::new(case.policy.clone(), ROOMY);
            let rig = &moved.rig;
            let home = moved.compartment();
            let elsewhere = CompartmentId::of(new_scope(rig, &moved.observer, ROOMY));
            moved.reads_also(elsewhere);
            let handle = moved.handle();
            let lease = handle.worker.lease(rig, moved.scope);
            let (mut held, _) = rig.task(lease.task);
            held.compartment = elsewhere;
            handle
                .worker
                .hooked()
                .after_get(Key::Task(lease.task), peer_put(rig, Record::Task(held)));
            let jobs = [(rig.correlation(), Presence::Live)];
            handle.kernel().begin_run(&lease, moved.run, &jobs).unwrap();
            let outcome = handle.call(&moved, &lease, &appends[0]).unwrap();
            assert!(matches!(outcome, ModelOutcome::Answered { .. }));
            let sent = moved.stand_in().calls().pop().unwrap();
            let output = moved.payload(&moved.entry(TraceLabel::Output, 0).unwrap());
            let cost = price(sent.prompt.len(), output.len());
            assert_eq!(
                charge_of(&outcome),
                cost,
                "the moved turn charges its answer's cost"
            );
            let blobs = rig.ports.ports().blob_store;
            let labels = [
                TraceLabel::Checkpoint,
                TraceLabel::Input,
                TraceLabel::Request,
                TraceLabel::Output,
            ];
            for label in labels {
                let entry = moved.entry(label, 0).expect("the turn's entry stands");
                assert_eq!(
                    (entry.task, entry.scope, entry.compartment),
                    (lease.task, moved.scope, elsewhere),
                    "{label:?}: the lease's task, the task row's scope and its compartment"
                );
                let PayloadRef::Stored(hash) = entry.payload_ref else {
                    panic!("a stored payload")
                };
                let held = (blobs.get(elsewhere, &hash), blobs.get(home, &hash));
                assert!(
                    matches!(held, (Ok(Some(_)), Ok(None))),
                    "{label:?}: the blob stands in the task's compartment alone"
                );
            }
            let instructions = ContentHash::of(&moved.policy.instruction_text);
            let held = (
                blobs.get(elsewhere, &instructions),
                blobs.get(home, &instructions),
            );
            assert!(
                matches!(held, (Ok(Some(_)), Ok(None))),
                "the instruction text's blob"
            );
            assert!(
                moved.spend().holds.is_empty(),
                "the scope's row settled the turn"
            );
            assert_eq!(
                moved.spend().settled,
                cost,
                "the scope's row settled the answer's cost"
            );

            let moments = ["the snapshot", "the first reservation plan"];
            for moment in moments {
                let fled = Case::new(case.policy.clone(), ROOMY);
                let rig = &fled.rig;
                let other = new_scope(rig, &fled.observer, ROOMY);
                let handle = fled.handle();
                let lease = handle.worker.lease(rig, fled.scope);
                handle.kernel().begin_run(&lease, fled.run, &[]).unwrap();
                let (mut held, _) = rig.task(lease.task);
                held.scope = other;
                let key = Key::Task(lease.task);
                let armed = if moment == "the snapshot" {
                    key.clone()
                } else {
                    Key::TraceEntry(run_entry_id(fled.run, TraceLabel::Checkpoint, 0))
                };
                let hooked = handle.worker.hooked();
                hooked.after_get(armed, peer_put(rig, Record::Task(held)));
                let seen = || {
                    (
                        hooked.ran().after_get,
                        hooked.reads(&key),
                        handle.quotes.seen().len(),
                        handle.draws.drawn(),
                        hooked.commit_attempts().len(),
                    )
                };
                let (ran, reads, quotes, minted, tried) = seen();
                let puts = handle.blobs.puts().len();
                let answer = handle.call(&fled, &lease, &appends[0]);
                assert_eq!(
                    answer,
                    Err(KernelError::Contended),
                    "the task moved under the quote"
                );
                let planned = usize::from(moment != "the snapshot");
                let want = (
                    ran + 1,
                    reads + 3,
                    quotes + planned,
                    minted + planned,
                    tried,
                );
                let rule =
                    "the move fired once, the task was read three times, and no commit was tried";
                assert_eq!(seen(), want, "{moment}: {rule}");
                let (task, _) = rig.task(lease.task);
                assert_eq!(
                    (task.compartment, task.scope, task.fencing_token),
                    (fled.compartment(), other, lease.token),
                    "{moment}: the scope alone moved, inside the call"
                );
                for scope in [fled.scope, other] {
                    assert!(spend_of(rig, scope).is_none(), "no scope's row took a hold");
                }
                assert_eq!(handle.blobs.puts().len(), puts, "the turn put no blob");
                assert!(
                    fled.stand_in().calls().is_empty(),
                    "the moved turn sends nothing"
                );
                assert_eq!(fled.entry(TraceLabel::Input, 0), None);
            }

            let parked = Case::new(case.policy.clone(), ROOMY);
            let rig = &parked.rig;
            let handle = parked.handle();
            let lease = handle.worker.lease(rig, parked.scope);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &rig.destination;
            let states = [
                (TaskState::Waiting, KernelError::IllegalTransition),
                (TaskState::Cancelled, KernelError::TaskCancelled),
            ];
            for (state, want) in states {
                let (mut task, _) = rig.task(lease.task);
                task.state = state;
                rig.put(Record::Task(task));
                let policy = &parked.policy;
                assert_refused(rig.observer(), caller, destination, want.clone(), || {
                    kernel.begin_run(&lease, parked.run, &[])
                });
                assert_refused(rig.observer(), caller, destination, want, || {
                    kernel.model_call(&lease, parked.run, policy, &appends[0], NO_LIMIT)
                });
            }
            assert!(
                parked.stand_in().calls().is_empty(),
                "a refused lease sends nothing"
            );

            let revoked = Case::new(case.policy.clone(), ROOMY);
            let rig = &revoked.rig;
            let parent = new_scope(rig, &revoked.observer, ROOMY);
            let (mut ancestor, _) = p5::scope_of(rig, parent);
            ancestor.authority = ancestor.authority.with_read(revoked.compartment());
            rig.put(Record::Scope(ancestor.clone()));
            let (mut child, version) = p5::scope_of(rig, revoked.scope);
            child.parent = Some(parent);
            let roomy = child.budget.cap();
            rig.put(Record::Scope(child.clone()));
            revoked.observer.cap(revoked.scope, version + 1, roomy);
            let handle = revoked.handle();
            let lease = handle.worker.lease(rig, revoked.scope);
            handle.kernel().begin_run(&lease, revoked.run, &[]).unwrap();
            handle.replies.record_applied();
            handle.call(&revoked, &lease, &appends[0]).unwrap();
            let applied = handle.replies.take_applied();
            assert_eq!(applied.len(), 5);
            for (commit, label) in [
                (INPUT_COMMIT, TraceLabel::Input),
                (REQUEST_COMMIT, TraceLabel::Request),
            ] {
                use tod_core::ports::record_store::Guard;
                let tx = &applied[commit - 1];
                assert_eq!(
                    tx.puts()[0].key(),
                    Key::TraceEntry(run_entry_id(revoked.run, label, 0))
                );
                assert!(
                    tx.guards().contains(&Guard::Fence(lease.task, lease.token)),
                    "{label:?} admission needs the lease fence"
                );
                for key in [
                    Key::Task(lease.task),
                    Key::Scope(revoked.scope),
                    Key::Scope(parent),
                ] {
                    let version = rig.row(&key).version();
                    assert!(
                        tx.guards()
                            .contains(&Guard::Check(key, Expect::Version(version)))
                    );
                }
            }
            // A new version with identical authority still invalidates the collected snapshot.
            handle.worker.hooked().after_get(
                Key::Scope(revoked.scope),
                peer_put(rig, Record::Scope(child.clone())),
            );
            let quotes = handle.quotes.seen().len();
            assert_eq!(
                handle
                    .kernel()
                    .model_call(&lease, revoked.run, &revoked.policy, b"", NOTHING),
                Err(KernelError::Contended),
            );
            assert_eq!(handle.quotes.seen().len(), quotes);
            revoked.observer.cap(revoked.scope, version + 2, roomy);
            for granted in [&ancestor, &child] {
                let mut bare = granted.clone();
                bare.authority = tod_core::records::Authority::empty();
                rig.put(Record::Scope(bare));
                let (kernel, caller) = (handle.kernel(), handle.records());
                let destination = &rig.destination;
                let denied = KernelError::Denied(DenialKind::Read);
                let policy = &revoked.policy;
                let minted = handle.draws.drawn();
                let puts = handle.blobs.puts().len();
                assert_refused(rig.observer(), caller, destination, denied.clone(), || {
                    kernel.model_call(&lease, revoked.run, policy, &appends[0], NO_LIMIT)
                });
                assert_refused(rig.observer(), caller, destination, denied, || {
                    kernel.begin_run(&lease, revoked.run, &[])
                });
                assert_eq!(handle.draws.drawn(), minted, "a denied read mints no id");
                assert_eq!(handle.blobs.puts().len(), puts);
                assert_eq!(handle.quotes.seen().len(), quotes);
                assert_eq!(
                    revoked.stand_in().calls().len(),
                    1,
                    "a revoked read sends nothing"
                );
                rig.put(Record::Scope(granted.clone()));
            }
            revoked.observer.cap(revoked.scope, version + 4, roomy);
            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                before_commit(
                    &handle.worker.store,
                    commit,
                    peer_put(rig, Record::Scope(ancestor.clone())),
                );
                let settled = revoked.spend().settled;
                assert_eq!(
                    handle.call(&revoked, &lease, b""),
                    Err(KernelError::Contended)
                );
                assert!(revoked.spend().holds.is_empty());
                assert_eq!(
                    revoked.spend().settled,
                    settled,
                    "a turn refused at commit {commit} settles at nothing"
                );
                assert!(revoked.entry(TraceLabel::Request, 1).is_none());
                assert_eq!(
                    revoked.entry(TraceLabel::Input, 1).is_some(),
                    commit == REQUEST_COMMIT
                );
                assert_eq!(revoked.stand_in().calls().len(), 1);
            }
            handle.call(&revoked, &lease, &appends[0]).unwrap();
            let (bytes, _) = revoked.rebuilt(2);
            assert!(
                bytes.starts_with(&revoked.rebuilt(0).0),
                "the run goes on with its prefix"
            );

            let vanished = Case::new(case.policy.clone(), ROOMY);
            let rig = &vanished.rig;
            let (handle, peer) = (vanished.handle(), vanished.handle());
            let lease = handle.worker.lease(rig, vanished.scope);
            handle
                .kernel()
                .begin_run(&lease, vanished.run, &[])
                .unwrap();
            let (settler, scope) = (Arc::downgrade(&peer.worker.kernel), vanished.scope);
            let watched = settler.clone();
            let stand_in = Arc::downgrade(vanished.stand_in());
            vanished.stand_in().on_call(Box::new(move || {
                let sent = stand_in.upgrade().unwrap().calls().pop().unwrap();
                let settler = settler.upgrade().expect("the peer's kernel stands");
                let settled = settler.settle_spend(scope, sent.correlation, NOTHING);
                assert_eq!(
                    settled,
                    Ok(()),
                    "the peer settles the turn's hold at nothing"
                );
            }));
            let outcome = handle.call(&vanished, &lease, &appends[0]).unwrap();
            let calls = vanished.stand_in().calls();
            assert_eq!(calls.len(), 1, "the turn sent once");
            let hold = vanished.quote(calls[0].prompt.len());
            let output = vanished.entry(TraceLabel::Output, 0).unwrap();
            let cost = price(calls[0].prompt.len(), vanished.payload(&output).len());
            assert!(
                NOTHING < cost && cost < hold,
                "the answer's cost lies inside its hold"
            );
            assert_eq!(
                output.cost, cost,
                "the output entry holds the answer's cost"
            );
            assert_eq!(
                charge_of(&outcome),
                hold,
                "a turn whose settle found no hold reports the hold's amount"
            );
            let (spend, version) = spend_of(rig, vanished.scope).unwrap();
            assert_eq!(
                (spend.holds.len(), spend.settled, version),
                (0, NOTHING, 2),
                "the turn's own settle posted nothing"
            );
            drop(peer);
            assert!(
                watched.upgrade().is_none(),
                "the stand-in's hook holds the peer's kernel weakly"
            );

            for moment in moments {
                let shifted = Case::new(case.policy.clone(), ROOMY);
                let rig = &shifted.rig;
                let away = CompartmentId::of(new_scope(rig, &shifted.observer, ROOMY));
                shifted.reads_also(away);
                let handle = shifted.handle();
                let lease = handle.worker.lease(rig, shifted.scope);
                handle.kernel().begin_run(&lease, shifted.run, &[]).unwrap();
                let (mut held, _) = rig.task(lease.task);
                held.compartment = away;
                let key = Key::Task(lease.task);
                let armed = if moment == "the snapshot" {
                    key.clone()
                } else {
                    Key::TraceEntry(run_entry_id(shifted.run, TraceLabel::Checkpoint, 0))
                };
                let hooked = handle.worker.hooked();
                hooked.after_get(armed, peer_put(rig, Record::Task(held)));
                let seen = || {
                    (
                        hooked.ran().after_get,
                        hooked.reads(&key),
                        handle.quotes.seen().len(),
                        handle.draws.drawn(),
                        hooked.commit_attempts().len(),
                    )
                };
                let (ran, reads, quotes, minted, tried) = seen();
                let puts = handle.blobs.puts().len();
                let answer = handle.call(&shifted, &lease, &appends[0]);
                assert_eq!(
                    answer,
                    Err(KernelError::Contended),
                    "the task changed compartment under the quote"
                );
                let planned = usize::from(moment != "the snapshot");
                let want = (
                    ran + 1,
                    reads + 3,
                    quotes + planned,
                    minted + planned,
                    tried,
                );
                let rule =
                    "the move fired once, the task was read three times, and no commit was tried";
                assert_eq!(seen(), want, "{moment}: {rule}");
                let (task, _) = rig.task(lease.task);
                assert_eq!(
                    (task.compartment, task.scope, task.fencing_token),
                    (away, shifted.scope, lease.token),
                    "the compartment alone moved, inside the call"
                );
                assert!(
                    spend_of(rig, shifted.scope).is_none(),
                    "the scope's row took no hold"
                );
                assert_eq!(handle.blobs.puts().len(), puts, "the turn put no blob");
                assert!(
                    shifted.stand_in().calls().is_empty(),
                    "the moved turn sends nothing"
                );
                assert_eq!(shifted.entry(TraceLabel::Input, 0), None);
            }

            let strayed = Case::new(case.policy.clone(), ROOMY);
            let rig = &strayed.rig;
            let away = CompartmentId::of(new_scope(rig, &strayed.observer, ROOMY));
            strayed.reads_also(away);
            let handle = strayed.handle();
            let lease = handle.worker.lease(rig, strayed.scope);
            handle.kernel().begin_run(&lease, strayed.run, &[]).unwrap();
            handle.call(&strayed, &lease, &appends[0]).unwrap();
            let (mut held, _) = rig.task(lease.task);
            held.compartment = away;
            rig.put(Record::Task(held));
            let (caller, destination) = (handle.records(), &rig.destination);
            let (puts, minted) = (handle.blobs.puts().len(), handle.draws.drawn());
            let settled = strayed.spend().settled;
            let foreign = KernelError::Trace(TraceError::ForeignPart(1));
            assert_refused(rig.observer(), caller, destination, foreign, || {
                handle.call(&strayed, &lease, &appends[0])
            });
            let spend = strayed.spend();
            assert_eq!(
                (spend.holds.len(), spend.settled),
                (0, settled),
                "a run whose checkpoint stands in another compartment than its task's reserves nothing"
            );
            assert_eq!(
                (handle.blobs.puts().len(), handle.draws.drawn()),
                (puts, minted),
                "the strayed turn puts no blob and mints no id"
            );
            assert_eq!(strayed.stand_in().calls().len(), 1, "and sends nothing");
            assert_eq!(strayed.entry(TraceLabel::Input, 1), None);

            let retried = Case::new(case.policy.clone(), ROOMY);
            let rig = &retried.rig;
            let away = CompartmentId::of(new_scope(rig, &retried.observer, ROOMY));
            retried.reads_also(away);
            let handle = retried.handle();
            let lease = handle.worker.lease(rig, retried.scope);
            handle.kernel().begin_run(&lease, retried.run, &[]).unwrap();
            let (mut held, _) = rig.task(lease.task);
            held.compartment = away;
            let (scope, version) = p5::scope_of(rig, retried.scope);
            retried
                .observer
                .cap(retried.scope, version + 1, scope.budget.cap());
            let bump = peer_put(rig, Record::Scope(scope));
            let moves = peer_put(rig, Record::Task(held));
            let hooked = handle.worker.hooked();
            hooked.before_commit(move || {
                bump();
                moves();
            });
            let key = Key::Task(lease.task);
            let (reads, tried) = (hooked.reads(&key), hooked.commit_attempts().len());
            let puts = handle.blobs.puts().len();
            let answer = handle.call(&retried, &lease, &appends[0]);
            assert_eq!(
                answer,
                Err(KernelError::Contended),
                "the reservation's second plan finds the task moved"
            );
            let conflict = CommitError::Conflict(Key::Scope(retried.scope));
            assert_eq!(
                hooked.commit_attempts()[tried..],
                [Err(conflict)],
                "the first plan's commit met the scope row changed, and no second commit followed"
            );
            assert_eq!(
                hooked.reads(&key),
                reads + 5,
                "the snapshot reads the task twice, the first reservation plan twice and the second once"
            );
            assert!(
                spend_of(rig, retried.scope).is_none(),
                "the scope's row took no hold"
            );
            assert_eq!(handle.blobs.puts().len(), puts, "the turn put no blob");
            assert!(
                retried.stand_in().calls().is_empty(),
                "the moved turn sends nothing"
            );
            assert_eq!(retried.entry(TraceLabel::Input, 0), None);

            let cancelled = Case::new(case.policy.clone(), ROOMY);
            let rig = &cancelled.rig;
            let handle = cancelled.handle();
            let lease = handle.worker.lease(rig, cancelled.scope);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &rig.destination;
            assert_eq!(kernel.cancel_task(lease.task), Ok(()));
            let (task, _) = rig.task(lease.task);
            assert_eq!(task.state, TaskState::Cancelled);
            assert_ne!(
                task.fencing_token, lease.token,
                "the cancel advanced the stored token"
            );
            let policy = &cancelled.policy;
            let want = KernelError::TaskCancelled;
            assert_refused(rig.observer(), caller, destination, want.clone(), || {
                kernel.begin_run(&lease, cancelled.run, &[])
            });
            assert_refused(rig.observer(), caller, destination, want, || {
                kernel.model_call(&lease, cancelled.run, policy, &appends[0], NO_LIMIT)
            });
            assert!(
                cancelled.stand_in().calls().is_empty(),
                "a cancelled task's lease sends nothing"
            );

            let unread = Case::new(case.policy.clone(), ROOMY);
            let rig = &unread.rig;
            let handle = unread.handle();
            let lease = handle.worker.lease(rig, unread.scope);
            let closed = CompartmentId::of(new_scope(rig, &unread.observer, ROOMY));
            let (mut task, _) = rig.task(lease.task);
            task.compartment = closed;
            rig.put(Record::Task(task));
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &rig.destination;
            let puts = handle.blobs.puts().len();
            let denied = KernelError::Denied(DenialKind::Read);
            assert_refused(rig.observer(), caller, destination, denied, || {
                kernel.begin_run(&lease, unread.run, &[])
            });
            assert_eq!(
                handle.blobs.puts().len(),
                puts,
                "a denied begin_run puts no blob"
            );
            assert_eq!(unread.entry(TraceLabel::Checkpoint, 0), None);
            unread.reads_also(closed);
            let id = run_entry_id(unread.run, TraceLabel::Checkpoint, 0);
            assert_eq!(kernel.begin_run(&lease, unread.run, &[]), Ok(id));
            let stored = unread.entry(TraceLabel::Checkpoint, 0);
            assert_eq!(
                stored.map(|entry| entry.compartment),
                Some(closed),
                "with the read granted, the same call stores the checkpoint"
            );
            let (mut narrowed, version) = p5::scope_of(rig, unread.scope);
            let own = CompartmentId::of(unread.scope);
            narrowed.authority = tod_core::records::Authority::empty().with_read(own);
            let cap = narrowed.budget.cap();
            rig.put(Record::Scope(narrowed));
            unread.observer.cap(unread.scope, version + 1, cap);
            let denied = KernelError::Denied(DenialKind::Read);
            let (policy, minted) = (&unread.policy, handle.draws.drawn());
            assert_refused(rig.observer(), caller, destination, denied.clone(), || {
                kernel.model_call(&lease, unread.run, policy, &appends[0], NO_LIMIT)
            });
            assert_refused(rig.observer(), caller, destination, denied, || {
                kernel.begin_run(&lease, unread.run, &[])
            });
            assert_eq!(
                (handle.draws.drawn(), unread.stand_in().calls().len()),
                (minted, 0),
                "a chain that reads its scope's compartment and not the task's mints and sends nothing"
            );

            let planted = |seized: &Case, label: TraceLabel| {
                let mut entry = seized.entry(TraceLabel::Checkpoint, 0).unwrap();
                entry.id = run_entry_id(seized.run, label, 0);
                entry.kind = label.kind();
                entry
            };
            let legs = [
                (TraceLabel::Input, "task"),
                (TraceLabel::Input, "run"),
                (TraceLabel::Output, "task"),
                (TraceLabel::Output, "kind"),
            ];
            for (label, field) in legs {
                let seized = Case::new(case.policy.clone(), ROOMY);
                let rig = &seized.rig;
                let handle = seized.handle();
                let lease = handle.worker.lease(rig, seized.scope);
                let other = handle.worker.lease(rig, seized.scope);
                handle.kernel().begin_run(&lease, seized.run, &[]).unwrap();
                if label == TraceLabel::Output {
                    rig.put(Record::TraceEntry(planted(&seized, TraceLabel::Input)));
                }
                let mut foreign = planted(&seized, label);
                match field {
                    "task" => foreign.task = other.task,
                    "run" => foreign.run = RunId::mint(rig.at(), rig.draw()).unwrap(),
                    _ => foreign.kind = TraceLabel::Input.kind(),
                }
                rig.put(Record::TraceEntry(foreign));
                let (caller, destination) = (handle.records(), &rig.destination);
                let puts = handle.blobs.puts().len();
                assert_refused(
                    rig.observer(),
                    caller,
                    destination,
                    KernelError::WrongTask,
                    || handle.call(&seized, &lease, &appends[0]),
                );
                let leg = format!("a row of another {field} at the {label:?} id");
                assert!(seized.stand_in().calls().is_empty(), "{leg} sends nothing");
                assert!(handle.quotes.seen().is_empty(), "{leg} is quoted nowhere");
                assert!(spend_of(rig, seized.scope).is_none(), "{leg} holds nothing");
                assert_eq!(handle.blobs.puts().len(), puts, "{leg} puts no blob");
            }
            let own = Case::new(case.policy.clone(), ROOMY);
            let handle = own.handle();
            let lease = handle.worker.lease(&own.rig, own.scope);
            handle.kernel().begin_run(&lease, own.run, &[]).unwrap();
            own.rig
                .put(Record::TraceEntry(planted(&own, TraceLabel::Input)));
            let outcome = handle.call(&own, &lease, &appends[0]).unwrap();
            assert!(
                matches!(outcome, ModelOutcome::Answered { .. }),
                "the run's own input with no output keeps its position"
            );
            let input = own.entry(TraceLabel::Input, 1).expect("the turn's input");
            assert_eq!(own.payload(&input), appends[0]);
            own.stores(1, &[0]);
        }

        #[test]
        fn model_call_survives_a_kill_at_each_commit() {
            let mut draws = stream("model_call_survives_a_kill_at_each_commit");
            let mut policy = policy(&mut draws);
            // The test expects settlement to charge the answer's cost exactly once and clear the hold.
            policy.max_output = u32::try_from(draws.between(33, 48)).unwrap();
            let plans: Vec<KillPlan> = (1..=6)
                .map(|kill| {
                    let earlier = draws.between(0, 2);
                    let earlier = (0..earlier).map(|n| text(&mut draws, &format!("earlier {n}:")));
                    let earlier = earlier.collect();
                    let killed = text(&mut draws, &format!("killed at {kill}:"));
                    (earlier, killed, text(&mut draws, "successor:"))
                })
                .collect();
            let (put_later, third) = (text(&mut draws, "put later:"), text(&mut draws, "third:"));
            let later = draws.between(1, 3);
            let (mut plans_killed, mut plans_successor) = (Vec::new(), Vec::new());
            for (kill, (earlier, killed, successor)) in (1..=6).zip(plans) {
                if kill == 1 {
                    plans_killed.clone_from(&killed);
                    plans_successor.clone_from(&successor);
                }
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let (first, second) = (case.handle(), case.handle());
                let lease = first.worker.lease(rig, case.scope);
                first.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let mut prefix = case.first_prefix();
                for append in &earlier {
                    let invoked = first.quotes.invoked();
                    let outcome = first.call(&case, &lease, append).unwrap();
                    assert_eq!(
                        first.quotes.invoked(),
                        invoked + 1,
                        "an earlier turn invokes the port's call once"
                    );
                    let ModelOutcome::Answered { output, .. } = outcome else {
                        panic!("an earlier turn is answered: {outcome:?}")
                    };
                    assert_eq!(
                        output,
                        first.quotes.last_answer().output,
                        "an earlier turn returns the adapter's bytes"
                    );
                    prefix = [prefix, append.clone(), output].concat();
                }
                let p = earlier.len() as u64;
                let len = prefix.len() + killed.len();
                let hold = case.quote(len);
                let most = case.policy.max_output.min(32) as usize;
                let next = case.quote(len + most + successor.len());
                let settled =
                    spend_of(rig, case.scope).map_or(0, |(row, _)| row.settled.billionths());
                let cap = settled + hold.billionths() + next.billionths();
                let _ = set_cap(rig, &case.observer, case.scope, cap);
                let (logged, puts) = (case.stand_in().calls().len(), first.blobs.puts().len());
                let invoked = [&first, &second].map(|handle| handle.quotes.invoked());
                rig.observer().advance(1 + kill);
                let reserved_at = rig.observer().now().unwrap();
                let before = (kill == 1).then(|| snapshot(rig.observer()));
                if kill == 5 {
                    fail_the_end_read(&case, &first, REQUEST_COMMIT);
                }
                let refused = kill.min(5);
                first
                    .records()
                    .kill_after(first.records().commits() + refused - 1);
                let answer = first.call(&case, &lease, &killed);
                assert!(
                    first.records().killed(),
                    "leg {kill}: commit {refused} was refused; legs 5 and 6 share the release guard's"
                );
                assert!(
                    !first.replies.get_armed(),
                    "leg {kill}: a placed read failed"
                );
                let unknown = kind_alone(PortErrorKind::OutcomeUnknown);
                match kill {
                    1 => {
                        assert_eq!(answer, Err(KernelError::Unavailable));
                        assert_eq!(snapshot(rig.observer()), before.unwrap());
                        assert_eq!(first.blobs.puts().len(), puts);
                    }
                    2..=4 => assert_eq!(answer, Err(unknown), "kill {kill}"),
                    _ => {
                        let adapter = first.quotes.last_answer();
                        assert_eq!(
                            case.payload(&case.entry(TraceLabel::Output, p).unwrap()),
                            adapter.output
                        );
                        assert_eq!(
                            answer,
                            Err(KernelError::Unavailable),
                            "kill {kill}: the release guard meets the dead store"
                        );
                    }
                }
                let holds = spend_of(rig, case.scope).map_or_else(Vec::new, |(row, _)| row.holds);
                let stood =
                    spend_of(rig, case.scope).map_or(0, |(row, _)| row.settled.billionths());
                let settled = if kill == 6 {
                    settled + first.quotes.last_answer().cost.billionths()
                } else {
                    settled
                };
                assert_eq!(
                    stood, settled,
                    "leg {kill}: the turn's cost is settled in leg 6 alone"
                );
                let stands = |label| case.entry(label, p).is_some();
                let entries =
                    [TraceLabel::Input, TraceLabel::Request, TraceLabel::Output].map(stands);
                let sent = case.stand_in().calls().len() - logged;
                let want = match kill {
                    1 => ([false; 3], 0),
                    2 => ([false; 3], 0),
                    3 => ([true, false, false], 0),
                    4 => ([true, true, false], 1),
                    _ => ([true; 3], 1),
                };
                assert_eq!((entries, sent), want, "what stands after kill {kill}");
                assert_eq!(
                    first.quotes.invoked() - invoked[0],
                    sent,
                    "kill {kill}: the killed turn invokes the port's call once where it sends"
                );
                if kill == 1 {
                    assert!(holds.is_empty(), "a refused reservation holds nothing");
                } else if kill == 6 {
                    assert!(holds.is_empty(), "leg 6: the end commit released the hold");
                } else {
                    let held: Vec<(Cost, _)> = holds
                        .iter()
                        .map(|hold| (hold.amount, hold.reserved_at))
                        .collect();
                    assert_eq!(held, [(hold, reserved_at)], "kill {kill} leaves the hold");
                }
                if kill == 2 {
                    let wrote = first.blobs.puts()[puts..].to_vec();
                    assert_eq!(
                        wrote,
                        [case.policy.instruction_text.clone(), killed.clone()]
                    );
                }

                let outcome = second.call(&case, &lease, &successor);
                assert_eq!(
                    second.quotes.invoked(),
                    invoked[1] + 1,
                    "kill {kill}: the successor invokes the port's call once"
                );
                let ModelOutcome::Answered { .. } = outcome.unwrap() else {
                    panic!("the successor's turn is answered")
                };
                assert_eq!(
                    case.stand_in().calls().len(),
                    logged + sent + 1,
                    "kill {kill}: the successor sends once"
                );
                let (taken, before) = match kill {
                    1 | 2 => (p, prefix.clone()),
                    3 | 4 => (p + 1, [prefix.clone(), killed.clone()].concat()),
                    _ => {
                        let output = case.entry(TraceLabel::Output, p).unwrap();
                        (
                            p + 1,
                            [prefix.clone(), killed.clone(), case.payload(&output)].concat(),
                        )
                    }
                };
                let input = case
                    .entry(TraceLabel::Input, taken)
                    .expect("the successor's input");
                assert_eq!(
                    case.payload(&input),
                    successor,
                    "kill {kill}: the successor takes {taken}"
                );
                let (bytes, _) = case.rebuilt(taken);
                assert_eq!(bytes, next_prompt(&before, &successor), "kill {kill}");
                assert_eq!(case.stand_in().calls().pop().unwrap().prompt, bytes);
                let after = spend_of(rig, case.scope).unwrap().0.holds;
                let left: Vec<Cost> = after.iter().map(|hold| hold.amount).collect();
                let want: Vec<Cost> = if matches!(kill, 1 | 6) {
                    vec![]
                } else {
                    vec![hold]
                };
                assert_eq!(left, want, "kill {kill}: the dead turn's hold still counts");
                assert_eq!(
                    after, holds,
                    "kill {kill}: the holds stand as the kill left them"
                );
                let dead = [p];
                let outputless = if matches!(kill, 3 | 4) {
                    &dead[..]
                } else {
                    &[]
                };
                case.stores(taken, outputless);
                let answer = case.payload(&case.entry(TraceLabel::Output, taken).unwrap());
                assert_eq!(
                    answer,
                    second.quotes.last_answer().output,
                    "kill {kill}: the successor's output entry holds the adapter's bytes"
                );
                let cost = price(bytes.len(), answer.len());
                assert_eq!(
                    case.spend().settled.billionths(),
                    settled + cost.billionths(),
                    "kill {kill}: the successor settles its answer's cost alone"
                );
                if kill != 4 {
                    continue;
                }

                // The killed turn's output id remains available after the successor's call. A host kernel whose
                // clock reads the run id's time and whose draw holds the id's low bits mints that id, so its
                // `record_trace` commits a new row at that id.
                let unused = run_entry_id(case.run, TraceLabel::Output, p);
                let mut wired = rig.ports.worker().ports();
                wired.clock = Arc::new(InMemoryClock::new(rig.at()));
                wired.entropy = Arc::new(Drawn(u128::from_be_bytes(unused.to_bytes())));
                let host = Kernel::new(wired, WorkerId::mint(rig.at(), rig.draw()).unwrap());
                let (task, scope) = (lease.task, case.scope);
                let context = TraceContext::new(task, case.run, NOTHING, scope, case.compartment());
                let payload = TracePayload::Bytes(put_later.clone());
                let wrote = host.record_trace(&context, TraceLabel::Output.kind(), payload);
                assert_eq!(
                    wrote,
                    Ok(unused),
                    "the host's entry takes the unused output id"
                );
                let _ = set_cap(rig, &case.observer, case.scope, ROOMY);
                let seen = || {
                    (
                        second.draws.drawn(),
                        second.blobs.puts().len(),
                        second.quotes.seen().len(),
                        second.quotes.invoked(),
                        case.stand_in().calls().len(),
                        case.spend(),
                    )
                };
                let before = seen();
                let (caller, destination) = (second.records(), &rig.destination);
                let contended = KernelError::Contended;
                assert_refused(rig.observer(), caller, destination, contended, || {
                    second.call(&case, &lease, &third)
                });
                let rule =
                    "mints no id, puts no blob, asks no quote, sends nothing and holds nothing";
                assert_eq!(
                    seen(),
                    before,
                    "behind an output put at the unused id the turn {rule}"
                );
                assert_eq!(case.entry(TraceLabel::Input, taken + 1), None);
            }

            let lost = Case::new(policy.clone(), ROOMY);
            let handle = lost.handle();
            let lease = handle.worker.lease(&lost.rig, lost.scope);
            handle.kernel().begin_run(&lease, lost.run, &[]).unwrap();
            let replies = handle.replies.clone();
            before_commit(&handle.worker.store, 4, move || replies.lose_next());
            let outcome = handle.call(&lost, &lease, &plans_killed).unwrap();
            assert!(matches!(outcome, ModelOutcome::Answered { .. }));
            let calls = lost.stand_in().calls();
            assert_eq!(calls.len(), 1, "the turn sent once");
            assert_eq!(
                handle.replies.lost(),
                1,
                "the end commit applied and its reply was lost"
            );
            let hold = lost.quote(calls[0].prompt.len());
            let output = lost.payload(&lost.entry(TraceLabel::Output, 0).unwrap());
            let cost = price(calls[0].prompt.len(), output.len());
            assert!(
                NOTHING < cost && cost < hold,
                "the answer's cost lies inside its hold"
            );
            assert_eq!(
                charge_of(&outcome),
                hold,
                "an end commit whose reply is lost reports the hold's amount"
            );
            let spend = lost.spend();
            assert_eq!(
                (spend.holds.len(), spend.settled),
                (0, cost),
                "the row holds the answer's cost and no hold"
            );

            let late = Case::new(policy.clone(), ROOMY);
            let (first, second) = (late.handle(), late.handle());
            let lease = first.worker.lease(&late.rig, late.scope);
            first.kernel().begin_run(&lease, late.run, &[]).unwrap();
            let served = ModelVersion::new("late-server").unwrap();
            late.stand_in().shape_next(AnswerShape {
                served_by: Some(served.clone()),
                ..Default::default()
            });
            let (racer, raced_lease, run) = (second.worker.kernel.clone(), lease.clone(), late.run);
            let (raced_policy, successor) = (late.policy.clone(), plans_successor.clone());
            before_commit(&first.worker.store, 4, move || {
                let outcome =
                    racer.model_call(&raced_lease, run, &raced_policy, &successor, NO_LIMIT);
                assert!(outcome.is_ok(), "the next turn is served: {outcome:?}");
            });
            let answer = first.call(&late, &lease, &plans_killed);
            let Ok(ModelOutcome::Answered { output, charge, .. }) = answer else {
                panic!("the late answer remains available: {answer:?}")
            };
            assert_eq!(late.stand_in().calls().len(), 2, "each turn sent once");
            assert_eq!(
                late.entry(TraceLabel::Output, 0),
                None,
                "the late output stays outside the prefix"
            );
            assert!(
                late.spend().holds.is_empty(),
                "the late turn settled by its outcome"
            );
            let (next, _) = late.rebuilt(1);
            let want = next_prompt(
                &[late.first_prefix(), plans_killed.clone()].concat(),
                &plans_successor,
            );
            assert_eq!(next, want, "the next request leaves the late output out");
            late.stores(1, &[0]);
            let calls = late.stand_in().calls();
            let most = late.policy.max_output.min(32) as usize;
            let costs = [0, 1].map(|at| price(calls[at].prompt.len(), most).billionths());
            assert_eq!(charge.billionths(), costs[0]);
            assert_eq!(output.len(), most);
            assert_eq!(
                output,
                first.quotes.last_answer().output,
                "the late turn returns the adapter's bytes"
            );
            late.holds(TraceLabel::LateOutput, 0, lease.task, charge, &served);
            let recorded = late.entry(TraceLabel::LateOutput, 0).unwrap();
            assert_eq!(late.payload(&recorded), output);
            let spend = late.spend();
            assert_eq!(
                (spend.holds.len(), spend.settled.billionths()),
                (0, costs[0] + costs[1]),
                "the late turn and the next each settled its answer's cost"
            );
            first.call(&late, &lease, b"third").unwrap();
            late.stores(2, &[0]);
            assert!(
                late.rebuilt(2).0.starts_with(&next),
                "the third request keeps the second"
            );

            let planted = Case::new(policy.clone(), ROOMY);
            let (first, second) = (planted.handle(), planted.handle());
            let lease = first.worker.lease(&planted.rig, planted.scope);
            first.kernel().begin_run(&lease, planted.run, &[]).unwrap();
            planted
                .stand_in()
                .fail_next(ModelError::new(ModelFault::Server, "a placed fault"));
            first.call(&planted, &lease, &plans_killed).unwrap();
            let settled = planted.spend().settled;
            before_commit(
                &second.worker.store,
                INPUT_COMMIT,
                plant_output(&planted, 0),
            );
            let answer = second.call(&planted, &lease, &plans_successor);
            assert_eq!(
                answer,
                Err(KernelError::Contended),
                "a left-out output landed first"
            );
            assert_eq!(
                planted.stand_in().calls().len(),
                1,
                "the refused turn sends nothing"
            );
            let spend = planted.spend();
            assert_eq!((spend.holds.len(), spend.settled), (0, settled));
            assert_eq!(planted.entry(TraceLabel::Input, 1), None);

            let long = Case::new(policy.clone(), ROOMY);
            let handle = long.handle();
            let lease = handle.worker.lease(&long.rig, long.scope);
            handle.kernel().begin_run(&lease, long.run, &[]).unwrap();
            for _ in 0..65 {
                long.stand_in()
                    .fail_next(ModelError::new(ModelFault::Throttled, "a placed fault"));
                let outcome = handle.call(&long, &lease, b"quiet").unwrap();
                assert!(matches!(outcome, ModelOutcome::Faulted { .. }));
            }
            let outcome = handle.call(&long, &lease, b"answered").unwrap();
            assert!(
                matches!(outcome, ModelOutcome::Answered { .. }),
                "past 64 outputless turns"
            );
            assert_eq!(long.stand_in().calls().len(), 66, "each turn sent once");

            for position in [0, later] {
                for label in [TraceLabel::Output, TraceLabel::LateOutput] {
                    let sibling = Case::new(policy.clone(), ROOMY);
                    let handle = sibling.handle();
                    let lease = handle.worker.lease(&sibling.rig, sibling.scope);
                    handle.kernel().begin_run(&lease, sibling.run, &[]).unwrap();
                    for _ in 0..position {
                        let outcome = handle.call(&sibling, &lease, b"answered");
                        assert!(
                            matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                            "a turn ahead of position {position} is answered: {outcome:?}"
                        );
                    }
                    let sent = position as usize;
                    let mut orphan = sibling.entry(TraceLabel::Checkpoint, 0).unwrap();
                    orphan.id = run_entry_id(sibling.run, label, position);
                    orphan.kind = label.kind();
                    sibling.rig.put(Record::TraceEntry(orphan));
                    let (caller, destination) = (handle.records(), &sibling.rig.destination);
                    let seen = || {
                        (
                            handle.draws.drawn(),
                            handle.blobs.puts().len(),
                            handle.quotes.seen().len(),
                            handle.quotes.invoked(),
                        )
                    };
                    let before = seen();
                    let reserved = spend_of(&sibling.rig, sibling.scope);
                    let contended = KernelError::Contended;
                    assert_refused(
                        sibling.rig.observer(),
                        caller,
                        destination,
                        contended,
                        || handle.call(&sibling, &lease, b"orphaned"),
                    );
                    let rule = "mints no id, puts no blob, asks no quote and sends nothing";
                    assert_eq!(
                        seen(),
                        before,
                        "a {label:?} without its input at position {position}: the turn {rule}"
                    );
                    assert_eq!(
                        sibling.stand_in().calls().len(),
                        sent,
                        "the damaged slot at position {position} sends nothing"
                    );
                    assert_eq!(sibling.entry(TraceLabel::Input, position), None);
                    assert_eq!(
                        reserved.is_none(),
                        position == 0,
                        "a spend row stands behind the answered turns alone"
                    );
                    assert_eq!(
                        spend_of(&sibling.rig, sibling.scope),
                        reserved,
                        "nothing was reserved"
                    );
                }
            }

            let siblings = [
                TraceLabel::Request,
                TraceLabel::Output,
                TraceLabel::LateOutput,
                TraceLabel::Fault,
            ];
            for position in [0, later] {
                for label in siblings {
                    let raced = Case::new(policy.clone(), ROOMY);
                    let handle = raced.handle();
                    let lease = handle.worker.lease(&raced.rig, raced.scope);
                    handle.kernel().begin_run(&lease, raced.run, &[]).unwrap();
                    for _ in 0..position {
                        let outcome = handle.call(&raced, &lease, b"answered");
                        assert!(
                            matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                            "a turn ahead of position {position} is answered: {outcome:?}"
                        );
                    }
                    let sent = position as usize;
                    let settled =
                        spend_of(&raced.rig, raced.scope).map_or(NOTHING, |(row, _)| row.settled);
                    let mut late = raced.entry(TraceLabel::Checkpoint, 0).unwrap();
                    late.id = run_entry_id(raced.run, label, position);
                    late.kind = label.kind();
                    let planted = late.clone();
                    let store = raced.rig.worker_store();
                    before_commit(&handle.worker.store, INPUT_COMMIT, move || {
                        let put = Transaction::new().put(Record::TraceEntry(late), Expect::Absent);
                        assert_eq!(store.commit(put), Ok(()), "the sibling commits");
                    });
                    let tried = handle.worker.hooked().commit_attempts().len();
                    let answer = handle.call(&raced, &lease, b"raced at its own position");
                    let rule = "landed at the turn's position before its input commit";
                    assert_eq!(
                        answer,
                        Err(KernelError::Contended),
                        "a {label:?} {rule}, position {position}"
                    );
                    let conflict = CommitError::Conflict(Key::TraceEntry(planted.id));
                    assert_eq!(
                        handle.worker.hooked().commit_attempts()[tried..],
                        [Ok(()), Err(conflict), Ok(())],
                        "the reservation, the input commit refused on the {label:?} id, and the settle"
                    );
                    assert_eq!(
                        raced.stand_in().calls().len(),
                        sent,
                        "the raced turn at position {position} sends nothing"
                    );
                    assert_eq!(handle.quotes.invoked(), sent);
                    let spend = raced.spend();
                    let kept = if position == 0 { NOTHING } else { settled };
                    assert_eq!(
                        (spend.holds.len(), spend.settled),
                        (0, kept),
                        "position 0 has nothing settled; a later one keeps what its answered turns settled"
                    );
                    assert_eq!(raced.entry(TraceLabel::Input, position), None);
                    assert_eq!(
                        raced.entry(TraceLabel::Request, position).is_some(),
                        label == TraceLabel::Request
                    );
                    assert_eq!(
                        raced.entry(label, position),
                        Some(planted),
                        "the {label:?} row stands as planted"
                    );
                }
            }

            let own = Case::new(policy.clone(), ROOMY);
            let handle = own.handle();
            let lease = handle.worker.lease(&own.rig, own.scope);
            handle.kernel().begin_run(&lease, own.run, &[]).unwrap();
            let (store, run) = (own.rig.worker_store(), own.run);
            before_commit(&handle.worker.store, 4, move || {
                let key = Key::TraceEntry(run_entry_id(run, TraceLabel::Input, 0));
                let Record::TraceEntry(mut entry) = store.get(&key).unwrap().unwrap().into_record()
                else {
                    unreachable!("a trace entry under a trace key")
                };
                entry.id = run_entry_id(run, TraceLabel::Output, 0);
                entry.kind = TraceLabel::Output.kind();
                let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                assert_eq!(store.commit(put), Ok(()), "the planted output commits");
            });
            let tried = handle.worker.hooked().commit_attempts().len();
            let puts = handle.blobs.puts().len();
            let answer = handle.call(&own, &lease, b"taken after the send");
            let refused = kind_alone(PortErrorKind::Refused);
            assert_eq!(answer, Err(refused), "a sent turn whose output id is taken");
            assert_eq!(own.stand_in().calls().len(), 1, "the turn was sent once");
            let taken = Key::TraceEntry(run_entry_id(own.run, TraceLabel::Output, 0));
            let met = Err(CommitError::Conflict(taken));
            let rule =
                "the output write met its own id, no further write followed, and the turn settled";
            assert_eq!(
                handle.worker.hooked().commit_attempts()[tried..],
                [Ok(()), Ok(()), Ok(()), met, Ok(())],
                "{rule}"
            );
            let output = handle.quotes.last_answer().output;
            let wrote = handle.blobs.puts()[puts..].to_vec();
            assert_eq!(
                wrote.iter().filter(|bytes| **bytes == output).count(),
                1,
                "the answer's bytes are put once"
            );
            assert!(
                own.spend().holds.is_empty(),
                "the sent turn settled by its outcome"
            );
            let cost = handle.quotes.last_answer().cost;
            let quote = handle.quotes.seen()[0].3;
            assert!(
                NOTHING < cost && cost < quote,
                "the answer's cost lies inside its hold"
            );
            assert_eq!(
                own.spend().settled,
                cost,
                "the sent turn settled the cost the adapter answered"
            );
        }

        #[test]
        fn checkpoint_rejects_rows_from_another_compartment() {
            let policy = policy(&mut stream(
                "checkpoint_rejects_rows_from_another_compartment",
            ));
            for row in ["operation", "wait"] {
                let mixed = Case::new(policy.clone(), ROOMY);
                let handle = mixed.handle();
                let lease = handle.worker.lease(&mixed.rig, mixed.scope);
                let elsewhere = CompartmentId::of(new_scope(&mixed.rig, &mixed.observer, ROOMY));
                let at = mixed.rig.at();
                if row == "operation" {
                    let (kind, to) = (EffectKind::new("elsewhere").unwrap(), tracker());
                    let id = OperationId::derive(elsewhere, lease.task, Serves::Goal, &kind, &to);
                    let hash = ContentHash::of(b"elsewhere");
                    let operation =
                        Operation::new(id, lease.task, hash, to, mixed.scope, elsewhere, at);
                    mixed.rig.put(Record::Operation(operation));
                } else {
                    let correlation = mixed.rig.correlation();
                    let request = wait_on(correlation, at.as_millis() + 60_000);
                    let wait = Wait::new(
                        correlation,
                        lease.task,
                        request.trigger,
                        request.deadline,
                        request.cancel_rule,
                        mixed.scope,
                        elsewhere,
                        at,
                    );
                    mixed.rig.put(Record::Wait(wait));
                }
                let puts = handle.blobs.puts().len();
                let begun = handle.kernel().begin_run(&lease, mixed.run, &[]);
                assert_eq!(
                    begun,
                    Err(KernelError::WrongTask),
                    "the task's {row} of another compartment"
                );
                assert_eq!(mixed.entry(TraceLabel::Checkpoint, 0), None);
                assert_eq!(handle.blobs.puts().len(), puts);
            }

            let listed = Case::new(policy, ROOMY);
            let rig = &listed.rig;
            let handle = listed.handle();
            let lease = handle.worker.lease(rig, listed.scope);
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
            let bound = arrival("foreign").with_task(lease.task);
            rig.ports.intake().push(&elsewhere, bound);
            let [bound] = rig.kernel.intake(&elsewhere, 8).unwrap().stored[..] else {
                panic!("one stored event of the foreign source")
            };
            let event = rig.event(bound);
            assert_eq!(
                (event.compartment, event.task, event.status),
                (unreadable, Some(lease.task), EventStatus::Pending),
                "intake bound the event to the task in the cursor's compartment"
            );
            assert!(
                !p5::scope_of(rig, listed.scope)
                    .0
                    .authority
                    .can_read(unreadable),
                "the task's scope grants no read of that compartment"
            );
            let local = listed.pending_event(lease.task, "local");
            let mut pending = vec![bound, local];
            pending.sort();
            let puts = handle.blobs.puts().len();
            let id = run_entry_id(listed.run, TraceLabel::Checkpoint, 0);
            assert_eq!(
                handle.kernel().begin_run(&lease, listed.run, &[]),
                Ok(id),
                "a task with a pending event of another compartment begins its run"
            );
            let lines: String = pending
                .iter()
                .map(|id| format!("event {} Pending\n", hex(&id.to_bytes())))
                .collect();
            let checkpoint = listed.entry(TraceLabel::Checkpoint, 0).unwrap();
            assert_eq!(
                listed.payload(&checkpoint),
                lines.as_bytes(),
                "the checkpoint lists each pending event id, in ascending order"
            );
            assert_eq!(checkpoint.compartment, listed.compartment());
            assert_eq!(
                handle.blobs.puts()[puts..],
                [lines.clone().into_bytes()],
                "the checkpoint is the one blob put"
            );
            let wake = handle.kernel().wake_context(lease.task).unwrap();
            assert_eq!(
                wake.pending_events, pending,
                "the wake context lists every pending event id"
            );
            assert_eq!(
                handle.worker.hooked().reads(&Key::Event(bound)),
                0,
                "a listed id reads no event row by its key"
            );
            assert_eq!(
                rig.event(bound),
                event,
                "the event row stands as intake stored it"
            );
            let outcome = handle.call(&listed, &lease, b"the run's first turn");
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "a turn of that run is answered: {outcome:?}"
            );
            let sent = listed.stand_in().calls().pop().unwrap();
            let prompt = next_prompt(&listed.first_prefix(), b"the run's first turn");
            assert_eq!(sent.prompt, prompt, "the turn sends the stored checkpoint");
            assert!(listed.first_prefix().ends_with(lines.as_bytes()));
        }

        #[test]
        fn provider_error_maps_to_one_recovery() {
            let mut draws = stream("provider_error_maps_to_one_recovery");
            let policy = policy(&mut draws);
            let mut classes = ModelFault::ALL;
            draws.shuffle(&mut classes);
            let appends: Vec<Vec<u8>> = classes
                .iter()
                .map(|fault| text(&mut draws, fault.as_str()))
                .collect();
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            let (put_kind, get_kind) = (kinds[draws.index(3)], kinds[draws.index(3)]);
            let (put_append, get_append) = (text(&mut draws, "put:"), text(&mut draws, "get:"));
            let (fault_kind, fault_append) =
                (kinds[draws.index(3)], text(&mut draws, "fault entry:"));

            let case = Case::new(policy.clone(), ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let mut settled = 0;
            for (at, (fault, append)) in classes.iter().zip(&appends).enumerate() {
                let position = at as u64;
                case.stand_in()
                    .fail_next(ModelError::new(*fault, "a placed provider fault"));
                let outcome = handle.call(&case, &lease, append).unwrap();
                assert_eq!(
                    handle.quotes.invoked(),
                    at + 1,
                    "{fault:?}: the faulted turn invokes the port's call once"
                );
                let calls = case.stand_in().calls();
                assert_eq!(calls.len(), at + 1, "{fault:?} is shown by its logged call");
                let hold = case.quote(calls[at].prompt.len());
                let (recovery, charge) = match fault {
                    ModelFault::Throttled | ModelFault::Overloaded => {
                        (ModelRecovery::BackOff, NOTHING)
                    }
                    ModelFault::TooLong => (ModelRecovery::Compact, NOTHING),
                    ModelFault::Server | ModelFault::Unknown => (ModelRecovery::Retry, hold),
                    ModelFault::Invalid | ModelFault::Unauthorized => {
                        (ModelRecovery::Stop, NOTHING)
                    }
                };
                let want = ModelOutcome::Faulted { recovery, charge };
                assert_eq!(outcome, want, "{fault:?} has one recovery and one charge");
                case.holds(
                    TraceLabel::Fault,
                    position,
                    lease.task,
                    charge,
                    &case.policy.model,
                );
                let entry = case.entry(TraceLabel::Fault, position).unwrap();
                assert_eq!(case.payload(&entry), fault.as_str().as_bytes());
                assert_eq!(case.entry(TraceLabel::Output, position), None);
                settled += charge.billionths();
                let spend = case.spend();
                assert!(
                    spend.holds.is_empty(),
                    "{fault:?}: no hold of the turn stands"
                );
                assert_eq!(
                    spend.settled.billionths(),
                    settled,
                    "{fault:?} raises settled by its charge"
                );
            }

            // The put of `append`; the first part read of the request's checks, armed before the input's
            // commit; the rebuild's first get, the manifest's; and the read of the request row behind its commit.
            for leg in ["put", "check", "get", "row"] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let detail = "a store's own detail";
                let (append, kind) = match leg {
                    "put" => {
                        handle
                            .blobs
                            .fail_put_of(&put_append, PortError::new(put_kind, detail));
                        (&put_append, put_kind)
                    }
                    "row" => {
                        let replies = handle.replies.clone();
                        let request = run_entry_id(case.run, TraceLabel::Request, 0);
                        before_commit(&handle.worker.store, REQUEST_COMMIT, move || {
                            let error = PortError::new(get_kind, detail);
                            replies.refuse_get_of(Key::TraceEntry(request), error);
                        });
                        (&get_append, get_kind)
                    }
                    _ => {
                        let blobs = handle.blobs.clone();
                        let commit = if leg == "check" {
                            INPUT_COMMIT
                        } else {
                            REQUEST_COMMIT
                        };
                        before_commit(&handle.worker.store, commit, move || {
                            blobs.fail_next_get(PortError::new(get_kind, detail));
                        });
                        (&get_append, get_kind)
                    }
                };
                let answer = handle.call(&case, &lease, append);
                assert_eq!(
                    answer,
                    Err(kind_alone(kind)),
                    "the {leg} leg returns the kind alone"
                );
                let stands = [TraceLabel::Input, TraceLabel::Request]
                    .map(|label| case.entry(label, 0).is_some());
                let want = [leg != "put", leg == "get" || leg == "row"];
                assert_eq!(stands, want, "the {leg} leg's input and request entries");
                let refused = handle.blobs.refused();
                let want = match leg {
                    "put" => vec![ContentHash::of(append)],
                    "check" => vec![ContentHash::of(&case.policy.instruction_text)],
                    "row" => vec![],
                    _ => {
                        let request = case
                            .entry(TraceLabel::Request, 0)
                            .expect("the request entry stands");
                        let tod_core::records::PayloadRef::Stored(manifest) = request.payload_ref
                        else {
                            panic!("a stored manifest")
                        };
                        vec![manifest]
                    }
                };
                assert_eq!(refused, want, "the {leg} leg's fault fired at its blob");
                assert!(
                    !handle.replies.get_armed(),
                    "the {leg} leg's row fault fired"
                );
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled),
                    (0, NOTHING),
                    "the {leg} leg settles at nothing"
                );
                assert!(
                    case.stand_in().calls().is_empty(),
                    "the {leg} leg sends nothing"
                );
            }

            // A failed fault write behind the send settles by the outcome, then returns the write's error.
            for (fault, whole) in [(ModelFault::Server, true), (ModelFault::Throttled, false)] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let name = fault.as_str().as_bytes();
                let detail = "a blob store's own detail";
                handle
                    .blobs
                    .fail_put_of(name, PortError::new(fault_kind, detail));
                case.stand_in()
                    .fail_next(ModelError::new(fault, "a placed fault"));
                let answer = handle.call(&case, &lease, &fault_append);
                assert_eq!(
                    answer,
                    Err(kind_alone(fault_kind)),
                    "the write's error keeps its kind alone"
                );
                assert_eq!(
                    handle.blobs.refused(),
                    [ContentHash::of(name)],
                    "the fault's put failed"
                );
                let calls = case.stand_in().calls();
                assert_eq!(calls.len(), 1, "the turn was sent once");
                let hold = case.quote(calls[0].prompt.len());
                assert!(NOTHING < hold, "the hold is above nothing");
                let charge = if whole { hold } else { NOTHING };
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled),
                    (0, charge),
                    "{fault:?} settles at its charge: the whole hold for `Server`, nothing for `Throttled`"
                );
                let stands = [TraceLabel::Input, TraceLabel::Request, TraceLabel::Fault]
                    .map(|label| case.entry(label, 0).is_some());
                assert_eq!(
                    stands,
                    [true, true, false],
                    "the input and the request stand, and no fault entry"
                );
            }
            assert_ne!(
                ModelFault::Server.charge(Cost::from_billionths(1)),
                ModelFault::Throttled.charge(Cost::from_billionths(1)),
                "the two classes charge apart"
            );

            // The quote reads the checkpoint first, which is part 1 of the request behind the instruction text.
            for leg in ["instructions", "quote", "lost"] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                let jobs = [(case.rig.correlation(), Presence::Live)];
                handle.kernel().begin_run(&lease, case.run, &jobs).unwrap();
                let detail = "a blob store's own detail";
                let checkpoint = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                let stored = ContentHash::of(&case.payload(&checkpoint));
                let (refusal, want) = match leg {
                    "instructions" => {
                        let text = &case.policy.instruction_text;
                        handle
                            .blobs
                            .fail_put_of(text, PortError::new(put_kind, detail));
                        (kind_alone(put_kind), ContentHash::of(text))
                    }
                    "quote" => {
                        handle.blobs.fail_next_get(PortError::new(get_kind, detail));
                        (kind_alone(get_kind), stored)
                    }
                    _ => {
                        handle.blobs.lose_next_get();
                        (KernelError::Trace(TraceError::MissingPart(1)), stored)
                    }
                };
                let answer = handle.call(&case, &lease, &put_append);
                assert_eq!(answer, Err(refusal), "the {leg} leg");
                assert_eq!(handle.blobs.refused(), [want], "the {leg} leg's blob");
                let spend =
                    spend_of(&case.rig, case.scope).map(|(row, _)| (row.holds, row.settled));
                let reserved = (leg == "instructions").then_some((vec![], NOTHING));
                assert_eq!(spend, reserved, "the {leg} leg holds nothing");
                assert!(
                    case.stand_in().calls().is_empty(),
                    "the {leg} leg sends nothing"
                );
                assert_eq!(case.entry(TraceLabel::Input, 0), None);
            }
            let case = Case::new(policy.clone(), ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            let detail = "a blob store's own detail";
            handle
                .blobs
                .fail_put_of(b"", PortError::new(put_kind, detail));
            let begun = handle.kernel().begin_run(&lease, case.run, &[]);
            assert_eq!(begun, Err(kind_alone(put_kind)), "begin_run keeps the kind");
            assert_eq!(handle.blobs.refused(), [ContentHash::of(b"")]);
            assert_eq!(case.entry(TraceLabel::Checkpoint, 0), None);

            let same_bytes = "the same bytes in other parts";
            for leg in [
                "a longer request",
                "a shifted cut",
                "other bytes",
                same_bytes,
            ] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                let jobs = [(case.rig.correlation(), Presence::Live)];
                handle.kernel().begin_run(&lease, case.run, &jobs).unwrap();
                let instructions = ContentHash::of(&case.policy.instruction_text);
                let id = |label| EvidenceRef::Trace(run_entry_id(case.run, label, 0));
                let (checkpoint, input) = (id(TraceLabel::Checkpoint), id(TraceLabel::Input));
                let prompt = next_prompt(&case.first_prefix(), &get_append);
                let mut parts = vec![EvidenceRef::Blob(instructions), checkpoint, input];
                let (breakpoints, bytes) = match leg {
                    "a shifted cut" => (vec![2, 3], prompt.clone()),
                    "a longer request" => {
                        parts.push(input);
                        (vec![1, 3], [prompt.clone(), get_append.clone()].concat())
                    }
                    "the same bytes in other parts" => {
                        let cut = case.policy.instruction_text.len();
                        let blobs = case.rig.ports.ports().blob_store;
                        let rest = blobs.put(case.compartment(), &prompt[cut..]).unwrap();
                        parts = vec![EvidenceRef::Blob(instructions), EvidenceRef::Blob(rest)];
                        (vec![1, 2], prompt.clone())
                    }
                    _ => {
                        let mut forged = case.policy.instruction_text.clone();
                        forged[0] ^= 1;
                        let blobs = case.rig.ports.ports().blob_store;
                        let stored = blobs.put(case.compartment(), &forged).unwrap();
                        parts[0] = EvidenceRef::Blob(stored);
                        let rest = &prompt[forged.len()..];
                        (vec![1, 3], [forged.as_slice(), rest].concat())
                    }
                };
                let request = run_entry_id(case.run, TraceLabel::Request, 0);
                let replace = replace_request(&case, request, parts, breakpoints, &bytes);
                let store = handle.worker.store.clone();
                before_commit(&handle.worker.store, REQUEST_COMMIT, move || {
                    store.inner().before_get(Key::TraceEntry(request), replace);
                });
                let answer = handle.call(&case, &lease, &get_append);
                assert_eq!(answer, Err(KernelError::Contended), "{leg}");
                assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
                let (rebuilt, offsets) = case.rebuilt(0);
                assert_eq!(rebuilt, bytes, "{leg}: the replacement stands and rebuilds");
                let cut = case.policy.instruction_text.len() as u64;
                let quoted = (prompt.len(), [cut, prompt.len() as u64]);
                let same = (rebuilt.len(), &offsets[..]) == (quoted.0, &quoted.1[..]);
                let keeps = leg == "other bytes" || leg == same_bytes;
                let rule = "whether the replacement keeps the quoted length and cuts";
                assert_eq!(same, keeps, "{leg}: {rule}");
                let rule = "whether the replacement rebuilds to the quoted bytes";
                let quoted = leg == "a shifted cut" || leg == same_bytes;
                assert_eq!(rebuilt == prompt, quoted, "{leg}: {rule}");
            }

            // The request row put again with one field changed and the turn's own manifest kept.
            for leg in ["another task", "another run", "another compartment"] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let rig = &case.rig;
                let task = TaskId::mint(rig.at(), rig.draw()).unwrap();
                let run = RunId::mint(rig.at(), rig.draw()).unwrap();
                let elsewhere = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
                let request = run_entry_id(case.run, TraceLabel::Request, 0);
                let replace = rewrite_request(&case, request, move |entry| match leg {
                    "another task" => entry.task = task,
                    "another run" => entry.run = run,
                    _ => entry.compartment = elsewhere,
                });
                let store = handle.worker.store.clone();
                before_commit(&handle.worker.store, REQUEST_COMMIT, move || {
                    store.inner().before_get(Key::TraceEntry(request), replace);
                });
                let answer = handle.call(&case, &lease, &get_append);
                assert_eq!(answer, Err(KernelError::Contended), "{leg}");
                assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
                let row = case.entry(TraceLabel::Request, 0).unwrap();
                let placed = (row.task, row.run, row.compartment);
                let own = (lease.task, case.run, case.compartment());
                assert_ne!(placed, own, "{leg}: the replacement stands");
                if leg != "another compartment" {
                    let prompt = next_prompt(&case.policy.instruction_text, &get_append);
                    let cuts = vec![
                        case.policy.instruction_text.len() as u64,
                        prompt.len() as u64,
                    ];
                    let rule = "the replaced row rebuilds to the quoted request";
                    assert_eq!(case.rebuilt(0), (prompt, cuts), "{leg}: {rule}");
                }
            }

            // A blob port that answers two puts with the hashes of other bytes: the instruction text's put stores
            // the text short of its last byte, and the append's put stores that byte and then the append. The
            // request rebuilds to the quoted bytes, with its first cut one byte early.
            let case = Case::new(policy.clone(), ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let text = &case.policy.instruction_text;
            assert_eq!(&case.first_prefix(), text, "the checkpoint is empty");
            let (head, last) = text.split_at(text.len() - 1);
            handle.blobs.answer_put_of(text, head);
            handle
                .blobs
                .answer_put_of(&get_append, &[last, &get_append].concat());
            let answer = handle.call(&case, &lease, &get_append);
            assert_eq!(answer, Err(KernelError::Contended), "a cut one byte early");
            assert!(case.stand_in().calls().is_empty(), "a cut one byte early");
            let spend = case.spend();
            assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING));
            let prompt = next_prompt(text, &get_append);
            let cuts = vec![text.len() as u64 - 1, prompt.len() as u64];
            let rule = "the request rebuilds to the quoted bytes, cut one byte early";
            assert_eq!(case.rebuilt(0), (prompt, cuts), "{rule}");
        }

        #[test]
        fn over_cap_model_call_sends_nothing() {
            let mut draws = stream("over_cap_model_call_sends_nothing");
            let policy = policy(&mut draws);
            let (first_append, second_append) =
                (text(&mut draws, "first:"), text(&mut draws, "second:"));
            let short = draws.between(1, 1_000);

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let lens = [&first_append, &second_append]
                .map(|append| case.first_prefix().len() + append.len());
            let cap = lens
                .map(|len| case.quote(len).billionths())
                .iter()
                .min()
                .unwrap()
                - short;
            let version = set_cap(rig, &case.observer, case.scope, cap);
            let (before, puts) = (snapshot(rig.observer()), handle.blobs.puts().len());
            let answer = handle.call(&case, &lease, &first_append);
            assert_eq!(answer, Err(KernelError::Denied(DenialKind::Budget)));
            let note = budget_note(rig, case.scope, version);
            let mut after = snapshot(rig.observer());
            let at = after.iter().position(|row| row.record().key() == note);
            let row = after.remove(at.expect("the refusal's alert note stands at its derived id"));
            assert!(matches!(row.record(), Record::Note(_)) && row.version() == 1);
            assert_eq!(
                after, before,
                "every other record stands at its store version"
            );
            let wrote = handle.blobs.puts()[puts..].to_vec();
            assert_eq!(
                wrote,
                [b"tod alert v1: budget".to_vec()],
                "the alert's text is the one blob put"
            );
            assert!(
                case.stand_in().calls().is_empty(),
                "a refused reservation sends nothing"
            );

            let caller = handle.records();
            let destination = &rig.destination;
            let denied = KernelError::Denied(DenialKind::Budget);
            let puts = handle.blobs.puts().len();
            assert_refused(rig.observer(), caller, destination, denied, || {
                handle.call(&case, &lease, &second_append)
            });
            assert_eq!(
                handle.blobs.puts().len(),
                puts,
                "the repeat denial puts no blob"
            );
            assert!(
                case.stand_in().calls().is_empty(),
                "the second refusal sends nothing"
            );
            assert_eq!(case.entry(TraceLabel::Input, 0), None);
        }

        #[test]
        fn canary_stands_in_no_stored_byte() {
            let mut draws = stream("canary_stands_in_no_stored_byte");
            let policy = policy(&mut draws);
            let canary = format!("canary {:016x}{:016x}", draws.draw(), draws.draw());
            let turns = draws.between(2, 4) as usize;
            let fault_at = draws.index(turns);
            let fault = ModelFault::ALL[draws.index(ModelFault::ALL.len())];
            let appends: Vec<Vec<u8>> = (0..turns)
                .map(|n| text(&mut draws, &format!("turn {n}:")))
                .collect();

            let needles = [
                canary.as_bytes().to_vec(),
                hex(canary.as_bytes()).into_bytes(),
                hex(canary.as_bytes()).to_uppercase().into_bytes(),
            ];
            let found = |hay: &[u8]| {
                needles
                    .iter()
                    .any(|needle| hay.windows(needle.len()).any(|w| w == needle))
            };
            for needle in &needles {
                assert!(
                    found(&[b"before ", &needle[..], b" after"].concat()),
                    "the scanner finds a planted needle"
                );
            }

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let secrets = InMemorySecrets::default();
            secrets.set(
                case.scope,
                "model-key",
                Secret::new(canary.as_bytes().to_vec()),
            );
            let set = secrets.get(case.scope, "model-key").unwrap();
            assert_eq!(
                set,
                Some(Secret::new(canary.as_bytes().to_vec())),
                "the canary is set"
            );
            let handle = case.handle();
            handle.replies.record_applied();
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            for (at, append) in appends.iter().enumerate() {
                if at == fault_at {
                    let detail = format!("the provider said {canary}");
                    case.stand_in().fail_next(ModelError::new(fault, &detail));
                }
                let outcome = handle.call(&case, &lease, append).unwrap();
                assert_eq!(
                    matches!(outcome, ModelOutcome::Faulted { .. }),
                    at == fault_at
                );
            }
            assert_eq!(
                case.stand_in().calls().len(),
                turns,
                "the faulted turn was sent"
            );
            let entry = case
                .entry(TraceLabel::Fault, fault_at as u64)
                .expect("the fault entry stands");
            assert_eq!(
                case.payload(&entry),
                fault.as_str().as_bytes(),
                "the placed fault fired"
            );

            for bytes in handle.blobs.puts() {
                assert!(!found(&bytes), "a put blob holds the canary");
            }
            let check = |record: &Record| {
                assert!(
                    !found(&encode(record).unwrap()),
                    "a stored body holds the canary"
                );
                assert!(
                    !found(format!("{record:?}").as_bytes()),
                    "a record's text holds the canary"
                );
            };
            let applied = handle.replies.take_applied();
            assert_eq!(applied.len(), handle.records().commits() as usize);
            for transaction in applied {
                for put in transaction.puts() {
                    check(put.record());
                }
            }
            for row in snapshot(rig.observer()) {
                check(row.record());
            }
            for position in 0..turns as u64 {
                assert!(
                    !found(&case.rebuilt(position).0),
                    "a rebuilt request holds the canary"
                );
            }
            for sent in case.stand_in().calls() {
                assert!(!found(&sent.prompt) && !found(format!("{sent:?}").as_bytes()));
            }
        }

        #[test]
        fn a_continuation_keeps_the_last_recorded_request_as_its_prefix() {
            let mut draws = stream("a_continuation_keeps_the_last_recorded_request_as_its_prefix");
            let policy = policy(&mut draws);
            let appends: Vec<Vec<u8>> = (0..4)
                .map(|n| text(&mut draws, &format!("turn {n}:")))
                .collect();
            let first_text = policy.instruction_text.clone();
            let mut swapped = first_text.clone();
            swapped[draws.index(first_text.len())] ^= 1;
            let longer = [&first_text[..], b"!"].concat();
            let shorter = first_text[..first_text.len() - 1].to_vec();
            let renamed = InstructionVersion::new("rules-changed").unwrap();
            let last_turn = text(&mut draws, "turn 4:");
            let mut other = appends[1].clone();
            other[draws.index(appends[1].len())] ^= 1;

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &rig.destination;
            kernel.begin_run(&lease, case.run, &[]).unwrap();
            let answered = |append: &[u8]| {
                let outcome = handle.call(&case, &lease, append);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "a turn under the first text is answered: {outcome:?}"
                );
            };
            answered(&appends[0]);
            let (first, _) = case.rebuilt(0);

            let refused = |append: &[u8], stands: &str| {
                for text in [&swapped, &longer, &shorter] {
                    for version in [&case.policy.instructions, &renamed] {
                        let mut changed = case.policy.clone();
                        changed.instruction_text.clone_from(text);
                        changed.instructions = version.clone();
                        let seen = || {
                            (
                                handle.draws.drawn(),
                                handle.blobs.puts().len(),
                                handle.quotes.seen().len(),
                                handle.quotes.invoked(),
                                case.stand_in().calls().len(),
                            )
                        };
                        let before = seen();
                        let read = handle.blobs.gets();
                        let contended = KernelError::Contended;
                        assert_refused(rig.observer(), caller, destination, contended, || {
                            kernel.model_call(&lease, case.run, &changed, append, NO_LIMIT)
                        });
                        let rule = "mints no id, puts no blob, asks no quote and sends nothing";
                        assert_eq!(seen(), before, "{stands}: another text {rule}");
                        let rule = "reads the last recorded request's manifest and no part";
                        assert_eq!(
                            handle.blobs.gets(),
                            read + 1,
                            "{stands}: another text {rule}"
                        );
                    }
                }
            };
            refused(&appends[1], "behind the first request");
            assert_eq!(case.entry(TraceLabel::Input, 1), None);

            answered(&appends[1]);
            let (second, cuts) = case.rebuilt(1);
            assert!(
                second.starts_with(&first),
                "the turn behind the refusals keeps the first request whole"
            );
            assert_eq!(cuts[0], first_text.len() as u64);
            case.stores(1, &[]);
            assert_eq!(
                case.stand_in().calls().len(),
                2,
                "each answered turn sent once"
            );

            let request = case.entry(TraceLabel::Request, 1).unwrap();
            let PayloadRef::Stored(manifest) = request.payload_ref else {
                panic!("a stored manifest")
            };
            let lost = handle.blobs.refused().len();
            handle.blobs.lose_next_get();
            let missing = KernelError::Trace(TraceError::MissingManifest);
            assert_refused(rig.observer(), caller, destination, missing, || {
                handle.call(&case, &lease, &appends[2])
            });
            let fault = PortError::new(PortErrorKind::Unavailable, "a placed fault");
            handle.blobs.fail_next_get(fault);
            let unavailable = kind_alone(PortErrorKind::Unavailable);
            assert_refused(rig.observer(), caller, destination, unavailable, || {
                handle.call(&case, &lease, &appends[2])
            });
            assert_eq!(
                handle.blobs.refused()[lost..],
                [manifest; 2],
                "a continuation reads the last recorded request's manifest ahead of every part"
            );
            assert_eq!(case.stand_in().calls().len(), 2);

            // A turn whose request commit loses to a peer's write leaves its input and no request, so the
            // run's last recorded request stands one position further back.
            let (scope, version) = p5::scope_of(rig, case.scope);
            case.observer
                .cap(case.scope, version + 1, scope.budget.cap());
            let peer = peer_put(rig, Record::Scope(scope));
            before_commit(&handle.worker.store, REQUEST_COMMIT, peer);
            let settled = case.spend().settled;
            let lost = handle.call(&case, &lease, &appends[2]);
            assert_eq!(lost, Err(KernelError::Contended), "the request commit lost");
            let spend = case.spend();
            assert_eq!(
                (spend.holds.len(), spend.settled),
                (0, settled),
                "the turn that lost its request commit settles at nothing"
            );
            assert!(
                case.entry(TraceLabel::Input, 2).is_some(),
                "its input stays"
            );
            assert_eq!(case.entry(TraceLabel::Request, 2), None);
            refused(&appends[3], "behind a position with no request");
            assert_eq!(case.entry(TraceLabel::Input, 3), None);

            answered(&appends[3]);
            let (fourth, _) = case.rebuilt(3);
            assert!(
                fourth.starts_with(&second),
                "the turn behind the lost request keeps the second request whole"
            );
            case.stores(3, &[2]);
            assert_eq!(
                case.stand_in().calls().len(),
                3,
                "each answered turn sent once"
            );

            // The request at position 3 references the input at position 1.
            let mut row = case.entry(TraceLabel::Input, 1).unwrap();
            let original = row.clone();
            let blobs = rig.ports.ports().blob_store;
            row.payload_ref = PayloadRef::Stored(blobs.put(case.compartment(), &other).unwrap());
            rig.put(Record::TraceEntry(row));
            let seen = || {
                (
                    handle.draws.drawn(),
                    handle.blobs.puts().len(),
                    handle.quotes.seen().len(),
                    handle.quotes.invoked(),
                    case.stand_in().calls().len(),
                )
            };
            let before = seen();
            let contended = KernelError::Contended;
            assert_refused(rig.observer(), caller, destination, contended, || {
                handle.call(&case, &lease, &last_turn)
            });
            let rule = "mints no id, puts no blob, asks no quote and sends nothing";
            assert_eq!(
                seen(),
                before,
                "behind an input put again with other bytes of its length the turn {rule}"
            );
            assert_eq!(case.entry(TraceLabel::Input, 4), None);
            rig.put(Record::TraceEntry(original));
            answered(&last_turn);
            let (fifth, _) = case.rebuilt(4);
            assert!(
                fifth.starts_with(&fourth),
                "with the input's bytes back the turn keeps the fourth request whole"
            );
            assert_eq!(
                case.stand_in().calls().len(),
                4,
                "each answered turn sent once"
            );

            let legs = [
                "another compartment",
                "a pointer payload",
                "more parts than the history",
            ];
            for leg in legs {
                let case = Case::new(case.policy.clone(), ROOMY);
                let rig = &case.rig;
                let handle = case.handle();
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                handle.call(&case, &lease, &appends[0]).unwrap();
                let request = run_entry_id(case.run, TraceLabel::Request, 0);
                let elsewhere = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
                if leg == "more parts than the history" {
                    let (sent, mut parts) = (case.rebuilt(0).0, case.parts(0, &[]));
                    parts.extend([EvidenceRef::Trace(request); 2]);
                    replace_request(&case, request, parts, vec![1, 3], &sent)();
                }
                rewrite_request(&case, request, move |entry| {
                    if leg == "another compartment" {
                        entry.compartment = elsewhere;
                    } else if leg == "a pointer payload" {
                        let PayloadRef::Stored(hash) = entry.payload_ref else {
                            panic!("a stored manifest")
                        };
                        let locator = Locator::new("mail:42").unwrap();
                        entry.payload_ref = PayloadRef::Fetchable { locator, hash };
                    }
                })();
                let seen = || {
                    (
                        handle.draws.drawn(),
                        handle.blobs.puts().len(),
                        handle.quotes.seen().len(),
                        handle.quotes.invoked(),
                        case.stand_in().calls().len(),
                    )
                };
                let before = seen();
                let (caller, destination) = (handle.records(), &rig.destination);
                let contended = KernelError::Contended;
                assert_refused(rig.observer(), caller, destination, contended, || {
                    handle.call(&case, &lease, &appends[1])
                });
                let rule = "mints no id, puts no blob, asks no quote and sends nothing";
                assert_eq!(seen(), before, "a request row with {leg}: the turn {rule}");
                assert_eq!(case.entry(TraceLabel::Input, 1), None, "{leg}");
            }
        }

        #[test]
        fn a_position_holds_an_output_or_a_fault() {
            let mut draws = stream("a_position_holds_an_output_or_a_fault");
            let policy = policy(&mut draws);
            let appends = [0, 1, 2].map(|n| text(&mut draws, &format!("turn {n}:")));
            let fault = ModelFault::ALL[draws.index(ModelFault::ALL.len())];
            // `sent` counts the turns sent before the plant. A turn on each handle behind the planted row
            // returns `Contended`.
            let refused_on_both = |case: &Case,
                                   turns: [&Handle; 2],
                                   lease: &Lease,
                                   label: TraceLabel,
                                   sent: usize| {
                for turn in turns {
                    let seen = || {
                        (
                            turn.draws.drawn(),
                            turn.blobs.puts().len(),
                            turn.quotes.seen().len(),
                            turn.quotes.invoked(),
                            case.stand_in().calls().len(),
                        )
                    };
                    let before = seen();
                    let (caller, destination) = (turn.records(), &case.rig.destination);
                    let contended = KernelError::Contended;
                    assert_refused(case.rig.observer(), caller, destination, contended, || {
                        turn.call(case, lease, &appends[2])
                    });
                    let rule = "mints no id, puts no blob, asks no quote and sends nothing";
                    assert_eq!(
                        seen(),
                        before,
                        "a planted {label:?}: the refused turn {rule}"
                    );
                }
                assert_eq!(case.entry(TraceLabel::Input, sent as u64), None);
                let rule = "each turn ahead of the plant sent once";
                assert_eq!(case.stand_in().calls().len(), sent, "{rule}");
            };
            // Each leg makes one turn, faulted where the leg's label is `Output` and answered where it is
            // `Fault`, so a planted row of that label completes the pair at position 0. When `behind == 1`,
            // the model answers the second turn while position 0 holds exactly one of `Output` and `Fault`.
            let legs = [
                (TraceLabel::Output, 0),
                (TraceLabel::Output, 1),
                (TraceLabel::Fault, 0),
                (TraceLabel::Fault, 1),
                (TraceLabel::LateOutput, 0),
                (TraceLabel::LateOutput, 1),
            ];
            for (label, behind) in legs {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let (handle, second) = (case.handle(), case.handle());
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let faulted = label == TraceLabel::Output;
                if faulted {
                    case.stand_in()
                        .fail_next(ModelError::new(fault, "a placed fault"));
                }
                let outcome = handle.call(&case, &lease, &appends[0]).unwrap();
                assert_eq!(
                    matches!(outcome, ModelOutcome::Faulted { .. }),
                    faulted,
                    "{outcome:?}"
                );
                let stands = |label| case.entry(label, 0).is_some();
                assert_eq!(
                    (stands(TraceLabel::Fault), stands(TraceLabel::Output)),
                    (faulted, !faulted),
                    "the turn left one of the two rows"
                );
                if behind == 1 {
                    let outcome = second.call(&case, &lease, &appends[1]);
                    assert!(
                        matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                        "with no {label:?} planted the next turn is answered: {outcome:?}"
                    );
                    case.stores(1, if faulted { &[0] } else { &[] });
                }
                let sent = 1 + behind;
                assert_eq!(case.stand_in().calls().len(), sent);
                plant(&case, label, 0)();
                let beside = if label == TraceLabel::LateOutput {
                    TraceLabel::LateOutput
                } else {
                    TraceLabel::Fault
                };
                assert!(
                    stands(beside) && stands(TraceLabel::Output),
                    "position 0 holds an output and a {beside:?}"
                );
                refused_on_both(&case, [&handle, &second], &lease, label, sent);
            }

            // The second handle commits the input of position 1 ahead of the first handle's output commit, so
            // the first handle's answer stands at the late-output id of position 0 and the output id stays free.
            for behind in [0, 1] {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, second) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (racer, raced_lease, run) =
                    (second.worker.kernel.clone(), lease.clone(), case.run);
                let (raced_policy, successor) = (case.policy.clone(), appends[1].clone());
                before_commit(&handle.worker.store, 4, move || {
                    let outcome =
                        racer.model_call(&raced_lease, run, &raced_policy, &successor, NO_LIMIT);
                    assert!(outcome.is_ok(), "the next turn is served: {outcome:?}");
                });
                let outcome = handle.call(&case, &lease, &appends[0]);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "the late write returns the answer: {outcome:?}"
                );
                let terminals = [
                    TraceLabel::Output,
                    TraceLabel::Fault,
                    TraceLabel::LateOutput,
                ];
                let stands = || terminals.map(|label| case.entry(label, 0).is_some());
                assert_eq!(
                    stands(),
                    [false, false, true],
                    "position 0 holds its late output alone"
                );
                if behind == 1 {
                    let outcome = second.call(&case, &lease, &appends[2]);
                    assert!(
                        matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                        "behind a lone late output the next turn is answered: {outcome:?}"
                    );
                    case.stores(2, &[0]);
                }
                let sent = 2 + behind;
                assert_eq!(case.stand_in().calls().len(), sent);
                plant(&case, TraceLabel::Output, 0)();
                assert_eq!(
                    stands(),
                    [true, false, true],
                    "position 0 holds an output and a late output"
                );
                let holds = case.spend();
                refused_on_both(&case, [&handle, &second], &lease, TraceLabel::Output, sent);
                assert_eq!(case.spend(), holds, "the refused turns hold nothing");
            }
        }

        #[test]
        fn a_turn_writes_one_terminal_entry_at_most() {
            let mut draws = stream("a_turn_writes_one_terminal_entry_at_most");
            let mut policy = policy(&mut draws);
            policy.max_output = u32::try_from(draws.between(33, 48)).unwrap();
            let (append, successor) = (text(&mut draws, "turn:"), text(&mut draws, "successor:"));
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            let put_kind = kinds[draws.index(3)];
            let refused = kind_alone(PortErrorKind::Refused);
            let terminals = [
                TraceLabel::Output,
                TraceLabel::Fault,
                TraceLabel::LateOutput,
            ];

            let legs = [
                (false, None),
                (false, Some(TraceLabel::Fault)),
                (false, Some(TraceLabel::LateOutput)),
                (true, None),
                (true, Some(TraceLabel::Output)),
                (true, Some(TraceLabel::LateOutput)),
            ];
            for (faulted, planted) in legs {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                if faulted {
                    let fault = ModelError::new(ModelFault::Server, "a placed fault");
                    case.stand_in().fail_next(fault);
                }
                if let Some(label) = planted {
                    case.stand_in()
                        .on_call(Box::new(plant_then(&case, label, 0)));
                }
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.call(&case, &lease, &append);
                let leg = format!("faulted {faulted}, planted {planted:?}");
                let calls = case.stand_in().calls();
                assert_eq!(calls.len(), 1, "{leg}: the turn sent once");
                assert_eq!(handle.quotes.invoked(), 1, "{leg}");
                let hold = case.quote(calls[0].prompt.len());
                let charge = if faulted {
                    hold
                } else {
                    handle.quotes.last_answer().cost
                };
                assert!(NOTHING < charge, "{leg}: the outcome charges above nothing");
                assert_eq!(
                    charge < hold,
                    !faulted,
                    "{leg}: an answer costs below its hold"
                );
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled),
                    (0, charge),
                    "{leg}: the hold is settled by the outcome"
                );
                let own = if faulted {
                    TraceLabel::Fault
                } else {
                    TraceLabel::Output
                };
                let stands = terminals.map(|label| case.entry(label, 0));
                let attempts = handle.worker.hooked().commit_attempts()[tried..].to_vec();
                let Some(label) = planted else {
                    let ok = matches!(
                        (&answer, faulted),
                        (Ok(ModelOutcome::Answered { .. }), false)
                            | (Ok(ModelOutcome::Faulted { .. }), true)
                    );
                    assert!(
                        ok,
                        "{leg}: with no row planted the turn returns its outcome: {answer:?}"
                    );
                    let want = terminals.map(|label| label == own);
                    assert_eq!(stands.map(|row| row.is_some()), want, "{leg}");
                    let commits = if faulted { 4 } else { 5 };
                    assert_eq!(attempts, vec![Ok(()); commits], "{leg}");
                    continue;
                };
                assert_eq!(answer, Err(refused.clone()), "{leg}");
                let row = planted_row(&case, label, 0);
                let want = terminals.map(|terminal| (terminal == label).then(|| row.clone()));
                assert_eq!(
                    stands, want,
                    "{leg}: the planted row stands alone, as planted"
                );
                let conflict = Err(CommitError::Conflict(Key::TraceEntry(row.id)));
                let want = [Ok(()), Ok(()), Ok(()), conflict, Ok(())];
                let rule = "the terminal write met the planted id, and the settle followed";
                assert_eq!(attempts, want, "{leg}: {rule}");
            }

            let behind_the_next_input = |planted: Option<TraceLabel>| {
                let case = Case::new(policy.clone(), ROOMY);
                let (first, second) = (case.handle(), case.handle());
                let lease = first.worker.lease(&case.rig, case.scope);
                first.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (racer, raced_lease, run) =
                    (second.worker.kernel.clone(), lease.clone(), case.run);
                let (raced_policy, raced_append) = (case.policy.clone(), successor.clone());
                let (store, blobs) = (first.worker.store.clone(), first.blobs.clone());
                let plant = planted.map(|label| plant_then(&case, label, 0));
                before_commit(&first.worker.store, 4, move || {
                    let outcome =
                        racer.model_call(&raced_lease, run, &raced_policy, &raced_append, NO_LIMIT);
                    assert!(outcome.is_ok(), "the next turn is served: {outcome:?}");
                    match plant {
                        Some(plant) => store.inner().before_commit(plant),
                        None => {
                            let output = blobs.puts().pop().expect("the output's put");
                            blobs.fail_put_of(&output, PortError::new(put_kind, "a placed fault"));
                        }
                    }
                });
                let tried = first.worker.hooked().commit_attempts().len();
                let answer = first.call(&case, &lease, &append);
                let leg = format!("behind the next input, planted {planted:?}");
                let want = planted.map_or(kind_alone(put_kind), |_| refused.clone());
                assert_eq!(answer, Err(want), "{leg}");
                assert_eq!(
                    case.stand_in().calls().len(),
                    2,
                    "{leg}: each turn sent once"
                );
                assert_eq!(first.quotes.invoked(), 1, "{leg}");
                let costs = [&first, &second].map(|handle| handle.quotes.last_answer().cost);
                let settled = Cost::from_billionths(costs[0].billionths() + costs[1].billionths());
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled),
                    (0, settled),
                    "{leg}: each turn settled its answer's cost"
                );
                let next = Key::TraceEntry(run_entry_id(run, TraceLabel::Input, 1));
                let mut want = vec![Ok(()), Ok(()), Ok(()), Err(CommitError::Conflict(next))];
                let stands = terminals.map(|label| case.entry(label, 0));
                if let Some(label) = planted {
                    let row = planted_row(&case, label, 0);
                    let rows = terminals.map(|terminal| (terminal == label).then(|| row.clone()));
                    assert_eq!(
                        stands, rows,
                        "{leg}: the planted row stands alone, as planted"
                    );
                    want.push(Err(CommitError::Conflict(Key::TraceEntry(row.id))));
                } else {
                    assert_eq!(
                        stands,
                        [None, None, None],
                        "{leg}: no terminal entry stands"
                    );
                    let output = first.quotes.last_answer().output;
                    assert_eq!(first.blobs.refused(), [ContentHash::of(&output)], "{leg}");
                }
                want.push(Ok(()));
                let attempts = first.worker.hooked().commit_attempts()[tried..].to_vec();
                let rule = "the output met the next input, the late write was refused, and the settle followed";
                assert_eq!(attempts, want, "{leg}: {rule}");
            };
            for planted in terminals.map(Some).into_iter().chain([None]) {
                behind_the_next_input(planted);
            }
        }

        const KERNEL_ATTEMPTS: usize = 8;

        #[test]
        fn a_renewal_inside_a_turn_is_planned_again() {
            let mut draws = stream("a_renewal_inside_a_turn_is_planned_again");
            let mut policy = policy(&mut draws);
            policy.max_output = u32::try_from(draws.between(33, 48)).unwrap();
            let appends = [0, 1].map(|n| text(&mut draws, &format!("turn {n}:")));
            struct Fixture {
                case: Case,
                handle: Handle,
                peer: Handle,
                lease: Lease,
            }
            let begun = || {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                Fixture {
                    case,
                    handle,
                    peer,
                    lease,
                }
            };
            let conflict = |lease: &Lease| Err(CommitError::Conflict(Key::Task(lease.task)));

            for point in ["the snapshot", "the input commit", "the request commit"] {
                let Fixture {
                    case,
                    handle,
                    peer,
                    lease,
                } = begun();
                let rig = &case.rig;
                let (renew, granted) = renewal(&peer, &lease);
                let key = Key::Task(lease.task);
                let store = &handle.worker.store;
                match point {
                    "the snapshot" => after_each_get(store, key.clone(), 1, renew),
                    "the input commit" => before_commit(store, INPUT_COMMIT, move || renew()),
                    _ => before_commit(store, REQUEST_COMMIT, move || renew()),
                }
                let hooked = handle.worker.hooked();
                let (reads, tried) = (hooked.reads(&key), hooked.commit_attempts().len());
                let (puts, minted) = (handle.blobs.puts().len(), handle.draws.drawn());
                let (_, version) = rig.task(lease.task);
                let outcome = handle.call(&case, &lease, &appends[0]);
                let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                    panic!("a turn renewed at {point} is answered: {outcome:?}")
                };
                assert_eq!(granted.load(Ordering::SeqCst), 1, "{point}: one renewal");
                let (task, now) = rig.task(lease.task);
                assert_eq!(
                    (task.fencing_token, now),
                    (lease.token, version + 1),
                    "{point}: the renewal alone moved the task row"
                );
                assert_eq!(case.stand_in().calls().len(), 1, "{point}: one send");
                assert_eq!(handle.quotes.invoked(), 1, "{point}");
                assert_eq!(handle.quotes.seen().len(), 1, "{point}: one quote");
                assert_eq!(
                    handle.draws.drawn(),
                    minted + 1,
                    "{point}: one id, the hold's"
                );
                let wrote = handle.blobs.puts()[puts..].to_vec();
                assert_eq!(
                    wrote[..2],
                    [case.policy.instruction_text.clone(), appends[0].clone()],
                    "{point}: the instruction text and the append are put once"
                );
                assert_eq!(wrote.len(), 4, "{point}: then the manifest and the output");
                assert_eq!(wrote[3], output, "{point}");
                let mut want = vec![Ok(()); 5];
                match point {
                    "the snapshot" => {}
                    "the input commit" => want.insert(1, conflict(&lease)),
                    _ => want.insert(2, conflict(&lease)),
                }
                let rule = "the commit that met the renewed row is made again, once";
                assert_eq!(hooked.commit_attempts()[tried..], want, "{point}: {rule}");
                assert_eq!(
                    hooked.reads(&key),
                    reads + 6,
                    "{point}: two snapshots and the reservation read the task twice each"
                );
                let input = case.entry(TraceLabel::Input, 0).expect("the turn's input");
                assert_eq!(case.payload(&input), appends[0], "{point}");
                case.stores(0, &[]);
                let stored = case
                    .entry(TraceLabel::Output, 0)
                    .expect("the turn's output");
                assert_eq!(case.payload(&stored), output, "{point}");
                assert_eq!(charge, handle.quotes.last_answer().cost, "{point}");
                let (spend, moved) = spend_of(rig, case.scope).unwrap();
                assert_eq!(
                    (spend.holds.len(), spend.settled, moved),
                    (0, charge, 2),
                    "{point}: one reservation, settled once by the answer's cost"
                );
                let prefix = [case.first_prefix(), appends[0].clone(), output].concat();
                let outcome = handle.call(&case, &lease, &appends[1]);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "{point}: the next turn is answered: {outcome:?}"
                );
                let (bytes, _) = case.rebuilt(1);
                let rule = "the next request holds the renewed turn's append once";
                assert_eq!(bytes, next_prompt(&prefix, &appends[1]), "{point}: {rule}");
            }

            // When `read_fails` is true, the fault must remain armed: another task read after the final
            // renewal would consume it.
            let bounds = [
                (KERNEL_ATTEMPTS - 1, false),
                (KERNEL_ATTEMPTS, false),
                (KERNEL_ATTEMPTS, true),
            ];
            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                for (renewals, read_fails) in bounds {
                    let Fixture {
                        case,
                        handle,
                        peer,
                        lease,
                    } = begun();
                    let (mut renew, granted) = renewal(&peer, &lease);
                    if read_fails {
                        let key = Key::Task(lease.task);
                        renew = then_fail_read(renew, &granted, renewals, &handle, key);
                    }
                    let chain = handle.worker.store.clone();
                    before_commit(&handle.worker.store, commit, move || {
                        renew();
                        before_each_commit(&chain, renewals - 1, renew);
                    });
                    let hooked = handle.worker.hooked();
                    let tried = hooked.commit_attempts().len();
                    let answer = handle.call(&case, &lease, &appends[0]);
                    let leg = format!(
                        "{renewals} renewals, one before each try of commit {commit}, a failing read {read_fails}"
                    );
                    assert_eq!(granted.load(Ordering::SeqCst), renewals, "{leg}");
                    let mut want = vec![Ok(()); commit - 1];
                    want.extend(vec![conflict(&lease); renewals]);
                    let sent = renewals < KERNEL_ATTEMPTS;
                    let rest = if sent { 6 - commit } else { 1 };
                    want.extend(vec![Ok(()); rest]);
                    assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}");
                    let stands = [TraceLabel::Input, TraceLabel::Request, TraceLabel::Output]
                        .map(|label| case.entry(label, 0).is_some());
                    let spend = case.spend();
                    if sent {
                        assert!(
                            matches!(answer, Ok(ModelOutcome::Answered { .. })),
                            "{leg}: the turn is answered: {answer:?}"
                        );
                        let cost = handle.quotes.last_answer().cost;
                        assert_eq!((spend.holds.len(), spend.settled), (0, cost), "{leg}");
                        assert_eq!(stands, [true; 3], "{leg}");
                    } else {
                        assert_eq!(answer, Err(KernelError::Contended), "{leg}");
                        assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
                        assert_eq!(stands, [commit == REQUEST_COMMIT, false, false], "{leg}");
                    }
                    assert_eq!(case.stand_in().calls().len(), usize::from(sent), "{leg}");
                    assert_eq!(handle.quotes.invoked(), usize::from(sent), "{leg}");
                    let rule = "the turn reads the task no more behind its last conflict";
                    assert_eq!(handle.replies.get_armed(), read_fails, "{leg}: {rule}");
                }
            }

            let bounds = bounds.map(|(renewals, read_fails)| (2 * renewals, read_fails));
            for verb in ["model_call", "begin_run"] {
                for (renewals, read_fails) in bounds {
                    let Fixture {
                        case,
                        handle,
                        peer,
                        lease,
                    } = begun();
                    let (mut renew, granted) = renewal(&peer, &lease);
                    let key = Key::Task(lease.task);
                    if read_fails {
                        renew = then_fail_read(renew, &granted, renewals, &handle, key.clone());
                    }
                    after_each_get(&handle.worker.store, key, renewals, renew);
                    let seen = || {
                        (
                            handle.draws.drawn(),
                            handle.blobs.puts().len(),
                            handle.quotes.seen().len(),
                            handle.quotes.invoked(),
                            handle.worker.hooked().commit_attempts().len(),
                            spend_of(&case.rig, case.scope),
                        )
                    };
                    let before = seen();
                    let id = run_entry_id(case.run, TraceLabel::Checkpoint, 0);
                    let passes = renewals < 2 * KERNEL_ATTEMPTS;
                    let leg = format!(
                        "{verb}, a renewal behind each of {renewals} task reads, a failing read {read_fails}"
                    );
                    if verb == "begin_run" {
                        let answer = handle.kernel().begin_run(&lease, case.run, &[]);
                        let want = if passes {
                            Ok(id)
                        } else {
                            Err(KernelError::Contended)
                        };
                        assert_eq!(answer, want, "{leg}");
                    } else {
                        let answer = handle.call(&case, &lease, &appends[0]);
                        let answered = matches!(answer, Ok(ModelOutcome::Answered { .. }));
                        assert_eq!(answered, passes, "{leg}: {answer:?}");
                        if !passes {
                            assert_eq!(answer, Err(KernelError::Contended), "{leg}");
                        }
                    }
                    if !passes || verb == "begin_run" {
                        assert_eq!(
                            seen(),
                            before,
                            "{leg}: nothing is minted, put, quoted or held"
                        );
                    }
                    assert_eq!(granted.load(Ordering::SeqCst), renewals, "{leg}");
                    let rule = "the verb reads the task no more behind its last snapshot";
                    assert_eq!(handle.replies.get_armed(), read_fails, "{leg}: {rule}");
                }
            }

            let parked = [
                ("state (Waiting)", TaskState::Waiting),
                ("state (Done)", TaskState::Done),
            ];
            let moves = [
                ("compartment", INPUT_COMMIT),
                ("compartment", REQUEST_COMMIT),
                ("scope", INPUT_COMMIT),
                ("scope", REQUEST_COMMIT),
                (parked[0].0, INPUT_COMMIT),
                (parked[0].0, REQUEST_COMMIT),
                (parked[1].0, INPUT_COMMIT),
                (parked[1].0, REQUEST_COMMIT),
            ];
            for (moved, commit) in moves {
                let Fixture {
                    case,
                    handle,
                    lease,
                    ..
                } = begun();
                let rig = &case.rig;
                let other = new_scope(rig, &case.observer, ROOMY);
                let (mut held, _) = rig.task(lease.task);
                let state = parked.iter().find(|(name, _)| *name == moved);
                let want = if let Some((_, state)) = state {
                    held.state = *state;
                    KernelError::IllegalTransition
                } else {
                    if moved == "compartment" {
                        held.compartment = CompartmentId::of(other);
                    } else {
                        held.scope = other;
                    }
                    KernelError::Contended
                };
                before_commit(
                    &handle.worker.store,
                    commit,
                    peer_put(rig, Record::Task(held.clone())),
                );
                let hooked = handle.worker.hooked();
                let tried = hooked.commit_attempts().len();
                let answer = handle.call(&case, &lease, &appends[0]);
                let leg =
                    format!("the task's {moved} moved under its token before commit {commit}");
                assert_eq!(answer, Err(want), "{leg}");
                assert_eq!(rig.task(lease.task).0, held, "{leg}: the moved row stands");
                let mut want = vec![Ok(()); commit - 1];
                want.extend([conflict(&lease), Ok(())]);
                let rule = "the commit met the moved row once, and the settle followed";
                assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}: {rule}");
                let stands = [TraceLabel::Input, TraceLabel::Request]
                    .map(|label| case.entry(label, 0).is_some());
                assert_eq!(stands, [commit == REQUEST_COMMIT, false], "{leg}");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
                assert!(spend_of(rig, other).is_none(), "{leg}");
                assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                assert_eq!(handle.quotes.invoked(), 0, "{leg}");
            }

            for verb in ["model_call", "begin_run"] {
                for (moved, state) in parked {
                    let Fixture {
                        case,
                        handle,
                        lease,
                        ..
                    } = begun();
                    let rig = &case.rig;
                    let (mut held, _) = rig.task(lease.task);
                    held.state = state;
                    let handoff = Handoff::new();
                    let (hand, watch) = (handoff.clone(), rig.worker_store());
                    let put = peer_put(rig, Record::Task(held.clone()));
                    let key = Key::Task(lease.task);
                    handle.worker.store.inner().after_get(key, move || {
                        put();
                        hand.hand(&watch);
                    });
                    let seen = || {
                        (
                            handle.draws.drawn(),
                            handle.blobs.puts().len(),
                            handle.quotes.seen().len(),
                            handle.quotes.invoked(),
                        )
                    };
                    let before = seen();
                    let (caller, destination) = (handle.records(), &rig.destination);
                    let (observer, refused) = (rig.observer(), KernelError::IllegalTransition);
                    if verb == "begin_run" {
                        let call = || handle.kernel().begin_run(&lease, case.run, &[]);
                        assert_refused_after_hook(
                            observer,
                            caller,
                            destination,
                            &handoff,
                            refused,
                            call,
                        );
                    } else {
                        let call = || handle.call(&case, &lease, &appends[0]);
                        assert_refused_after_hook(
                            observer,
                            caller,
                            destination,
                            &handoff,
                            refused,
                            call,
                        );
                    }
                    let leg = format!(
                        "{verb}, the task's {moved} moved under its token behind the first task read"
                    );
                    assert_eq!(rig.task(lease.task).0, held, "{leg}: the moved row stands");
                    assert_eq!(seen(), before, "{leg}: nothing is minted, put or quoted");
                    assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                }
            }

            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                let Fixture {
                    case,
                    handle,
                    peer,
                    lease,
                } = begun();
                let rig = &case.rig;
                let (renew, granted) = renewal(&peer, &lease);
                let (mut bare, _) = p5::scope_of(rig, case.scope);
                bare.authority = tod_core::records::Authority::empty();
                let revoke = peer_put(rig, Record::Scope(bare));
                before_commit(&handle.worker.store, commit, move || {
                    renew();
                    revoke();
                });
                let hooked = handle.worker.hooked();
                let tried = hooked.commit_attempts().len();
                let answer = handle.call(&case, &lease, &appends[0]);
                let leg = format!("a renewal and a revoked read before commit {commit}");
                assert_eq!(answer, Err(KernelError::Denied(DenialKind::Read)), "{leg}");
                assert_eq!(granted.load(Ordering::SeqCst), 1, "{leg}");
                let mut want = vec![Ok(()); commit - 1];
                want.extend([conflict(&lease), Ok(())]);
                assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}");
                let stands = [TraceLabel::Input, TraceLabel::Request]
                    .map(|label| case.entry(label, 0).is_some());
                assert_eq!(stands, [commit == REQUEST_COMMIT, false], "{leg}");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
                assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                assert_eq!(handle.quotes.invoked(), 0, "{leg}");
            }

            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                let Fixture {
                    case,
                    handle,
                    peer,
                    lease,
                } = begun();
                let rig = &case.rig;
                let (renew, granted) = renewal(&peer, &lease);
                let (mut lowered, version) = p5::scope_of(rig, case.scope);
                lowered.budget = tod_core::records::Budget::capped_at(Cost::from_billionths(1));
                let lower = p5::cap_commit(rig, &case.observer, case.scope, 1);
                before_commit(&handle.worker.store, commit, move || {
                    lower();
                    renew();
                });
                let hooked = handle.worker.hooked();
                let tried = hooked.commit_attempts().len();
                let answer = handle.call(&case, &lease, &appends[0]);
                let leg = format!("a renewal and a lowered cap before commit {commit}");
                let seen = (answer, case.stand_in().calls().len(), case.spend().settled);
                let rule = "the turn is contended, sends nothing and settles nothing";
                assert_eq!(
                    seen,
                    (Err(KernelError::Contended), 0, NOTHING),
                    "{leg}: {rule}"
                );
                assert_eq!(granted.load(Ordering::SeqCst), 1, "{leg}");
                let rule = "the peer's row holds the cap of 1 and the authority it held";
                let stored = p5::scope_of(rig, case.scope);
                assert_eq!(stored, (lowered, version + 1), "{leg}: {rule}");
                let mut want = vec![Ok(()); commit - 1];
                want.extend([conflict(&lease), Ok(())]);
                assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}");
                let stands = [TraceLabel::Input, TraceLabel::Request]
                    .map(|label| case.entry(label, 0).is_some());
                assert_eq!(stands, [commit == REQUEST_COMMIT, false], "{leg}");
                assert!(case.spend().holds.is_empty(), "{leg}");
                assert_eq!(handle.quotes.invoked(), 0, "{leg}");
                let again = handle.call(&case, &lease, &appends[1]);
                let seen = (
                    again,
                    case.stand_in().calls().len(),
                    handle.quotes.invoked(),
                );
                let denied = Err(KernelError::Denied(DenialKind::Budget));
                let rule = "a fresh call under the lease is over the cap and sends nothing";
                assert_eq!(seen, (denied, 0, 0), "{leg}: {rule}");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
            }

            let rows = ["the task's scope", "its parent", "the chain's root"];
            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                for (depth, moved) in rows.into_iter().enumerate() {
                    let case = Case::new(policy.clone(), ROOMY);
                    let root = deepen(&case, case.scope, 1, rows.len());
                    let (handle, peer) = (case.handle(), case.handle());
                    let lease = handle.worker.lease(&case.rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    let rig = &case.rig;
                    let parent = p5::scope_of(rig, case.scope).0.parent;
                    let chain = [case.scope, parent.expect("a parent"), root];
                    assert_eq!(p5::scope_of(rig, chain[1]).0.parent, Some(root));
                    let (renew, granted) = renewal(&peer, &lease);
                    let (row, version) = p5::scope_of(rig, chain[depth]);
                    case.observer
                        .cap(chain[depth], version + 1, row.budget.cap());
                    let rewrite = peer_put(rig, Record::Scope(row.clone()));
                    before_commit(&handle.worker.store, commit, move || {
                        rewrite();
                        renew();
                    });
                    let hooked = handle.worker.hooked();
                    let tried = hooked.commit_attempts().len();
                    let answer = handle.call(&case, &lease, &appends[0]);
                    let leg =
                        format!("a renewal and {moved} put again as it was before commit {commit}");
                    let seen = (answer, case.stand_in().calls().len(), case.spend().settled);
                    let rule = "the turn is contended, sends nothing and settles nothing";
                    assert_eq!(
                        seen,
                        (Err(KernelError::Contended), 0, NOTHING),
                        "{leg}: {rule}"
                    );
                    assert_eq!(granted.load(Ordering::SeqCst), 1, "{leg}: one renewal");
                    let rule = "the peer's row holds what it held, one version on";
                    let stored = p5::scope_of(rig, chain[depth]);
                    assert_eq!(stored, (row, version + 1), "{leg}: {rule}");
                    let mut want = vec![Ok(()); commit - 1];
                    want.extend([conflict(&lease), Ok(())]);
                    let rule = "the commit met the renewed task row once, and the settle followed";
                    assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}: {rule}");
                    let stands = [TraceLabel::Input, TraceLabel::Request]
                        .map(|label| case.entry(label, 0).is_some());
                    assert_eq!(stands, [commit == REQUEST_COMMIT, false], "{leg}");
                    assert!(case.spend().holds.is_empty(), "{leg}");
                    assert_eq!(handle.quotes.invoked(), 0, "{leg}");
                }
            }

            for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                for renewed in [true, false] {
                    let case = Case::new(policy.clone(), ROOMY);
                    let root = deepen(&case, case.scope, 1, DEEPEST);
                    let (handle, peer) = (case.handle(), case.handle());
                    let lease = handle.worker.lease(&case.rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    let rig = &case.rig;
                    let (renew, granted) = renewal(&peer, &lease);
                    let parent = new_scope(rig, &case.observer, ROOMY);
                    let (mut readable, _) = p5::scope_of(rig, parent);
                    readable.authority = readable.authority.with_read(case.compartment());
                    rig.put(Record::Scope(readable));
                    let (mut grown, version) = p5::scope_of(rig, root);
                    grown.parent = Some(parent);
                    let deepen_by_one = peer_put(rig, Record::Scope(grown.clone()));
                    before_commit(&handle.worker.store, commit, move || {
                        deepen_by_one();
                        if renewed {
                            renew();
                        }
                    });
                    let hooked = handle.worker.hooked();
                    let tried = hooked.commit_attempts().len();
                    let answer = handle.call(&case, &lease, &appends[0]);
                    let leg = format!(
                        "the deepest chain given one readable parent before commit {commit}, a renewal {renewed}"
                    );
                    let (want, met) = if renewed {
                        (KernelError::TooLarge, Key::Task(lease.task))
                    } else {
                        (KernelError::Contended, Key::Scope(root))
                    };
                    let seen = (answer, case.stand_in().calls().len(), case.spend().settled);
                    let rule = "the turn sends nothing and settles nothing";
                    assert_eq!(seen, (Err(want), 0, NOTHING), "{leg}: {rule}");
                    assert_eq!(
                        granted.load(Ordering::SeqCst),
                        usize::from(renewed),
                        "{leg}"
                    );
                    let rule = "the root row holds its new parent, one version on";
                    assert_eq!(
                        p5::scope_of(rig, root),
                        (grown, version + 1),
                        "{leg}: {rule}"
                    );
                    let mut want = vec![Ok(()); commit - 1];
                    want.extend([Err(CommitError::Conflict(met)), Ok(())]);
                    let rule = "the commit met that key once, and the settle followed";
                    assert_eq!(hooked.commit_attempts()[tried..], want, "{leg}: {rule}");
                    let stands = [TraceLabel::Input, TraceLabel::Request]
                        .map(|label| case.entry(label, 0).is_some());
                    assert_eq!(stands, [commit == REQUEST_COMMIT, false], "{leg}");
                    assert!(case.spend().holds.is_empty(), "{leg}");
                    assert_eq!(handle.quotes.invoked(), 0, "{leg}");
                }
            }
        }

        #[test]
        fn a_lease_lost_ahead_of_the_send_is_answered_as_lost() {
            let mut draws = stream("a_lease_lost_ahead_of_the_send_is_answered_as_lost");
            let policy = policy(&mut draws);
            let append = text(&mut draws, "turn:");
            let losses = [
                ("a takeover", KernelError::LeaseLost),
                ("a cancel", KernelError::TaskCancelled),
            ];
            for (loss, want) in losses {
                for commit in [INPUT_COMMIT, REQUEST_COMMIT] {
                    let case = Case::new(policy.clone(), ROOMY);
                    let rig = &case.rig;
                    let (handle, peer) = (case.handle(), case.handle());
                    let lease = handle.worker.lease(rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    let (taker, clock, task) =
                        (peer.worker.kernel.clone(), rig.worker_store(), lease.task);
                    let took = Arc::new(Mutex::new(Vec::new()));
                    let kept = took.clone();
                    before_commit(&handle.worker.store, commit, move || {
                        let done = if loss == "a takeover" {
                            clock.advance(LEASE_TERM_MS + 1);
                            taker.claim(task).map(|taken| taken.token)
                        } else {
                            taker.cancel_task(task).map(|()| lease.token)
                        };
                        kept.lock().unwrap().push(done);
                    });
                    let tried = handle.worker.hooked().commit_attempts().len();
                    let answer = handle.call(&case, &lease, &append);
                    let leg = format!("{loss} before commit {commit}");
                    assert_eq!(answer, Err(want.clone()), "{leg}");
                    let (stored, _) = rig.task(task);
                    let token = lease.token.successor().unwrap();
                    let done = took.lock().unwrap().clone();
                    if loss == "a takeover" {
                        assert_eq!(done, [Ok(token)], "{leg}: the peer's claim was granted");
                        assert_eq!(stored.state, TaskState::Running, "{leg}");
                    } else {
                        assert_eq!(
                            done,
                            [Ok(lease.token)],
                            "{leg}: the peer's cancel committed"
                        );
                        assert_eq!(stored.state, TaskState::Cancelled, "{leg}");
                    }
                    assert_eq!(
                        stored.fencing_token, token,
                        "{leg}: the stored token moved on"
                    );
                    let fenced = Err(CommitError::Fenced(task));
                    let attempts = handle.worker.hooked().commit_attempts()[tried..].to_vec();
                    let entered = commit - INPUT_COMMIT;
                    let mut want = vec![Ok(()); 1 + entered];
                    want.extend([fenced, Ok(())]);
                    let rule = "the fence refused the turn's commit, and the settle followed";
                    assert_eq!(attempts, want, "{leg}: {rule}");
                    assert_eq!(
                        handle.quotes.invoked(),
                        0,
                        "{leg}: the port's call is not invoked"
                    );
                    assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                    assert_eq!(case.entry(TraceLabel::Request, 0), None, "{leg}");
                    assert_eq!(
                        case.entry(TraceLabel::Input, 0).is_some(),
                        commit == REQUEST_COMMIT,
                        "{leg}: the input stands where its commit came first"
                    );
                    let spend = case.spend();
                    assert_eq!(
                        (spend.holds.len(), spend.settled),
                        (0, NOTHING),
                        "{leg}: the hold is settled at nothing"
                    );
                }
            }
        }

        const DEEPEST: usize = TRANSACTION_BOUND - 8;

        #[test]
        fn a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote() {
            let mut draws =
                stream("a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote");
            let policy = policy(&mut draws);
            let appends = [0, 1, 2].map(|n| text(&mut draws, &format!("turn {n}:")));
            let fault = ModelFault::ALL[draws.index(ModelFault::ALL.len())];

            let case = Case::new(policy.clone(), ROOMY);
            let rig = &case.rig;
            let root = deepen(&case, case.scope, 1, DEEPEST);
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            handle.replies.record_applied();
            case.stand_in()
                .fail_next(ModelError::new(fault, "a placed fault"));
            let outcome = handle.call(&case, &lease, &appends[0]);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Faulted { .. })),
                "the deepest chain's first turn is sent: {outcome:?}"
            );
            let outcome = handle.call(&case, &lease, &appends[1]);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "the deepest chain's turn behind a fault is answered: {outcome:?}"
            );
            let applied = handle.replies.take_applied();
            let inputs: Vec<usize> = [0, 1]
                .map(|position| {
                    let key = Key::TraceEntry(run_entry_id(case.run, TraceLabel::Input, position));
                    let commit = applied.iter().find(|tx| tx.puts()[0].key() == key);
                    commit.expect("the input's commit").len()
                })
                .to_vec();
            assert_eq!(
                inputs,
                [TRANSACTION_BOUND - 1, TRANSACTION_BOUND],
                "behind a fault the input commit fills the transaction bound"
            );

            let root = deepen(&case, root, DEEPEST, DEEPEST + 1);
            let fresh = Case::new(policy.clone(), ROOMY);
            let fresh_root = deepen(&fresh, fresh.scope, 1, DEEPEST + 1);
            let first = fresh.handle();
            let fresh_lease = first.worker.lease(&fresh.rig, fresh.scope);
            let id = run_entry_id(fresh.run, TraceLabel::Checkpoint, 0);
            for _ in 0..2 {
                assert_eq!(
                    first.kernel().begin_run(&fresh_lease, fresh.run, &[]),
                    Ok(id),
                    "begin_run and its repeat hold no bound of a turn's commit"
                );
            }
            let faulted = Case::new(policy, ROOMY);
            let top = deepen(&faulted, faulted.scope, 1, DEEPEST);
            let third = faulted.handle();
            let faulted_lease = third.worker.lease(&faulted.rig, faulted.scope);
            third
                .kernel()
                .begin_run(&faulted_lease, faulted.run, &[])
                .unwrap();
            faulted
                .stand_in()
                .fail_next(ModelError::new(fault, "a placed fault"));
            let outcome = third.call(&faulted, &faulted_lease, &appends[0]);
            assert!(matches!(outcome, Ok(ModelOutcome::Faulted { .. })));
            let top = deepen(&faulted, top, DEEPEST, DEEPEST + 1);

            let legs = [
                (&case, &handle, &lease, "behind an answer", 2, 2),
                (&fresh, &first, &fresh_lease, "a first turn", 0, 0),
                (&faulted, &third, &faulted_lease, "behind a fault", 1, 1),
            ];
            let mut roots = [root, fresh_root, top];
            let mut reached = DEEPEST + 1;
            for depth in [DEEPEST + 1, DEEPEST + 2, TRANSACTION_BOUND + 1] {
                for ((case, handle, lease, leg, position, sent), root) in
                    legs.iter().zip(&mut roots)
                {
                    *root = deepen(case, *root, reached, depth);
                    let seen = || {
                        (
                            handle.draws.drawn(),
                            handle.blobs.puts().len(),
                            handle.quotes.seen().len(),
                            handle.quotes.invoked(),
                            case.stand_in().calls().len(),
                            spend_of(&case.rig, case.scope),
                        )
                    };
                    let before = seen();
                    let (caller, destination) = (handle.records(), &case.rig.destination);
                    let too_large = KernelError::TooLarge;
                    assert_refused(case.rig.observer(), caller, destination, too_large, || {
                        handle.call(case, lease, &appends[2])
                    });
                    let rule =
                        "mints no id, puts no blob, asks no quote, sends nothing and holds nothing";
                    assert_eq!(
                        seen(),
                        before,
                        "{leg}, a chain of {depth} scopes: the turn {rule}"
                    );
                    assert_eq!(case.entry(TraceLabel::Input, *position), None, "{leg}");
                    assert_eq!(case.stand_in().calls().len(), *sent, "{leg}");
                }
                reached = depth;
            }
        }

        /// `Manifest::to_bytes` writes a turn's request of at most this many trace parts.
        const MOST_TRACE_PARTS: u64 = 61_676;
        const ANSWERED: u64 = (MOST_TRACE_PARTS - 2) / 2;

        /// The checkpoint and the `ANSWERED` turns leave room for one trace part, the next turn's input. Each
        /// open turn takes one part more.
        fn long_run(policy: ModelPolicy, open: [u64; 2], stored: &[u8]) -> (Case, Handle, Lease) {
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            put_history(&case, lease.task, open, ANSWERED, stored);
            (case, handle, lease)
        }

        fn encoded(case: &Case, open: [u64; 2], len: u64) -> Result<usize, ManifestError> {
            let behind = open[0] + ANSWERED;
            let outputless: Vec<u64> = (0..open[0]).chain(behind..behind + open[1]).collect();
            let parts = case.parts(behind + open[1], &outputless);
            let count = parts.len() as u64;
            assert_eq!(count, 1 + MOST_TRACE_PARTS + open[0] + open[1]);
            let whole = Manifest::new(parts, vec![1, count], len, ContentHash::of(b""));
            whole.unwrap().to_bytes().map(|bytes| bytes.len())
        }

        const TURN: [TraceLabel; 5] = [
            TraceLabel::Input,
            TraceLabel::Request,
            TraceLabel::Output,
            TraceLabel::Fault,
            TraceLabel::LateOutput,
        ];

        #[test]
        fn a_history_one_part_under_the_manifest_bound_is_answered() {
            let mut draws = stream("a_history_one_part_under_the_manifest_bound_is_answered");
            let policy = policy(&mut draws);
            let stored = [b'a' + (draws.draw() % 26) as u8];
            let append = text(&mut draws, "turn:");

            let (case, handle, lease) = long_run(policy, [0, 0], &stored);
            let rule = "the next request encodes at the widest length";
            assert_eq!(
                encoded(&case, [0, 0], u64::MAX),
                Ok(MAX_MANIFEST_LEN),
                "{rule}"
            );
            let outcome = handle.call(&case, &lease, &append);
            let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                panic!("one part under the bound the turn is answered: {outcome:?}")
            };
            assert_eq!(output, handle.quotes.last_answer().output);
            let sent = case.stand_in().calls();
            assert_eq!((sent.len(), handle.quotes.invoked()), (1, 1));
            let history = stored.repeat(2 * ANSWERED as usize);
            let prompt = [case.first_prefix(), history, append.clone()].concat();
            assert!(
                sent[0].prompt == prompt,
                "the turn sends the instruction text, the checkpoint, each row's bytes and its input"
            );
            case.stores(ANSWERED, &[]);
            let request = case.entry(TraceLabel::Request, ANSWERED).unwrap();
            let room = MAX_MANIFEST_LEN - case.payload(&request).len();
            assert!(
                room < 17,
                "the stored manifest leaves {room} bytes, less than a trace part's 17"
            );
            let rows = TURN.map(|label| case.entry(label, ANSWERED).is_some());
            assert_eq!(rows, [true, true, true, false, false]);
            let input = case.entry(TraceLabel::Input, ANSWERED).unwrap();
            assert_eq!(case.payload(&input), append);
            let answer = case.entry(TraceLabel::Output, ANSWERED).unwrap();
            assert_eq!(case.payload(&answer), output);
            let cost = price(prompt.len(), output.len());
            let spend = case.spend();
            assert_eq!(
                (charge, spend.holds.len(), spend.settled),
                (cost, 0, cost),
                "the turn settled its answer's cost"
            );
        }

        #[test]
        fn a_history_at_the_manifest_bound_is_refused_ahead_of_the_hold() {
            let mut draws = stream("a_history_at_the_manifest_bound_is_refused_ahead_of_the_hold");
            let policy = policy(&mut draws);
            let stored = [b'a' + (draws.draw() % 26) as u8];
            let append = text(&mut draws, "turn:");

            let histories = [
                ("an open turn behind the answered turns", [0, 1]),
                ("an output behind an earlier open turn", [1, 0]),
            ];
            for (history, open) in histories {
                let (case, handle, lease) = long_run(policy.clone(), open, &stored);
                let rig = &case.rig;
                let rule = "the next request encodes at no length";
                assert_eq!(
                    encoded(&case, open, 0),
                    Err(ManifestError::TooLong),
                    "{history}: {rule}"
                );
                let ends = [TraceLabel::Input, TraceLabel::Output]
                    .map(|label| case.entry(label, ANSWERED).is_some());
                let rule =
                    "the last stored position holds its input, and its output behind no open turn";
                assert_eq!(ends, [true, open[1] == 0], "{history}: {rule}");
                let seen = || {
                    (
                        handle.draws.drawn(),
                        handle.blobs.puts().len(),
                        handle.blobs.gets(),
                        handle.quotes.seen().len(),
                        handle.quotes.invoked(),
                        case.stand_in().calls().len(),
                        spend_of(rig, case.scope),
                        TURN.map(|label| case.entry(label, ANSWERED + 1).is_some()),
                    )
                };
                let before = (seen(), snapshot(rig.observer()), handle.records().commits());
                let answer = handle.call(&case, &lease, &append);
                let too_long = TraceError::MalformedManifest(ManifestError::TooLong);
                assert_eq!(answer, Err(KernelError::Trace(too_long)), "{history}");
                let rule = "mints no id, puts no blob, reads no blob, asks no quote, sends nothing, holds \
                            nothing and leaves no row at its position";
                assert_eq!(seen(), before.0, "{history}: the refused turn {rule}");
                let after = (snapshot(rig.observer()), handle.records().commits());
                assert!(
                    after == (before.1, before.2),
                    "{history}: the refused turn commits nothing and every row stands as it was"
                );
            }
        }

        #[test]
        fn provider_call_is_reserved_before_it_is_sent_and_settled_after() {
            let mut draws = stream("provider_call_is_reserved_before_it_is_sent_and_settled_after");
            let policy = policy_at_64(&mut draws);
            let served = ModelVersion::new(&format!("served-{}", draws.between(1, 9))).unwrap();
            let [body, faulted] = [0, 1].map(|_| no_text(&mut draws, 100));

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let handle = case.handle();
            let (kernel, provider, run) = (handle.kernel(), case.provider(), case.run);
            let lease = handle.worker.lease(rig, case.scope);
            kernel.begin_run(&lease, run, &[]).unwrap();
            let intruder = handle.worker.lease(rig, case.scope);
            let (caller, destination) = (handle.records(), &rig.destination);
            let seen = || {
                (
                    handle.draws.drawn(),
                    handle.blobs.puts().len(),
                    handle.quotes.invoked(),
                )
            };
            let before = seen();
            let wrong = KernelError::WrongTask;
            assert_refused(rig.observer(), caller, destination, wrong, || {
                handle.provide(&case, &intruder, run, &body)
            });
            let rule = "mints no id, puts no blob and sends nothing";
            assert_eq!(seen(), before, "a run id of another task {rule}");
            assert_eq!(handle.quotes.seen(), [], "and asks no quote");

            let hold = Cost::from_billionths(356_000);
            let quoted = (provider.model.clone(), 100, 64, hold);
            let below = Cost::from_billionths(355_999);
            let stored = (snapshot(rig.observer()), caller.commits());
            let outcome = kernel.provider_call(&lease, run, &provider, &body, below);
            assert_eq!(outcome, Ok(ModelOutcome::OverLimit));
            assert_eq!(
                (snapshot(rig.observer()), caller.commits()),
                stored,
                "a quote above the limit changes no record"
            );
            assert_eq!(seen(), before, "a quote above the limit {rule}");
            assert_eq!(handle.quotes.seen(), std::slice::from_ref(&quoted));
            case.forwarded_alone(0);

            let inside = Arc::new(Mutex::new(None));
            let (kept, store, scope) = (inside.clone(), rig.worker_store(), case.scope);
            let reader = case.handle().worker.kernel;
            let stand_in = Arc::downgrade(case.stand_in());
            let ran = case.inside_the_send(move || {
                let logged = stand_in.upgrade().unwrap().forwards();
                let labels = [TraceLabel::Request, TraceLabel::Output, TraceLabel::Fault];
                let entries = labels.map(|label| entry_at(&store, run_entry_id(run, label, 0)));
                let rebuilt = reader.rebuild_prompt(run_entry_id(run, TraceLabel::Request, 0));
                let rebuilt = rebuilt.map(|prompt| prompt.bytes().to_vec());
                *kept.lock().unwrap() = Some((entries, spend_in(&store, scope), rebuilt, logged));
            });
            case.stand_in().shape_next(AnswerShape {
                served_by: Some(served.clone()),
                ..Default::default()
            });
            let outcome = kernel.provider_call(&lease, run, &provider, &body, hold);
            let Ok(ModelOutcome::Answered {
                output,
                stop,
                charge,
            }) = outcome
            else {
                panic!("a call whose quote equals the limit is answered: {outcome:?}")
            };
            let cost = Cost::from_billionths(228_000);
            assert_eq!((output.len(), stop, charge), (32, StopReason::End, cost));
            assert_eq!(output, handle.quotes.last_answer().output);
            assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
            let (entries, spend, rebuilt, logged) = inside.lock().unwrap().take().unwrap();
            let [held] = &spend.holds[..] else {
                panic!("one hold stands inside the send: {spend:?}")
            };
            assert_eq!((held.amount, spend.settled), (hold, NOTHING));
            let sent = [Forwarded {
                correlation: held.correlation,
                body: body.clone(),
                model: provider.model.clone(),
                max_output: 64,
            }];
            assert_eq!(
                case.stand_in().forwards(),
                sent,
                "one forward under the hold's id: the body, the policy's model and limit"
            );
            assert_eq!(logged, sent, "the log holds it before the hook runs");
            assert_eq!(handle.quotes.invoked(), 1, "the verb asks the port once");
            let request = case.entry(TraceLabel::Request, 0);
            assert!(request.is_some());
            assert_eq!(
                entries,
                [request, None, None],
                "the request entry alone stands inside the send"
            );
            assert_eq!(rebuilt, Ok(body.clone()), "it rebuilds the body sent");
            case.holds(TraceLabel::Request, 0, lease.task, NOTHING, &provider.model);
            case.holds(TraceLabel::Output, 0, lease.task, cost, &served);
            let stored = case.entry(TraceLabel::Output, 0).unwrap();
            assert_eq!(case.payload(&stored), output);
            assert_eq!(case.entry(TraceLabel::Fault, 0), None);
            case.stores_body(0, &[&body], &body);
            case.spent(&[], 228_000);
            assert_eq!(
                spend_of(rig, case.scope).unwrap().1,
                2,
                "the call reserves once and settles once"
            );
            assert_eq!(handle.quotes.seen(), [quoted.clone(), quoted]);
            assert_eq!(handle.draws.drawn(), before.0 + 1, "the hold's id alone");
            case.forwarded_alone(1);

            case.stand_in()
                .fail_next(ModelError::new(ModelFault::Throttled, "a placed fault"));
            handle.replies.record_applied();
            assert_eq!(
                handle.provide(&case, &lease, run, &faulted),
                Ok(ModelOutcome::Faulted {
                    recovery: ModelRecovery::BackOff,
                    charge: NOTHING,
                })
            );
            let applied = handle.replies.take_applied();
            let puts: Vec<usize> = applied.iter().map(|commit| commit.puts().len()).collect();
            assert_eq!(puts, [1, 1, 2], "a faulted call takes no release guard");
            case.holds(TraceLabel::Fault, 1, lease.task, NOTHING, &provider.model);
            let stored = case.entry(TraceLabel::Fault, 1).unwrap();
            assert_eq!(case.payload(&stored), b"throttled", "the class's name");
            assert_eq!(case.entry(TraceLabel::Output, 1), None);
            case.spent(&[], 228_000);
            case.forwarded_alone(2);
        }

        #[test]
        fn overlapping_provider_calls_at_the_cap_admit_one() {
            let mut draws = stream("overlapping_provider_calls_at_the_cap_admit_one");
            let policy = policy_at_64(&mut draws);
            let [body, refused] = [0, 1].map(|_| no_text(&mut draws, 100));

            let case = Case::new(policy, 400_000);
            let rig = &case.rig;
            let (first, second) = (case.handle(), case.handle());
            let lease = first.worker.lease(rig, case.scope);
            first.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let rival = second.worker.lease(rig, case.scope);
            let other = RunId::mint(rig.at(), rig.draw()).unwrap();
            second.kernel().begin_run(&rival, other, &[]).unwrap();
            let puts = second.blobs.puts().len();
            let inside = Arc::new(Mutex::new(None));
            let (kept, store, scope) = (inside.clone(), rig.worker_store(), case.scope);
            let (kernel, provider) = (second.worker.kernel.clone(), case.provider());
            let stand_in = Arc::downgrade(case.stand_in());
            let ran = case.inside_the_send(move || {
                let answer = kernel.provider_call(&rival, other, &provider, &refused, NO_LIMIT);
                let logged = stand_in.upgrade().unwrap().forwards();
                *kept.lock().unwrap() = Some((answer, spend_in(&store, scope), logged));
            });
            let outcome = first.provide(&case, &lease, case.run, &body).unwrap();
            assert_eq!(charge_of(&outcome).billionths(), 228_000);
            assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
            let (answer, spend, logged) = inside.lock().unwrap().take().unwrap();
            assert_eq!(answer, Err(KernelError::Denied(DenialKind::Budget)));
            let holds: Vec<(CorrelationId, u64)> = spend
                .holds
                .iter()
                .map(|hold| (hold.correlation, hold.amount.billionths()))
                .collect();
            let sent = case.stand_in().forwards()[0].correlation;
            assert_eq!(
                logged,
                case.stand_in().forwards(),
                "the first call's forward stands in the log inside its send"
            );
            assert_eq!(holds, [(sent, 356_000)], "the first call's hold alone");
            assert_eq!(
                second.blobs.puts()[puts..],
                [b"tod alert v1: budget".to_vec()],
                "the denied call puts its alert's text alone"
            );
            for label in [TraceLabel::Request, TraceLabel::Output, TraceLabel::Fault] {
                let id = run_entry_id(other, label, 0);
                assert_eq!(entry_at(rig.observer(), id), None, "{label:?}");
            }
            let rows = snapshot(rig.observer());
            let notes = rows
                .iter()
                .filter(|row| matches!(row.record(), Record::Note(_)));
            assert_eq!(
                notes.map(|row| row.record().key()).collect::<Vec<_>>(),
                [budget_note(rig, case.scope, 1)],
                "one budget alert note"
            );
            case.spent(&[], 228_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_provider_body_is_stored_by_parts_that_later_bodies_share() {
            let mut draws = stream("a_provider_body_is_stored_by_parts_that_later_bodies_share");
            let policy = policy_at_64(&mut draws);
            let first = no_text(&mut draws, 20_000);
            let second = [&first[..16_384], &no_text(&mut draws, 3_616)].concat();
            assert_ne!(first[16_384..], second[16_384..]);

            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let mut put = Vec::new();
            for (position, body) in [(0, &first), (1, &second), (2, &first)] {
                let before = handle.blobs.puts();
                let outcome = handle.provide(&case, &lease, case.run, body);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "the run's call at position {position} is answered: {outcome:?}"
                );
                assert!(case.entry(TraceLabel::Output, position).is_some());
                let parts = [&body[..8_192], &body[8_192..16_384], &body[16_384..]];
                case.stores_body(position, &parts, body);
                let sent = case.stand_in().forwards().pop().unwrap();
                assert!(sent.body == *body, "call {position} sends the whole body");
                let puts = handle.blobs.puts()[before.len()..].to_vec();
                assert_eq!(puts[..3], parts, "the parts are put in order");
                let fresh = puts.iter().filter(|bytes| !before.contains(bytes));
                put.push((puts.len(), fresh.count()));
            }
            assert_eq!(
                put,
                [(5, 5), (5, 3), (5, 0)],
                "each call puts three parts, the manifest and the answer; the second shares two parts, the third all"
            );
            let [one, two] = [0, 1].map(|position| case.manifest(position));
            assert_eq!(one.parts()[..2], two.parts()[..2]);
            assert_ne!(one.parts()[2], two.parts()[2]);
            case.forwarded_alone(3);
        }

        #[test]
        fn a_provider_answer_over_its_bound_is_an_unknown_fault() {
            let mut draws = stream("a_provider_answer_over_its_bound_is_an_unknown_fault");
            let policy = policy_at_64(&mut draws);
            let [over, at] = [0, 1].map(|_| no_text(&mut draws, 100));

            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            handle.quotes.pad_next_forward(1_048_578);
            let charge = Cost::from_billionths(356_000);
            assert_eq!(
                handle.provide(&case, &lease, case.run, &over),
                Ok(ModelOutcome::Faulted {
                    recovery: ModelRecovery::Retry,
                    charge,
                })
            );
            let padded = handle.quotes.last_answer();
            assert_eq!(
                (padded.output.len(), padded.cost.billionths()),
                (1_048_578, 228_000),
                "the adapter answered one byte over the bound, under its quote"
            );
            let model = &case.policy.model;
            case.holds(TraceLabel::Fault, 0, lease.task, charge, model);
            let fault = case.entry(TraceLabel::Fault, 0).unwrap();
            assert_eq!(case.payload(&fault), b"unknown");
            assert_eq!(case.entry(TraceLabel::Output, 0), None);
            assert!(
                !handle.blobs.puts().contains(&padded.output),
                "the answer over the bound is not put"
            );
            case.spent(&[], 356_000);

            handle.quotes.pad_next_forward(1_048_577);
            let outcome = handle.provide(&case, &lease, case.run, &at);
            let Ok(ModelOutcome::Answered { output, .. }) = outcome else {
                panic!("an answer at the bound is answered")
            };
            assert_eq!(output.len(), 1_048_577);
            let stored = case.entry(TraceLabel::Output, 1).unwrap();
            assert!(case.payload(&stored) == output, "the answer is stored");
            case.spent(&[], 584_000);
            case.forwarded_alone(2);
        }

        #[test]
        fn a_provider_answer_is_withheld_where_its_authority_ended() {
            let mut draws = stream("a_provider_answer_is_withheld_where_its_authority_ended");
            let policy = policy_at_64(&mut draws);
            let [body, next] = [0, 1].map(|_| no_text(&mut draws, 100));

            for inside in [true, false] {
                let place = if inside {
                    "a claim inside the send"
                } else {
                    "a claim ahead of the request commit"
                };
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let taken = Arc::new(Mutex::new(None));
                let (kept, clock, task) = (taken.clone(), rig.worker_store(), lease.task);
                let taker = peer.worker.kernel.clone();
                let claim = move || {
                    clock.advance(31_000);
                    let taken = taker.claim(task).map(|taken| taken.token.get());
                    *kept.lock().unwrap() = Some(taken);
                };
                if inside {
                    case.inside_the_send(claim);
                } else {
                    before_commit(&handle.worker.store, 2, claim);
                }
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                assert_eq!(answer, Err(KernelError::LeaseLost), "{place}");
                assert_eq!(*taken.lock().unwrap(), Some(Ok(2)), "{place} is granted");
                let attempts = handle.worker.hooked().commit_attempts()[tried..].to_vec();
                let fenced = Err(CommitError::Fenced(task));
                let (want, sent, settled, cost) = if inside {
                    let three = [Ok(()), Ok(()), Ok(())];
                    let want = [&three[..], &[fenced]].concat();
                    (want, 1, 228_000, Some(228_000))
                } else {
                    (vec![Ok(()), fenced, Ok(())], 0, 0, None)
                };
                assert_eq!(attempts, want, "{place}: the call's commits");
                assert_eq!(case.entry(TraceLabel::Request, 0).is_some(), inside);
                let output = case.entry(TraceLabel::Output, 0);
                assert_eq!(
                    output.map(|entry| entry.cost.billionths()),
                    cost,
                    "{place}: the output stands at its cost where the call was sent"
                );
                case.spent(&[], settled);
                case.forwarded_alone(sent);
                let (caller, destination) = (handle.records(), &rig.destination);
                let lost = KernelError::LeaseLost;
                assert_refused(rig.observer(), caller, destination, lost.clone(), || {
                    handle.kernel().renew(&lease)
                });
                assert_refused(rig.observer(), caller, destination, lost, || {
                    handle.provide(&case, &lease, case.run, &next)
                });
                case.forwarded_alone(sent);
            }

            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (mut revoked, _) = p5::scope_of(rig, case.scope);
            revoked.authority = Authority::empty().with_publish(tracker());
            let ran = case.inside_the_send(peer_put(rig, Record::Scope(revoked)));
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(KernelError::Denied(DenialKind::Read)),
                "a read revoked inside the send withholds the answer"
            );
            assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
            let output = case.entry(TraceLabel::Output, 0).unwrap();
            assert_eq!(output.cost.billionths(), 228_000);
            case.spent(&[], 228_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn provider_call_survives_a_kill_ahead_of_each_commit() {
            let mut draws = stream("provider_call_survives_a_kill_ahead_of_each_commit");
            let policy = policy_at_64(&mut draws);
            let plans: Vec<[Vec<u8>; 2]> = (1..=5)
                .map(|_| [0, 1].map(|_| no_text(&mut draws, 100)))
                .collect();
            for (kill, [killed, successor]) in (1..=5).zip(plans) {
                let case = Case::new(policy.clone(), 712_000);
                let rig = &case.rig;
                let (first, second) = (case.handle(), case.handle());
                let lease = first.worker.lease(rig, case.scope);
                first.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let before = (snapshot(rig.observer()), first.blobs.puts().len());
                if kill == 4 {
                    fail_the_end_read(&case, &first, 2);
                }
                let refused = kill.min(4);
                first
                    .records()
                    .kill_after(first.records().commits() + refused - 1);
                let answer = first.provide(&case, &lease, case.run, &killed);
                assert!(
                    first.records().killed(),
                    "leg {kill}: commit {refused} was refused; legs 4 and 5 share the release guard's"
                );
                assert!(
                    !first.replies.get_armed(),
                    "leg {kill}: a placed read failed"
                );
                let unknown = kind_alone(PortErrorKind::OutcomeUnknown);
                let unavailable = KernelError::Unavailable;
                let (none, hold): (&[u64], &[u64]) = (&[], &[356_000]);
                let (refusal, entries, sent, holds, settled, total) = match kill {
                    1 => (unavailable, [false; 3], 0, none, 0, 228_000),
                    2 => (unknown, [false; 3], 0, hold, 0, 228_000),
                    3 => (unknown, [true, false, false], 1, hold, 0, 228_000),
                    4 => (unavailable, [true, true, false], 1, hold, 0, 228_000),
                    _ => (unavailable, [true, true, false], 1, none, 228_000, 456_000),
                };
                assert_eq!(answer, Err(refusal), "kill {kill} returns no answer");
                if kill == 1 {
                    let after = (snapshot(rig.observer()), first.blobs.puts().len());
                    assert_eq!(after, before, "a refused hold leaves no row and no blob");
                }
                let dead_rows = || {
                    let mut rows = snapshot(rig.observer());
                    rows.retain(|row| {
                        matches!(row.record(), Record::TraceEntry(entry) if entry.run == case.run)
                    });
                    rows
                };
                let held = || spend_of(rig, case.scope).map_or(vec![], |(row, _)| row.holds);
                let dead = (dead_rows(), held());
                assert_eq!(
                    [TraceLabel::Request, TraceLabel::Output, TraceLabel::Fault]
                        .map(|label| case.entry(label, 0).is_some()),
                    entries,
                    "kill {kill}: the request, output and fault entries that stand"
                );
                if let Some(output) = case.entry(TraceLabel::Output, 0) {
                    assert_eq!(output.cost.billionths(), 228_000, "kill {kill}");
                }
                case.spent(holds, settled);
                case.forwarded_alone(sent);

                let run = RunId::mint(rig.at(), rig.draw()).unwrap();
                second.kernel().begin_run(&lease, run, &[]).unwrap();
                let outcome = second.provide(&case, &lease, run, &successor);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "kill {kill}: the successor is answered: {outcome:?}"
                );
                for label in [TraceLabel::Request, TraceLabel::Output] {
                    let own = entry_at(rig.observer(), run_entry_id(run, label, 0));
                    assert!(own.is_some(), "kill {kill}: the successor's {label:?}");
                }
                assert_eq!(
                    (dead_rows(), held()),
                    dead,
                    "kill {kill}: the dead run's rows keep their store versions, and its hold stands"
                );
                case.spent(holds, total);
                case.forwarded_alone(sent + 1);
            }
        }

        #[test]
        fn a_provider_call_refuses_a_position_that_holds_a_terminal_entry() {
            let mut draws =
                stream("a_provider_call_refuses_a_position_that_holds_a_terminal_entry");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for label in [
                TraceLabel::Output,
                TraceLabel::Fault,
                TraceLabel::LateOutput,
            ] {
                for raced in [false, true] {
                    let case = Case::new(policy.clone(), ROOMY);
                    let rig = &case.rig;
                    let handle = case.handle();
                    let lease = handle.worker.lease(rig, case.scope);
                    let (caller, destination) = (handle.records(), &rig.destination);
                    let seen = || (handle.draws.drawn(), handle.blobs.puts().len());
                    let provide = || handle.provide(&case, &lease, case.run, &body);
                    let checkpoint = run_entry_id(case.run, TraceLabel::Checkpoint, 0);
                    let before = seen();
                    let absent = KernelError::NotFound(Key::TraceEntry(checkpoint));
                    assert_refused(rig.observer(), caller, destination, absent, provide);
                    assert_eq!(seen(), before, "a run that never began");
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();

                    let mut stray = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                    stray.id = run_entry_id(case.run, label, 0);
                    stray.kind = label.kind();
                    let key = Key::TraceEntry(stray.id);
                    let place = peer_put(rig, Record::TraceEntry(stray.clone()));
                    let leg = format!("{label:?}, raced: {raced}");
                    if raced {
                        before_commit(&handle.worker.store, 2, place);
                        let tried = handle.worker.hooked().commit_attempts().len();
                        assert_eq!(provide(), Err(KernelError::Contended), "{leg}");
                        assert_eq!(
                            handle.worker.hooked().commit_attempts()[tried..],
                            [Ok(()), Err(CommitError::Conflict(key)), Ok(())],
                            "{leg}: the hold, the refused request commit and the settle"
                        );
                        case.spent(&[], 0);
                    } else {
                        place();
                        let before = seen();
                        let contended = KernelError::Contended;
                        assert_refused(rig.observer(), caller, destination, contended, provide);
                        assert_eq!(seen(), before, "{leg}: no id is minted, no blob is put");
                        assert_eq!(handle.quotes.seen(), [], "{leg}: no quote is asked");
                    }
                    assert_eq!(case.entry(TraceLabel::Request, 0), None, "{leg}");
                    assert_eq!(case.entry(label, 0), Some(stray), "{leg}: the row stands");
                    let (stand_in, invoked) = (case.stand_in(), handle.quotes.invoked());
                    let logs = (stand_in.forwards().len(), stand_in.calls().len(), invoked);
                    assert_eq!(logs, (0, 0, 0), "{leg}: nothing is sent");
                }
            }
        }

        #[test]
        fn a_provider_call_settles_at_nothing_where_its_body_is_not_recorded() {
            let mut draws =
                stream("a_provider_call_settles_at_nothing_where_its_body_is_not_recorded");
            let policy = policy_at_64(&mut draws);
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            let body = no_text(&mut draws, 100);
            let part = ContentHash::of(&body);
            let listed = Manifest::new(vec![EvidenceRef::Blob(part)], vec![], 100, part);
            let manifest = listed.unwrap().to_bytes().unwrap();
            let detail = "a blob store's own detail";
            for kind in kinds {
                let missing = KernelError::Trace(TraceError::MissingPart(0));
                for (leg, refusal, refused) in [
                    ("part", kind_alone(kind), vec![part]),
                    ("read-back", kind_alone(kind), vec![part]),
                    ("lost part", missing, vec![part]),
                    (
                        "manifest",
                        kind_alone(kind),
                        vec![ContentHash::of(&manifest)],
                    ),
                    ("other manifest", KernelError::Contended, vec![]),
                ] {
                    let case = Case::new(policy.clone(), ROOMY);
                    let handle = case.handle();
                    let lease = handle.worker.lease(&case.rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    let (blobs, error) = (&handle.blobs, PortError::new(kind, detail));
                    match leg {
                        "part" => blobs.fail_put_of(&body, error),
                        "read-back" => blobs.fail_next_get(error),
                        "lost part" => blobs.lose_next_get(),
                        "manifest" => blobs.fail_put_of(&manifest, error),
                        _ => blobs.answer_put_of(&manifest, b"other bytes"),
                    }
                    let tried = handle.worker.hooked().commit_attempts().len();
                    let answer = handle.provide(&case, &lease, case.run, &body);
                    assert_eq!(answer, Err(refusal), "the {leg} leg");
                    assert_eq!(blobs.refused(), refused, "the {leg} leg's blob");
                    assert_eq!(
                        handle.worker.hooked().commit_attempts()[tried..],
                        [Ok(()), Ok(())],
                        "the {leg} leg reserves once and settles once"
                    );
                    case.spent(&[], 0);
                    assert_eq!(case.entry(TraceLabel::Request, 0), None, "the {leg} leg");
                    case.forwarded_alone(0);
                }
            }
        }

        #[test]
        fn a_provider_call_passes_over_a_request_with_no_terminal_entry() {
            let mut draws = stream("a_provider_call_passes_over_a_request_with_no_terminal_entry");
            let policy = policy_at_64(&mut draws);
            let [lost, next, third] = [0, 1, 2].map(|_| no_text(&mut draws, 100));
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let replies = handle.replies.clone();
            before_commit(&handle.worker.store, 2, move || replies.lose_next());
            assert_eq!(
                handle.provide(&case, &lease, case.run, &lost),
                Err(kind_alone(PortErrorKind::OutcomeUnknown)),
                "the request commit applied and its reply was lost"
            );
            assert_eq!(handle.replies.lost(), 1);
            case.stores_body(0, &[&lost], &lost);
            case.spent(&[], 0);
            case.forwarded_alone(0);

            let request = case.entry(TraceLabel::Request, 0);
            let passed = || {
                let labels = [
                    TraceLabel::Request,
                    TraceLabel::Output,
                    TraceLabel::Fault,
                    TraceLabel::LateOutput,
                ];
                labels.map(|label| case.entry(label, 0))
            };
            let lone = [request.clone(), None, None, None];
            assert_eq!(passed(), lone, "the request stands alone at position 0");
            let outcome = handle.provide(&case, &lease, case.run, &next);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "the call behind a lone request is answered: {outcome:?}"
            );
            case.stores_body(1, &[&next], &next);
            assert!(case.entry(TraceLabel::Output, 1).is_some());
            assert_eq!(passed(), lone, "the passed position gains no row");
            case.spent(&[], 228_000);
            case.forwarded_alone(1);

            let mut stray = request.clone().unwrap();
            stray.id = run_entry_id(case.run, TraceLabel::LateOutput, 0);
            stray.kind = TraceLabel::LateOutput.kind();
            peer_put(&case.rig, Record::TraceEntry(stray.clone()))();
            let outcome = handle.provide(&case, &lease, case.run, &third);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "a late output beside a passed request refuses no call: {outcome:?}"
            );
            case.stores_body(2, &[&third], &third);
            assert!(case.entry(TraceLabel::Output, 2).is_some());
            assert_eq!(
                passed(),
                [request, None, None, Some(stray)],
                "the passed position keeps its rows and gains none"
            );
            case.spent(&[], 456_000);
            assert!(case.stand_in().calls().is_empty());
            let sent = case.stand_in().forwards();
            let sent: Vec<_> = sent.iter().map(|sent| &sent.body).collect();
            assert_eq!(sent, [&next, &third], "the later bodies alone are sent");
        }

        #[test]
        fn a_provider_body_past_the_manifest_bound_puts_no_part() {
            let mut draws = stream("a_provider_body_past_the_manifest_bound_puts_no_part");
            let policy = policy_at_64(&mut draws);
            let mut body = vec![0; 31_773 * 8_192 + 1];
            let at = draws.index(body.len());
            body[at] = draws.draw() as u8 | 0x80;
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let before = handle.blobs.puts().len();
            let tried = handle.worker.hooked().commit_attempts().len();
            let long = TraceError::MalformedManifest(ManifestError::TooLong);
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(KernelError::Trace(long)),
                "the manifest of 31,774 parts passes its bound"
            );
            assert_eq!(handle.blobs.puts().len(), before, "no part is put");
            assert_eq!(
                handle.worker.hooked().commit_attempts()[tried..],
                [Ok(()), Ok(())],
                "the call reserves once and settles once"
            );
            case.spent(&[], 0);
            assert_eq!(case.entry(TraceLabel::Request, 0), None);
            case.forwarded_alone(0);
        }

        #[test]
        fn a_provider_answer_ahead_of_a_later_input_is_stored_as_a_late_output() {
            let mut draws =
                stream("a_provider_answer_ahead_of_a_later_input_is_stored_as_a_late_output");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let mut later = case.entry(TraceLabel::Checkpoint, 0).unwrap();
            later.id = run_entry_id(case.run, TraceLabel::Input, 1);
            later.kind = TraceLabel::Input.kind();
            peer_put(&case.rig, Record::TraceEntry(later.clone()))();

            let outcome = handle.provide(&case, &lease, case.run, &body);
            let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                panic!("a later input refuses no provider call: {outcome:?}")
            };
            assert_eq!(charge.billionths(), 228_000);
            case.stores_body(0, &[&body], &body);
            let model = &case.policy.model;
            case.holds(TraceLabel::LateOutput, 0, lease.task, charge, model);
            let late = case.entry(TraceLabel::LateOutput, 0).unwrap();
            assert_eq!(case.payload(&late), output, "the answer is stored");
            assert_eq!(
                [TraceLabel::Output, TraceLabel::Fault].map(|label| case.entry(label, 0)),
                [None, None],
                "the late output is the call's one terminal entry"
            );
            assert_eq!(case.entry(TraceLabel::Input, 1), Some(later));
            case.spent(&[], 228_000);
            let logs = (case.stand_in().forwards(), case.stand_in().calls());
            assert_eq!((logs.0.len(), logs.1.len()), (1, 0));
        }

        #[test]
        fn a_provider_call_takes_the_deepest_scope_chain_of_a_turn() {
            let mut draws = stream("a_provider_call_takes_the_deepest_scope_chain_of_a_turn");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let root = deepen(&case, case.scope, 1, DEEPEST);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            handle.replies.record_applied();
            let outcome = handle.provide(&case, &lease, case.run, &body);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "the deepest chain's provider call is answered: {outcome:?}"
            );
            let key = Key::TraceEntry(run_entry_id(case.run, TraceLabel::Request, 0));
            let applied = handle.replies.take_applied();
            let request = applied.iter().find(|tx| tx.puts()[0].key() == key);
            assert_eq!(
                request.expect("the request's commit").len(),
                TRANSACTION_BOUND - 1,
                "one put, three absence checks and the check of the store's row join the admission"
            );

            deepen(&case, root, DEEPEST, DEEPEST + 1);
            let seen = || {
                (
                    handle.draws.drawn(),
                    handle.blobs.puts().len(),
                    handle.quotes.seen().len(),
                    spend_of(&case.rig, case.scope),
                )
            };
            let before = seen();
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(KernelError::TooLarge),
                "one scope more is refused"
            );
            assert_eq!(seen(), before, "no id, no blob, no quote and no hold");
            case.forwarded_alone(1);
        }

        #[test]
        fn a_provider_call_refuses_a_task_that_moved_under_its_quote() {
            let mut draws = stream("a_provider_call_refuses_a_task_that_moved_under_its_quote");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let rig = &case.rig;
            let other = new_scope(rig, &case.observer, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (mut held, _) = rig.task(lease.task);
            held.scope = other;
            let hooked = handle.worker.hooked();
            let walked = Key::TraceEntry(run_entry_id(case.run, TraceLabel::LateOutput, 0));
            hooked.after_get(walked, peer_put(rig, Record::Task(held)));
            let seen = || {
                (
                    hooked.ran().after_get,
                    handle.quotes.seen().len(),
                    handle.draws.drawn(),
                    hooked.commit_attempts().len(),
                    handle.blobs.puts().len(),
                )
            };
            let (ran, quotes, minted, tried, puts) = seen();
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(KernelError::Contended),
                "the task moved under the quote"
            );
            let rule = "the move fired once; the call asked one quote, minted one id, tried no commit and put no blob";
            assert_eq!(
                seen(),
                (ran + 1, quotes + 1, minted + 1, tried, puts),
                "{rule}"
            );
            let (task, _) = rig.task(lease.task);
            assert_eq!(
                (task.compartment, task.scope, task.fencing_token),
                (case.compartment(), other, lease.token),
                "the scope alone moved, inside the call"
            );
            for scope in [case.scope, other] {
                assert!(spend_of(rig, scope).is_none(), "no scope's row took a hold");
            }
            assert_eq!(case.entry(TraceLabel::Request, 0), None);
            case.forwarded_alone(0);
        }

        #[test]
        fn a_provider_answer_behind_a_failed_settle_is_charged_its_hold_which_stands() {
            let mut draws =
                stream("a_provider_answer_behind_a_failed_settle_is_charged_its_hold_which_stands");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (replies, row) = (handle.replies.clone(), Key::Spend(case.scope));
            let ran = case.inside_the_send(move || {
                let fault = PortError::new(PortErrorKind::Unavailable, "a placed fault");
                replies.refuse_get_of(row, fault);
            });
            let tried = handle.worker.hooked().commit_attempts().len();
            let outcome = handle.provide(&case, &lease, case.run, &body);
            let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                panic!("an answer behind a failed settle is released: {outcome:?}")
            };
            assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
            assert!(
                !handle.replies.get_armed(),
                "the settle's read of the spend row failed"
            );
            assert_eq!(
                charge.billionths(),
                356_000,
                "a failed settle reports the hold's amount"
            );
            let stored = case.entry(TraceLabel::Output, 0).unwrap();
            assert_eq!(stored.cost.billionths(), 228_000);
            assert_eq!(case.payload(&stored), output, "the answer is stored");
            assert_eq!(
                handle.worker.hooked().commit_attempts()[tried..],
                [Ok(()), Ok(()), Ok(()), Ok(())],
                "the hold, the request, the output and the release guard"
            );
            case.spent(&[356_000], 0);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_turn_settles_a_hold_placed_again_under_its_id_in_its_own_millisecond_alone() {
            let mut draws = stream(
                "a_turn_settles_a_hold_placed_again_under_its_id_in_its_own_millisecond_alone",
            );
            let (policy, append) = (policy_at_64(&mut draws), text(&mut draws, "go:"));
            for later in [0, 1] {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (store, scope, held) = (case.rig.worker_store(), case.scope, lease.clone());
                let ran = case.inside_the_send(move || {
                    let hold = spend_in(&store, scope).holds.remove(0);
                    let (kernel, id) = (peer.kernel(), hold.correlation);
                    kernel.settle_spend(scope, id, NOTHING).unwrap();
                    store.advance(later);
                    kernel.reserve_spend(&held, id, hold.amount).unwrap();
                });
                let outcome = handle.call(&case, &lease, &append);
                let Ok(ModelOutcome::Answered { charge, .. }) = outcome else {
                    panic!("{outcome:?}")
                };
                assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
                let cost = handle.quotes.last_answer().cost;
                let quoted = handle.quotes.seen()[0].3;
                assert!(cost < quoted);
                assert_eq!(case.entry(TraceLabel::Output, 0).unwrap().cost, cost);
                let held = vec![quoted.billionths()];
                let want = [(cost, vec![], cost), (quoted, held, NOTHING)];
                let (charged, holds, settled) = &want[usize::from(later > 0)];
                assert_eq!(charge, *charged);
                case.spent(holds, settled.billionths());
            }
        }

        #[test]
        fn an_end_commit_that_meets_a_peer_s_hold_is_planned_again() {
            let mut draws = stream("an_end_commit_that_meets_a_peer_s_hold_is_planned_again");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for moves in [1, KERNEL_ATTEMPTS - 1, KERNEL_ATTEMPTS] {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let rival = peer.worker.lease(&case.rig, case.scope);
                let ids: Vec<_> = (0..moves).map(|_| case.rig.correlation()).collect();
                let (kernel, ids) = (peer.worker.kernel.clone(), Mutex::new(ids));
                let step: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    let id = ids.lock().unwrap().pop().expect("one id a move");
                    let held = kernel.reserve_spend(&rival, id, Cost::from_billionths(400_000));
                    assert_eq!(held, Ok(()), "the peer's hold lands");
                });
                let chain = handle.worker.store.clone();
                before_commit(&handle.worker.store, 3, move || {
                    step();
                    before_each_commit(&chain, moves - 1, step);
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                handle.replies.record_applied();
                let outcome = handle.provide(&case, &lease, case.run, &body);
                let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                    panic!("{moves} moves: the paid answer is released: {outcome:?}")
                };
                let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
                let mut attempts = vec![Ok(()), Ok(())];
                attempts.extend(vec![met; moves]);
                attempts.extend([Ok(()), Ok(())]);
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{moves} moves: the hold, the request, the end commit's tries and the release guard"
                );
                let applied = handle.replies.take_applied();
                let puts: Vec<usize> = applied.iter().map(|tx| tx.puts().len()).collect();
                let stored = case.entry(TraceLabel::Output, 0).unwrap();
                assert_eq!(stored.cost.billionths(), 228_000, "{moves} moves");
                assert_eq!(case.payload(&stored), output, "{moves} moves");
                let mut holds = vec![400_000; moves];
                let (read, row, paid) = if moves < KERNEL_ATTEMPTS {
                    (228_000, 2, 228_000)
                } else {
                    holds.insert(0, 356_000);
                    (356_000, 1, 0)
                };
                assert_eq!(
                    (charge.billionths(), puts),
                    (read, vec![1, 1, row, 0]),
                    "{moves} moves: the charge and the puts of each commit"
                );
                case.spent(&holds, paid);
                let blobs = handle.blobs.puts();
                let answers = blobs.iter().filter(|bytes| **bytes == output).count();
                assert_eq!(answers, 1, "{moves} moves: the answer's bytes are put once");
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_later_try_and_an_entry_alone_call_the_model_port_once() {
            let mut draws = stream("a_later_try_and_an_entry_alone_call_the_model_port_once");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let legs = [
                (1, false, 228_000),
                (1, true, 356_000),
                (KERNEL_ATTEMPTS, false, 356_000),
            ];
            for (moves, refused, read) in legs {
                let leg = format!("{moves} moves, a refused try {refused}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let rival = peer.worker.lease(&case.rig, case.scope);
                let ids: Vec<_> = (0..moves).map(|_| case.rig.correlation()).collect();
                let (kernel, ids) = (peer.worker.kernel.clone(), Mutex::new(ids));
                let step: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    let id = ids.lock().unwrap().pop().expect("one id a move");
                    let held = kernel.reserve_spend(&rival, id, Cost::from_billionths(400_000));
                    assert_eq!(held, Ok(()), "the peer's hold lands");
                });
                let chain = handle.worker.store.clone();
                before_commit(&handle.worker.store, 3, move || {
                    step();
                    before_each_commit(&chain, moves - 1, step);
                    if refused {
                        chain.refuse_next_commit();
                    }
                });
                let sent = handle.quotes.invoked();
                let tried = handle.worker.hooked().commit_attempts().len();
                let outcome = handle.provide(&case, &lease, case.run, &body);
                let charge = charge_of(&outcome.expect("the paid answer is released"));
                assert_eq!(
                    charge.billionths(),
                    read,
                    "{leg}: the charge the caller reads"
                );
                let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
                let mut attempts = vec![Ok(()), Ok(())];
                attempts.extend(vec![met; moves]);
                attempts.extend([Ok(()), Ok(())]);
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{leg}: the hold, the request, each try that conflicts, the end entry's commit and the release guard"
                );
                let refusals = handle.worker.store.refused().len();
                assert_eq!(refusals, usize::from(refused), "{leg}: the refused try");
                assert_eq!(
                    handle.quotes.invoked() - sent,
                    1,
                    "{leg}: the kernel calls the model port once"
                );
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn the_hold_of_an_end_entry_that_fails_alone_is_settled() {
            let mut draws = stream("the_hold_of_an_end_entry_that_fails_alone_is_settled");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let peers = [
                Some((TraceLabel::Fault, 0)),
                Some((TraceLabel::Input, 1)),
                None,
            ];
            for peer in peers {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                fail_the_end_read(&case, &handle, 2);
                let met = peer.map(|(label, position)| {
                    let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                    entry.id = run_entry_id(case.run, label, position);
                    entry.kind = label.kind();
                    let key = Key::TraceEntry(entry.id);
                    case.inside_the_send(peer_put(&case.rig, Record::TraceEntry(entry)));
                    Err(CommitError::Conflict(key))
                });
                if met.is_none() {
                    let replies = handle.replies.clone();
                    case.inside_the_send(move || replies.lose_next());
                }
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                assert!(
                    !handle.replies.get_armed(),
                    "{peer:?}: the row's read failed"
                );
                let mut attempts = vec![Ok(()), Ok(()), met.unwrap_or(Ok(())), Ok(())];
                let output = case.entry(TraceLabel::Output, 0).is_some();
                let late = case.entry(TraceLabel::LateOutput, 0).is_some();
                let stands = match peer {
                    Some((TraceLabel::Input, _)) => {
                        assert_eq!(charge_of(&answer.unwrap()).billionths(), 228_000);
                        attempts.push(Ok(()));
                        (false, true)
                    }
                    Some(_) => {
                        assert_eq!(answer, Err(kind_alone(PortErrorKind::Refused)));
                        (false, false)
                    }
                    None => {
                        assert_eq!(answer, Err(kind_alone(PortErrorKind::OutcomeUnknown)));
                        (true, false)
                    }
                };
                assert_eq!((output, late), stands, "{peer:?}: the call's end entry");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{peer:?}: the hold, the request, the entry alone and what settles the hold"
                );
                case.spent(&[], 228_000);
                assert_eq!(case.stand_in().forwards().len(), 1, "{peer:?}: one send");
            }
        }

        #[test]
        fn an_end_commit_that_fails_unapplied_is_settled_alone() {
            let mut draws = stream("an_end_commit_that_fails_unapplied_is_settled_alone");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let ends = [
                "the first try",
                "a try behind a peer's hold",
                "the entry alone",
                "the late output",
            ];
            for (end, clock) in ends.into_iter().flat_map(|end| [(end, false), (end, true)]) {
                let leg = format!("{end}, a failed clock {clock}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let store = handle.worker.store.clone();
                let fail = move || {
                    if clock {
                        store.inner().fail_next_clock(PortErrorKind::Unavailable);
                    } else {
                        store.refuse_next_commit();
                    }
                };
                let (mut attempts, mut holds) = (vec![Ok(()), Ok(())], vec![]);
                match end {
                    "a try behind a peer's hold" => {
                        hold_ahead_of_the_end(&case, &handle, &peer, fail);
                        attempts.push(Err(CommitError::Conflict(Key::Spend(case.scope))));
                        attempts.push(Ok(()));
                        holds.extend([356_000, 400_000]);
                    }
                    "the late output" => {
                        let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                        entry.id = run_entry_id(case.run, TraceLabel::Input, 1);
                        entry.kind = TraceLabel::Input.kind();
                        attempts.push(Err(CommitError::Conflict(Key::TraceEntry(entry.id))));
                        let put = peer_put(&case.rig, Record::TraceEntry(entry));
                        before_commit(&handle.worker.store, 3, move || {
                            put();
                            fail();
                        });
                    }
                    "the entry alone" => {
                        fail_the_end_read(&case, &handle, 2);
                        case.inside_the_send(fail);
                    }
                    _ => {
                        case.inside_the_send(fail);
                    }
                }
                attempts.push(Ok(()));
                let tried = handle.worker.hooked().commit_attempts().len();
                handle.replies.record_applied();
                let kind = if clock {
                    PortErrorKind::Unavailable
                } else {
                    PortErrorKind::OutcomeUnknown
                };
                let answer = handle.provide(&case, &lease, case.run, &body);
                let alone = end == "a try behind a peer's hold";
                if alone {
                    let charge = charge_of(&answer.expect("the paid answer is released"));
                    assert_eq!(charge.billionths(), 356_000, "{leg}: the hold's amount");
                } else {
                    let failed = Err(kind_alone(kind));
                    assert_eq!(answer, failed, "{leg}: the caller reads the failure");
                }
                assert!(!handle.replies.get_armed(), "{leg}: a placed read failed");
                let refused = handle.worker.store.refused();
                let refused: Vec<usize> = refused.iter().map(|tx| tx.puts().len()).collect();
                let faults = handle.worker.hooked().ran().clock_faults;
                let puts = if end == "the entry alone" { 1 } else { 2 };
                let want = if clock { (vec![], 1) } else { (vec![puts], 0) };
                assert_eq!((refused, faults), want, "{leg}: the end commit failed");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{leg}: the hold, the request, a conflict where one is placed, then the settle or the entry and the release guard"
                );
                let applied = handle.replies.take_applied();
                let last = applied.last().expect("a commit applied");
                let puts: Vec<usize> = applied.iter().map(|tx| tx.puts().len()).collect();
                if alone {
                    assert_eq!(puts, [1, 1, 1, 0], "{leg}: the entry stands alone");
                } else {
                    let shape = (puts.len(), last.puts().len(), last.guards().len());
                    assert_eq!(shape, (3, 1, 0), "{leg}: the settle stands alone");
                }
                let ends = [
                    TraceLabel::Output,
                    TraceLabel::Fault,
                    TraceLabel::LateOutput,
                ];
                let stand = ends.map(|label| case.entry(label, 0).is_some());
                assert_eq!(stand, [alone, false, false], "{leg}: the end entries");
                case.spent(&holds, if alone { 0 } else { 228_000 });
                assert_eq!(case.stand_in().forwards().len(), 1, "{leg}: one send");
            }
        }

        #[test]
        fn an_end_entry_whose_try_fails_behind_a_peer_s_hold_commits_alone() {
            let mut draws =
                stream("an_end_entry_whose_try_fails_behind_a_peer_s_hold_commits_alone");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for leg in ["released", "the entry's id unread", "the lease taken"] {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (store, replies) = (handle.worker.store.clone(), handle.replies.clone());
                let (clock, taker) = (case.rig.worker_store(), peer.worker.kernel.clone());
                let (task, output) = (lease.task, run_entry_id(case.run, TraceLabel::Output, 0));
                hold_ahead_of_the_end(&case, &handle, &peer, move || {
                    store.refuse_next_commit();
                    if leg == "the entry's id unread" {
                        let fault = PortError::new(PortErrorKind::Unavailable, "a placed fault");
                        replies.refuse_get_of(Key::TraceEntry(output), fault);
                    }
                    store.inner().before_commit(move || {
                        if leg == "the lease taken" {
                            clock.advance(31_000);
                            let token = taker.claim(task).map(|taken| taken.token.get());
                            assert_eq!(token, Ok(2), "the claim is granted");
                        }
                    });
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                assert!(!handle.replies.get_armed(), "{leg}: a placed read failed");
                let refused = handle.worker.store.refused();
                let refused: Vec<usize> = refused.iter().map(|tx| tx.puts().len()).collect();
                assert_eq!(refused, [2], "{leg}: one try of the end commit is refused");
                let guard = if leg == "the lease taken" {
                    Err(CommitError::Fenced(task))
                } else {
                    Ok(())
                };
                let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    [Ok(()), Ok(()), met, Ok(()), guard],
                    "{leg}: the hold, the request, the first try, the entry alone and the release guard"
                );
                let stored = case.entry(TraceLabel::Output, 0).expect("the paid answer");
                assert_eq!(stored.cost.billionths(), 228_000, "{leg}");
                let bytes = case.payload(&stored);
                let read = answer.map(|outcome| match outcome {
                    ModelOutcome::Answered { output, charge, .. } => (output, charge.billionths()),
                    other => panic!("{leg}: {other:?}"),
                });
                let want = if leg == "the lease taken" {
                    Err(KernelError::LeaseLost)
                } else {
                    Ok((bytes.clone(), 356_000))
                };
                assert_eq!(read, want, "{leg}: the stored bytes and the hold's amount");
                let row = case.spend();
                let holds = row
                    .holds
                    .iter()
                    .map(|hold| (hold.amount.billionths(), hold.call));
                let own = (356_000, Some((case.run, 0)));
                assert_eq!(holds.collect::<Vec<_>>(), [own, (400_000, None)], "{leg}");
                case.spent(&[356_000, 400_000], 0);
                let blobs = handle.blobs.puts();
                let puts = blobs.iter().filter(|put| **put == bytes).count();
                assert_eq!(puts, 1, "{leg}: the answer's bytes are put once");
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_lone_end_entry_that_meets_a_peer_s_entry_hands_on_the_next_input_alone() {
            let mut draws =
                stream("a_lone_end_entry_that_meets_a_peer_s_entry_hands_on_the_next_input_alone");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let peers = [
                (TraceLabel::Input, 1),
                (TraceLabel::Fault, 0),
                (TraceLabel::LateOutput, 0),
                (TraceLabel::Output, 0),
            ];
            for (label, position) in peers {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                entry.id = run_entry_id(case.run, label, position);
                entry.kind = label.kind();
                let own = Err(CommitError::Conflict(Key::TraceEntry(entry.id)));
                let put = peer_put(&case.rig, Record::TraceEntry(entry.clone()));
                let store = handle.worker.store.clone();
                hold_ahead_of_the_end(&case, &handle, &peer, move || {
                    store.refuse_next_commit();
                    store.inner().before_commit(put);
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                assert_eq!(handle.worker.store.refused().len(), 1, "{label:?}");
                let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
                let mut attempts = vec![Ok(()), Ok(()), met, own, Ok(())];
                if label == TraceLabel::Input {
                    attempts.push(Ok(()));
                    let charge = charge_of(&answer.expect("the late output is released"));
                    assert_eq!(charge.billionths(), 228_000, "the late output's own charge");
                    let late = case.entry(TraceLabel::LateOutput, 0).expect("the answer");
                    assert_eq!(late.cost.billionths(), 228_000);
                    assert_eq!(case.entry(TraceLabel::Output, 0), None);
                } else {
                    let failed = Err(kind_alone(PortErrorKind::OutcomeUnknown));
                    assert_eq!(answer, failed, "{label:?}: the failed try's own error");
                    assert_eq!(case.entry(label, 0), Some(entry), "the peer's entry stands");
                }
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{label:?}: the hold, the request, the first try, the entry alone and what settles the hold"
                );
                case.spent(&[400_000], 228_000);
                assert_eq!(case.stand_in().forwards().len(), 1, "{label:?}: one send");
            }
        }

        #[test]
        fn an_entry_alone_leaves_an_entry_that_stands_at_its_id() {
            let mut draws = stream("an_entry_alone_leaves_an_entry_that_stands_at_its_id");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for behind in [false, true] {
                let leg = format!("behind a failed try {behind}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                entry.id = run_entry_id(case.run, TraceLabel::Output, 0);
                entry.kind = TraceLabel::Output.kind();
                let taken = Err(CommitError::Conflict(Key::TraceEntry(entry.id)));
                let put = peer_put(&case.rig, Record::TraceEntry(entry.clone()));
                let mut attempts = vec![Ok(()), Ok(())];
                let (failed, holds): (_, &[u64]) = if behind {
                    let (store, scope) = (handle.worker.store.clone(), case.scope);
                    hold_ahead_of_the_end(&case, &handle, &peer, move || {
                        let clock = store.clone();
                        store.inner().before_get(Key::Spend(scope), move || {
                            put();
                            clock.inner().fail_next_clock(PortErrorKind::Unavailable);
                        });
                    });
                    attempts.push(Err(CommitError::Conflict(Key::Spend(case.scope))));
                    (PortErrorKind::Unavailable, &[400_000])
                } else {
                    fail_the_end_read(&case, &handle, 2);
                    case.inside_the_send(put);
                    (PortErrorKind::Refused, &[])
                };
                attempts.extend([taken, Ok(())]);
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                assert_eq!(answer, Err(kind_alone(failed)), "{leg}: the call's error");
                assert!(!handle.replies.get_armed(), "{leg}: a placed read failed");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{leg}: the hold, the request, a conflict where one is placed, the entry alone and the settle"
                );
                let stands = case.entry(TraceLabel::Output, 0);
                assert_eq!(
                    stands,
                    Some(entry),
                    "{leg}: the peer's entry keeps its bytes"
                );
                case.spent(holds, 228_000);
                assert_eq!(case.stand_in().forwards().len(), 1, "{leg}: one send");
            }
        }

        #[test]
        fn an_entry_alone_that_fails_behind_another_first_hold_of_its_id_settles_nothing() {
            use tod_core::records::Hold;

            let mut draws = stream(
                "an_entry_alone_that_fails_behind_another_first_hold_of_its_id_settles_nothing",
            );
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let (handle, peer) = (case.handle(), case.handle());
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let mut entry = case.entry(TraceLabel::Checkpoint, 0).unwrap();
            entry.id = run_entry_id(case.run, TraceLabel::Fault, 0);
            entry.kind = TraceLabel::Fault.kind();
            let sibling = Err(CommitError::Conflict(Key::TraceEntry(entry.id)));
            let put = peer_put(&case.rig, Record::TraceEntry(entry));
            let (store, raw) = (handle.worker.store.clone(), case.rig.worker_store());
            let scope = case.scope;
            hold_ahead_of_the_end(&case, &handle, &peer, move || {
                store.refuse_next_commit();
                store.inner().before_commit(move || {
                    put();
                    let held = raw.get(&Key::Spend(scope)).unwrap().expect("a spend row");
                    let expect = Expect::Version(held.version());
                    let mut row = spend_in(&raw, scope);
                    let (id, at) = (row.holds[0].correlation, row.holds[0].reserved_at);
                    row.holds
                        .insert(0, Hold::new(id, Cost::from_billionths(7), at));
                    let moved = Transaction::new().put(Record::Spend(row), expect);
                    assert_eq!(raw.commit(moved), Ok(()), "the peer's row lands");
                });
            });
            let tried = handle.worker.hooked().commit_attempts().len();
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(kind_alone(PortErrorKind::OutcomeUnknown)),
                "the failed try's own error"
            );
            assert_eq!(handle.worker.store.refused().len(), 1, "one try is refused");
            let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
            assert_eq!(
                handle.worker.hooked().commit_attempts()[tried..],
                [Ok(()), Ok(()), met, sibling],
                "the hold, the request, the first try and the entry alone, and no settle behind another first hold"
            );
            let row = case.spend();
            let held = row.holds.iter().map(|hold| hold.amount.billionths());
            assert_eq!(
                (held.collect::<Vec<_>>(), row.settled.billionths()),
                (vec![7, 356_000, 400_000], 0),
                "each hold stands and the scope is charged nothing"
            );
            assert_eq!(case.stand_in().forwards().len(), 1, "one send");
        }

        #[test]
        fn a_failed_try_that_lands_ahead_of_its_lone_entry_reads_its_own_error() {
            let mut draws =
                stream("a_failed_try_that_lands_ahead_of_its_lone_entry_reads_its_own_error");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let (handle, peer) = (case.handle(), case.handle());
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (store, other) = (handle.worker.store.clone(), peer.worker.store.clone());
            hold_ahead_of_the_end(&case, &handle, &peer, move || {
                store.refuse_next_commit();
                let kept = store.clone();
                store.inner().before_commit(move || {
                    let late = kept.refused().pop().expect("the failed try");
                    assert_eq!(other.commit(late), Ok(()), "the failed try lands late");
                });
            });
            let tried = handle.worker.hooked().commit_attempts().len();
            assert_eq!(
                handle.provide(&case, &lease, case.run, &body),
                Err(kind_alone(PortErrorKind::OutcomeUnknown)),
                "the failed try's own error, where the entry alone meets a taken id"
            );
            let output = Key::TraceEntry(run_entry_id(case.run, TraceLabel::Output, 0));
            let met = [Key::Spend(case.scope), output].map(|key| Err(CommitError::Conflict(key)));
            assert_eq!(
                handle.worker.hooked().commit_attempts()[tried..],
                [&[Ok(()), Ok(())], &met[..]].concat(),
                "the hold, the request, the first try and the entry alone"
            );
            let stored = case
                .entry(TraceLabel::Output, 0)
                .expect("the late try's entry");
            assert_eq!(stored.cost.billionths(), 228_000);
            case.spent(&[400_000], 228_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_clock_that_fails_behind_a_peer_s_hold_ends_its_try_ahead_of_a_commit() {
            let mut draws =
                stream("a_clock_that_fails_behind_a_peer_s_hold_ends_its_try_ahead_of_a_commit");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let kinds = [
                (PortErrorKind::Unavailable, PortErrorKind::Refused),
                (PortErrorKind::Refused, PortErrorKind::OutcomeUnknown),
                (PortErrorKind::OutcomeUnknown, PortErrorKind::Unavailable),
            ];
            let alone = ["applies", "fails its clock", "is refused"];
            for ((kind, second), alone) in kinds.into_iter().flat_map(|k| alone.map(|a| (k, a))) {
                let leg = format!("{kind:?}, the entry alone {alone}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let store = handle.worker.store.clone();
                hold_ahead_of_the_end(&case, &handle, &peer, move || {
                    match alone {
                        "fails its clock" => store.inner().fail_next_clock(second),
                        "is refused" => store.refuse_next_commit(),
                        _ => {}
                    }
                    store.inner().fail_next_clock(kind);
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                let answer = handle.provide(&case, &lease, case.run, &body);
                let faults = handle.worker.hooked().ran().clock_faults;
                let refused = handle.worker.store.refused();
                let refused: Vec<usize> = refused.iter().map(|tx| tx.puts().len()).collect();
                let met = Err(CommitError::Conflict(Key::Spend(case.scope)));
                let mut attempts = vec![Ok(()), Ok(()), met, Ok(())];
                let (failed, puts, holds, settled): (_, &[usize], &[u64], _) = match alone {
                    "applies" => {
                        attempts.push(Ok(()));
                        let charge = charge_of(&answer.expect("the paid answer is released"));
                        assert_eq!(charge.billionths(), 356_000, "{leg}: the hold's amount");
                        (1, &[], &[356_000, 400_000], 0)
                    }
                    _ => {
                        assert_eq!(answer, Err(kind_alone(kind)), "{leg}: the try's own error");
                        if alone == "is refused" {
                            (1, &[1], &[400_000], 228_000)
                        } else {
                            (2, &[], &[400_000], 228_000)
                        }
                    }
                };
                assert_eq!((faults, &refused[..]), (failed, puts), "{leg}: what failed");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{leg}: the hold, the request, the first try, then the entry and the guard or the settle"
                );
                let stands = case.entry(TraceLabel::Output, 0).is_some();
                assert_eq!(stands, alone == "applies", "{leg}: the end entry");
                case.spent(holds, settled);
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_matching_entry_beside_the_turn_s_standing_hold_is_no_read_back() {
            use tod_core::records::Hold;

            let mut draws =
                stream("a_matching_entry_beside_the_turn_s_standing_hold_is_no_read_back");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let legs = [
                (false, TraceLabel::Fault),
                (true, TraceLabel::Fault),
                (true, TraceLabel::Output),
            ];
            for (behind, kind) in legs {
                let leg = format!("behind a peer's hold {behind}, the kind {kind:?}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let fault = ModelError::new(ModelFault::Server, "a placed fault");
                case.stand_in().fail_next(fault);
                let (store, handled) = (case.rig.worker_store(), handle.worker.store.clone());
                let (run, scope, seen) = (case.run, case.scope, Arc::new(Mutex::new(None)));
                let rows = [
                    Key::TraceEntry(run_entry_id(run, TraceLabel::Fault, 0)),
                    Key::Spend(scope),
                ];
                let (kept, keys) = (seen.clone(), rows.clone());
                let land = move || {
                    let request = run_entry_id(run, TraceLabel::Request, 0);
                    let mut entry = entry_at(&store, request).expect("the request stands");
                    let name = ModelFault::Server.as_str().as_bytes();
                    entry.payload_ref = PayloadRef::Stored(ContentHash::of(name));
                    (entry.id, entry.kind) = (run_entry_id(run, TraceLabel::Fault, 0), kind.kind());
                    let held = store.get(&Key::Spend(scope)).unwrap().expect("a spend row");
                    let expect = Expect::Version(held.version());
                    let mut row = spend_in(&store, scope);
                    entry.cost = row.holds[0].amount;
                    let (id, at) = (row.holds[0].correlation, row.holds[0].reserved_at);
                    row.holds
                        .insert(0, Hold::new(id, Cost::from_billionths(7), at));
                    let put = Transaction::new()
                        .put(Record::TraceEntry(entry), Expect::Absent)
                        .put(Record::Spend(row), expect);
                    assert_eq!(store.commit(put), Ok(()), "the peer's rows land");
                    *kept.lock().unwrap() = Some(keys.map(|key| store.get(&key).unwrap()));
                    let records = handled.inner().records();
                    records.kill_after(records.commits());
                };
                let tried = handle.worker.hooked().commit_attempts().len();
                let mut attempts = vec![Ok(()), Ok(())];
                if behind {
                    let store = handle.worker.store.clone();
                    hold_ahead_of_the_end(&case, &handle, &peer, move || {
                        store.inner().before_commit(land);
                    });
                    attempts.push(Err(CommitError::Conflict(Key::Spend(scope))));
                } else {
                    before_commit(&handle.worker.store, 3, land);
                }
                attempts.push(Err(CommitError::Unavailable));
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    Err(kind_alone(PortErrorKind::OutcomeUnknown)),
                    "{leg}: the turn's hold stands, so the settle did not apply"
                );
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{leg}: no entry alone behind an entry at the id, and no settle behind another first hold"
                );
                let stood = rows.map(|key| case.rig.observer().get(&key).unwrap());
                let seen = seen.lock().unwrap().take();
                assert_eq!(seen, Some(stood), "{leg}: both rows keep their bytes");
                let held = case.spend().holds;
                let held: Vec<u64> = held.iter().map(|hold| hold.amount.billionths()).collect();
                assert_eq!(held[..2], [7, 356_000], "{leg}: the turn's hold is second");
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_fault_whose_end_commit_s_reply_is_lost_is_read_back() {
            let mut draws = stream("a_fault_whose_end_commit_s_reply_is_lost_is_read_back");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let legs = [
                (ModelFault::Throttled, ModelRecovery::BackOff, 0, false),
                (ModelFault::Server, ModelRecovery::Retry, 356_000, false),
                (ModelFault::Server, ModelRecovery::Retry, 356_000, true),
            ];
            for (fault, recovery, cost, unread) in legs {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let placed = ModelError::new(fault, "a placed fault");
                case.stand_in().fail_next(placed);
                let (replies, scope) = (handle.replies.clone(), case.scope);
                before_commit(&handle.worker.store, 3, move || {
                    replies.lose_next();
                    if unread {
                        refuse_the_row(&replies, scope);
                    }
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                let charge = Cost::from_billionths(356_000);
                let want = if unread {
                    Err(kind_alone(PortErrorKind::OutcomeUnknown))
                } else {
                    Ok(ModelOutcome::Faulted { recovery, charge })
                };
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    want,
                    "{fault:?}, the row unread {unread}: the fault with the hold's amount, or the error"
                );
                assert!(
                    !handle.replies.get_armed(),
                    "{fault:?}: a placed read failed"
                );
                assert_eq!(handle.replies.lost(), 1, "{fault:?}: one reply was lost");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    [Ok(()), Ok(()), Ok(())],
                    "{fault:?}: no commit follows the end commit"
                );
                let stored = case.entry(TraceLabel::Fault, 0).unwrap();
                assert_eq!(stored.cost.billionths(), cost, "{fault:?}");
                assert_eq!(case.payload(&stored), fault.as_str().as_bytes());
                case.spent(&[], cost);
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_killed_end_commit_takes_no_peer_s_entry_for_its_own() {
            let mut draws = stream("a_killed_end_commit_takes_no_peer_s_entry_for_its_own");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for differs in [
                "nothing",
                "payload",
                "cost",
                "task",
                "run",
                "kind",
                "standing hold",
            ] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let other = (peer.worker.lease(rig, case.scope).task, rig.draw());
                let other = (other.0, RunId::mint(rig.at(), other.1).unwrap());
                let fault = ModelError::new(ModelFault::Server, "a placed fault");
                case.stand_in().fail_next(fault);
                let (store, kernel) = (rig.worker_store(), peer.worker.kernel.clone());
                let (run, scope, seen) = (case.run, case.scope, Arc::new(Mutex::new(None)));
                let (kept, end) = (seen.clone(), run_entry_id(run, TraceLabel::Fault, 0));
                before_commit(&handle.worker.store, 3, move || {
                    let request = run_entry_id(run, TraceLabel::Request, 0);
                    let mut entry = entry_at(&store, request).expect("the request stands");
                    let name = ModelFault::Server.as_str().as_bytes();
                    let own = PayloadRef::Stored(ContentHash::of(name));
                    let payload = std::mem::replace(&mut entry.payload_ref, own);
                    let held = spend_in(&store, scope).holds.remove(0);
                    (entry.id, entry.kind) = (end, TraceLabel::Fault.kind());
                    entry.cost = held.amount;
                    match differs {
                        "payload" => entry.payload_ref = payload,
                        "cost" => entry.cost = NOTHING,
                        "task" => entry.task = other.0,
                        "run" => entry.run = other.1,
                        "kind" => entry.kind = TraceLabel::Output.kind(),
                        _ => {}
                    }
                    let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                    assert_eq!(store.commit(put), Ok(()), "the peer's entry lands");
                    if differs != "standing hold" {
                        let settled = kernel.settle_spend(scope, held.correlation, held.amount);
                        assert_eq!(settled, Ok(()), "the peer settles the call's hold");
                    }
                    let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                    *kept.lock().unwrap() = Some(rows.map(|key| store.get(&key).unwrap()));
                });
                let records = handle.records();
                records.kill_after(records.commits() + 2);
                let tried = handle.worker.hooked().commit_attempts().len();
                let want = if differs == "nothing" {
                    Ok(ModelOutcome::Faulted {
                        recovery: ModelRecovery::Retry,
                        charge: Cost::from_billionths(356_000),
                    })
                } else {
                    Err(kind_alone(PortErrorKind::OutcomeUnknown))
                };
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    want,
                    "{differs}: the fault where each compared field matches, or the error"
                );
                assert!(records.killed(), "{differs}: the end commit was refused");
                let dead = Err(CommitError::Unavailable);
                let mut attempts = vec![Ok(()), Ok(()), dead.clone()];
                if differs == "standing hold" {
                    attempts.push(dead);
                }
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{differs}: one try of the end commit, then a settle where the hold stands"
                );
                let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                let rows = rows.map(|key| rig.observer().get(&key).unwrap());
                let seen = seen.lock().unwrap().take();
                assert_eq!(seen, Some(rows), "{differs}: both rows keep their bytes");
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_try_whose_clock_is_refused_or_unavailable_reads_no_entry_back() {
            let mut draws =
                stream("a_try_whose_clock_is_refused_or_unavailable_reads_no_entry_back");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for kind in [PortErrorKind::Unavailable, PortErrorKind::Refused] {
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let fault = ModelError::new(ModelFault::Server, "a placed fault");
                case.stand_in().fail_next(fault);
                let (store, kernel) = (case.rig.worker_store(), peer.worker.kernel.clone());
                let (run, scope, seen) = (case.run, case.scope, Arc::new(Mutex::new(None)));
                let (kept, end) = (seen.clone(), run_entry_id(run, TraceLabel::Fault, 0));
                let clock = handle.worker.store.clone();
                let lay = move || {
                    let request = run_entry_id(run, TraceLabel::Request, 0);
                    let mut entry = entry_at(&store, request).expect("the request stands");
                    let name = ModelFault::Server.as_str().as_bytes();
                    entry.payload_ref = PayloadRef::Stored(ContentHash::of(name));
                    let held = spend_in(&store, scope).holds.remove(0);
                    (entry.id, entry.kind) = (end, TraceLabel::Fault.kind());
                    entry.cost = held.amount;
                    let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                    assert_eq!(store.commit(put), Ok(()), "the peer's entry lands");
                    let settled = kernel.settle_spend(scope, held.correlation, held.amount);
                    assert_eq!(settled, Ok(()), "the peer settles the call's hold");
                    let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                    *kept.lock().unwrap() = Some(rows.map(|key| store.get(&key).unwrap()));
                    clock.inner().fail_next_clock(kind);
                };
                let planned = handle.worker.store.clone();
                case.inside_the_send(move || planned.inner().after_get(Key::Spend(scope), lay));
                let tried = handle.worker.hooked().commit_attempts().len();
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    Err(kind_alone(kind)),
                    "{kind:?}: the clock's error behind a try that made no commit"
                );
                let faults = handle.worker.hooked().ran().clock_faults;
                assert_eq!(faults, 1, "{kind:?}: the try's read of the clock failed");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    [Ok(()), Ok(())],
                    "{kind:?}: the hold and the request, and no commit behind the failed clock"
                );
                let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                let rows = rows.map(|key| case.rig.observer().get(&key).unwrap());
                let seen = seen.lock().unwrap().take();
                assert_eq!(seen, Some(rows), "{kind:?}: both rows keep their bytes");
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_try_whose_clock_has_an_unknown_outcome_reads_a_matching_entry_back() {
            let mut draws =
                stream("a_try_whose_clock_has_an_unknown_outcome_reads_a_matching_entry_back");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let unknown = PortErrorKind::OutcomeUnknown;
            for matching in [true, false] {
                let leg = format!("a matching entry stands {matching}");
                let case = Case::new(policy.clone(), ROOMY);
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let fault = ModelError::new(ModelFault::Throttled, "a placed fault");
                case.stand_in().fail_next(fault);
                let (store, kernel) = (case.rig.worker_store(), peer.worker.kernel.clone());
                let (run, scope, seen) = (case.run, case.scope, Arc::new(Mutex::new(None)));
                let (kept, end) = (seen.clone(), run_entry_id(run, TraceLabel::Fault, 0));
                let clock = handle.worker.store.clone();
                let lay = move || {
                    if matching {
                        let request = run_entry_id(run, TraceLabel::Request, 0);
                        let mut entry = entry_at(&store, request).expect("the request stands");
                        let name = ModelFault::Throttled.as_str().as_bytes();
                        entry.payload_ref = PayloadRef::Stored(ContentHash::of(name));
                        (entry.id, entry.kind) = (end, TraceLabel::Fault.kind());
                        entry.cost = NOTHING;
                        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                        assert_eq!(store.commit(put), Ok(()), "the matching entry lands");
                    }
                    let held = spend_in(&store, scope).holds.remove(0);
                    let settled = kernel.settle_spend(scope, held.correlation, NOTHING);
                    assert_eq!(settled, Ok(()), "the call's hold is settled at its charge");
                    let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                    *kept.lock().unwrap() = Some(rows.map(|key| store.get(&key).unwrap()));
                    clock.inner().fail_next_clock(unknown);
                };
                let planned = handle.worker.store.clone();
                case.inside_the_send(move || planned.inner().after_get(Key::Spend(scope), lay));
                let tried = handle.worker.hooked().commit_attempts().len();
                let want = if matching {
                    Ok(ModelOutcome::Faulted {
                        recovery: ModelRecovery::BackOff,
                        charge: Cost::from_billionths(356_000),
                    })
                } else {
                    Err(kind_alone(unknown))
                };
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    want,
                    "{leg}: the fault with the hold's amount, or the clock's error"
                );
                let faults = handle.worker.hooked().ran().clock_faults;
                assert_eq!(faults, 1, "{leg}: the try's read of the clock failed");
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    [Ok(()), Ok(())],
                    "{leg}: the hold and the request, and no commit behind the failed clock"
                );
                let stands = case.entry(TraceLabel::Fault, 0).is_some();
                assert_eq!(stands, matching, "{leg}: the end entry");
                let rows = [Key::TraceEntry(end), Key::Spend(scope)];
                let rows = rows.map(|key| case.rig.observer().get(&key).unwrap());
                let seen = seen.lock().unwrap().take();
                assert_eq!(seen, Some(rows), "{leg}: both rows as they stood");
                case.spent(&[], 0);
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_try_whose_clock_has_an_unknown_outcome_takes_no_other_entry_for_its_own() {
            let mut draws =
                stream("a_try_whose_clock_has_an_unknown_outcome_takes_no_other_entry_for_its_own");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let unknown = PortErrorKind::OutcomeUnknown;
            for differs in ["payload", "cost", "task", "run", "kind", "standing hold"] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let (handle, peer) = (case.handle(), case.handle());
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let other = (peer.worker.lease(rig, case.scope).task, rig.draw());
                let other = (other.0, RunId::mint(rig.at(), other.1).unwrap());
                let fault = ModelError::new(ModelFault::Throttled, "a placed fault");
                case.stand_in().fail_next(fault);
                let (store, kernel) = (rig.worker_store(), peer.worker.kernel.clone());
                let (run, scope, seen) = (case.run, case.scope, Arc::new(Mutex::new(None)));
                let (kept, end) = (seen.clone(), run_entry_id(run, TraceLabel::Fault, 0));
                let clock = handle.worker.store.clone();
                let lay = move || {
                    let request = run_entry_id(run, TraceLabel::Request, 0);
                    let mut entry = entry_at(&store, request).expect("the request stands");
                    let name = ModelFault::Throttled.as_str().as_bytes();
                    let own = PayloadRef::Stored(ContentHash::of(name));
                    let payload = std::mem::replace(&mut entry.payload_ref, own);
                    (entry.id, entry.kind) = (end, TraceLabel::Fault.kind());
                    entry.cost = NOTHING;
                    match differs {
                        "payload" => entry.payload_ref = payload,
                        "cost" => entry.cost = Cost::from_billionths(1),
                        "task" => entry.task = other.0,
                        "run" => entry.run = other.1,
                        "kind" => entry.kind = TraceLabel::Output.kind(),
                        _ => {}
                    }
                    let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                    assert_eq!(store.commit(put), Ok(()), "the entry lands at the end id");
                    if differs != "standing hold" {
                        let held = spend_in(&store, scope).holds.remove(0);
                        let settled = kernel.settle_spend(scope, held.correlation, NOTHING);
                        assert_eq!(settled, Ok(()), "the call's hold is settled at its charge");
                    }
                    *kept.lock().unwrap() = Some(store.get(&Key::TraceEntry(end)).unwrap());
                    clock.inner().fail_next_clock(unknown);
                };
                let planned = handle.worker.store.clone();
                case.inside_the_send(move || planned.inner().after_get(Key::Spend(scope), lay));
                let tried = handle.worker.hooked().commit_attempts().len();
                assert_eq!(
                    handle.provide(&case, &lease, case.run, &body),
                    Err(kind_alone(unknown)),
                    "{differs}: the clock's error, as a commit's unknown outcome reads beside these rows"
                );
                let faults = handle.worker.hooked().ran().clock_faults;
                assert_eq!(faults, 1, "{differs}: the try's read of the clock failed");
                let mut attempts = vec![Ok(()), Ok(())];
                if differs == "standing hold" {
                    attempts.push(Ok(()));
                }
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{differs}: the hold and the request, then the settle of a hold that stands"
                );
                let stood = case.rig.observer().get(&Key::TraceEntry(end)).unwrap();
                let seen = seen.lock().unwrap().take();
                assert_eq!(seen, Some(stood), "{differs}: the entry keeps its bytes");
                case.spent(&[], 0);
                case.forwarded_alone(1);
            }
        }

        #[test]
        fn a_provider_body_of_two_equal_parts_lists_the_part_twice() {
            let mut draws = stream("a_provider_body_of_two_equal_parts_lists_the_part_twice");
            let policy = policy_at_64(&mut draws);
            let part = no_text(&mut draws, 8_192);
            let body = [&part[..], &part[..]].concat();

            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let before = handle.blobs.puts().len();
            let outcome = handle.provide(&case, &lease, case.run, &body);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "a body of two equal parts is answered: {outcome:?}"
            );
            case.stores_body(0, &[&part, &part], &body);
            let puts = handle.blobs.puts()[before..].to_vec();
            assert_eq!(puts[..2], [&part[..], &part[..]], "each part is put");
            assert_eq!(puts.len(), 4, "two parts, the manifest and the answer");
            let sent = case.stand_in().forwards().pop().unwrap();
            assert!(sent.body == body, "the whole body is sent");
            case.spent(&[], 16_512_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_provider_call_quotes_and_forwards_its_policy_s_limit() {
            let mut draws = stream("a_provider_call_quotes_and_forwards_its_policy_s_limit");
            let mut policy = policy_at_64(&mut draws);
            policy.max_output = 8;
            let body = no_text(&mut draws, 100);

            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (provider, hold) = (case.provider(), Cost::from_billionths(132_000));
            let outcome = handle
                .kernel()
                .provider_call(&lease, case.run, &provider, &body, hold);
            let Ok(ModelOutcome::Answered {
                output,
                stop,
                charge,
            }) = outcome
            else {
                panic!(
                    "a call whose quote at a limit of 8 equals its limit is answered: {outcome:?}"
                )
            };
            assert_eq!(
                (output.len(), stop, charge),
                (8, StopReason::OutputLimit, hold),
                "an answer cut at the policy's limit costs its quote"
            );
            let quoted = (provider.model.clone(), 100, 8, hold);
            assert_eq!(
                handle.quotes.seen(),
                [quoted],
                "one quote at the policy's limit"
            );
            let sent = case.stand_in().forwards();
            let limits: Vec<u32> = sent.iter().map(|sent| sent.max_output).collect();
            assert_eq!(limits, [8], "one forward at the policy's limit");
            case.spent(&[], 132_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_provider_call_refuses_a_terminal_entry_at_a_later_position_ahead_of_the_quote() {
            let mut draws = stream(
                "a_provider_call_refuses_a_terminal_entry_at_a_later_position_ahead_of_the_quote",
            );
            let policy = policy_at_64(&mut draws);
            let [first, second] = [0, 1].map(|_| no_text(&mut draws, 100));
            for label in [
                TraceLabel::Output,
                TraceLabel::Fault,
                TraceLabel::LateOutput,
            ] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let handle = case.handle();
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let outcome = handle.provide(&case, &lease, case.run, &first);
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "{label:?}: the call at position 0 is answered: {outcome:?}"
                );
                let mut stray = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                stray.id = run_entry_id(case.run, label, 1);
                stray.kind = label.kind();
                peer_put(rig, Record::TraceEntry(stray.clone()))();
                let seen = || {
                    (
                        handle.draws.drawn(),
                        handle.blobs.puts().len(),
                        handle.quotes.seen().len(),
                        case.stand_in().forwards().len(),
                        case.stand_in().calls().len(),
                    )
                };
                let before = seen();
                let (caller, destination) = (handle.records(), &rig.destination);
                let contended = KernelError::Contended;
                assert_refused(rig.observer(), caller, destination, contended, || {
                    handle.provide(&case, &lease, case.run, &second)
                });
                let rule = "no id is minted, no blob is put, no quote is asked and nothing is sent";
                assert_eq!(seen(), before, "{label:?}: {rule}");
                let logs = "the first call's forward alone stands in the two logs";
                assert_eq!((before.3, before.4), (1, 0), "{label:?}: {logs}");
                assert_eq!(case.entry(TraceLabel::Request, 1), None, "{label:?}");
                assert_eq!(
                    case.entry(label, 1),
                    Some(stray),
                    "{label:?}: the row stands"
                );
            }
        }

        #[test]
        fn a_provider_fault_of_each_class_is_sent_once_and_charged_by_its_class() {
            let mut draws =
                stream("a_provider_fault_of_each_class_is_sent_once_and_charged_by_its_class");
            let policy = policy_at_64(&mut draws);
            let mut classes = ModelFault::ALL;
            draws.shuffle(&mut classes);
            let bodies: Vec<Vec<u8>> = classes.iter().map(|_| no_text(&mut draws, 100)).collect();

            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let (hold, mut settled) = (Cost::from_billionths(356_000), 0);
            for (at, (fault, body)) in classes.iter().zip(&bodies).enumerate() {
                case.stand_in()
                    .fail_next(ModelError::new(*fault, "a placed provider fault"));
                let outcome = handle.provide(&case, &lease, case.run, body);
                let (recovery, charge) = match fault {
                    ModelFault::Throttled | ModelFault::Overloaded => {
                        (ModelRecovery::BackOff, NOTHING)
                    }
                    ModelFault::TooLong => (ModelRecovery::Compact, NOTHING),
                    ModelFault::Server | ModelFault::Unknown => (ModelRecovery::Retry, hold),
                    ModelFault::Invalid | ModelFault::Unauthorized => {
                        (ModelRecovery::Stop, NOTHING)
                    }
                };
                let want = ModelOutcome::Faulted { recovery, charge };
                assert_eq!(
                    outcome,
                    Ok(want),
                    "{fault:?} has one recovery and one charge"
                );
                let sent = case.stand_in().forwards();
                let sent: Vec<_> = sent.iter().map(|sent| &sent.body).collect();
                let handed: Vec<_> = bodies[..=at].iter().collect();
                assert_eq!(sent, handed, "{fault:?}: the faulted body is sent once");
                assert_eq!(handle.quotes.invoked(), at + 1, "{fault:?}");
                let (position, model) = (at as u64, &case.policy.model);
                case.holds(TraceLabel::Fault, position, lease.task, charge, model);
                let entry = case.entry(TraceLabel::Fault, position).unwrap();
                assert_eq!(case.payload(&entry), fault.as_str().as_bytes());
                assert_eq!(case.entry(TraceLabel::Output, position), None);
                settled += charge.billionths();
                case.spent(&[], settled);
                case.forwarded_alone(at + 1);
            }
        }

        #[test]
        fn a_paused_store_refuses_a_model_turn_ahead_of_its_quote() {
            let mut draws = stream("a_paused_store_refuses_a_model_turn_ahead_of_its_quote");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for verb in [Verb::Model, Verb::Provider] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let handle = case.handle();
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let refused = |want: KernelError, row: &str| {
                    let seen = || {
                        (
                            handle.quotes.seen().len(),
                            handle.draws.drawn(),
                            handle.blobs.puts().len(),
                        )
                    };
                    let (before, gets) = (seen(), store_gets(&handle));
                    let (caller, destination) = (handle.records(), &rig.destination);
                    assert_refused(rig.observer(), caller, destination, want, || {
                        verb.ask(&handle, &case, &lease, &body)
                    });
                    assert_eq!(store_gets(&handle), gets + 1, "{verb:?}, {row}: one get");
                    let rule = "asks no quote, mints no id and puts no blob";
                    assert_eq!(seen(), before, "{verb:?}, {row}: the call {rule}");
                    verb.sent_alone(&case, 0);
                    case.spent(&[], 0);
                };
                rig.pause();
                refused(KernelError::Paused, "the store's pause");
                rig.put(rig.bent_store_scope(Some(rig.at())));
                refused(KernelError::Unavailable, "another shape under a pause");
                rig.put(rig.bent_store_scope(None));
                refused(KernelError::Unavailable, "another shape with no pause");
                rig.resume();
                let (resumed, _) = p5::scope_of(rig, ScopeId::STORE);
                assert_eq!(resumed.paused_at, None, "the row stands with no time");
                verb.served(&handle, &case, &lease, &body);
            }
        }

        #[test]
        fn a_pause_on_the_task_s_own_scope_refuses_no_model_turn() {
            let mut draws = stream("a_pause_on_the_task_s_own_scope_refuses_no_model_turn");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for verb in [Verb::Model, Verb::Provider] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (mut own, version) = p5::scope_of(&case.rig, case.scope);
                own.paused_at = Some(case.rig.at());
                let cap = own.budget.cap();
                case.rig.put(Record::Scope(own.clone()));
                case.observer.cap(case.scope, version + 1, cap);
                assert_eq!(p5::scope_of(&case.rig, case.scope).0, own);
                let store = case.rig.observer().get(&Key::Scope(ScopeId::STORE));
                assert_eq!(store, Ok(None), "the task's own scope alone is paused");
                verb.served(&handle, &case, &lease, &body);
            }
        }

        #[test]
        fn a_pause_behind_the_first_read_fails_a_turn_s_request_commit() {
            let mut draws = stream("a_pause_behind_the_first_read_fails_a_turn_s_request_commit");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for (verb, request) in [(Verb::Model, REQUEST_COMMIT), (Verb::Provider, 2)] {
                let lifted: Option<fn(&Rig) -> Record> = Some(|rig| rig.store_scope(None));
                let bent: Option<fn(&Rig) -> Record> = Some(|rig| rig.bent_store_scope(None));
                for (paused_before, at, then, want) in [
                    (false, request, None, KernelError::Paused),
                    (true, request, None, KernelError::Paused),
                    (false, request, lifted, KernelError::Contended),
                    (true, request, lifted, KernelError::Contended),
                    (false, request, bent, KernelError::Unavailable),
                    (false, 1, None, KernelError::Paused),
                ] {
                    let row = format!("{verb:?}, paused before {paused_before}, at {at}, {want:?}");
                    let case = Case::new(policy.clone(), ROOMY);
                    let rig = &case.rig;
                    let handle = case.handle();
                    let lease = handle.worker.lease(rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    if paused_before {
                        rig.pause();
                        rig.resume();
                    }
                    let (pause, then) = (rig.pause_hook(), then.map(|row| peer_put(rig, row(rig))));
                    before_commit(&handle.worker.store, at, move || {
                        pause();
                        if let Some(then) = then {
                            then();
                        }
                    });
                    let tried = handle.worker.hooked().commit_attempts().len();
                    let gets = store_gets(&handle);
                    assert_eq!(verb.ask(&handle, &case, &lease, &body), Err(want), "{row}");
                    let rule = "the first read and one behind the failed check";
                    assert_eq!(store_gets(&handle), gets + 2, "{row}: {rule}");
                    let ran = handle.worker.hooked().ran().before_commit;
                    assert_eq!(ran, at, "{row}: one hook a commit, the pause at the last");
                    let mut attempts = vec![Ok(()); request - 1];
                    attempts.push(Err(CommitError::Conflict(Key::Scope(ScopeId::STORE))));
                    attempts.push(Ok(()));
                    assert_eq!(
                        handle.worker.hooked().commit_attempts()[tried..],
                        attempts,
                        "{row}: the request commit fails on the store's row and the hold is settled"
                    );
                    assert_eq!(case.entry(TraceLabel::Request, 0), None, "{row}");
                    let input = case.entry(TraceLabel::Input, 0).is_some();
                    assert_eq!(
                        input,
                        matches!(verb, Verb::Model),
                        "{row}: the input stands"
                    );
                    verb.sent_alone(&case, 0);
                    case.spent(&[], 0);
                    rig.resume();
                    verb.served(&handle, &case, &lease, &body);
                    if matches!(verb, Verb::Provider) {
                        case.stores_body(0, &[&body], &body);
                        case.spent(&[], 228_000);
                    }
                }
            }
        }

        #[test]
        fn a_request_commit_planned_again_keeps_its_check_of_the_store_s_row() {
            let mut draws =
                stream("a_request_commit_planned_again_keeps_its_check_of_the_store_s_row");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for (verb, request) in [(Verb::Model, REQUEST_COMMIT), (Verb::Provider, 2)] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let ((renew, renewed), pause) =
                    (renewal(&case.handle(), &lease), case.rig.pause_hook());
                before_commit(&handle.worker.store, request, move || {
                    renew();
                    pause();
                });
                let tried = handle.worker.hooked().commit_attempts().len();
                let gets = store_gets(&handle);
                let answer = verb.ask(&handle, &case, &lease, &body);
                assert_eq!(answer, Err(KernelError::Paused), "{verb:?}");
                let rule = "no get for the new plan";
                assert_eq!(store_gets(&handle), gets + 2, "{verb:?}: {rule}");
                assert_eq!(renewed.load(Ordering::SeqCst), 1, "{verb:?}");
                let moved = [Key::Task(lease.task), Key::Scope(ScopeId::STORE)];
                let mut attempts = vec![Ok(()); request - 1];
                attempts.extend(moved.map(|key| Err(CommitError::Conflict(key))));
                attempts.push(Ok(()));
                assert_eq!(
                    handle.worker.hooked().commit_attempts()[tried..],
                    attempts,
                    "{verb:?}: the commit behind the renewal fails on the store's row"
                );
                verb.sent_alone(&case, 0);
                case.spent(&[], 0);
            }
        }

        #[test]
        fn a_provider_call_sent_before_a_pause_is_settled_and_released() {
            let mut draws = stream("a_provider_call_sent_before_a_pause_is_settled_and_released");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            let case = Case::new(policy, ROOMY);
            let handle = case.handle();
            let lease = handle.worker.lease(&case.rig, case.scope);
            handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
            let ran = case.inside_the_send(case.rig.pause_hook());
            let gets = store_gets(&handle);
            let outcome = handle.provide(&case, &lease, case.run, &body);
            let rule = "the settle and the release read no pause";
            assert_eq!(store_gets(&handle), gets + 1, "{rule}");
            let Ok(ModelOutcome::Answered { output, charge, .. }) = outcome else {
                panic!("a call sent before the pause is answered: {outcome:?}")
            };
            assert_eq!((output.len(), charge.billionths()), (32, 228_000));
            assert_eq!(ran.load(Ordering::SeqCst), 1, "the hook ran once");
            let (store, _) = p5::scope_of(&case.rig, ScopeId::STORE);
            assert!(
                store.paused_at.is_some(),
                "the store is paused at the return"
            );
            assert!(case.entry(TraceLabel::Output, 0).is_some());
            case.spent(&[], 228_000);
            case.forwarded_alone(1);
        }

        #[test]
        fn a_lease_lost_under_the_store_s_pause_answers_a_model_turn_as_lost() {
            let mut draws =
                stream("a_lease_lost_under_the_store_s_pause_answers_a_model_turn_as_lost");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for verb in [Verb::Model, Verb::Provider] {
                for want in [KernelError::LeaseLost, KernelError::TaskCancelled] {
                    let row = format!("{verb:?}, {want:?}");
                    let case = Case::new(policy.clone(), ROOMY);
                    let rig = &case.rig;
                    let (handle, peer) = (case.handle(), case.handle());
                    let lease = handle.worker.lease(rig, case.scope);
                    handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                    let taker = &peer.worker.kernel;
                    let lost = if want == KernelError::LeaseLost {
                        rig.worker_store().advance(LEASE_TERM_MS + 1);
                        taker.claim(lease.task).map(drop)
                    } else {
                        taker.cancel_task(lease.task)
                    };
                    assert_eq!(lost, Ok(()), "{row}: the lease is lost ahead of the pause");
                    rig.pause();
                    let gets = store_gets(&handle);
                    let (caller, destination) = (handle.records(), &rig.destination);
                    assert_refused(rig.observer(), caller, destination, want, || {
                        verb.ask(&handle, &case, &lease, &body)
                    });
                    let rule = "no get of the store's row";
                    assert_eq!(store_gets(&handle), gets, "{row}: {rule}");
                    verb.sent_alone(&case, 0);
                }
            }
        }

        #[test]
        fn a_read_denied_under_the_store_s_pause_answers_a_model_turn_as_denied() {
            let mut draws =
                stream("a_read_denied_under_the_store_s_pause_answers_a_model_turn_as_denied");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for verb in [Verb::Model, Verb::Provider] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let handle = case.handle();
                let lease = handle.worker.lease(rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (granted, version) = p5::scope_of(rig, case.scope);
                let (mut bare, cap) = (granted.clone(), granted.budget.cap());
                bare.authority = Authority::empty();
                rig.put(Record::Scope(bare));
                case.observer.cap(case.scope, version + 1, cap);
                rig.pause();
                let gets = store_gets(&handle);
                let (caller, destination) = (handle.records(), &rig.destination);
                let denied = KernelError::Denied(DenialKind::Read);
                assert_refused(rig.observer(), caller, destination, denied, || {
                    verb.ask(&handle, &case, &lease, &body)
                });
                let rule = "no get of the store's row";
                assert_eq!(store_gets(&handle), gets, "{verb:?}: {rule}");
                rig.put(Record::Scope(granted));
                case.observer.cap(case.scope, version + 2, cap);
                let paused = KernelError::Paused;
                assert_refused(rig.observer(), caller, destination, paused, || {
                    verb.ask(&handle, &case, &lease, &body)
                });
                let rule = "with the read granted the call reads the pause";
                assert_eq!(store_gets(&handle), gets + 1, "{verb:?}: {rule}");
                verb.sent_alone(&case, 0);
            }
        }

        #[test]
        fn a_run_with_no_checkpoint_reads_the_store_s_pause_ahead_of_its_checkpoint() {
            let mut draws =
                stream("a_run_with_no_checkpoint_reads_the_store_s_pause_ahead_of_its_checkpoint");
            let policy = policy_at_64(&mut draws);
            let body = no_text(&mut draws, 100);
            for verb in [Verb::Model, Verb::Provider] {
                let case = Case::new(policy.clone(), ROOMY);
                let rig = &case.rig;
                let handle = case.handle();
                let lease = handle.worker.lease(rig, case.scope);
                let id = run_entry_id(case.run, TraceLabel::Checkpoint, 0);
                let checkpoint = Key::TraceEntry(id);
                let reads = || {
                    let read = handle.worker.hooked().reads(&checkpoint);
                    (store_gets(&handle), read)
                };
                let (caller, destination) = (handle.records(), &rig.destination);
                rig.pause();
                let before = reads();
                let paused = KernelError::Paused;
                assert_refused(rig.observer(), caller, destination, paused, || {
                    verb.ask(&handle, &case, &lease, &body)
                });
                let rule = "one get of the store's row and none of the checkpoint";
                assert_eq!(reads(), (before.0 + 1, before.1), "{verb:?}: {rule}");
                rig.resume();
                let absent = KernelError::NotFound(checkpoint.clone());
                assert_refused(rig.observer(), caller, destination, absent, || {
                    verb.ask(&handle, &case, &lease, &body)
                });
                let rule = "behind the resume the call reads the absent checkpoint";
                assert_eq!(reads(), (before.0 + 2, before.1 + 1), "{verb:?}: {rule}");
                verb.sent_alone(&case, 0);
            }
        }
    }
}
