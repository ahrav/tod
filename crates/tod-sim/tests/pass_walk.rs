//! The seed determines one task's initial wait and operation states and schedules actions during the
//! worker's waking pass. The worker runs over the simulation's port wrappers. A second handle performs each
//! scheduled action before a drawn port call of the pass. After the pass the case reads the record and checks
//! the four rules of `RULES`. The engine places an action by the ordinal of the worker's port call alone.
//!
//! Replay one seed with
//! `TOD_SEED=<seed> TOD_WALKS=1 cargo test -p tod-sim --test pass_walk -- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard};

use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryKey,
    DestinationId, EffectKind, EventKind, InstructionVersion, Key, ModelVersion, Operation,
    OperationId, OperationState, PayloadRef, Scope, ScopeId, SourceCursor, SourceId, TaskId,
    TaskState, Timestamp, TraceId, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::TraceLabel;
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, Lease, ModelPolicy, Settlement, Step, StepEnd, ToolRequest,
    WaitRequest,
};
use tod_kernel::{Kernel, PassKind, RunLimits, Worker};
use tod_sim::ports::{
    Call, Engine, Grant, Keys, Method, OperationPut, Outcome, Probe, SlotId, Verb, hold, slot_ports,
};

const START: u64 = 1_700_000_000_000;
const FAR_MS: u64 = 1 << 40;
const WORKER: SlotId = SlotId(0);
const SETUP: SlotId = SlotId(1);
const FRESH: SlotId = SlotId(2);

const SEEDS: u64 = 4096;

const ONE_LINE: usize = 0;
const OPEN_LISTED: usize = 1;
const RECONCILED: usize = 2;
const ENDED_CLEAN: usize = 3;
const TAKEN_UP: usize = 4;

const RULES: [(&str, &str); 5] = [
    (
        "one line a row",
        "Each pair of kind word and id stands on at most one line of a stored checkpoint.",
    ),
    (
        "each open row listed",
        "The run's checkpoint lists each wait and each operation of the task that is open at both the start \
         and the end of the pass, and each wait or operation line gives a state its row held inside the \
         pass.",
    ),
    (
        "no run ahead of a reconcile",
        "When a pass starts a run, each operation of the task that stood Dispatched or Unknown at the pass's \
         start with its write held by the destination is stored Confirmed, and its checkpoint line says \
         Confirmed.",
    ),
    (
        "an ended wake wrote nothing",
        "A pass that ends its wake before a run starts leaves the stored checkpoints and the runner's runs \
         as they were, and its commits put operations it confirms from a write the destination held at the \
         pass's start, the entries of those outcomes, and the task's row where the pass renewed the lease.",
    ),
    (
        "an ended wake is taken up again",
        "Behind a pass that ended its wake, once the lease has lapsed, a fresh worker claims the task and \
         its next pass starts a run whose checkpoint keeps the first three rules; a cancelled task stays \
         unclaimed.",
    ),
];

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

/// `Stream` seeds SplitMix64 with a mix of `seed` and the label bytes.
struct Stream(u64);

impl Stream {
    fn new(seed: u64, label: &str) -> Self {
        let mixed = label
            .bytes()
            .fold(seed ^ 0x9e37_79b9_7f4a_7c15, |state, byte| {
                state.wrapping_mul(0x0100_0000_01b3) ^ u64::from(byte)
            });
        Self(mixed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// The first five acts change the task's rows through the second handle. `FailCall` fails the selected port
/// call before its effect. `Crash` causes the selected port call and all subsequent calls by the worker to
/// fail. `LostAnswer` applies the commit but reports unavailability to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Act {
    Settle,
    Cancel,
    PutTask,
    Receipt,
    WaitLands,
    FailCall,
    Crash,
    LostAnswer,
}

#[derive(Debug, Clone)]
struct Fired {
    at: u64,
    act: Act,
    method: Method,
    did: String,
}

#[derive(Default)]
struct Watch {
    armed: bool,
    calls: u64,
    plan: Vec<(u64, Act, u64)>,
    fired: Vec<Fired>,
    commits: Vec<(Vec<Key>, Vec<OperationPut>)>,
    shots: Vec<Rows>,
    drop_outcome: bool,
    delivered: bool,
}

#[derive(Default)]
struct Hand {
    watch: Mutex<Watch>,
    other: Mutex<Option<Other>>,
}

impl Hand {
    fn watch(&self) -> MutexGuard<'_, Watch> {
        hold(&self.watch, "the walk's watch")
    }

    fn setup_grant(&self, call: &Call) -> Grant {
        let mut watch = self.watch();
        match call.method {
            Method::Deliver => watch.delivered = watch.drop_outcome,
            Method::Commit if watch.delivered => return Grant::FailBefore,
            _ => {}
        }
        Grant::Proceed
    }

    fn due(&self) -> Vec<(u64, Act, u64)> {
        let mut watch = self.watch();
        if !watch.armed {
            return Vec::new();
        }
        watch.calls += 1;
        let now = watch.calls;
        let plan = std::mem::take(&mut watch.plan);
        let (due, later) = plan.into_iter().partition(|(at, ..)| *at == now);
        watch.plan = later;
        due
    }
}

impl Engine for Hand {
    fn before(&self, slot: SlotId, call: &Call) -> Grant {
        if slot == SETUP {
            return self.setup_grant(call);
        }
        let mut grant = Grant::Proceed;
        for (at, act, pick) in self.due() {
            let asked = match act {
                Act::FailCall => Some(Grant::FailBefore),
                Act::Crash => Some(Grant::Crash),
                Act::LostAnswer => Some(Grant::ApplyAndFail),
                _ => None,
            };
            let did = match asked {
                Some(asked) if call.method.allows(asked) => {
                    grant = asked;
                    "granted".to_owned()
                }
                Some(_) => "outside the method's grants".to_owned(),
                None => {
                    let other = hold(&self.other, "the walk's second handle");
                    let acted = other.as_ref().map(|other| {
                        let did = other.act(act, pick);
                        (did, rows(&other.host, other.task))
                    });
                    let (did, shot) = acted.unwrap_or_default();
                    self.watch().shots.push(shot);
                    did
                }
            };
            let method = call.method;
            self.watch().fired.push(Fired {
                at,
                act,
                method,
                did,
            });
        }
        grant
    }

    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome) {
        let mut watch = self.watch();
        let applied = call.method == Method::Commit && *outcome == Outcome::Done;
        if slot == WORKER && watch.armed && applied {
            let keys = match &call.keys {
                Keys::Puts(keys) => keys.clone(),
                _ => Vec::new(),
            };
            watch.commits.push((keys, call.operations.clone()));
        }
    }

    fn start(&self, _slot: SlotId, _verb: &Verb, _lease: Option<&Lease>) {}

    fn end(&self, _slot: SlotId, _verb: &Verb, _probe: Option<&Probe>) {}

    fn local(&self, _slot: SlotId) -> bool {
        true
    }
}

fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a valid name")
}

fn scope_id() -> ScopeId {
    ScopeId::mint(at(START), 1).expect("an id time inside the id range")
}

fn records(host: &InMemoryPorts, kind: RecordKind) -> Vec<Record> {
    let rows = host.record_store().scan(kind);
    let rows = rows.expect("the in-memory store answers a scan");
    rows.into_iter().map(|row| row.into_record()).collect()
}

fn waits_of(host: &InMemoryPorts, task: TaskId) -> Vec<Wait> {
    let rows = records(host, RecordKind::Wait).into_iter();
    let own = rows.filter_map(|row| match row {
        Record::Wait(wait) if wait.task == task => Some(wait),
        _ => None,
    });
    own.collect()
}

fn operations_of(host: &InMemoryPorts, task: TaskId) -> Vec<Operation> {
    let rows = records(host, RecordKind::Operation).into_iter();
    let own = rows.filter_map(|row| match row {
        Record::Operation(operation) if operation.task == task => Some(operation),
        _ => None,
    });
    own.collect()
}

fn is_sent(state: OperationState) -> bool {
    matches!(state, OperationState::Dispatched | OperationState::Unknown)
}

fn chosen<T>(items: &[T], pick: u64) -> Option<&T> {
    let count = u64::try_from(items.len()).ok().filter(|count| *count > 0)?;
    items.get(usize::try_from(pick % count).ok()?)
}

struct Other {
    kernel: Kernel,
    host: Arc<InMemoryPorts>,
    task: TaskId,
}

impl Other {
    fn act(&self, act: Act, pick: u64) -> String {
        let store = self.host.record_store();
        let now = store.now().expect("the in-memory store answers its clock");
        match act {
            Act::Settle => {
                let waits = waits_of(&self.host, self.task).into_iter();
                let due =
                    waits.filter(|wait| wait.state == WaitState::Open && wait.deadline <= now);
                let due: Vec<CorrelationId> = due.map(|wait| wait.correlation_id).collect();
                let Some(id) = chosen(&due, pick) else {
                    return "no due wait".to_owned();
                };
                format!("{:?}", self.kernel.settle_wait(*id, Settlement::Timeout))
            }
            Act::Cancel => format!("{:?}", self.kernel.cancel_task(self.task)),
            Act::PutTask => {
                let row = store.get(&Key::Task(self.task));
                let row = row.expect("the in-memory store answers a read");
                let row = row.expect("the task's row");
                let version = row.version();
                let put = Transaction::new().put(row.into_record(), Expect::Version(version));
                format!("{:?}", store.commit(put))
            }
            Act::Receipt => {
                let rows = operations_of(&self.host, self.task).into_iter();
                let sent: Vec<Operation> = rows.filter(|row| is_sent(row.state)).collect();
                let Some(row) = chosen(&sent, pick) else {
                    return "no sent operation".to_owned();
                };
                let writes = self.host.destination().writes(&tracker());
                let held = writes.iter().find(|write| write.operation_id() == row.id);
                let (receipt, how) = match held {
                    Some(write) => (write.receipt().clone(), "a held write"),
                    None => {
                        let late = self.host.destination().deliver(row, b"payload");
                        let late = late.expect("the in-memory destination takes a write");
                        (late, "a late write")
                    }
                };
                let recorded = self.kernel.record_receipt(row.id, receipt);
                format!("{how}: {recorded:?}")
            }
            Act::WaitLands => {
                let id = CorrelationId::mint(at(START), 5_000 + u128::from(pick));
                let id = id.expect("an id time inside the id range");
                let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let scope = scope_id();
                let home = CompartmentId::of(scope);
                let far = at(START + FAR_MS);
                let wait = Wait::new(id, self.task, trigger, far, rule, scope, home, now);
                let put = Transaction::new().put(Record::Wait(wait), Expect::Absent);
                format!("{:?}", store.commit(put))
            }
            Act::FailCall | Act::Crash | Act::LostAnswer => String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Rows {
    waits: BTreeMap<CorrelationId, WaitState>,
    operations: BTreeMap<OperationId, OperationState>,
    held: BTreeSet<OperationId>,
    checkpoints: BTreeMap<TraceId, (CompartmentId, ContentHash)>,
}

fn rows(host: &InMemoryPorts, task: TaskId) -> Rows {
    let waits = waits_of(host, task).into_iter();
    let operations = operations_of(host, task).into_iter();
    let writes = host.destination().writes(&tracker());
    let kind = TraceLabel::Checkpoint.kind();
    let entries = records(host, RecordKind::TraceEntry).into_iter();
    let checkpoints = entries.filter_map(|row| match row {
        Record::TraceEntry(entry) if entry.task == task && entry.kind == kind => {
            match entry.payload_ref {
                PayloadRef::Stored(hash) => Some((entry.id, (entry.compartment, hash))),
                PayloadRef::Fetchable { .. } => None,
            }
        }
        _ => None,
    });
    Rows {
        waits: waits
            .map(|wait| (wait.correlation_id, wait.state))
            .collect(),
        operations: operations.map(|row| (row.id, row.state)).collect(),
        held: writes.iter().map(|write| write.operation_id()).collect(),
        checkpoints: checkpoints.collect(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

type Line = (String, String, String);
type Broken = Vec<(usize, String)>;
type States = BTreeMap<(&'static str, String), Vec<String>>;

fn states(shots: &[Rows]) -> States {
    let mut held = States::new();
    for rows in shots {
        for (id, state) in &rows.waits {
            let key = ("wait", hex(&id.to_bytes()));
            held.entry(key).or_default().push(format!("{state:?}"));
        }
        for (id, state) in &rows.operations {
            let key = ("operation", hex(id.as_bytes()));
            held.entry(key).or_default().push(format!("{state:?}"));
        }
    }
    held
}

fn checkpoint_lines(
    host: &InMemoryPorts,
    before: &Rows,
    after: &Rows,
) -> Result<Vec<Line>, String> {
    let fresh = |id: &&TraceId| !before.checkpoints.contains_key(*id);
    let new: Vec<&TraceId> = after.checkpoints.keys().filter(fresh).collect();
    let [id] = new[..] else {
        return Err(format!("a started run stored {} checkpoints", new.len()));
    };
    let (home, hash) = after.checkpoints[id];
    let bytes = host.ports().blob_store.get(home, &hash);
    let bytes = bytes.expect("the in-memory blob store answers a read");
    let bytes = bytes.ok_or_else(|| "the checkpoint's blob is absent".to_owned())?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().map(|line| {
        let mut words = line.split(' ').map(str::to_owned);
        let mut word = || words.next().unwrap_or_default();
        (word(), word(), word())
    });
    Ok(lines.collect())
}

/// `shots` holds the task's rows at the start of the pass, after each act of the second handle and at the end
/// of the pass, in that order.
fn judge_started(host: &InMemoryPorts, shots: &[Rows], checked: &mut [u64; 5]) -> Broken {
    let (Some(before), Some(after)) = (shots.first(), shots.last()) else {
        return Vec::new();
    };
    let lines = match checkpoint_lines(host, before, after) {
        Ok(lines) => lines,
        Err(text) => return vec![(OPEN_LISTED, text)],
    };
    let mut broken = Vec::new();
    let mut seen = BTreeSet::new();
    for (kind, id, _) in &lines {
        checked[ONE_LINE] += 1;
        if !seen.insert((kind, id)) {
            broken.push((ONE_LINE, format!("{kind} {id} stands on two lines")));
        }
    }
    let held = states(shots);
    let ends = states(&[before.clone(), after.clone()]);
    let listed = |kind: &str, id: &str| -> Vec<&str> {
        let own = lines.iter().filter(|line| line.0 == kind && line.1 == id);
        own.map(|line| line.2.as_str()).collect()
    };
    let open = |state: &String| {
        matches!(
            state.as_str(),
            "Open" | "Intended" | "Dispatched" | "Unknown"
        )
    };
    for ((kind, id), row) in &ends {
        if row.len() != 2 || !row.iter().all(open) {
            continue;
        }
        checked[OPEN_LISTED] += 1;
        let lines = listed(kind, id);
        let inside = &held[&(*kind, id.clone())];
        if !lines.iter().any(|line| inside.iter().any(|at| at == line)) {
            let text = format!("the open {kind} {id} stood {inside:?} and has the lines {lines:?}");
            broken.push((OPEN_LISTED, text));
        }
    }
    for (kind, id, state) in &lines {
        let word = match kind.as_str() {
            "wait" => "wait",
            "operation" => "operation",
            _ => continue,
        };
        let row = held.get(&(word, id.clone()));
        if !row.is_some_and(|row| row.contains(state)) {
            let text = format!("the line {kind} {id} {state} names a row that stood {row:?}");
            broken.push((OPEN_LISTED, text));
        }
    }
    for (id, state) in &before.operations {
        if !is_sent(*state) || !before.held.contains(id) {
            continue;
        }
        let name = hex(id.as_bytes());
        checked[RECONCILED] += 1;
        let end = after.operations.get(id);
        let lines = listed("operation", &name);
        let confirmed = end == Some(&OperationState::Confirmed);
        if !confirmed || lines.iter().any(|line| *line != "Confirmed") {
            let text = format!(
                "the operation {name} stood {state:?} with its write held; behind the started run it stands \
                 {end:?} with the lines {lines:?}"
            );
            broken.push((RECONCILED, text));
        }
    }
    broken
}

type Commits = [(Vec<Key>, Vec<OperationPut>)];

fn judge_ended(
    before: &Rows,
    after: &Rows,
    task: TaskId,
    ended: (usize, bool),
    commits: &Commits,
) -> Broken {
    let (runs, renewed) = ended;
    let mut broken = Vec::new();
    let fresh = |id: &&TraceId| !before.checkpoints.contains_key(*id);
    let new = after.checkpoints.keys().filter(fresh).count();
    if new > 0 {
        broken.push((
            ENDED_CLEAN,
            format!("the ended wake stored {new} checkpoints"),
        ));
    }
    if runs > 0 {
        broken.push((ENDED_CLEAN, format!("the ended wake submitted {runs} runs")));
    }
    for (keys, operations) in commits {
        let confirms = |id: &OperationId| {
            let confirmed = OperationState::Confirmed;
            let put = operations
                .iter()
                .any(|put| put.id == *id && put.state == confirmed);
            put && before.held.contains(id)
        };
        let outcome = operations.iter().any(|put| confirms(&put.id));
        for key in keys {
            let fits = match key {
                Key::Operation(id) => confirms(id),
                Key::TraceEntry(_) => outcome,
                Key::Task(id) => renewed && *id == task,
                _ => false,
            };
            if !fits {
                broken.push((ENDED_CLEAN, format!("the ended wake put {key:?}")));
            }
        }
    }
    broken
}

struct Leaves;

impl ScriptedPeer for Leaves {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        PeerMove::Exit
    }
}

struct Asks(u8, TaskId);

fn asks_model() -> bool {
    std::env::var("TOD_PROBE_ASK").is_ok_and(|asked| asked == "model")
}

fn first_request(task: TaskId) -> RunRequest {
    let asked = std::env::var("TOD_PROBE_ASK").unwrap_or_default();
    match asked.as_str() {
        "read" => RunRequest::Read(Key::Task(task)),
        "keys" => RunRequest::RowKeys { after: None },
        "effect" => {
            let kind = EffectKind::new("late").expect("a valid label");
            let effect = EffectRequest::new(kind, tracker(), b"payload".to_vec());
            RunRequest::RequestEffect(effect)
        }
        "tool" => RunRequest::RunTool(ToolRequest::new(b"job".to_vec())),
        "model" => RunRequest::ModelCall(b"turn".to_vec()),
        _ => RunRequest::WakeContext,
    }
}

impl ScriptedPeer for Asks {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        self.0 += 1;
        match self.0 {
            1 => PeerMove::Ask(first_request(self.1)),
            2 => {
                let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let wait = WaitRequest::new(mint_wait(9_000), trigger, at(START + FAR_MS), rule);
                PeerMove::Ask(RunRequest::RegisterWait(wait))
            }
            _ => PeerMove::Exit,
        }
    }
}

struct World {
    host: Arc<InMemoryPorts>,
    hand: Arc<Hand>,
    runner: Arc<InMemoryRunner>,
    worker: Worker,
    task: TaskId,
    renews: bool,
}

/// The store's time of the worker's seeking pass: the setup's lease has lapsed by then.
const SEEK: u64 = START + 2_000 + LEASE_TERM_MS;

fn mint_wait(draw: u128) -> CorrelationId {
    CorrelationId::mint(at(START), draw).expect("an id time inside the id range")
}

fn setup_rows(draw: &mut Stream, host: &InMemoryPorts, hand: &Hand, setup: &Kernel, task: TaskId) {
    let lease = setup.claim(task).expect("claim");
    let context = setup.wake_context(task).expect("wake_context");
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut waits = vec![WaitRequest::new(
        mint_wait(999),
        trigger,
        at(START + FAR_MS),
        rule,
    )];
    let mut timed_out = Vec::new();
    for n in 0..draw.below(7) {
        let id = mint_wait(1_000 + u128::from(n));
        let deadline = match draw.below(5) {
            0 | 1 => START + FAR_MS,
            2 => SEEK + 500,
            3 => {
                timed_out.push(id);
                START + 10
            }
            _ => START + 10,
        };
        waits.push(WaitRequest::new(id, trigger, at(deadline), rule));
    }
    let onward = Step::new(context.pending_events, waits, Vec::new(), StepEnd::Continue);
    setup.commit_step(&lease, onward).expect("the first step");
    for n in 0..draw.below(7) {
        let kind = EffectKind::new(&format!("send-{n}")).expect("a valid label");
        let request = EffectRequest::new(kind, tracker(), b"payload".to_vec());
        let id = setup
            .request_effect(&lease, request)
            .expect("request_effect");
        match draw.below(5) {
            0 => continue,
            1 => {}
            2 => hand.watch().drop_outcome = true,
            3 => host.destination().lose_next_response(),
            _ => host.destination().drop_next_request(),
        }
        drop(setup.dispatch(&lease, id));
        let mut watch = hand.watch();
        (watch.drop_outcome, watch.delivered) = (false, false);
    }
    host.record_store().set(at(START + 1_000));
    for id in timed_out {
        let settled = setup.settle_wait(id, Settlement::Timeout);
        assert!(settled.is_ok(), "the setup settles a due wait: {settled:?}");
    }
}

fn world(seed: u64) -> World {
    let mut draw = Stream::new(seed, "world");
    let host = Arc::new(InMemoryPorts::new(seed));
    host.record_store().set(at(START));
    host.clock().set(at(START));
    let scope = scope_id();
    let home = CompartmentId::of(scope);
    let own = SourceId::new("own").expect("a valid source");
    let authority = Authority::empty().with_read(home).with_publish(tracker());
    let budget = Budget::capped_at(Cost::from_billionths(if asks_model() {
        1 << 40
    } else {
        1
    }));
    let scope_row = Scope::new(scope, authority, budget, home, at(START));
    let cursor = SourceCursor::new(own.clone(), 60_000, scope, home, at(START));
    let first = Transaction::new()
        .put(Record::Scope(scope_row), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    let landed = host.record_store().commit(first);
    landed.expect("the scope and the cursor land");
    let kind = EventKind::new("report").expect("a valid label");
    let key = DeliveryKey::new("seed").expect("a valid key");
    let arrival = Arrival::new(key, kind, Vec::new(), b"payload".to_vec());
    host.intake().push(&own, arrival);

    let hand = Arc::new(Hand::default());
    let mint = |draw| WorkerId::mint(at(START), draw).expect("an id time inside the id range");
    let seat = |time: u64| {
        let seat = Arc::new(host.worker());
        seat.clock().set(at(time));
        seat
    };
    let (ports, _gate) = slot_ports(SETUP, seat(START), hand.clone());
    let setup = Kernel::new(ports, mint(1));
    let stored = setup.intake(&own, 1).expect("the seed intake").stored;
    let bound = setup.bind(stored[0]).expect("bind");
    let task = bound.expect("a task for the seed event");
    setup_rows(&mut draw, &host, &hand, &setup, task);
    drop(setup);
    host.record_store().set(at(SEEK));

    let (ports, _gate) = slot_ports(WORKER, seat(SEEK), hand.clone());
    let runner = Arc::new(InMemoryRunner::default());
    runner.on_submit(Box::new(|task| {
        if std::env::var_os("TOD_PROBE").is_some() {
            Box::new(Asks(0, task))
        } else {
            Box::new(Leaves)
        }
    }));
    let page = 4 + usize::try_from(draw.below(13)).expect("a draw below 13");
    let page = PageLimit::new(page).expect("a page limit of 4 to 16");
    let limits = RunLimits::new(8, 60_000, page);
    let worker = Worker::new(ports, runner.clone(), vec![own], limits).expect("a worker");
    let worker = if asks_model() {
        let model = ModelVersion::new("model-1").expect("a valid model version");
        let rules = InstructionVersion::new("rules-1").expect("a valid instruction version");
        let policy = ModelPolicy::new(model, rules, b"rules".to_vec(), 64);
        worker.with_model(policy, Cost::from_billionths(0))
    } else {
        worker
    };
    let other = Other {
        kernel: Kernel::new(seat(SEEK).ports(), mint(3)),
        host: Arc::clone(&host),
        task,
    };
    *hold(&hand.other, "the walk's second handle") = Some(other);
    World {
        host,
        hand,
        runner,
        worker,
        task,
        renews: draw.below(8) == 0,
    }
}

struct Seen {
    did: PassKind,
    calls: u64,
    fired: Vec<Fired>,
    broken: Broken,
    start: Rows,
    checked: [u64; 5],
}

fn is_cancelled(host: &InMemoryPorts, task: TaskId) -> bool {
    let row = host.record_store().get(&Key::Task(task));
    let row = row.expect("the in-memory store answers a read");
    let state = row.map(|row| match row.into_record() {
        Record::Task(task) => task.state,
        _ => TaskState::Cancelled,
    });
    state == Some(TaskState::Cancelled)
}

fn taken_up(
    world: (&Arc<InMemoryPorts>, &Arc<Hand>, &Arc<InMemoryRunner>),
    task: TaskId,
) -> Broken {
    let (host, hand, runner) = world;
    host.record_store().advance(LEASE_TERM_MS + 1_000);
    let now = host.record_store().now();
    let seat = Arc::new(host.worker());
    seat.clock()
        .set(now.expect("the in-memory store answers its clock"));
    let (ports, _gate) = slot_ports(FRESH, seat, hand.clone());
    let limits = RunLimits::new(8, 60_000, PageLimit::MAX);
    let own = SourceId::new("own").expect("a valid source");
    let fresh = Worker::new(ports, runner.clone(), vec![own], limits);
    let mut fresh = fresh.expect("a worker");
    let runs = runner.runs().len();
    let seek = fresh.pass().did;
    let before = rows(host, task);
    let wake = fresh.pass().did;
    let after = rows(host, task);
    let passes = (seek, wake);
    if is_cancelled(host, task) {
        let rests = passes == (PassKind::Idle, PassKind::Idle) && runner.runs().len() == runs;
        let text = format!("a fresh worker's passes over the cancelled task answer {passes:?}");
        return Vec::from_iter((!rests).then_some((TAKEN_UP, text)));
    }
    if passes != (PassKind::Claimed, PassKind::Started) {
        let text = format!("a fresh worker's passes answer {passes:?}");
        return vec![(TAKEN_UP, text)];
    }
    let again = judge_started(host, &[before, after], &mut [0; 5]);
    let named = |(rule, text): (usize, String)| (TAKEN_UP, format!("{}: {text}", RULES[rule].0));
    again.into_iter().map(named).collect()
}

fn walk(seed: u64, plan: Vec<(u64, Act, u64)>) -> Seen {
    let World {
        host,
        hand,
        runner,
        mut worker,
        task,
        renews,
    } = world(seed);
    let claimed = worker.pass().did;
    assert_eq!(claimed, PassKind::Claimed, "seed {seed}: the seeking pass");
    let ahead = if renews { LEASE_TERM_MS / 3 } else { 0 };
    host.record_store().advance(ahead + 1_000);
    let start = rows(&host, task);
    {
        let mut watch = hand.watch();
        watch.armed = true;
        watch.plan = plan;
    }
    let mut renewed = false;
    let mut did = PassKind::Quiet;
    for _ in 0..4 {
        let pass = worker.pass();
        renewed |= pass.renewed;
        did = pass.did;
        if did != PassKind::Quiet {
            break;
        }
    }
    let (calls, fired, commits, mut shots) = {
        let mut watch = hand.watch();
        watch.armed = false;
        let fired = std::mem::take(&mut watch.fired);
        let commits = std::mem::take(&mut watch.commits);
        (
            watch.calls,
            fired,
            commits,
            std::mem::take(&mut watch.shots),
        )
    };
    let end = rows(&host, task);
    shots.insert(0, start.clone());
    shots.push(end.clone());
    let ended = (runner.runs().len(), renewed);
    if std::env::var_os("TOD_PROBE").is_some() {
        let kinds = commits.iter().flat_map(|(keys, _)| keys).map(|key| {
            let text = format!("{key:?}");
            text.split('(').next().unwrap_or_default().to_owned()
        });
        let kinds: Vec<String> = kinds.collect();
        let acts = fired
            .iter()
            .map(|fired| (fired.at, fired.act, fired.method));
        let acts: Vec<_> = acts.collect();
        let cancelled = is_cancelled(&host, task);
        println!(
            "probe: seed {seed}: answer {did:?}, renewed {renewed}, cancelled {cancelled}, the pass put \
             {kinds:?}, acts {acts:?}"
        );
    }
    let mut checked = [0; 5];
    let mut broken = match did {
        PassKind::Started => judge_started(&host, &shots, &mut checked),
        PassKind::Ended(_) | PassKind::Quiet => {
            checked[ENDED_CLEAN] += 1;
            judge_ended(&start, &end, task, ended, &commits)
        }
        ref other => vec![(ENDED_CLEAN, format!("the waking pass answers {other:?}"))],
    };
    if did != PassKind::Started {
        drop(worker);
        checked[TAKEN_UP] += 1;
        broken.extend(taken_up((&host, &hand, &runner), task));
    } else if std::env::var_os("TOD_PROBE").is_some() {
        let cancelled = is_cancelled(&host, task);
        let held = |host: &InMemoryPorts| host.destination().writes(&tracker()).len();
        let sent = |host: &InMemoryPorts| host.model_access().calls().len();
        let (writes, calls) = (held(&host), sent(&host));
        let first = worker.pass().did;
        let (landed, called) = (held(&host) - writes, sent(&host) - calls);
        let second = worker.pass().did;
        println!(
            "probe: seed {seed}: behind the start, cancelled {cancelled}: {first:?}, {landed} writes \
             landed, {called} model calls; {second:?}"
        );
    }
    Seen {
        did,
        calls,
        fired,
        broken,
        start,
        checked,
    }
}

const ACTS: [Act; 13] = [
    Act::Settle,
    Act::Settle,
    Act::Settle,
    Act::PutTask,
    Act::PutTask,
    Act::Receipt,
    Act::Receipt,
    Act::WaitLands,
    Act::FailCall,
    Act::FailCall,
    Act::FailCall,
    Act::Cancel,
    Act::Crash,
];

const LOST: [Act; 4] = [Act::LostAnswer, Act::LostAnswer, Act::Settle, Act::PutTask];

fn plan(seed: u64, calls: u64, acts: &[Act]) -> Vec<(u64, Act, u64)> {
    let mut draw = Stream::new(seed, "plan");
    let kinds = u64::try_from(acts.len()).expect("a count of acts");
    let count = 1 + draw.below(3);
    let drawn = (0..count).map(|_| {
        let at = 1 + draw.below(calls + 2);
        let act = acts[usize::try_from(draw.below(kinds)).expect("a draw below the count")];
        (at, act, draw.next())
    });
    drawn.collect()
}

#[derive(Default)]
struct Sum {
    passes: BTreeMap<String, u64>,
    acts: BTreeMap<String, u64>,
    rows: BTreeMap<String, u64>,
    calls: Option<(u64, u64)>,
    red: [u64; 5],
    first: [Option<u64>; 5],
    reds: BTreeSet<(usize, u64)>,
    checked: [u64; 5],
    lost: BTreeSet<u64>,
    shown: Vec<String>,
}

impl Sum {
    fn add(&mut self, seed: u64, leg: &str, seen: &Seen) {
        let count = |tally: &mut BTreeMap<String, u64>, name: String| {
            *tally.entry(name).or_default() += 1;
        };
        count(&mut self.passes, format!("{:?}", seen.did));
        for fired in &seen.fired {
            count(&mut self.acts, format!("{:?}: {}", fired.act, fired.did));
            if fired.act == Act::LostAnswer && fired.did == "granted" {
                self.lost.insert(seed);
            }
        }
        for (sum, checked) in self.checked.iter_mut().zip(seen.checked) {
            *sum += checked;
        }
        for state in seen.start.waits.values() {
            count(&mut self.rows, format!("wait {state:?}"));
        }
        for (id, state) in &seen.start.operations {
            let held = is_sent(*state) && seen.start.held.contains(id);
            let held = if held { ", write held" } else { "" };
            count(&mut self.rows, format!("operation {state:?}{held}"));
        }
        let (least, most) = self.calls.unwrap_or((seen.calls, seen.calls));
        self.calls = Some((least.min(seen.calls), most.max(seen.calls)));
        let mut rules = BTreeSet::new();
        for (rule, text) in &seen.broken {
            if rules.insert(*rule) {
                self.red[*rule] += 1;
                self.first[*rule].get_or_insert(seed);
                self.reds.insert((*rule, seed));
            }
            if self.shown.len() < 6 {
                let acts = seen.fired.iter().map(|fired| {
                    let Fired {
                        at,
                        act,
                        method,
                        did,
                    } = fired;
                    format!("{act:?} ahead of call {at} ({method:?}): {did}")
                });
                let acts: Vec<String> = acts.collect();
                let (name, did) = (RULES[*rule].0, &seen.did);
                let line = format!(
                    "seed {seed}, {leg}: {name}: {text}; the pass answers {did:?}; {acts:?}"
                );
                self.shown.push(line);
            }
        }
    }

    fn print(&self, name: &str, leg: &str) {
        let Self {
            passes,
            acts,
            rows,
            calls,
            ..
        } = self;
        println!("pass_walk: {name}: {leg}: watched passes by answer: {passes:?}");
        println!(
            "pass_walk: {name}: {leg}: port calls of a watched pass, least and most: {calls:?}"
        );
        println!("pass_walk: {name}: {leg}: rows at the start of the watched passes: {rows:?}");
        println!("pass_walk: {name}: {leg}: acts by what each did: {acts:?}");
        let [lines, open, held, ended, again] = self.checked;
        println!(
            "pass_walk: {name}: {leg}: judged: {lines} checkpoint lines, {open} rows open at both ends of a \
             pass, {held} sent operations with a held write behind a started run, {ended} ended passes, \
             {again} tasks behind an ended pass"
        );
        for (rule, (short, _)) in RULES.iter().enumerate() {
            let (red, first) = (self.red[rule], self.first[rule]);
            println!("pass_walk: {name}: {leg}: {short}: {red} red seeds, the first {first:?}");
        }
        for line in &self.shown {
            println!("pass_walk: {name}: {line}");
        }
    }
}

fn walk_all(name: &str, acts: &[Act]) -> (Sum, Sum) {
    let number = |name: &str, unset: u64| match std::env::var(name) {
        Ok(text) => text
            .parse()
            .unwrap_or_else(|_| panic!("{name}={text} is a decimal number")),
        Err(_) => unset,
    };
    let first = number("TOD_SEED", 0);
    let seeds: Vec<u64> = (0..number("TOD_WALKS", SEEDS))
        .map(|n| first.wrapping_add(n))
        .collect();
    let (mut calm, mut armed) = (Sum::default(), Sum::default());
    for &seed in &seeds {
        let twin = walk(seed, Vec::new());
        calm.add(seed, "calm", &twin);
        let seen = walk(seed, plan(seed, twin.calls, acts));
        armed.add(seed, "armed", &seen);
    }
    println!(
        "pass_walk: {name}: {} seeds, each walked calm and armed",
        seeds.len()
    );
    calm.print(name, "calm");
    armed.print(name, "armed");
    (calm, armed)
}

fn sentences() -> String {
    let rules = RULES
        .iter()
        .map(|(short, sentence)| format!("{short}: {sentence}"));
    rules.collect::<Vec<_>>().join("\n")
}

#[test]
fn the_waking_pass_keeps_the_rules_of_the_record() {
    let (calm, armed) = walk_all("acts", &ACTS);
    let red: u64 = calm.red.iter().chain(&armed.red).sum();
    let shown = [calm.shown, armed.shown].concat().join("\n");
    assert_eq!(red, 0, "a rule is broken.\n{}\n{shown}", sentences());
}

#[test]
fn only_a_lost_commit_answer_leaves_a_checkpoint_behind_an_ended_wake() {
    let (calm, armed) = walk_all("lost", &LOST);
    let shown = [calm.shown, armed.shown.clone()].concat().join("\n");
    let rest = calm.red.iter().chain(&armed.red[..ENDED_CLEAN]);
    let first: u64 = rest.sum::<u64>() + armed.red[TAKEN_UP];
    assert_eq!(first, 0, "a rule is broken.\n{}\n{shown}", sentences());
    let seeds = armed.lost.len();
    let red = armed.red[ENDED_CLEAN];
    println!("pass_walk: lost: a lost answer was granted in {seeds} seeds; rule 4 is red in {red}");
    let mut reds = armed.reds.iter();
    let outside = reds.find(|(rule, seed)| *rule == ENDED_CLEAN && !armed.lost.contains(seed));
    assert_eq!(outside, None, "rule 4 is red with no lost answer.\n{shown}");
}
