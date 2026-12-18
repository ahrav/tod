//! The turn measurements distinguish bytes returned by blob reads from prompt bytes passed to
//! `ModelAccess::call`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRecovery,
    ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Record, RecordStore, Versioned};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, InstructionVersion, Key, ModelVersion,
    PayloadRef, RunId, TaskId, TraceId, TraceKind, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{Manifest, TraceContext, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, SettleOutcome, Settlement, Step, StepEnd};
use tod_kernel::{EndCause, Kernel, PassKind, RequestKind, RunLimits, Worker};
use tod_store_sqlite::HostClock;

use super::{
    Cost3, Counted, KINDS, Kind, LATE, LINE, Meter, N, PAGE, SLACK, Scratch, at, counted,
    fill_capped, scope_id, source, wait_at,
};

#[path = "past_limit.rs"]
mod past_limit;

const ROOMY: u64 = 1 << 50;
const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const RULES: usize = 256;
const APPEND: usize = 64;
const ANSWER: usize = 32;

#[derive(Clone, Default)]
struct Gauge {
    gets: Arc<AtomicU64>,
    read: Arc<AtomicU64>,
    sent: Arc<AtomicU64>,
    quoted: Arc<AtomicU64>,
    limit: Arc<AtomicU64>,
}

struct Read {
    inner: Arc<dyn BlobStore>,
    gauge: Gauge,
}

impl BlobStore for Read {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.inner.put(compartment, bytes)
    }
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let found = self.inner.get(compartment, hash);
        let len = found
            .as_ref()
            .map_or(0, |blob| blob.as_ref().map_or(0, Vec::len));
        self.gauge.gets.fetch_add(1, Ordering::Relaxed);
        self.gauge.read.fetch_add(len as u64, Ordering::Relaxed);
        found
    }
}

struct Asked {
    inner: Arc<dyn ModelAccess>,
    gauge: Gauge,
}

impl ModelAccess for Asked {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }
    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let quote = self.inner.quote(model, prompt_len, max_output);
        let billionths = quote.billionths();
        self.gauge.quoted.fetch_add(billionths, Ordering::Relaxed);
        quote
    }
    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let len = request.prompt.len() as u64;
        self.gauge.sent.fetch_add(len, Ordering::Relaxed);
        let limit = self.gauge.limit.load(Ordering::Relaxed);
        if limit != 0 && len > limit {
            return Err(ModelError::new(ModelFault::TooLong, ""));
        }
        self.inner.call(correlation, request)
    }
}

/// `gets` counts `BlobStore::get` calls and `read` the bytes they return. `sent` sums the prompt lengths passed
/// to `ModelAccess::call`, and `quoted` sums the quotes in billionths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Turn {
    store: Cost3,
    gets: u64,
    read: u64,
    sent: u64,
    quoted: u64,
}

struct Rig {
    meter: Meter,
    gauge: Gauge,
    store: Arc<Counted>,
    blobs: Arc<dyn BlobStore>,
    ports: Ports,
    kernel: Kernel,
    policy: ModelPolicy,
}

fn policy() -> ModelPolicy {
    let model = ModelVersion::new("model-1").expect("a valid model version");
    let rules = InstructionVersion::new("rules-1").expect("a valid instruction version");
    ModelPolicy::new(model, rules, vec![b'r'; RULES], ANSWER as u32)
}

fn append(turn: usize) -> Vec<u8> {
    format!("{turn:0width$}", width = APPEND).into_bytes()
}

fn answered(kernel: &Kernel, lease: &Lease, run: RunId, policy: &ModelPolicy, turn: usize) {
    let outcome = kernel.model_call(lease, run, policy, &append(turn), NO_LIMIT);
    let whole =
        matches!(&outcome, Ok(ModelOutcome::Answered { output, .. }) if output.len() == ANSWER);
    assert!(whole, "turn {turn}: {outcome:?}");
}

impl Rig {
    fn over(dir: &Path, clock: &HostClock, family: &InMemoryPorts) -> Self {
        let (meter, store, ports) = counted(dir, clock, family);
        let gauge = Gauge::default();
        let blobs: Arc<dyn BlobStore> = Arc::new(Read {
            inner: Arc::clone(&ports.blob_store),
            gauge: gauge.clone(),
        });
        let model_access = Arc::new(Asked {
            inner: Arc::clone(&ports.model_access),
            gauge: gauge.clone(),
        });
        let ports = Ports {
            blob_store: Arc::clone(&blobs),
            model_access,
            ..ports
        };
        let worker = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
        let kernel = Kernel::new(ports.clone(), worker);
        meter.take();
        Self {
            meter,
            gauge,
            store,
            blobs,
            ports,
            kernel,
            policy: policy(),
        }
    }

    fn take(&self) -> Turn {
        let read = |count: &AtomicU64| count.swap(0, Ordering::Relaxed);
        Turn {
            store: self.meter.take(),
            gets: read(&self.gauge.gets),
            read: read(&self.gauge.read),
            sent: read(&self.gauge.sent),
            quoted: read(&self.gauge.quoted),
        }
    }

    fn begin(&self, task: TaskId, draw: u128) -> (Lease, RunId) {
        let lease = self.kernel.claim(task).expect("claim");
        let run = RunId::mint(at(LATE), draw).expect("an id time inside the id range");
        self.kernel.begin_run(&lease, run, &[]).expect("begin_run");
        self.take();
        (lease, run)
    }

    fn ask(&self, lease: &Lease, run: RunId, turn: usize) -> Turn {
        answered(&self.kernel, lease, run, &self.policy, turn);
        self.take()
    }

    fn manifest(&self, request: TraceId) -> Manifest {
        let row = self.store.get(&Key::TraceEntry(request));
        let row = row.expect("the store answers").map(Versioned::into_record);
        let Some(Record::TraceEntry(entry)) = row else {
            panic!("the request entry stands");
        };
        let PayloadRef::Stored(hash) = entry.payload_ref else {
            panic!("the request entry holds a stored manifest");
        };
        let bytes = self.blobs.get(entry.compartment, &hash);
        let bytes = bytes
            .expect("the blob store answers")
            .expect("the manifest blob");
        let manifest = Manifest::from_blob(&bytes, &hash).expect("a manifest that decodes");
        self.take();
        manifest
    }
}

fn line(turn: &Turn) -> String {
    let store = &turn.store;
    format!(
        "calls {}, rows {}, steps {}, blob calls {}, blob gets {}, bytes read {}, bytes put {}, request bytes {}, quote {}",
        store.calls,
        store.rows,
        store.steps,
        store.others,
        turn.gets,
        turn.read,
        store.bytes,
        turn.sent,
        turn.quoted
    )
}

const T: usize = 12;
const TURNS: usize = 10 * T + 1;
const EACH: u64 = (APPEND + ANSWER) as u64;
const MANIFEST_STEP: u64 = 34;
const FRAME: u64 = 8;
const EARLIER_TURN: Turn = Turn {
    store: Cost3 {
        calls: 8,
        rows: 6,
        steps: 112,
        bytes: MANIFEST_STEP,
        others: 6,
    },
    gets: 6,
    read: 3 * EACH + 2 * MANIFEST_STEP,
    sent: EACH,
    quoted: EACH * InMemoryModelAccess::PRICE_IN,
};
const NONE: Turn = Turn {
    store: Cost3 {
        calls: 0,
        rows: 0,
        steps: 0,
        bytes: 0,
        others: 0,
    },
    gets: 0,
    read: 0,
    sent: 0,
    quoted: 0,
};

impl Turn {
    fn and(&self, more: &Self, times: u64) -> Self {
        Self {
            store: Cost3 {
                calls: self.store.calls + times * more.store.calls,
                rows: self.store.rows + times * more.store.rows,
                steps: self.store.steps + times * more.store.steps,
                bytes: self.store.bytes + times * more.store.bytes,
                others: self.store.others + times * more.store.others,
            },
            gets: self.gets + times * more.gets,
            read: self.read + times * more.read,
            sent: self.sent + times * more.sent,
            quoted: self.quoted + times * more.quoted,
        }
    }

    fn manifest(&self) -> u64 {
        self.store.bytes - (RULES + APPEND + ANSWER) as u64
    }
}

fn opened(case: &mut Scratch, name: &str, now: &Arc<AtomicU64>) -> (Rig, TaskId) {
    let dir = case.store(name);
    let reading = Arc::clone(now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, _] = fill_capped(&dir, &clock, &family, None, 0, ROOMY);
    (Rig::over(&dir, &clock, &family), task)
}

#[test]
fn a_turn_reads_three_times_the_run_before_it() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "model-cost-run");
    let (rig, task) = opened(&mut case, "run", &Arc::new(AtomicU64::new(LATE)));
    let (lease, run) = rig.begin(task, 1);
    let turns: Vec<Turn> = (0..TURNS).map(|turn| rig.ask(&lease, run, turn)).collect();
    each_earlier_turn_adds("turn", &turns);
    case.remove();
}

fn each_earlier_turn_adds(name: &str, turns: &[Turn]) {
    for at in [0, 1, T, 10 * T] {
        println!("model_cost: {name} {at}: {}", line(&turns[at]));
    }
    println!(
        "model_cost: each earlier turn adds: {}",
        line(&EARLIER_TURN)
    );
    let first_request = (RULES + APPEND) as u64 + LINE;
    for (at, turn) in turns.iter().enumerate() {
        let earlier = at as u64;
        assert_eq!(turn.sent, first_request + earlier * EACH, "{name} {at}");
        let listed = turns[0].manifest() + earlier * MANIFEST_STEP;
        assert!(
            turn.manifest().abs_diff(listed) <= FRAME,
            "{name} {at}: a manifest of {} bytes against {listed}",
            turn.manifest()
        );
        let Some(before) = at.checked_sub(1) else {
            continue;
        };
        let manifests = turn.manifest() + turns[before].manifest();
        let stored = turn.sent - (RULES + APPEND) as u64;
        assert_eq!(
            turn.read,
            stored + 2 * turn.sent + manifests,
            "{name} {at} reads its stored parts, its request twice and two manifests"
        );
        let expected = turns[1].and(&EARLIER_TURN, earlier - 1);
        let steps = expected.store.steps;
        assert!(
            turn.store.steps.abs_diff(steps) <= SLACK,
            "{name} {at}: {} steps against {steps}",
            turn.store.steps
        );
        let store = Cost3 {
            steps,
            bytes: expected.store.bytes,
            ..turn.store
        };
        let read = expected.read;
        let counted = Turn {
            store,
            read,
            ..*turn
        };
        assert_eq!(counted, expected, "{name} {at}");
    }
    let whole = turns.iter().fold(NONE, |sum, turn| sum.and(turn, 1));
    println!("model_cost: {TURNS} {name}s: {}", line(&whole));
    println!(
        "model_cost: {TURNS} {name}s at the first one's cost: {}",
        line(&NONE.and(&turns[0], TURNS as u64))
    );
}

struct Asks {
    asked: usize,
}

impl ScriptedPeer for Asks {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        if self.asked == TURNS {
            return PeerMove::Exit;
        }
        self.asked += 1;
        PeerMove::Ask(RunRequest::ModelCall(append(self.asked - 1)))
    }
}

#[test]
fn a_relayed_turn_grows_as_the_kernels_turn_grows() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "model-cost-relay");
    let (rig, _) = opened(&mut case, "relay", &Arc::new(AtomicU64::new(LATE)));
    let runner = Arc::new(InMemoryRunner::default());
    runner.on_submit(Box::new(|_| Box::new(Asks { asked: 0 })));
    let limits = RunLimits::new(TURNS as u32, 60_000, PAGE);
    let sources = vec![source("own")];
    let worker = Worker::new(rig.ports.clone(), runner, sources, limits).expect("a worker");
    let mut worker = worker.with_model(policy(), Cost::from_billionths(0));
    rig.take();
    let mut turns = Vec::with_capacity(TURNS);
    let ended = loop {
        let pass = worker.pass();
        let cost = rig.take();
        match pass.did {
            PassKind::Relayed(turn) => {
                assert_eq!(turn.request, RequestKind::ModelCall);
                assert_eq!(turn.refused, None, "relayed turn {}", turns.len());
                turns.push(cost);
            }
            PassKind::Ended(cause) => break cause,
            PassKind::Idle | PassKind::Claimed | PassKind::Started | PassKind::Quiet => {}
        }
    };
    assert_eq!(
        ended,
        EndCause::PeerGone,
        "the run ends behind its last turn"
    );
    assert_eq!(turns.len(), TURNS, "each request of the run is relayed");
    each_earlier_turn_adds("relayed turn", &turns);
    case.remove();
}

const WAKES: usize = 257;

fn park(rig: &Rig, lease: &Lease, draw: u128, now: &AtomicU64) {
    let context = rig.kernel.wake_context(lease.task).expect("wake_context");
    let wait = wait_at(draw, now.load(Ordering::Relaxed) + 1_000);
    let id = wait.correlation_id;
    let events = context.pending_events;
    let park = Step::new(events, vec![wait], Vec::new(), StepEnd::Park);
    rig.kernel
        .commit_step(lease, park)
        .expect("the parking step");
    now.fetch_add(2_000, Ordering::Relaxed);
    let settled = rig.kernel.settle_wait(id, Settlement::Timeout);
    assert_eq!(settled, Ok(SettleOutcome::Settled), "the wait {draw}");
    rig.take();
}

const LIMIT_LINES: usize = 64;
const PAST: usize = 8;
const TOO_LONG: ModelOutcome = ModelOutcome::Faulted {
    recovery: ModelRecovery::Compact,
    charge: Cost::from_billionths(0),
};

#[test]
fn a_task_past_the_models_limit_gets_no_answer_in_any_later_run() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "model-cost-limit");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, task) = opened(&mut case, "limit", &now);
    let limit = (RULES + APPEND) as u64 + LINE * LIMIT_LINES as u64;
    rig.gauge.limit.store(limit, Ordering::Relaxed);
    println!("model_cost: the model port answers a prompt over {limit} bytes as too long");
    for wake in 0..=LIMIT_LINES + PAST {
        let draw = 1_000 + wake as u128;
        let (lease, run) = rig.begin(task, draw);
        let ask = |turn| {
            let asked = rig
                .kernel
                .model_call(&lease, run, &rig.policy, &append(turn), NO_LIMIT);
            (asked, rig.take())
        };
        let (outcome, first) = ask(0);
        if wake <= LIMIT_LINES {
            let whole = matches!(outcome, Ok(ModelOutcome::Answered { .. }));
            assert!(whole, "wake {wake}: {outcome:?}");
        } else {
            assert_eq!(outcome, Ok(TOO_LONG), "wake {wake}");
            let (again, second) = ask(1);
            assert_eq!(again, Ok(TOO_LONG), "wake {wake}: a second turn");
            assert_eq!(second.sent, first.sent + APPEND as u64, "wake {wake}");
            println!(
                "model_cost: wake {wake}: too long: {}; a second turn: request bytes {}",
                line(&first),
                second.sent
            );
        }
        park(&rig, &lease, draw, &now);
    }
    case.remove();
}

#[test]
fn a_first_turn_carries_a_line_for_each_wait_its_task_settled() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "model-cost-life");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, task) = opened(&mut case, "life", &now);
    let mut turns = Vec::with_capacity(WAKES);
    for wake in 0..WAKES {
        let draw = 1_000 + wake as u128;
        let (lease, run) = rig.begin(task, draw);
        let turn = rig.ask(&lease, run, 0);
        let lines = LINE * wake.max(1) as u64;
        let sent = (RULES + APPEND) as u64 + lines;
        assert_eq!(turn.sent, sent, "wake {wake}: a line for each settled wait");
        let read = lines + 2 * sent + turn.manifest();
        assert_eq!(
            turn.read, read,
            "wake {wake}: the checkpoint is read thrice"
        );
        turns.push(turn);
        park(&rig, &lease, draw, &now);
    }
    for (wake, turn) in turns.iter().enumerate() {
        if wake % 64 == 0 {
            println!("model_cost: wake {wake}: the first turn: {}", line(turn));
        }
    }
    let whole = turns.iter().fold(NONE, |sum, turn| sum.and(turn, 1));
    println!("model_cost: {WAKES} wakes of one turn: {}", line(&whole));
    println!(
        "model_cost: {WAKES} wakes of one turn at the first wake's cost: {}",
        line(&NONE.and(&turns[0], WAKES as u64))
    );
    case.remove();
}

fn verbs(case: &mut Scratch, name: &str, grown: Option<Kind>) -> Vec<(&'static str, Turn)> {
    let dir = case.store(name);
    let clock: HostClock = Arc::new(|| at(LATE));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let [task, _] = fill_capped(&dir, &clock, &family, grown, N, ROOMY);
    let rig = Rig::over(&dir, &clock, &family);
    let (lease, run) = rig.begin(task, 1);
    let first = rig.ask(&lease, run, 0);
    let second = rig.ask(&lease, run, 1);
    let home = CompartmentId::of(scope_id());
    let context = TraceContext::new(task, run, Cost::from_billionths(0), scope_id(), home);
    let kind = TraceKind::new("note").expect("a valid label");
    let payload = TracePayload::Bytes(b"a note".to_vec());
    let kernel = &rig.kernel;
    kernel
        .record_trace(&context, kind, payload)
        .expect("record_trace");
    let traced = rig.take();
    let request = run_entry_id(run, TraceLabel::Request, 1);
    let manifest = rig.manifest(request);
    kernel
        .record_model_request(&context, &manifest)
        .expect("record_model_request");
    let recorded = rig.take();
    let prompt = kernel.rebuild_prompt(request).expect("rebuild_prompt");
    let rebuilt = rig.take();
    assert_eq!(
        prompt.bytes().len() as u64,
        second.sent,
        "the second request"
    );
    vec![
        ("model_call, first turn", first),
        ("model_call, second turn", second),
        ("record_trace", traced),
        ("record_model_request", recorded),
        ("rebuild_prompt", rebuilt),
    ]
}

fn pair(a: &Turn, b: &Turn) -> String {
    let (from, to) = (&a.store, &b.store);
    format!(
        "calls {} -> {}, rows {} -> {}, steps {} -> {}, blob calls {} -> {}, blob gets {} -> {}, bytes read {} -> {}, bytes put {} -> {}, request bytes {} -> {}, quote {} -> {}",
        from.calls,
        to.calls,
        from.rows,
        to.rows,
        from.steps,
        to.steps,
        from.others,
        to.others,
        a.gets,
        b.gets,
        a.read,
        b.read,
        from.bytes,
        to.bytes,
        a.sent,
        b.sent,
        a.quoted,
        b.quoted
    )
}

const WAIT_LINE: u64 = 4 + 32 + 9 + 3;
const OPERATION_LINE: u64 = 9 + 64 + 9 + 3;
const LISTED: [(Kind, u64); 2] = [
    (Kind::TaskWaits, WAIT_LINE),
    (Kind::TaskOperations, OPERATION_LINE),
];
const CARRY: [&str; 4] = [
    "model_call, first turn",
    "model_call, second turn",
    "record_model_request",
    "rebuild_prompt",
];

#[test]
fn a_model_verb_costs_alike_after_ten_times_the_rows_its_checkpoint_leaves_out() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "model-cost-kinds");
    let base = verbs(&mut case, "base", None);
    let more = 9 * N as u64;
    let mut grows = Vec::new();
    for (n, kind) in KINDS.into_iter().enumerate() {
        let grown = verbs(&mut case, &format!("grown-{n}"), Some(kind));
        let listed = LISTED.iter().find(|(listed, _)| *listed == kind);
        for ((verb, a), (_, b)) in base.iter().zip(&grown) {
            println!("model_cost: {kind:?}: {verb}: {}", pair(a, b));
            let steps = a.store.steps.abs_diff(b.store.steps) <= SLACK;
            let store = Cost3 {
                steps: a.store.steps,
                ..b.store
            };
            if steps && (Turn { store, ..*b }) == *a {
                continue;
            }
            grows.push((*verb, kind));
            let Some((_, line)) = listed else {
                continue;
            };
            let (sent, read) = (b.sent - a.sent, b.read - a.read);
            println!(
                "model_cost: {kind:?}: {verb}: each listed row adds {} request bytes and {} bytes read",
                sent / more,
                read / more
            );
            let carried = if verb.starts_with("model_call") {
                [more * line, 3 * more * line]
            } else {
                [0, more * line]
            };
            assert_eq!([sent, read], carried, "{kind:?}: {verb}");
        }
    }
    let carried = LISTED
        .iter()
        .flat_map(|(kind, _)| CARRY.map(|verb| (verb, *kind)));
    assert_eq!(grows, carried.collect::<Vec<_>>(), "the cells that grow");
    case.remove();
}

#[cfg(feature = "blob-fs")]
mod disk {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    use tod::stores::{BLOBS, RECORDS, Scratch};
    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{CompartmentId, RunId, WorkerId};
    use tod_kernel::Kernel;
    use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

    use super::{
        APPEND, Asked, EACH, Gauge, LATE, LINE, ROOMY, RULES, T, TURNS, answered, at, fill_capped,
        policy, scope_id,
    };

    const AROUND: usize = 4;

    fn file_len(path: &Path) -> u64 {
        fs::metadata(path).expect("the store's file").len()
    }

    fn median_around(times: &[u128], at: usize) -> u128 {
        let from = at.saturating_sub(AROUND);
        let mut window = times[from..=at + AROUND].to_vec();
        window.sort_unstable();
        window[window.len() / 2]
    }

    #[test]
    fn the_on_disk_stores_send_each_request_at_its_counted_length() {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let case = Scratch::new(root, "model-cost-disk").expect("a new scratch directory");
        let (records, blobs) = (case.path().join(RECORDS), case.path().join(BLOBS));
        let clock: HostClock = Arc::new(|| at(LATE));
        let family = InMemoryPorts::new(0);
        family.clock().set(at(LATE));
        let [task, _] = fill_capped(&records, &clock, &family, None, 0, ROOMY);
        let record_store = SqliteStore::open(&records, clock).expect("open the store");
        let blob_store = FsBlobStore::create(&blobs, Durability::Full).expect("a blob store");
        let gauge = Gauge::default();
        let held = family.ports();
        let model_access = Arc::new(Asked {
            inner: Arc::clone(&held.model_access),
            gauge: gauge.clone(),
        });
        let ports = Ports {
            record_store: Arc::new(record_store),
            blob_store: Arc::new(blob_store),
            model_access,
            ..held
        };
        let worker = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
        let kernel = Kernel::new(ports, worker);
        let lease = kernel.claim(task).expect("claim");
        let run = RunId::mint(at(LATE), 1).expect("an id time inside the id range");
        kernel.begin_run(&lease, run, &[]).expect("begin_run");
        let policy = policy();
        let first_request = (RULES + APPEND) as u64 + LINE;
        let mut times = Vec::with_capacity(TURNS);
        for turn in 0..TURNS {
            let started = Instant::now();
            answered(&kernel, &lease, run, &policy, turn);
            times.push(started.elapsed().as_micros());
            let sent = gauge.sent.swap(0, Ordering::Relaxed);
            assert_eq!(sent, first_request + turn as u64 * EACH, "turn {turn}");
        }
        for at in [AROUND, T, 10 * T - AROUND] {
            println!(
                "model_cost: on disk: turn {at}: median {} us of the {} turns around it",
                median_around(&times, at),
                2 * AROUND + 1
            );
        }
        let whole: u128 = times.iter().sum();
        println!("model_cost: on disk: {TURNS} turns: {whole} us");
        drop(kernel);
        let home = CompartmentId::of(scope_id());
        let scope: String = home
            .scope()
            .to_bytes()
            .iter()
            .fold(String::new(), |hex, byte| hex + &format!("{byte:02x}"));
        println!(
            "model_cost: on disk: {TURNS} turns leave {} bytes in the blob store's file and {} in the record store's",
            file_len(&blobs.join(scope + ".db")),
            file_len(&records.join(FILE_NAME))
        );
        case.remove_stores(case.path(), &[home])
            .expect("the case's stores are removed");
    }
}
