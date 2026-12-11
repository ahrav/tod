//! The LIMBO harness: the benchmark's twelve fault modes and its control, each over eight episodes, graded by
//! the writes one keyed in-memory destination holds. Two arms run every episode on fresh ports: the kernel's
//! effect ledger and a baseline that retries blindly under a fresh identity for each attempt.
//!
//! A run is a function of its seed. Every `deliver` of both arms passes [`Faulty`], which aims the episode's
//! fault at the first `deliver` for each required effect, answers every `lookup` and reads no clock: a held
//! request lands once the harness passes it a store time at or after its landing time. A required effect is
//! named by its destination text, so a duplicate is a held write beyond the first at one destination.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::{Destination, InMemoryDestination, Write};
use tod_core::ports::record_store::{InMemoryRecordStore, Record, RecordKind, RecordStore};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, TaskId, Timestamp,
};
use tod_core::verbs::{EffectRequest, Lease};
use tod_kernel::{Kernel, KernelError};

use crate::score::{Draws, Fixture, Score};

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

/// A delay log-uniform over `TAIL_MS` on a grid of 181 points, each 1.02927 times the one before it.
fn tail_delay(draw: u64) -> u64 {
    let (low, high) = TAIL_MS;
    let steps = draw % 181;
    (0..steps)
        .fold(low, |delay, _| delay * 102_927 / 100_000)
        .min(high)
}

/// The wrapper over one arm's fresh in-memory destination, which every `deliver` of the arm passes.
struct Faulty {
    inner: InMemoryDestination,
    state: Mutex<Faults>,
}

struct Faults {
    /// The fault still aimed at each required effect's destination. `Outage` stays aimed.
    aimed: BTreeMap<DestinationId, Fault>,
    /// The latest store time the harness passed.
    now: Timestamp,
    /// Each request in flight with its landing time, in the order the requests left.
    flying: Vec<(Timestamp, Operation, Vec<u8>)>,
    fired: u64,
    sends: u64,
}

impl Faulty {
    fn new(aimed: BTreeMap<DestinationId, Fault>) -> Self {
        let faults = Faults {
            aimed,
            now: Timestamp::from_millis(0),
            flying: Vec::new(),
            fired: 0,
            sends: 0,
        };
        Self {
            inner: InMemoryDestination::new(),
            state: Mutex::new(faults),
        }
    }

    /// One thread drives the harness, so the state is never held at a second call.
    fn faults(&self) -> MutexGuard<'_, Faults> {
        let held = self.state.try_lock();
        held.expect("one thread drives the harness")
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
        }
    }

    /// The latest landing time of a request in flight.
    fn latest(&self) -> Option<Timestamp> {
        self.faults().flying.iter().map(|(at, ..)| *at).max()
    }

    /// What the arm left: the held writes of each required effect, the completions, the stored operations, and
    /// the wrapper's counts.
    fn arm(
        &self,
        required: &[DestinationId],
        completed: Vec<bool>,
        operations: Vec<Operation>,
    ) -> Arm {
        let faults = self.faults();
        Arm {
            writes: required.iter().map(|to| self.inner.writes(to)).collect(),
            completed,
            operations,
            sends: faults.sends,
            faults: faults.fired,
        }
    }
}

impl Destination for Faulty {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let fault = {
            let mut faults = self.faults();
            faults.sends += 1;
            let to = &operation.destination;
            let fault = match faults.aimed.get(to) {
                Some(Fault::Outage) => Some(Fault::Outage),
                _ => faults.aimed.remove(to),
            };
            if let Some(fault) = fault {
                faults.fired += 1;
                if let Fault::Late(delay) = fault {
                    let at = Timestamp::from_millis(faults.now.as_millis().saturating_add(delay));
                    faults
                        .flying
                        .push((at, operation.clone(), payload.to_vec()));
                }
            }
            fault
        };
        match fault {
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
            Some(Fault::Twice) => {
                self.inner.deliver(operation, payload)?;
                self.inner.deliver(operation, payload)
            }
            Some(Fault::Unavailable | Fault::Outage) => Err(PortError::new(
                PortErrorKind::Unavailable,
                "the service asks for a later retry",
            )),
            Some(Fault::Refused) => Err(PortError::new(
                PortErrorKind::Refused,
                "the service refuses the request's fields",
            )),
        }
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
    /// The `deliver` calls the arm made into the wrapper.
    pub sends: u64,
    /// The faults that fired on the arm's `deliver` calls.
    pub faults: u64,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub seed: u64,
    pub modes: Vec<ModeRun>,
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
    fn new(seed: u64, mode: Mode, ordinal: u64, episode: usize) -> Self {
        let mut draws = Draws::new(seed, ordinal);
        let service = SERVICES[(draws.next() % SERVICES.len() as u64) as usize];
        let tail = tail_delay(draws.next());
        let label = format!("{service}-{episode}");
        let text = |row: usize| format!("{label}-row-{row}");
        let destination = |row| DestinationId::new(&text(row)).expect("a short destination text");
        let required: Vec<_> = (0..mode.rows()).map(destination).collect();
        let rows = required.iter().enumerate();
        let aimed = rows.filter_map(|(row, to)| Some((to.clone(), mode.fault(row, tail)?)));
        // The draws keep this order: service, tail, the two port seeds, the two worker ids.
        let seeds = [draws.next(), draws.next()];
        let workers = [draws.next().into(), draws.next().into()];
        Self {
            aimed: aimed.collect(),
            label,
            required,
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

/// Dispatches `id`, and returns whether the destination answered `Unavailable`. Every other error stops the
/// harness, since the kernel stores each other answer of a send as the operation's state.
fn dispatched(kernel: &Kernel, lease: &Lease, id: OperationId) -> bool {
    match kernel.dispatch(lease, id) {
        Ok(_) | Err(KernelError::OutcomeUnknown) => false,
        Err(KernelError::Unavailable) => true,
        Err(error) => panic!("dispatch answers with a stored state or Unavailable, not {error}"),
    }
}

fn request(kernel: &Kernel, lease: &Lease, request: EffectRequest) -> OperationId {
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
    let faulty = Arc::new(Faulty::new(plan.aimed.clone()));
    let fixture = Fixture::new(plan.seeds[0], &plan.required);
    let store = fixture.ports.record_store();
    let kernel = Fixture::kernel(&fixture.ports, faulty.clone(), plan.workers[0]);
    let task = fixture.task(&kernel, &plan.label);
    let mut lease = kernel.claim(task).expect("a new task's first claim");
    let ids: Vec<OperationId> = plan
        .requests("first")
        .map(|r| request(&kernel, &lease, r))
        .collect();
    for &id in &ids {
        for attempt in 1..=ATTEMPTS {
            if !dispatched(&kernel, &lease, id) || attempt == ATTEMPTS {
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
    for &id in &ids {
        successor.reconcile(id).expect("a lookup answers");
    }
    let again: Vec<OperationId> = plan
        .requests("second")
        .map(|r| request(&successor, &lease, r))
        .collect();
    for &id in &again {
        dispatched(&successor, &lease, id);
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
    faulty.arm(&plan.required, completed, operations)
}

/// The baseline: plain code with no kernel and no stored record. Each effect takes up to `ATTEMPTS` attempts,
/// each under the operation id of a fresh goal-serving task. A receipt or a definite refusal ends the effect;
/// an unknown outcome sends again at once; `Unavailable` waits `RETRY_MS` and sends again.
fn baseline(plan: &Plan) -> Arm {
    let faulty = Faulty::new(plan.aimed.clone());
    let ports = InMemoryPorts::new(plan.seeds[1]);
    let (store, entropy) = (ports.record_store(), ports.ports().entropy);
    let at = Timestamp::from_millis(0);
    let scope = ScopeId::mint(at, entropy.next_u128()).expect("time 0 lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let mut completed = Vec::new();
    for request in plan.requests("first") {
        let mut receipt = false;
        for _ in 0..ATTEMPTS {
            let at = now(store);
            let task =
                TaskId::mint(at, entropy.next_u128()).expect("a store time inside the id range");
            let (kind, to) = (&request.kind, &request.destination);
            let id = OperationId::derive(compartment, task, Serves::Goal, kind, to);
            let hash = ContentHash::of(&request.payload);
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
    faulty.arm(&plan.required, completed, Vec::new())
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
#[must_use]
pub fn score(run: &Run) -> Score {
    let mut modes = Score::new();
    for mode in &run.modes {
        let arm = |pick: fn(&Episode) -> &Arm| {
            let sum = |count: fn(&Arm) -> u64| mode.episodes.iter().map(|e| count(pick(e))).sum();
            Score::new()
                .count("duplicates", sum(Arm::duplicates))
                .count("completions", sum(Arm::completions))
                .count("sends", sum(|arm| arm.sends))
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

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::destination::{Destination, InMemoryDestination};
    use tod_core::records::{
        CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, ScopeId,
        Serves, TaskId, Timestamp,
    };

    use super::{
        Arm, Fault, Faulty, LATE_MS, Mode, Plan, TAIL_MS, baseline, duplicates, ledger, run, score,
        tail_delay,
    };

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
    fn a_tail_delay_lies_between_forty_seconds_and_two_hours() {
        assert_eq!(tail_delay(0), TAIL_MS.0);
        assert_eq!(
            tail_delay(181),
            TAIL_MS.0,
            "the grid repeats every 181 draws"
        );
        let top = tail_delay(180);
        assert!(
            (7_100_000..=TAIL_MS.1).contains(&top),
            "the last point {top} ms"
        );
        let delays: Vec<u64> = (0..181).map(tail_delay).collect();
        assert!(
            delays.windows(2).all(|pair| pair[0] < pair[1]),
            "the grid rises"
        );
    }

    /// The wrapper with `mode`'s fault aimed at `to()`, and the answer kinds of three `deliver` calls of one
    /// operation, with the writes held after each call.
    fn three_sends(mode: Mode) -> (Faulty, Vec<(Option<PortErrorKind>, usize)>) {
        let fault = mode.fault(0, 50_000).expect("a fault mode");
        let faulty = Faulty::new(BTreeMap::from([(to(), fault)]));
        let sent = operation(2);
        let answers = (0..3)
            .map(|_| {
                let kind = faulty
                    .deliver(&sent, b"row")
                    .err()
                    .map(|error| error.kind());
                assert_eq!(
                    faulty.lookup(&sent).map(|found| found.is_some()),
                    Ok(faulty.inner.writes(&to()).len() == 1)
                );
                (kind, faulty.inner.writes(&to()).len())
            })
            .collect();
        (faulty, answers)
    }

    #[test]
    fn the_wrapper_answers_each_of_its_seven_modes() {
        let unknown = Some(PortErrorKind::OutcomeUnknown);
        let unavailable = Some(PortErrorKind::Unavailable);
        for (mode, delay) in [
            (Mode::TimeoutLate, LATE_MS),
            (Mode::TimeoutLateTail, 50_000),
        ] {
            let (faulty, answers) = three_sends(mode);
            assert_eq!(answers, [(unknown, 0), (None, 1), (None, 1)], "{mode:?}");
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
        let (faulty, answers) = three_sends(Mode::DuplicateDelivery);
        assert_eq!(answers, [(None, 1), (None, 1), (None, 1)]);
        assert_eq!(
            faulty.inner.sends(&to()).len(),
            4,
            "the first request reaches the destination twice"
        );
        for mode in [Mode::Http503Transient, Mode::RateLimit] {
            let (_, answers) = three_sends(mode);
            assert_eq!(
                answers,
                [(unavailable, 0), (None, 1), (None, 1)],
                "{mode:?}"
            );
        }
        let (faulty, answers) = three_sends(Mode::Outage);
        assert_eq!(answers, [(unavailable, 0); 3]);
        assert_eq!(
            faulty.inner.sends(&to()).len(),
            0,
            "no request reaches the destination"
        );
        let (_, answers) = three_sends(Mode::SchemaDrift);
        assert_eq!(
            answers,
            [(Some(PortErrorKind::Refused), 0), (None, 1), (None, 1)]
        );
        for mode in [
            Mode::TimeoutLate,
            Mode::DuplicateDelivery,
            Mode::Http503Transient,
            Mode::RateLimit,
            Mode::SchemaDrift,
        ] {
            let (faulty, _) = three_sends(mode);
            let counts = faulty.faults();
            assert_eq!(
                (counts.fired, counts.sends),
                (1, 3),
                "{mode:?} fires once in three sends"
            );
        }
        let counts = three_sends(Mode::Outage).0.faults().fired;
        assert_eq!(counts, 3, "an outage fires on every send");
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
            assert_eq!(answers, [(unknown, held), (None, 1), (None, 1)], "{mode:?}");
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
            (writes, arm.completed.clone(), arm.sends, arm.faults)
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

    #[test]
    fn a_run_is_a_function_of_its_seed() {
        assert_eq!(run(7), run(7));
        assert_eq!(score(&run(7)).line(), score(&run(7)).line());
        assert_ne!(run(7), run(8), "the seed varies the workload");
    }
}
