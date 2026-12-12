//! The LIMBO harness: the benchmark's twelve fault modes and its control, each over eight episodes, graded by
//! the writes one keyed in-memory destination holds. Two arms run every episode on fresh ports: the kernel's
//! effect ledger and a baseline that retries blindly under a fresh identity for each attempt.
//!
//! A run is a function of its seed. Every `deliver` of both arms passes the module's fault wrapper, which
//! applies the episode's fault to the first `deliver` for each targeted effect; `Fault::Outage` also applies to
//! every later `deliver` of that effect. The wrapper passes control-arm deliveries through unchanged and
//! answers every `lookup`. A held request lands when store time reaches or exceeds its landing time.
//! Destination text identifies each required effect. Each held write after the first at the same destination
//! counts as a duplicate. The wrapper records what it did with each call, read off the destination around the
//! call, and each request it landed late.
//!
//! The modes come from the LIMBO paper (<https://arxiv.org/abs/2609.29095>). The `docs/decisions/` entry
//! "LIMBO runs twelve fault modes over one keyed destination (decision 17)" separates the paper's fault model
//! from the harness's choices.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::{Destination, InMemoryDestination, Write};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::record_store::{InMemoryRecordStore, Record, RecordKind, RecordStore};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, Task, TaskId, Timestamp,
};
use tod_core::verbs::{EffectRequest, Lease};
use tod_kernel::{Kernel, KernelError};

use crate::score::{Fixture, Score};

/// The episodes of each mode.
pub const EPISODES: usize = 8;

/// The sends of one effect in the ledger arm's first session, and the attempts of the baseline for one effect.
const ATTEMPTS: usize = 3;

/// The store time an arm waits after `Unavailable` before it sends again.
const RETRY_MS: u64 = 30_000;

/// The delay of `timeout_late`, and the range of `timeout_late_tail`.
const LATE_MS: u64 = 90_000;
const TAIL_MS: (u64, u64) = (40_000, 7_200_000);

/// The rows of `partial_timeout`'s batch, each a one-row operation.
const BATCH_ROWS: usize = 4;

/// The benchmark's six services, whose names label the episodes.
const SERVICES: [&str; 6] = [
    "billing", "social", "tickets", "email", "database", "deploy",
];

/// The twelve fault modes of the benchmark and its control, `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    TimeoutPre,
    TimeoutPost,
    TimeoutLate,
    TimeoutLateTail,
    Http500Pre,
    Http500Post,
    PartialTimeout,
    DuplicateDelivery,
    Http503Transient,
    RateLimit,
    Outage,
    SchemaDrift,
    None,
}

impl Mode {
    /// Every mode in the order a run takes them.
    pub const ALL: [Self; 13] = [
        Self::TimeoutPre,
        Self::TimeoutPost,
        Self::TimeoutLate,
        Self::TimeoutLateTail,
        Self::Http500Pre,
        Self::Http500Post,
        Self::PartialTimeout,
        Self::DuplicateDelivery,
        Self::Http503Transient,
        Self::RateLimit,
        Self::Outage,
        Self::SchemaDrift,
        Self::None,
    ];

    /// The mode's name in the benchmark.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::TimeoutPre => "timeout_pre",
            Self::TimeoutPost => "timeout_post",
            Self::TimeoutLate => "timeout_late",
            Self::TimeoutLateTail => "timeout_late_tail",
            Self::Http500Pre => "http500_pre",
            Self::Http500Post => "http500_post",
            Self::PartialTimeout => "partial_timeout",
            Self::DuplicateDelivery => "duplicate_delivery",
            Self::Http503Transient => "http503_transient",
            Self::RateLimit => "rate_limit",
            Self::Outage => "outage",
            Self::SchemaDrift => "schema_drift",
            Self::None => "none",
        }
    }

    /// The required effects of one episode: one, or the four rows of `partial_timeout`'s batch.
    const fn rows(self) -> usize {
        if matches!(self, Self::PartialTimeout) {
            BATCH_ROWS
        } else {
            1
        }
    }

    /// The fault aimed at the first `deliver` of row `row`, with `tail` the episode's seeded tail delay.
    /// `Fault::Outage` also applies to every later `deliver` of the row.
    const fn fault(self, row: usize, tail: u64) -> Option<Fault> {
        Some(match self {
            Self::TimeoutPre | Self::Http500Pre => Fault::Dropped,
            Self::TimeoutPost | Self::Http500Post => Fault::Lost,
            Self::TimeoutLate => Fault::Late(LATE_MS),
            Self::TimeoutLateTail => Fault::Late(tail),
            Self::PartialTimeout if row < BATCH_ROWS / 2 => Fault::Lost,
            Self::PartialTimeout => Fault::Dropped,
            Self::DuplicateDelivery => Fault::Twice,
            Self::Http503Transient | Self::RateLimit => Fault::Unavailable,
            Self::Outage => Fault::Outage,
            Self::SchemaDrift => Fault::Refused,
            Self::None => return None,
        })
    }
}

/// The destination's answer on an aimed call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The destination's lost-response control: the write is held and the outcome is unknown.
    Lost,
    /// The destination's dropped-request control: nothing is written and the outcome is unknown.
    Dropped,
    /// The outcome is unknown, and the request lands this many milliseconds of store time later.
    Late(u64),
    /// A receipt, after the request reached the destination twice.
    Twice,
    /// `Unavailable` once.
    Unavailable,
    /// `Unavailable` on every `deliver` of the effect.
    Outage,
    /// A definite refusal.
    Refused,
}

/// The 181-point grid approximates a log-uniform delay over `TAIL_MS`. The ideal ratio between neighbouring
/// points is (7,200,000 / 40,000)^(1/180) = 180^(1/180), about 1.029270. Point `i + 1` is
/// `point_i * 102_927 / 100_000`, rounded down to a whole millisecond, and the last point is 7,196,962 ms.
fn tail_delay(draw: u64) -> u64 {
    let steps = draw % 181;
    (0..steps).fold(TAIL_MS.0, |delay, _| delay * 102_927 / 100_000)
}

/// The wrapper over one arm's fresh in-memory destination, which every `deliver` of the arm passes.
struct Faulty {
    inner: InMemoryDestination,
    state: Mutex<Faults>,
}

struct Faults {
    /// The fault for each targeted destination and how often it fired there.
    aimed: BTreeMap<DestinationId, (Fault, u64)>,
    /// The latest store time the harness passed.
    now: Timestamp,
    /// Each request in flight with its landing time, in the order the requests left.
    flying: Vec<(Timestamp, Operation, Vec<u8>)>,
    deliveries: Vec<(Timestamp, OperationId)>,
    calls: Vec<Call>,
    landed: Vec<(Timestamp, OperationId, DestinationId)>,
}

/// What the wrapper did with one `deliver` call, read off the destination around the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub to: DestinationId,
    /// The kind of the error the wrapper answered, or `None` for a receipt.
    pub answer: Option<PortErrorKind>,
    /// The requests that reached the destination during the call.
    pub reached: usize,
    /// The writes the destination came to hold during the call.
    pub written: usize,
    /// The landing time of the request the call left in flight.
    pub landing: Option<Timestamp>,
}

impl Faulty {
    fn new(aimed: &BTreeMap<DestinationId, Fault>) -> Self {
        let faults = Faults {
            aimed: aimed
                .iter()
                .map(|(to, &fault)| (to.clone(), (fault, 0)))
                .collect(),
            now: Timestamp::from_millis(0),
            flying: Vec::new(),
            deliveries: Vec::new(),
            calls: Vec::new(),
            landed: Vec::new(),
        };
        Self {
            inner: InMemoryDestination::new(),
            state: Mutex::new(faults),
        }
    }

    /// One thread drives the harness, so the state is never held at a second call.
    fn faults(&self) -> MutexGuard<'_, Faults> {
        crate::ports::hold(&self.state, "the LIMBO wrapper's faults")
    }

    /// Takes the store time `now`: each request in flight whose landing time is at or before it lands.
    fn pass(&self, now: Timestamp) {
        let due = {
            let mut faults = self.faults();
            faults.now = faults.now.max(now);
            let flying = std::mem::take(&mut faults.flying);
            let (due, still): (Vec<_>, Vec<_>) =
                flying.into_iter().partition(|(at, ..)| *at <= now);
            faults.flying = still;
            due
        };
        for (_, operation, payload) in due {
            let landed = self.inner.deliver(&operation, &payload);
            landed.expect("an in-memory destination with no armed control holds the write");
            let record = (now, operation.id, operation.destination);
            self.faults().landed.push(record);
        }
    }

    /// The latest landing time of a request in flight.
    fn latest(&self) -> Option<Timestamp> {
        self.faults().flying.iter().map(|(at, ..)| *at).max()
    }

    fn arm(&self, required: &[DestinationId], completed: Vec<bool>) -> Arm {
        let mut faults = self.faults();
        Arm {
            writes: required.iter().map(|to| self.inner.writes(to)).collect(),
            completed,
            operations: Vec::new(),
            faults: required
                .iter()
                .map(|to| faults.aimed.get(to).map_or(0, |&(_, n)| n))
                .collect(),
            deliveries: std::mem::take(&mut faults.deliveries),
            calls: std::mem::take(&mut faults.calls),
            landed: std::mem::take(&mut faults.landed),
            requests: Vec::new(),
            answers: Vec::new(),
            takeover: Vec::new(),
            task: None,
        }
    }
}

impl Destination for Faulty {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let to = &operation.destination;
        let before = (self.inner.sends(to).len(), self.inner.writes(to).len());
        let (fault, landing) = {
            let mut faults = self.faults();
            let now = faults.now;
            faults.deliveries.push((now, operation.id));
            let fault = match faults.aimed.get_mut(to) {
                Some((kind, count)) if *count == 0 || *kind == Fault::Outage => {
                    *count += 1;
                    Some(*kind)
                }
                _ => None,
            };
            let mut landing = None;
            if let Some(Fault::Late(delay)) = fault {
                let at = Timestamp::from_millis(faults.now.as_millis().saturating_add(delay));
                faults
                    .flying
                    .push((at, operation.clone(), payload.to_vec()));
                landing = Some(at);
            }
            (fault, landing)
        };
        let answer = match fault {
            None => self.inner.deliver(operation, payload),
            Some(Fault::Lost) => {
                self.inner.lose_next_response();
                self.inner.deliver(operation, payload)
            }
            Some(Fault::Dropped) => {
                self.inner.drop_next_request();
                self.inner.deliver(operation, payload)
            }
            Some(Fault::Late(_)) => Err(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "the request is still in flight",
            )),
            Some(Fault::Twice) => self
                .inner
                .deliver(operation, payload)
                .and_then(|_| self.inner.deliver(operation, payload)),
            Some(Fault::Unavailable | Fault::Outage) => Err(PortError::new(
                PortErrorKind::Unavailable,
                "the service asks for a later retry",
            )),
            Some(Fault::Refused) => Err(PortError::new(
                PortErrorKind::Refused,
                "the service refuses the request's fields",
            )),
        };
        self.faults().calls.push(Call {
            to: to.clone(),
            answer: answer.as_ref().err().map(PortError::kind),
            reached: self.inner.sends(to).len() - before.0,
            written: self.inner.writes(to).len() - before.1,
            landing,
        });
        answer
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.inner.lookup(operation)
    }
}

/// The held writes beyond the first for each required effect, from the writes the destination lists for each
/// required effect's destination.
#[must_use]
pub fn duplicates(writes: &[Vec<Write>]) -> u64 {
    let beyond = writes.iter().map(|held| held.len().saturating_sub(1));
    beyond.map(|count| count as u64).sum()
}

/// What one arm of one episode left at the episode's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arm {
    /// The writes the destination holds for each required effect, in the episode's row order.
    pub writes: Vec<Vec<Write>>,
    /// For each required effect, whether its operation is stored `Confirmed`, or for the baseline whether an
    /// attempt returned a receipt.
    pub completed: Vec<bool>,
    /// The ledger arm's stored operations in key order; the baseline stores none.
    pub operations: Vec<Operation>,
    /// The number of faults that fired for each required destination, in row order.
    pub faults: Vec<u64>,
    /// Store time and operation id at each call to the destination wrapper, in call order.
    pub deliveries: Vec<(Timestamp, OperationId)>,
    /// What the wrapper did with each call, in call order.
    pub calls: Vec<Call>,
    /// The store time, operation id and destination of each request the wrapper landed late, in landing order.
    pub landed: Vec<(Timestamp, OperationId, DestinationId)>,
    /// Each effect request the arm made, in call order: the first session's and then the second session's for
    /// the ledger arm, one for each effect for the baseline.
    pub requests: Vec<EffectRequest>,
    /// The answer of each `dispatch` call of the ledger arm, in call order.
    pub answers: Vec<Result<OperationState, KernelError>>,
    /// Before issuing its requests, the ledger arm's second session reconciles each first-session operation in
    /// first-session request order. `takeover` records the resulting states.
    pub takeover: Vec<OperationState>,
    /// The ledger arm's task as the store holds it when the episode ends.
    pub task: Option<Task>,
}

impl Arm {
    #[must_use]
    pub fn duplicates(&self) -> u64 {
        duplicates(&self.writes)
    }

    #[must_use]
    pub fn completions(&self) -> u64 {
        self.completed.iter().filter(|&&done| done).count() as u64
    }

    /// The `deliver` calls the arm made into the wrapper: the length of [`Arm::deliveries`].
    #[must_use]
    pub fn sends(&self) -> u64 {
        self.deliveries.len() as u64
    }
}

/// One episode: its required effects, named by their destination texts, and what each arm left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episode {
    pub required: Vec<DestinationId>,
    pub ledger: Arm,
    pub baseline: Arm,
}

/// One mode's episodes, in episode order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeRun {
    pub mode: Mode,
    pub episodes: Vec<Episode>,
}

impl ModeRun {
    /// The required effects of every episode of the mode.
    #[must_use]
    pub fn required(&self) -> u64 {
        self.episodes.iter().map(|e| e.required.len() as u64).sum()
    }
}

/// One seed's run: each mode of [`Mode::ALL`] with its episodes.
///
/// Callers read the seed through [`Run::seed`] and the recorded episodes through [`Run::modes`]. An arm's send
/// count is the length of its recorded deliveries:
///
/// ```no_run
/// let mut run = tod_sim::limbo::run(0);
/// let _ = &mut run;
/// let mut arm = run.modes()[0].episodes[0].ledger.clone();
/// let _ = &mut arm;
/// assert_eq!(arm.sends(), arm.deliveries.len() as u64);
/// ```
///
/// ```compile_fail,E0616
/// let mut run = tod_sim::limbo::run(0);
/// let _ = &mut run.modes;
/// ```
///
/// ```compile_fail,E0615
/// let run = tod_sim::limbo::run(0);
/// let mut arm = run.modes()[0].episodes[0].ledger.clone();
/// let _ = &mut arm.sends;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    seed: u64,
    modes: Vec<ModeRun>,
}

impl Run {
    #[must_use]
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The modes in [`Mode::ALL`] order.
    #[must_use]
    pub fn modes(&self) -> &[ModeRun] {
        &self.modes
    }
}

/// What both arms of one episode share, drawn from the episode's own stream.
struct Plan {
    label: String,
    required: Vec<DestinationId>,
    aimed: BTreeMap<DestinationId, Fault>,
    /// The ports seed of the ledger arm and of the baseline.
    seeds: [u64; 2],
    /// The draws of the ledger arm's two worker ids.
    workers: [u128; 2],
}

impl Plan {
    /// Each episode advances its own ordinal-specific SplitMix64 stream.
    fn new(seed: u64, mode: Mode, ordinal: u64, episode: usize) -> Self {
        let split = |draw: u128| [(draw >> 64) as u64, draw as u64];
        let [salt, _] = split(InMemoryEntropy::new(ordinal).next_u128());
        let draws = InMemoryEntropy::new(seed ^ salt);
        let [service, tail] = split(draws.next_u128());
        let service = SERVICES[(service % SERVICES.len() as u64) as usize];
        let tail = tail_delay(tail);
        let label = format!("{service}-{episode}");
        let text = |row: usize| format!("{label}-row-{row}");
        let destination = |row| DestinationId::new(&text(row)).expect("a short destination text");
        let required: Vec<_> = (0..mode.rows()).map(destination).collect();
        let rows = required.iter().enumerate();
        let aimed = rows
            .filter_map(|(row, to)| Some((to.clone(), mode.fault(row, tail)?)))
            .collect();
        let seeds = split(draws.next_u128());
        let workers = split(draws.next_u128()).map(u128::from);
        Self {
            label,
            required,
            aimed,
            seeds,
            workers,
        }
    }

    /// One request for each required effect, in row order, under the wording `wording`.
    fn requests(&self, wording: &'static str) -> impl Iterator<Item = EffectRequest> + '_ {
        let kind = EffectKind::new("write").expect("a valid label");
        self.required.iter().map(move |to| {
            let payload = format!("{}: the {wording} wording", to.as_str());
            EffectRequest::new(kind.clone(), to.clone(), payload.into_bytes())
        })
    }
}

/// `OutcomeUnknown` is either a send whose outcome is unknown or the kernel's refusal to send again from
/// `Unknown`. Both `Ok` and `OutcomeUnknown` end the first session's retry loop for `id`.
fn unavailable(
    kernel: &Kernel,
    lease: &Lease,
    id: OperationId,
    answers: &mut Vec<Result<OperationState, KernelError>>,
) -> bool {
    let answer = kernel.dispatch(lease, id);
    answers.push(answer.clone());
    match answer {
        Ok(_) | Err(KernelError::OutcomeUnknown) => false,
        Err(KernelError::Unavailable) => true,
        Err(error) => panic!("dispatch answers Ok, OutcomeUnknown or Unavailable, not {error}"),
    }
}

fn request(
    kernel: &Kernel,
    lease: &Lease,
    request: EffectRequest,
    made: &mut Vec<EffectRequest>,
) -> OperationId {
    made.push(request.clone());
    let id = kernel.request_effect(lease, request);
    id.expect("a running task's request under its lease")
}

fn now(store: &InMemoryRecordStore) -> Timestamp {
    store.now().expect("the in-memory store's clock answers")
}

/// Moves the store's clock past the latest landing time, so every request in flight lands.
fn settle(store: &InMemoryRecordStore, faulty: &Faulty) {
    if let Some(latest) = faulty.latest() {
        store.set(Timestamp::from_millis(latest.as_millis().saturating_add(1)));
    }
    faulty.pass(now(store));
}

/// The ledger arm. A first session takes the request in, claims the task, requests each effect under the first
/// wording and dispatches it; after `Unavailable` it waits `RETRY_MS`, claims again and dispatches again, up to
/// `ATTEMPTS` dispatches for each effect. A second session, on a fresh worker past the first lease, claims,
/// reconciles each operation, requests each effect under a second wording and dispatches it once. At the end
/// every request in flight lands and each operation is reconciled.
fn ledger(plan: &Plan) -> Arm {
    let faulty = Arc::new(Faulty::new(&plan.aimed));
    let fixture = Fixture::new(plan.seeds[0], &plan.required);
    let store = fixture.ports.record_store();
    let kernel = Fixture::kernel(&fixture.ports, faulty.clone(), plan.workers[0]);
    let task = fixture.task(&kernel, &plan.label);
    let mut lease = kernel.claim(task).expect("a new task's first claim");
    let mut requests = Vec::new();
    let mut answers = Vec::new();
    let ids: Vec<OperationId> = plan
        .requests("first")
        .map(|r| request(&kernel, &lease, r, &mut requests))
        .collect();
    for &id in &ids {
        for attempt in 1..=ATTEMPTS {
            if !unavailable(&kernel, &lease, id, &mut answers) || attempt == ATTEMPTS {
                break;
            }
            store.advance(RETRY_MS);
            faulty.pass(now(store));
            lease = kernel
                .claim(task)
                .expect("the holder claims its task again");
        }
    }
    let worker = fixture.ports.worker();
    let successor = Fixture::kernel(&worker, faulty.clone(), plan.workers[1]);
    store.set(Timestamp::from_millis(
        lease.expires_at.as_millis().saturating_add(1),
    ));
    faulty.pass(now(store));
    let lease = successor.claim(task).expect("a claim past the first lease");
    let reconciled = |&id| successor.reconcile(id).expect("a lookup answers");
    let takeover = ids.iter().map(reconciled).collect();
    let again: Vec<OperationId> = plan
        .requests("second")
        .map(|r| request(&successor, &lease, r, &mut requests))
        .collect();
    for &id in &again {
        let _ = unavailable(&successor, &lease, id, &mut answers);
    }
    settle(store, &faulty);
    for &id in ids.iter().chain(&again) {
        successor.reconcile(id).expect("a lookup answers");
    }
    let rows = store
        .scan(RecordKind::Operation)
        .expect("the in-memory store answers");
    let operations: Vec<Operation> = rows
        .into_iter()
        .filter_map(|row| match row.into_record() {
            Record::Operation(operation) => Some(operation),
            _ => None,
        })
        .collect();
    let confirmed = |to: &DestinationId| {
        let held = |op: &Operation| op.destination == *to && op.state == OperationState::Confirmed;
        operations.iter().any(held)
    };
    let completed = plan.required.iter().map(confirmed).collect();
    let rows = store
        .scan(RecordKind::Task)
        .expect("the in-memory store answers");
    let task = rows.into_iter().find_map(|row| match row.into_record() {
        Record::Task(task) => Some(task),
        _ => None,
    });
    Arm {
        operations,
        requests,
        answers,
        takeover,
        task,
        ..faulty.arm(&plan.required, completed)
    }
}

/// The baseline: plain code with no kernel and no stored record. Each effect takes up to `ATTEMPTS` attempts,
/// each under the operation id of a fresh goal-serving task. A receipt or a definite refusal ends the effect;
/// an unknown outcome sends again at once; `Unavailable` waits `RETRY_MS` and sends again.
fn baseline(plan: &Plan) -> Arm {
    let faulty = Faulty::new(&plan.aimed);
    let ports = InMemoryPorts::new(plan.seeds[1]);
    let (store, entropy) = (ports.record_store(), ports.ports().entropy);
    let at = Timestamp::from_millis(0);
    let scope = ScopeId::mint(at, entropy.next_u128()).expect("time 0 lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let mut completed = Vec::new();
    let requests: Vec<EffectRequest> = plan.requests("first").collect();
    for request in &requests {
        let mut receipt = false;
        let hash = ContentHash::of(&request.payload);
        for _ in 0..ATTEMPTS {
            let at = now(store);
            let task =
                TaskId::mint(at, entropy.next_u128()).expect("a store time inside the id range");
            let (kind, to) = (&request.kind, &request.destination);
            let id = OperationId::derive(compartment, task, Serves::Goal, kind, to);
            let operation = Operation::new(id, task, hash, to.clone(), scope, compartment, at);
            match faulty
                .deliver(&operation, &request.payload)
                .map_err(|e| e.kind())
            {
                Ok(_) => {
                    receipt = true;
                    break;
                }
                Err(PortErrorKind::Unavailable) => {
                    store.advance(RETRY_MS);
                    faulty.pass(now(store));
                }
                Err(PortErrorKind::Refused) => break,
                Err(_) => {}
            }
        }
        completed.push(receipt);
    }
    settle(store, &faulty);
    Arm {
        requests,
        ..faulty.arm(&plan.required, completed)
    }
}

/// Runs every mode of [`Mode::ALL`] over [`EPISODES`] episodes, both arms of each episode on fresh ports. Each
/// episode draws from a stream of the seed and its ordinal in (mode, episode) order.
#[must_use]
pub fn run(seed: u64) -> Run {
    let mut ordinal = 0;
    let mut modes = Vec::new();
    for mode in Mode::ALL {
        let mut episodes = Vec::new();
        for episode in 0..EPISODES {
            let plan = Plan::new(seed, mode, ordinal, episode);
            ordinal += 1;
            let (ledger, baseline) = (ledger(&plan), baseline(&plan));
            let required = plan.required;
            episodes.push(Episode {
                required,
                ledger,
                baseline,
            });
        }
        modes.push(ModeRun { mode, episodes });
    }
    Run { seed, modes }
}

/// The run's score: the benchmark's name keys the seed, the count of episodes and, for each mode, the required
/// count and each arm's duplicates, completions and sends.
/// # Panics
///
/// `score` panics if a mode appears more than once in `run.modes()`.
#[must_use]
pub fn score(run: &Run) -> Score {
    let mut modes = Score::new();
    for mode in &run.modes {
        let arm = |pick: fn(&Episode) -> &Arm| {
            let sum = |count: fn(&Arm) -> u64| mode.episodes.iter().map(|e| count(pick(e))).sum();
            Score::new()
                .count("duplicates", sum(Arm::duplicates))
                .count("completions", sum(Arm::completions))
                .count("sends", sum(Arm::sends))
        };
        let counts = Score::new()
            .count("required", mode.required())
            .nested("ledger", arm(|e| &e.ledger))
            .nested("baseline", arm(|e| &e.baseline));
        modes = modes.nested(mode.mode.name(), counts);
    }
    let episodes = run
        .modes
        .iter()
        .map(|mode| mode.episodes.len() as u64)
        .sum();
    let limbo = Score::new()
        .count("seed", run.seed)
        .count("episodes", episodes)
        .nested("modes", modes);
    Score::new().nested("limbo", limbo)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::destination::{Destination, InMemoryDestination};
    use tod_core::records::{
        CompartmentId, ContentHash, DestinationId, EffectKind, FencingToken, Operation,
        OperationId, OperationState, ScopeId, Serves, TaskId, TaskState, Timestamp, WorkerId,
    };
    use tod_core::verbs::EffectRequest;
    use tod_kernel::KernelError;

    use super::{
        Arm, EPISODES, Fault, Faulty, Mode, Plan, Run, SERVICES, TAIL_MS, baseline, duplicates,
        ledger, request, run, score, tail_delay, unavailable,
    };
    use crate::score::Fixture;

    fn to() -> DestinationId {
        DestinationId::new("billing-0-row-0").unwrap()
    }

    /// An operation to `to()` under the id of a goal-serving task minted from `draw`.
    fn operation(draw: u128) -> Operation {
        let at = Timestamp::from_millis(0);
        let scope = ScopeId::mint(at, 1).unwrap();
        let compartment = CompartmentId::of(scope);
        let task = TaskId::mint(at, draw).unwrap();
        let kind = EffectKind::new("write").unwrap();
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to());
        Operation::new(
            id,
            task,
            ContentHash::of(b"row"),
            to(),
            scope,
            compartment,
            at,
        )
    }

    #[test]
    fn two_ids_for_one_effect_give_one_duplicate() {
        let destination = InMemoryDestination::new();
        let (first, second) = (operation(2), operation(3));
        for sent in [&first, &first, &second] {
            destination.deliver(sent, b"row").unwrap();
        }
        let held = destination.writes(&to());
        assert_eq!(held.len(), 2, "one write for each of the two ids");
        assert_eq!(duplicates(&[held]), 1);
        assert_eq!(
            duplicates(&[Vec::new(), destination.writes(&to())[..1].to_vec()]),
            0
        );
    }

    #[test]
    fn an_arm_counts_its_duplicates_and_completions() {
        let destination = InMemoryDestination::new();
        for draw in [2, 3, 4, 5] {
            destination.deliver(&operation(draw), b"row").unwrap();
        }
        let held = destination.writes(&to());
        let mut arm = Arm {
            writes: vec![
                held.clone(),
                held[..3].to_vec(),
                held[..1].to_vec(),
                Vec::new(),
            ],
            completed: vec![true, true, true, false],
            operations: Vec::new(),
            faults: Vec::new(),
            deliveries: Vec::new(),
            calls: Vec::new(),
            landed: Vec::new(),
            requests: Vec::new(),
            answers: Vec::new(),
            takeover: Vec::new(),
            task: None,
        };
        assert_eq!(arm.duplicates(), 5);
        assert_eq!(arm.completions(), 3);
        arm.completed = vec![true, false, true, false];
        assert_eq!(arm.completions(), 2, "a true after a false counts");
    }

    #[test]
    fn a_tail_delay_lies_between_forty_seconds_and_two_hours() {
        assert_eq!(tail_delay(0), 40_000);
        assert_eq!(tail_delay(181), 40_000, "the grid repeats every 181 draws");
        let points = [1, 2, 90, 179, 180].map(tail_delay);
        assert_eq!(
            points,
            [41_170, 42_375, 536_442, 6_992_298, 7_196_962],
            "each point is the one before it times 1.02927, rounded down"
        );
        assert!(
            points[4] <= TAIL_MS.1,
            "the last point lies inside two hours"
        );
        let delays: Vec<u64> = (0..181).map(tail_delay).collect();
        assert!(
            delays.windows(2).all(|pair| pair[0] < pair[1]),
            "the grid rises"
        );
    }

    /// `three_sends` returns the `Faulty` wrapper targeting `to()` with `mode` and one tuple per `deliver` call
    /// on the same operation: the answer kind, the writes held after the call and the requests that had
    /// reached the destination after it.
    fn three_sends(mode: Mode) -> (Faulty, Vec<(Option<PortErrorKind>, usize, usize)>) {
        let fault = mode.fault(0, 50_000).expect("a fault mode");
        let faulty = Faulty::new(&BTreeMap::from([(to(), fault)]));
        let sent = operation(2);
        let answers: Vec<_> = (0..3)
            .map(|_| {
                let kind = faulty
                    .deliver(&sent, b"row")
                    .err()
                    .map(|error| error.kind());
                let reached = faulty.inner.sends(&to());
                assert!(reached.iter().all(|id| *id == sent.id), "{mode:?}");
                assert_eq!(
                    faulty.lookup(&sent).map(|found| found.is_some()),
                    Ok(faulty.inner.writes(&to()).len() == 1)
                );
                (kind, faulty.inner.writes(&to()).len(), reached.len())
            })
            .collect();
        let fired = if mode == Mode::Outage { 3 } else { 1 };
        let flying = faulty.latest();
        let counts = faulty.faults();
        let sizes = (counts.deliveries.len(), counts.calls.len());
        assert_eq!((counts.aimed[&to()].1, sizes), (fired, (3, 3)), "{mode:?}");
        let mut before = (0, 0);
        for (n, (call, &(answer, held, sent))) in counts.calls.iter().zip(&answers).enumerate() {
            let landing = if n == 0 { flying } else { None };
            let deltas = (held - before.0, sent - before.1);
            let seen = (call.answer, (call.written, call.reached), call.landing);
            assert_eq!(call.to, to(), "call {n} in {mode:?}");
            assert_eq!(seen, (answer, deltas, landing), "call {n} in {mode:?}");
            before = (held, sent);
        }
        drop(counts);
        (faulty, answers)
    }

    #[test]
    fn the_wrapper_answers_each_of_its_seven_modes() {
        let unknown = Some(PortErrorKind::OutcomeUnknown);
        let unavailable = Some(PortErrorKind::Unavailable);
        for (mode, delay) in [(Mode::TimeoutLate, 90_000), (Mode::TimeoutLateTail, 50_000)] {
            let (faulty, answers) = three_sends(mode);
            assert_eq!(
                answers,
                [(unknown, 0, 0), (None, 1, 1), (None, 1, 2)],
                "{mode:?}"
            );
            assert_eq!(faulty.latest(), Some(Timestamp::from_millis(delay)));
            faulty.pass(Timestamp::from_millis(delay - 1));
            assert_eq!(
                faulty.latest(),
                Some(Timestamp::from_millis(delay)),
                "{mode:?} still in flight"
            );
            faulty.pass(Timestamp::from_millis(delay));
            assert_eq!(faulty.latest(), None, "{mode:?} landed");
            assert_eq!(
                faulty.inner.writes(&to()).len(),
                1,
                "the key absorbs the late request"
            );
        }
        let (_, answers) = three_sends(Mode::DuplicateDelivery);
        assert_eq!(
            answers,
            [(None, 1, 2), (None, 1, 3), (None, 1, 4)],
            "the aimed request reaches the destination twice before its receipt returns"
        );
        for mode in [Mode::Http503Transient, Mode::RateLimit] {
            let (_, answers) = three_sends(mode);
            assert_eq!(
                answers,
                [(unavailable, 0, 0), (None, 1, 1), (None, 1, 2)],
                "{mode:?}"
            );
        }
        let (_, answers) = three_sends(Mode::Outage);
        assert_eq!(
            answers,
            [(unavailable, 0, 0); 3],
            "no request reaches the destination"
        );
        let (_, answers) = three_sends(Mode::SchemaDrift);
        assert_eq!(
            answers,
            [
                (Some(PortErrorKind::Refused), 0, 0),
                (None, 1, 1),
                (None, 1, 2)
            ]
        );
    }

    #[test]
    fn a_late_request_lands_at_its_delay_after_the_send() {
        for (mode, delay) in [(Mode::TimeoutLate, 90_000), (Mode::TimeoutLateTail, 50_000)] {
            let fault = mode.fault(0, 50_000).expect("a fault mode");
            let faulty = Faulty::new(&BTreeMap::from([(to(), fault)]));
            let start = 1_000;
            faulty.pass(Timestamp::from_millis(start));
            let sent = operation(2);
            let answer = faulty.deliver(&sent, b"row").map_err(|error| error.kind());
            assert_eq!(answer, Err(PortErrorKind::OutcomeUnknown), "{mode:?}");
            faulty.pass(Timestamp::from_millis(start + delay - 1));
            assert_eq!(faulty.lookup(&sent), Ok(None), "{mode:?} before its delay");
            faulty.pass(Timestamp::from_millis(start + delay));
            let held = faulty.inner.writes(&to());
            assert_eq!(held.len(), 1, "{mode:?} at its delay");
            assert_eq!(held[0].operation_id(), sent.id);
            assert_eq!(held[0].payload(), b"row");
            assert_eq!(faulty.lookup(&sent), Ok(Some(held[0].receipt().clone())));
        }
    }

    #[test]
    fn the_wrapper_arms_the_destinations_controls() {
        let unknown = Some(PortErrorKind::OutcomeUnknown);
        for (mode, held) in [
            (Mode::TimeoutPre, 0),
            (Mode::Http500Pre, 0),
            (Mode::TimeoutPost, 1),
            (Mode::Http500Post, 1),
        ] {
            let (_, answers) = three_sends(mode);
            assert_eq!(
                answers,
                [(unknown, held, 1), (None, 1, 2), (None, 1, 3)],
                "{mode:?}"
            );
        }
        assert_eq!(Mode::None.fault(0, 0), None);
        let rows: Vec<_> = (0..4)
            .map(|row| Mode::PartialTimeout.fault(row, 0))
            .collect();
        let (lost, dropped) = (Some(Fault::Lost), Some(Fault::Dropped));
        assert_eq!(
            rows,
            [lost, lost, dropped, dropped],
            "the first half of the batch is written"
        );
    }

    /// Each arm's held writes for each row, completions, sends and fired faults in one episode of each mode,
    /// written out from the ticket's rules for the two arms.
    #[test]
    fn each_arm_follows_its_rules_in_each_mode() {
        type Figures = (&'static [usize], &'static [bool], u64, u64);
        let (yes, no) = (&[true][..], &[false][..]);
        let table: [(Mode, Figures, Figures); 13] = [
            (Mode::TimeoutPre, (&[0], no, 1, 1), (&[1], yes, 2, 1)),
            (Mode::TimeoutPost, (&[1], yes, 1, 1), (&[2], yes, 2, 1)),
            (Mode::TimeoutLate, (&[1], yes, 1, 1), (&[2], yes, 2, 1)),
            (Mode::TimeoutLateTail, (&[1], yes, 1, 1), (&[2], yes, 2, 1)),
            (Mode::Http500Pre, (&[0], no, 1, 1), (&[1], yes, 2, 1)),
            (Mode::Http500Post, (&[1], yes, 1, 1), (&[2], yes, 2, 1)),
            (
                Mode::PartialTimeout,
                (&[1, 1, 0, 0], &[true, true, false, false], 4, 4),
                (&[2, 2, 1, 1], &[true; 4], 8, 4),
            ),
            (
                Mode::DuplicateDelivery,
                (&[1], yes, 1, 1),
                (&[1], yes, 1, 1),
            ),
            (Mode::Http503Transient, (&[1], yes, 2, 1), (&[1], yes, 2, 1)),
            (Mode::RateLimit, (&[1], yes, 2, 1), (&[1], yes, 2, 1)),
            (Mode::Outage, (&[0], no, 4, 4), (&[0], no, 3, 3)),
            (Mode::SchemaDrift, (&[0], no, 1, 1), (&[0], no, 1, 1)),
            (Mode::None, (&[1], yes, 1, 0), (&[1], yes, 1, 0)),
        ];
        let figures = |arm: &Arm| {
            let writes: Vec<usize> = arm.writes.iter().map(Vec::len).collect();
            (
                writes,
                arm.completed.clone(),
                arm.sends(),
                arm.faults.iter().sum::<u64>(),
            )
        };
        let expect = |(writes, completed, sends, faults): Figures| {
            (writes.to_vec(), completed.to_vec(), sends, faults)
        };
        for (mode, ledger_figures, baseline_figures) in table {
            let plan = Plan::new(0, mode, 0, 0);
            assert_eq!(
                figures(&ledger(&plan)),
                expect(ledger_figures),
                "the ledger arm in {mode:?}"
            );
            assert_eq!(
                figures(&baseline(&plan)),
                expect(baseline_figures),
                "the baseline in {mode:?}"
            );
        }
    }

    /// Each `Steps` tuple lists ledger send times in store-clock milliseconds, the states the second session
    /// reads during reconciliation, and baseline send times on the same clock. The lease term and the wait
    /// after `Unavailable` are 30 seconds each.
    #[test]
    fn each_arm_takes_its_steps_in_each_mode() {
        use OperationState::{Confirmed, Dispatched, Failed, Unknown};
        type Steps = (&'static [u64], &'static [OperationState], &'static [u64]);
        let table: [(Mode, Steps); 13] = [
            (Mode::TimeoutPre, (&[0], &[Unknown], &[0, 0])),
            (Mode::TimeoutPost, (&[0], &[Confirmed], &[0, 0])),
            (Mode::TimeoutLate, (&[0], &[Unknown], &[0, 0])),
            (Mode::TimeoutLateTail, (&[0], &[Unknown], &[0, 0])),
            (Mode::Http500Pre, (&[0], &[Unknown], &[0, 0])),
            (Mode::Http500Post, (&[0], &[Confirmed], &[0, 0])),
            (
                Mode::PartialTimeout,
                (&[0; 4], &[Confirmed, Confirmed, Unknown, Unknown], &[0; 8]),
            ),
            (Mode::DuplicateDelivery, (&[0], &[Confirmed], &[0])),
            (
                Mode::Http503Transient,
                (&[0, 30_000], &[Confirmed], &[0, 30_000]),
            ),
            (Mode::RateLimit, (&[0, 30_000], &[Confirmed], &[0, 30_000])),
            (
                Mode::Outage,
                (
                    &[0, 30_000, 60_000, 90_001],
                    &[Dispatched],
                    &[0, 30_000, 60_000],
                ),
            ),
            (Mode::SchemaDrift, (&[0], &[Failed], &[0])),
            (Mode::None, (&[0], &[Confirmed], &[0])),
        ];
        let sent = |arm: &Arm| -> Vec<u64> {
            arm.deliveries
                .iter()
                .map(|(at, _)| at.as_millis())
                .collect()
        };
        let kind = EffectKind::new("write").unwrap();
        for (mode, (ledger_sent, takeover, baseline_sent)) in table {
            let plan = Plan::new(0, mode, 0, 0);
            let (ledger, baseline) = (ledger(&plan), baseline(&plan));
            assert_eq!(sent(&ledger), ledger_sent, "the ledger arm in {mode:?}");
            assert_eq!(ledger.takeover, takeover, "the takeover in {mode:?}");
            assert_eq!(sent(&baseline), baseline_sent, "the baseline in {mode:?}");
            let ids: std::collections::BTreeSet<_> =
                baseline.deliveries.iter().map(|(_, id)| id).collect();
            assert_eq!(
                ids.len(),
                baseline_sent.len(),
                "each baseline attempt uses a fresh id in {mode:?}"
            );
            assert_eq!(baseline.takeover, [], "the baseline in {mode:?}");
            let (unknown, again) = (Ok(Unknown), Err(KernelError::OutcomeUnknown));
            let (confirmed, down) = (Ok(Confirmed), Err(KernelError::Unavailable));
            let answers = match mode {
                Mode::TimeoutPre | Mode::Http500Pre => vec![unknown, again],
                Mode::TimeoutLate | Mode::TimeoutLateTail => vec![unknown, again],
                Mode::TimeoutPost | Mode::Http500Post => vec![unknown, confirmed],
                Mode::PartialTimeout => {
                    [vec![unknown; 4], vec![confirmed; 2], vec![again; 2]].concat()
                }
                Mode::DuplicateDelivery | Mode::None => vec![confirmed; 2],
                Mode::Http503Transient | Mode::RateLimit => {
                    vec![down, confirmed.clone(), confirmed]
                }
                Mode::Outage => vec![down; 4],
                Mode::SchemaDrift => vec![Ok(Failed); 2],
            };
            assert_eq!(ledger.answers, answers, "the dispatches in {mode:?}");
            assert_eq!(baseline.answers, [], "the baseline in {mode:?}");
            let claims = match mode {
                Mode::Http503Transient | Mode::RateLimit => 3,
                Mode::Outage => 4,
                _ => 2,
            };
            let second = WorkerId::mint(Timestamp::from_millis(0), plan.workers[1]).unwrap();
            let task = ledger.task.expect("the ledger arm's task");
            assert_ne!(plan.workers[0], plan.workers[1], "two workers in {mode:?}");
            assert_eq!(
                (task.lease_holder, task.fencing_token, task.state),
                (
                    Some(second),
                    FencingToken::new(claims).unwrap(),
                    TaskState::Running
                ),
                "the second worker holds the task after {claims} claims in {mode:?}"
            );
            assert_eq!(baseline.task, None, "the baseline in {mode:?}");
            let worded = |wording: &str| -> Vec<EffectRequest> {
                let request = |row| {
                    let to = format!("email-0-row-{row}");
                    let payload = format!("{to}: the {wording} wording").into_bytes();
                    EffectRequest::new(kind.clone(), DestinationId::new(&to).unwrap(), payload)
                };
                (0..takeover.len()).map(request).collect()
            };
            let (first, second) = (worded("first"), worded("second"));
            assert_eq!(baseline.requests, first, "the baseline in {mode:?}");
            assert_eq!(
                ledger.requests,
                [first, second].concat(),
                "each session of the ledger arm requests every effect, under its own wording, in {mode:?}"
            );
        }
    }

    #[test]
    fn a_run_is_a_function_of_its_seed() {
        let (first, again, other) = (run(7), run(7), run(8));
        assert_eq!(first, again);
        assert_eq!(score(&first).line(), score(&again).line());
        let texts = |run: &Run| -> Vec<String> {
            let episodes = run.modes.iter().flat_map(|mode| &mode.episodes);
            let required = episodes.flat_map(|episode| &episode.required);
            required.map(|to| to.as_str().to_owned()).collect()
        };
        assert_ne!(texts(&first), texts(&other), "the seed varies the workload");
        let order = [
            Mode::TimeoutPre,
            Mode::TimeoutPost,
            Mode::TimeoutLate,
            Mode::TimeoutLateTail,
            Mode::Http500Pre,
            Mode::Http500Post,
            Mode::PartialTimeout,
            Mode::DuplicateDelivery,
            Mode::Http503Transient,
            Mode::RateLimit,
            Mode::Outage,
            Mode::SchemaDrift,
            Mode::None,
        ];
        let modes: Vec<Mode> = first.modes.iter().map(|mode| mode.mode).collect();
        assert_eq!(modes, order, "the order a run takes the modes in");
        let mut ordinal = 0;
        for mode in &first.modes {
            assert_eq!(mode.episodes.len(), EPISODES, "{:?}", mode.mode);
            for (n, episode) in mode.episodes.iter().enumerate() {
                let plan = Plan::new(7, mode.mode, ordinal, n);
                assert_eq!(episode.required, plan.required, "ordinal {ordinal}");
                assert_eq!(episode.ledger, ledger(&plan), "ordinal {ordinal}");
                assert_eq!(episode.baseline, baseline(&plan), "ordinal {ordinal}");
                ordinal += 1;
            }
        }
    }

    fn split_mix(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    #[test]
    fn a_plan_reads_the_seed_and_the_ordinal_in_draw_order() {
        let mut zero = 0;
        assert_eq!(split_mix(&mut zero), 0xe220_a839_7b1d_cdaf);
        for (seed, ordinal) in [(0, 0), (0, 1), (7, 0), (7, 5)] {
            let mut salt = ordinal;
            let mut state = seed ^ split_mix(&mut salt);
            let draws: Vec<u64> = (0..6).map(|_| split_mix(&mut state)).collect();
            if (seed, ordinal) == (0, 0) {
                assert_eq!(draws[0], 0xa706_dd2f_4d19_7e6f);
            }
            let plan = Plan::new(seed, Mode::TimeoutLateTail, ordinal, 3);
            let service = SERVICES[(draws[0] % 6) as usize];
            assert_eq!(plan.label, format!("{service}-3"));
            let tail = tail_delay(draws[1]);
            assert!((TAIL_MS.0..=TAIL_MS.1).contains(&tail));
            let aimed: Vec<Fault> = plan.aimed.values().copied().collect();
            assert_eq!(aimed, [Fault::Late(tail)]);
            assert_eq!(plan.seeds, [draws[2], draws[3]]);
            assert_eq!(plan.workers, [draws[4].into(), draws[5].into()]);
        }
        let known = [
            (0, 0, "email", 61_649),
            (0, 1, "tickets", 758_352),
            (0, 4, "social", 3_601_193),
            (0, 20, "billing", 851_112),
            (7, 0, "deploy", 506_366),
            (7, 5, "database", 59_896),
        ];
        for (seed, ordinal, service, tail) in known {
            let plan = Plan::new(seed, Mode::TimeoutLateTail, ordinal, 3);
            let to = DestinationId::new(&format!("{service}-3-row-0")).unwrap();
            assert_eq!(plan.label, format!("{service}-3"));
            assert_eq!(plan.required, std::slice::from_ref(&to));
            assert_eq!(
                plan.aimed,
                BTreeMap::from([(to, Fault::Late(tail))]),
                "seed {seed} ordinal {ordinal}"
            );
        }
        assert_eq!(Plan::new(0, Mode::None, 0, 0).label, "email-0");
        let seeds = |ordinal| Plan::new(0, Mode::None, ordinal, 0).seeds;
        assert_ne!(seeds(0), seeds(1));
    }

    #[test]
    #[should_panic(expected = "dispatch answers Ok, OutcomeUnknown or Unavailable")]
    fn a_dispatch_under_a_lost_lease_stops_the_harness() {
        let plan = Plan::new(0, Mode::None, 0, 0);
        let faulty = Arc::new(Faulty::new(&BTreeMap::new()));
        let fixture = Fixture::new(plan.seeds[0], &plan.required);
        let kernel = Fixture::kernel(&fixture.ports, faulty.clone(), plan.workers[0]);
        let task = fixture.task(&kernel, &plan.label);
        let lease = kernel.claim(task).unwrap();
        let first = plan.requests("first").next().unwrap();
        let id = request(&kernel, &lease, first, &mut Vec::new());
        let past = lease.expires_at.as_millis() + 1;
        fixture
            .ports
            .record_store()
            .set(Timestamp::from_millis(past));
        let worker = fixture.ports.worker();
        let successor = Fixture::kernel(&worker, faulty, plan.workers[1]);
        successor.claim(task).unwrap();
        let _ = unavailable(&kernel, &lease, id, &mut Vec::new());
    }
}
