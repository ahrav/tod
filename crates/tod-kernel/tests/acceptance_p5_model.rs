//! The cases of `Kernel::model_call` and `Kernel::begin_run`. Each case seeds its choice stream with `TOD_SEED`
//! and its label, and draws its workload before its first write.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::model_access::{
    AnswerShape, InMemoryModelAccess, ModelAccess, ModelError, ModelFault, StopReason,
};
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::sandbox::Presence;
use tod_core::ports::secrets::{InMemorySecrets, Secret, Secrets};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, EffectKind, Event,
    EventId, EventKind, EvidenceRef, InstructionVersion, Key, ModelVersion, Operation, OperationId,
    OperationState, PayloadRef, Receipt, RunId, ScopeId, Serves, SourceId, Spend, TaskId,
    TaskState, TraceEntry, TraceId, Wait, encode,
};
use tod_core::trace::{Manifest, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

#[path = "support/p5.rs"]
#[allow(dead_code, reason = "the spend-cap support serves its own cases too")]
mod p5;

#[path = "support/p5_model.rs"]
mod p5_model;

use p5::{Logged, Observer, Worker, budget_note, new_scope, set_cap, spend_of};
use p5_model::{Blobs, entry_at, payload_of};
use support::{Hooked, Rig, Stream, assert_refused, snapshot, tod_seed, tracker, wait_on};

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
        let mut kept = None;
        let worker = Worker::with_blobs(&self.rig, &self.observer, |inner| {
            let blobs = Blobs::over(inner);
            kept = Some(blobs.clone());
            blobs
        });
        let blobs = kept.expect("the worker wrapped its blob store");
        Handle { worker, blobs }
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

/// A turn's commits, in order: the reservation, the input entry, the request entry, the output or fault
/// entry, and the settle.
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

/// The model path's refusal for a port failure of `kind`: the kind with an empty detail.
fn kind_alone(kind: PortErrorKind) -> KernelError {
    KernelError::Trace(tod_core::trace::TraceError::Port(PortError::new(kind, "")))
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

fn replace_request(
    case: &Case,
    id: TraceId,
    parts: Vec<EvidenceRef>,
    breakpoints: Vec<u64>,
    bytes: &[u8],
) -> impl FnOnce() + Send + 'static {
    let (store, blobs) = (case.rig.worker_store(), case.rig.ports.ports().blob_store);
    let (compartment, len, hash) = (
        case.compartment(),
        bytes.len() as u64,
        ContentHash::of(bytes),
    );
    move || {
        let manifest = Manifest::new(parts, breakpoints, len, hash).unwrap();
        let stored = blobs
            .put(compartment, &manifest.to_bytes().unwrap())
            .unwrap();
        let row = store
            .get(&Key::TraceEntry(id))
            .unwrap()
            .expect("the request entry stands");
        let version = row.version();
        let Record::TraceEntry(mut entry) = row.into_record() else {
            unreachable!("a trace entry under a trace key")
        };
        entry.payload_ref = PayloadRef::Stored(stored);
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Version(version));
        assert_eq!(store.commit(put), Ok(()), "the replacement commits");
    }
}

fn plant_output(case: &Case, position: u64) -> impl FnOnce() + Send + 'static {
    let mut entry = case
        .entry(TraceLabel::Input, position)
        .expect("the input stands");
    entry.id = run_entry_id(case.run, TraceLabel::Output, position);
    entry.kind = TraceLabel::Output.kind();
    let store = case.rig.worker_store();
    move || {
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        assert_eq!(store.commit(put), Ok(()), "the planted output commits");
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
            let closed = rig.correlation();
            case.open_wait(task, closed);
            let Record::Wait(mut settled) =
                rig.row(&tod_core::records::Key::Wait(closed)).into_record()
            else {
                unreachable!("a wait under a wait key")
            };
            settled.state = tod_core::records::WaitState::Completed;
            rig.put(Record::Wait(settled));
            assert!(
                closed < wait,
                "the closed wait's id sorts below the open one"
            );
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
            want.push(format!("wait {} Completed", hex(&closed.to_bytes())));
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
                let logged = case.stand_in().calls().len();
                let outcome = handle.call(&case, &lease, append).unwrap();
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
                    ModelOutcome::Answered { output: answer, .. } => {
                        assert_ne!(at, fault_at, "the placed fault fired at its turn");
                        let stored = output.expect("the output entry stands");
                        assert_eq!(case.payload(&stored), answer);
                        assert_eq!(faulted, None);
                        prefix.extend_from_slice(&answer);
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
            let destination = &handle.worker.destination;
            let (run, policy) = (case.run, &case.policy);
            let checkpoint =
                tod_core::records::Key::TraceEntry(run_entry_id(run, TraceLabel::Checkpoint, 0));
            let refusals = [
                (&stale, KernelError::LeaseLost),
                (&lease, KernelError::NotFound(checkpoint)),
            ];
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
            assert_refused(
                rig.observer(),
                caller,
                destination,
                KernelError::LeaseLost,
                || kernel.begin_run(&stale, run, &[]),
            );
            let intruder = handle.worker.lease(rig, case.scope);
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
            let first = case.quote(case.first_prefix().len() + appends[0].len());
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
            assert!(
                case.stand_in().calls().is_empty(),
                "an over-limit turn sends nothing"
            );
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (kept, store) = (seen.clone(), rig.worker_store());
            let stand_in = Arc::downgrade(case.stand_in());
            let scope = case.scope;
            case.stand_in().on_call(Box::new(move || {
                let sent = stand_in.upgrade().unwrap().calls().pop().unwrap();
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
                let version = spend_of(rig, case.scope).map_or(0, |(_, version)| version);
                let limit = if at == 0 { first } else { NO_LIMIT };
                let outcome = kernel
                    .model_call(&lease, run, policy, append, limit)
                    .unwrap();
                let moved = spend_of(rig, case.scope).unwrap().1 - version;
                assert_eq!(moved, 2, "turn {at} reserves once and settles once");
                let ModelOutcome::Answered {
                    stop: got, charge, ..
                } = outcome
                else {
                    panic!("turn {at} is answered: {outcome:?}")
                };
                assert_eq!(
                    got == StopReason::Refused,
                    at == refused_at,
                    "a refused answer is an answer"
                );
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
                let output = case.payload(&case.entry(TraceLabel::Output, position).unwrap());
                assert_eq!(
                    charge,
                    price(sent.prompt.len(), output.len()),
                    "turn {at} charges the answer's cost"
                );
                assert!(
                    charge < case.quote(sent.prompt.len()),
                    "the answer's cost is below its hold"
                );
                settled += charge.billionths();
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled.billionths()),
                    (0, settled)
                );
            }
            let seen = seen.lock().unwrap().clone();
            let calls = case.stand_in().calls();
            assert_eq!(seen.len(), turns, "the hook ran inside each call");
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
            let raced = Arc::new(Mutex::new(Vec::new()));
            let ran = raced.clone();
            before_commit(&handle.worker.store, INPUT_COMMIT, move || {
                let outcome =
                    kernel.model_call(&raced_lease, run, &raced_policy, &append, NO_LIMIT);
                let charge = outcome.as_ref().map(charge_of);
                assert!(charge.is_ok(), "the racing turn is answered: {outcome:?}");
                ran.lock().unwrap().extend(charge);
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
            let settled = row.settled.billionths() + raced[0].billionths();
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
            assert!(bytes.ends_with(&winner) && !bytes.ends_with(&lost));
            assert!(case.entry(TraceLabel::Output, position).is_some());
            assert_eq!(case.entry(TraceLabel::Input, position + 1), None);

            let moved = Case::new(case.policy.clone(), ROOMY);
            let rig = &moved.rig;
            let home = moved.compartment();
            let elsewhere = CompartmentId::of(new_scope(rig, &moved.observer, ROOMY));
            let (mut scope, version) = p5::scope_of(rig, moved.scope);
            scope.authority = scope.authority.with_read(elsewhere);
            rig.put(Record::Scope(scope));
            let roomy = Cost::from_billionths(ROOMY);
            moved.observer.cap(moved.scope, version + 1, roomy);
            let handle = moved.handle();
            let lease = handle.worker.lease(rig, moved.scope);
            type Change = Box<dyn FnOnce(&mut tod_core::records::Task) + Send>;
            let rewrite = |store: InMemoryRecordStore, task: TaskId, change: Change| {
                move || {
                    let row = store.get(&Key::Task(task)).unwrap().unwrap();
                    let version = row.version();
                    let Record::Task(mut held) = row.into_record() else {
                        unreachable!("a task under a task key")
                    };
                    change(&mut held);
                    let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
                    assert_eq!(store.commit(put), Ok(()), "the task row moves");
                }
            };
            let to =
                Box::new(move |task: &mut tod_core::records::Task| task.compartment = elsewhere);
            handle.worker.hooked().after_get(
                Key::Task(lease.task),
                rewrite(rig.worker_store(), lease.task, to),
            );
            let jobs = [(rig.correlation(), Presence::Live)];
            handle.kernel().begin_run(&lease, moved.run, &jobs).unwrap();
            let outcome = handle.call(&moved, &lease, &appends[0]).unwrap();
            assert!(matches!(outcome, ModelOutcome::Answered { .. }));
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
                    entry.compartment, elsewhere,
                    "{label:?}: the task's compartment"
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

            let fled = Case::new(case.policy.clone(), ROOMY);
            let rig = &fled.rig;
            let other = new_scope(rig, &fled.observer, ROOMY);
            let handle = fled.handle();
            let lease = handle.worker.lease(rig, fled.scope);
            handle.kernel().begin_run(&lease, fled.run, &[]).unwrap();
            let to = Box::new(move |task: &mut tod_core::records::Task| task.scope = other);
            handle.worker.hooked().after_get(
                Key::Task(lease.task),
                rewrite(rig.worker_store(), lease.task, to),
            );
            let answer = handle.call(&fled, &lease, &appends[0]);
            assert_eq!(
                answer,
                Err(KernelError::Contended),
                "the task moved under the quote"
            );
            for scope in [fled.scope, other] {
                assert!(spend_of(rig, scope).is_none(), "no scope's row took a hold");
            }
            assert!(
                fled.stand_in().calls().is_empty(),
                "the moved turn sends nothing"
            );
            assert_eq!(fled.entry(TraceLabel::Input, 0), None);

            let parked = Case::new(case.policy.clone(), ROOMY);
            let rig = &parked.rig;
            let handle = parked.handle();
            let lease = handle.worker.lease(rig, parked.scope);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &handle.worker.destination;
            let states = [
                (TaskState::Waiting, KernelError::IllegalTransition),
                (TaskState::Cancelled, KernelError::TaskCancelled),
            ];
            for (state, want) in states {
                let Record::Task(mut task) = rig.row(&Key::Task(lease.task)).into_record() else {
                    unreachable!("a task under a task key")
                };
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
            let handle = revoked.handle();
            let lease = handle.worker.lease(rig, revoked.scope);
            handle.kernel().begin_run(&lease, revoked.run, &[]).unwrap();
            handle.call(&revoked, &lease, &appends[0]).unwrap();
            let (granted, version) = p5::scope_of(rig, revoked.scope);
            let mut bare = granted.clone();
            bare.authority = tod_core::records::Authority::empty();
            rig.put(Record::Scope(bare));
            let roomy = Cost::from_billionths(ROOMY);
            revoked.observer.cap(revoked.scope, version + 1, roomy);
            let (kernel, caller) = (handle.kernel(), handle.records());
            let destination = &handle.worker.destination;
            let denied = KernelError::Denied(DenialKind::Read);
            let policy = &revoked.policy;
            assert_refused(rig.observer(), caller, destination, denied.clone(), || {
                kernel.model_call(&lease, revoked.run, policy, &appends[0], NO_LIMIT)
            });
            assert_refused(rig.observer(), caller, destination, denied, || {
                kernel.begin_run(&lease, revoked.run, &[])
            });
            assert_eq!(
                revoked.stand_in().calls().len(),
                1,
                "a revoked read sends nothing"
            );
            rig.put(Record::Scope(granted));
            revoked.observer.cap(revoked.scope, version + 2, roomy);
            handle.call(&revoked, &lease, &appends[0]).unwrap();
            let (bytes, _) = revoked.rebuilt(1);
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
            let (settler, scope) = (peer.worker.kernel.clone(), vanished.scope);
            let stand_in = Arc::downgrade(vanished.stand_in());
            vanished.stand_in().on_call(Box::new(move || {
                let sent = stand_in.upgrade().unwrap().calls().pop().unwrap();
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
        }

        #[test]
        fn model_call_survives_a_kill_at_each_commit() {
            let mut draws = stream("model_call_survives_a_kill_at_each_commit");
            let mut policy = policy(&mut draws);
            // An answer's cost then falls below its quote, so kill 5's charge tells the hold from the cost.
            policy.max_output = u32::try_from(draws.between(33, 48)).unwrap();
            let plans: Vec<KillPlan> = (1..=5)
                .map(|kill| {
                    let earlier = draws.between(0, 2);
                    let earlier = (0..earlier).map(|n| text(&mut draws, &format!("earlier {n}:")));
                    let earlier = earlier.collect();
                    let killed = text(&mut draws, &format!("killed at {kill}:"));
                    (earlier, killed, text(&mut draws, "successor:"))
                })
                .collect();
            let (mut plans_killed, mut plans_successor) = (Vec::new(), Vec::new());
            for (kill, (earlier, killed, successor)) in (1..=5).zip(plans) {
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
                    let outcome = first.call(&case, &lease, append).unwrap();
                    let ModelOutcome::Answered { output, .. } = outcome else {
                        panic!("an earlier turn is answered: {outcome:?}")
                    };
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
                rig.observer().advance(1 + kill);
                let reserved_at = rig.observer().now().unwrap();
                first
                    .records()
                    .kill_after(first.records().commits() + kill - 1);
                let answer = first.call(&case, &lease, &killed);
                assert!(first.records().killed(), "kill {kill} refused a commit");
                let unknown = kind_alone(PortErrorKind::OutcomeUnknown);
                match kill {
                    1 => assert_eq!(answer, Err(KernelError::Unavailable)),
                    2..=4 => assert_eq!(answer, Err(unknown), "kill {kill}"),
                    _ => assert_eq!(
                        answer.as_ref().map(charge_of),
                        Ok(hold),
                        "kill 5 charges the hold"
                    ),
                }
                let holds = spend_of(rig, case.scope).map_or_else(Vec::new, |(row, _)| row.holds);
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
                if kill == 1 {
                    assert!(holds.is_empty(), "a refused reservation holds nothing");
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
                let want: Vec<Cost> = if kill == 1 { vec![] } else { vec![hold] };
                assert_eq!(left, want, "kill {kill}: the dead turn's hold still counts");
            }

            let late = Case::new(policy.clone(), ROOMY);
            let (first, second) = (late.handle(), late.handle());
            let lease = first.worker.lease(&late.rig, late.scope);
            first.kernel().begin_run(&lease, late.run, &[]).unwrap();
            let (racer, raced_lease, run) = (second.worker.kernel.clone(), lease.clone(), late.run);
            let (raced_policy, successor) = (late.policy.clone(), plans_successor.clone());
            before_commit(&first.worker.store, 4, move || {
                let outcome =
                    racer.model_call(&raced_lease, run, &raced_policy, &successor, NO_LIMIT);
                assert!(outcome.is_ok(), "the next turn is served: {outcome:?}");
            });
            let answer = first.call(&late, &lease, &plans_killed);
            let refused = kind_alone(PortErrorKind::Refused);
            assert_eq!(answer, Err(refused), "the late output meets the next input");
            assert_eq!(late.stand_in().calls().len(), 2, "each turn sent once");
            assert_eq!(
                late.entry(TraceLabel::Output, 0),
                None,
                "the late output stands nowhere"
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
            first.call(&late, &lease, b"third").unwrap();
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

            let sibling = Case::new(policy.clone(), ROOMY);
            let handle = sibling.handle();
            let lease = handle.worker.lease(&sibling.rig, sibling.scope);
            handle.kernel().begin_run(&lease, sibling.run, &[]).unwrap();
            let mut orphan = sibling.entry(TraceLabel::Checkpoint, 0).unwrap();
            orphan.id = run_entry_id(sibling.run, TraceLabel::Output, 0);
            orphan.kind = TraceLabel::Output.kind();
            sibling.rig.put(Record::TraceEntry(orphan));
            let answer = handle.call(&sibling, &lease, b"orphaned");
            assert_eq!(
                answer,
                Err(KernelError::Contended),
                "an output stands without its input"
            );
            assert!(
                sibling.stand_in().calls().is_empty(),
                "the damaged slot sends nothing"
            );
            assert_eq!(sibling.entry(TraceLabel::Input, 0), None);
            assert!(
                spend_of(&sibling.rig, sibling.scope).is_none(),
                "nothing was reserved"
            );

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
            let answer = handle.call(&own, &lease, b"taken after the send");
            let refused = kind_alone(PortErrorKind::Refused);
            assert_eq!(answer, Err(refused), "a sent turn whose output id is taken");
            assert_eq!(own.stand_in().calls().len(), 1, "the turn was sent once");
            assert!(
                own.spend().holds.is_empty(),
                "the sent turn settled by its outcome"
            );

            let mixed = Case::new(policy, ROOMY);
            let handle = mixed.handle();
            let lease = handle.worker.lease(&mixed.rig, mixed.scope);
            let (kind, to) = (EffectKind::new("elsewhere").unwrap(), tracker());
            let elsewhere = CompartmentId::of(new_scope(&mixed.rig, &mixed.observer, ROOMY));
            let id = OperationId::derive(elsewhere, lease.task, Serves::Goal, &kind, &to);
            let hash = ContentHash::of(b"elsewhere");
            let at = mixed.rig.at();
            let operation = Operation::new(id, lease.task, hash, to, mixed.scope, elsewhere, at);
            mixed.rig.put(Record::Operation(operation));
            let begun = handle.kernel().begin_run(&lease, mixed.run, &[]);
            assert_eq!(
                begun,
                Err(KernelError::WrongTask),
                "a row of another compartment"
            );
            assert_eq!(mixed.entry(TraceLabel::Checkpoint, 0), None);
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
                let calls = case.stand_in().calls();
                assert_eq!(calls.len(), at + 1, "{fault:?} is shown by its logged call");
                let hold = case.quote(calls[at].prompt.len());
                let charge = fault.charge(hold);
                let want = ModelOutcome::Faulted {
                    recovery: fault.recovery(),
                    charge,
                };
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

            for leg in ["put", "get"] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                handle.kernel().begin_run(&lease, case.run, &[]).unwrap();
                let (append, kind) = if leg == "put" {
                    let detail = "a blob store's own detail";
                    handle
                        .blobs
                        .fail_put_of(&put_append, PortError::new(put_kind, detail));
                    (&put_append, put_kind)
                } else {
                    let blobs = handle.blobs.clone();
                    before_commit(&handle.worker.store, REQUEST_COMMIT, move || {
                        blobs.fail_next_get(PortError::new(get_kind, "a blob store's own detail"));
                    });
                    (&get_append, get_kind)
                };
                let answer = handle.call(&case, &lease, append);
                assert_eq!(
                    answer,
                    Err(kind_alone(kind)),
                    "the {leg} leg returns the kind alone"
                );
                let refused = handle.blobs.refused();
                let want = if leg == "put" {
                    ContentHash::of(append)
                } else {
                    let request = case
                        .entry(TraceLabel::Request, 0)
                        .expect("the request entry stands");
                    let tod_core::records::PayloadRef::Stored(manifest) = request.payload_ref
                    else {
                        panic!("a stored manifest")
                    };
                    manifest
                };
                assert_eq!(refused, [want], "the {leg} leg's fault fired at its blob");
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
                assert_eq!(case.entry(TraceLabel::Input, 0).is_some(), leg == "get");
            }

            // A failed fault write behind the send settles by the outcome, then returns the write's error.
            for fault in [ModelFault::Server, ModelFault::Throttled] {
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
                let spend = case.spend();
                assert_eq!(
                    (spend.holds.len(), spend.settled),
                    (0, fault.charge(hold)),
                    "{fault:?} settles at its charge"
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

            for leg in ["instructions", "quote"] {
                let case = Case::new(policy.clone(), ROOMY);
                let handle = case.handle();
                let lease = handle.worker.lease(&case.rig, case.scope);
                let jobs = [(case.rig.correlation(), Presence::Live)];
                handle.kernel().begin_run(&lease, case.run, &jobs).unwrap();
                let detail = "a blob store's own detail";
                let checkpoint = case.entry(TraceLabel::Checkpoint, 0).unwrap();
                let (kind, want) = if leg == "instructions" {
                    let text = &case.policy.instruction_text;
                    handle
                        .blobs
                        .fail_put_of(text, PortError::new(put_kind, detail));
                    (put_kind, ContentHash::of(text))
                } else {
                    let want = ContentHash::of(&case.payload(&checkpoint));
                    handle.blobs.fail_next_get(PortError::new(get_kind, detail));
                    (get_kind, want)
                };
                let answer = handle.call(&case, &lease, &put_append);
                assert_eq!(answer, Err(kind_alone(kind)), "the {leg} leg");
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

            for shifted in [false, true] {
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
                let (breakpoints, bytes) = if shifted {
                    (vec![2, 3], prompt)
                } else {
                    parts.push(input);
                    (vec![1, 4], [prompt, get_append.clone()].concat())
                };
                let request = run_entry_id(case.run, TraceLabel::Request, 0);
                let replace = replace_request(&case, request, parts, breakpoints, &bytes);
                let store = handle.worker.store.clone();
                before_commit(&handle.worker.store, REQUEST_COMMIT, move || {
                    store.inner().before_get(Key::TraceEntry(request), replace);
                });
                let answer = handle.call(&case, &lease, &get_append);
                let leg = if shifted {
                    "a shifted cut"
                } else {
                    "a longer request"
                };
                assert_eq!(answer, Err(KernelError::Contended), "{leg}");
                assert!(case.stand_in().calls().is_empty(), "{leg} sends nothing");
                let spend = case.spend();
                assert_eq!((spend.holds.len(), spend.settled), (0, NOTHING), "{leg}");
            }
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
            let destination = &handle.worker.destination;
            let denied = KernelError::Denied(DenialKind::Budget);
            assert_refused(rig.observer(), caller, destination, denied, || {
                handle.call(&case, &lease, &second_append)
            });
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
            for kind in RecordKind::ALL {
                for row in rig.observer().scan(kind).unwrap() {
                    let record = row.into_record();
                    assert!(
                        !found(&encode(&record).unwrap()),
                        "a stored body holds the canary"
                    );
                    assert!(
                        !found(format!("{record:?}").as_bytes()),
                        "a record's text holds the canary"
                    );
                }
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
    }
}
