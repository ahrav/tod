//! The engine: the loop that picks a slot and runs one role step, the nested steps inside a granted port call,
//! the oracle after each change and the fault phase.
//!
//! One thread runs a run. The engine holds its lock for one decision or one record, and releases it before a
//! role step, an adapter call or `World::snapshot`. A slot on the stack stands outside the slot table, and
//! only table entries take a step or a refill. The engine reads a stacked slot's verb and lease from its own
//! state, recorded at the verb's start mark and cleared at its end mark.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::mem::ManuallyDrop;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{
    CommitError, PageLimit, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Versioned,
};
use tod_core::predicates::{
    Concern, ExpectedWork, Snapshot, Tally, check_end, check_state, check_step, i5_e, i6_c,
};
use tod_core::records::{
    CorrelationId, EventId, EventStatus, FencingToken, Key, OperationId, OperationState, ScopeId,
    SourceId, TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{
    IntakeHealth, LEASE_TERM_MS, Lease, REST_CEILING_TERMS, RESTART_BOUND, StepEnd, rest_ms,
};

use crate::facts::{Paths, fact_paths};
use crate::faults::{
    Answer, Between, CallContext, Episode, FaultPlan, Holder, MAX_CLOCK_OFFSET_MS, Order, slot_id,
};
use crate::liveness::{PASS_CREDIT, PER_END, PER_GRANT, PER_SEEK, PER_UNKNOWN, PER_WAKE};
use crate::ports::{
    Call, DEAD_SLOT_PANIC, Engine, Found, Grant, Keys, Leased, Method, OperationPut, Outcome,
    PassMark, Port, Probe, Reading, Slack, SlotId, Stage, Verb, Window, hold,
};
use crate::report::{Counts, Decision, Failure, FailureId, Oracle, Report, Word};
use crate::roles::operator::moved;
use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};
use crate::roles::{Did, Role, classify, passed_unknowns};
use crate::scenarios::{Push, Scenario, View};
use crate::seed::{Streams, below};
use crate::slot::{
    Attempt, Evidence, Ground, Mark, Phase, Shared, SlotContext, admitted, commit_step, finished,
    found, grounds, lease_floor, link_checks, opens, over_bound, pass_fence, registration, rests,
    watched, woke,
};
use crate::world::World;

pub const KIND_PICK: u16 = 0x0300;
pub const KIND_PUSH: u16 = 0x0301;
pub const KIND_LIVENESS_CLOCK: u16 = 0x0302;

pub const FAULT_BOUND: u32 = 600;
pub const STORE_START: Timestamp = Timestamp::from_millis(MAX_CLOCK_OFFSET_MS + 1);
/// `renewal.late` judges a pass whose lease has at most `RENEW_BY_MS` milliseconds left at the start mark.
/// The kernel's renewal threshold satisfies `RENEW_BY_MS < RENEW_AHEAD_MS < RENEW_FROM_MS`.
pub const RENEW_BY_MS: u64 = LEASE_TERM_MS / 2;
pub const RENEW_FROM_MS: u64 = LEASE_TERM_MS / 4 * 3;
/// `take_in.late` requires `current.read_intake` when `current.reading` is at least `TAKE_IN_BY_MS` milliseconds
/// after `worker.reference`, `worker.holds_run` is true, and both `faulted` and `take_in_exempt` are false.
/// `TAKE_IN_BY_MS` equals the kernel's `TAKE_IN_MS`.
pub const TAKE_IN_BY_MS: u64 = 1_000;

pub mod witness;

/// The verb in flight of a slot, recorded at its start mark and cleared at its end mark.
struct Flight {
    mark: Mark,
    /// The run's last snapshot at the start mark.
    start: Option<Arc<Snapshot>>,
    /// The store's time at the start mark.
    at: Timestamp,
    has_applied: bool,
    /// A completion eligible for the marked registration was pending at the verb's start.
    pending_completion: bool,
    commit_attempts: u32,
    /// The lease's token differed from its task's stored token at the start mark.
    stale: bool,
    /// For an `intake`, its source's stored position at the start mark.
    stored: Option<u64>,
    /// `true` once an applied commit of this `intake` moved its cursor by exactly `COMMIT_BOUND` deliveries.
    full: bool,
    /// `true` once this `intake` counted `SPLIT_READ`.
    split: bool,
    /// For an `intake`, the deliveries its source held past the stored cursor at its last source read.
    backlog: u64,
    /// `marked` identifies the operation that the `dispatch`'s own applied commit set to `Dispatched`.
    marked: Option<OperationId>,
    /// For `RegisterWait` with a lease, `completion_pending` records whether a matching completion existed at
    /// the start mark. Otherwise, `completion_pending` is `false`.
    completion_pending: bool,
    /// `first_reads` holds each `Key` that `credits` in `Run::reading` accepted as the sole row key of a `Reading`.
    first_reads: BTreeSet<Key>,
    /// `refused_calls` counts the port calls of a `Bind` or a `Dispatch` that started in the liveness phase while
    /// `stands_moved` returned `true`. An applied commit of the verb sets `refused_calls` to `None`.
    refused_calls: Option<u32>,
}

/// `Acks` tracks lost and pending acknowledgements for `fault.ack_again`. `lost` holds, per source, each
/// position whose acknowledgement a fault lost and that no later acknowledgement has covered; `pending` holds,
/// per slot, the source and the position that its `intake` committed past the adapter's acknowledged position
/// and has yet to acknowledge; `refused` holds each slot whose `ack` in flight was granted `FailBefore` or
/// `Crash`, from that grant until the engine applies it.
#[derive(Default)]
struct Acks {
    lost: BTreeMap<SourceId, BTreeSet<u64>>,
    pending: BTreeMap<SlotId, (SourceId, u64)>,
    refused: BTreeSet<SlotId>,
}

impl Acks {
    /// `slot`'s `intake` commit moved `source`'s cursor to `position` while the adapter acknowledged through
    /// `acked`: the position is pending for the slot where it lies past `acked`.
    fn committed(&mut self, slot: SlotId, source: SourceId, position: u64, acked: u64) {
        self.pending.remove(&slot);
        if position > acked {
            self.pending.insert(slot, (source, position));
        }
    }

    /// A fault cut or refused `slot`'s acknowledgement, or applied its commit and reported it unavailable:
    /// `cut` records the slot's pending position as lost where it lies past `acked`, and returns whether it did.
    fn cut(&mut self, slot: SlotId, acked: u64) -> bool {
        let Some((source, position)) = self.pending.remove(&slot) else {
            return false;
        };
        let lost = position > acked;
        if lost {
            self.lost.entry(source).or_default().insert(position);
        }
        lost
    }

    /// `slot`'s acknowledgement of `source` returned; `moved` holds the adapter's new position if it advanced.
    /// `answered` retires the lost positions of `source` through the new position, and returns `true` where it
    /// retired at least one, the new position is at or below the position stored at the `intake`'s start mark
    /// (`held`), and no other slot's `intake` of the source holds a pending position at or past the highest
    /// retired one. A `FailBefore` or `Crash` grant disqualifies a peer's pending position from the coverage
    /// check.
    fn answered(
        &mut self,
        slot: SlotId,
        source: &SourceId,
        moved: Option<u64>,
        held: Option<u64>,
    ) -> bool {
        self.pending.remove(&slot);
        let (Some(now), Some(lost)) = (moved, self.lost.get_mut(source)) else {
            return false;
        };
        let retired = lost.iter().copied().filter(|at| *at <= now).max();
        lost.retain(|at| *at > now);
        let Some(highest) = retired else {
            return false;
        };
        let peer = self.pending.iter().any(|(peer, (pending, at))| {
            !self.refused.contains(peer) && pending == source && *at >= highest
        });
        held.is_some_and(|held| now <= held) && !peer
    }

    /// `ended` runs at the end mark of `slot`'s verb: the slot's next verb starts with an empty pending position
    /// and outside `refused`.
    fn ended(&mut self, slot: SlotId) {
        self.pending.remove(&slot);
        self.refused.remove(&slot);
    }
}

/// Episode 2's watch over the stale holder's verb, from the other slot's claim to the verb's end.
struct StaleWatch {
    holder: SlotId,
    counter: &'static str,
    task: TaskId,
    token: FencingToken,
}

type Roles = Vec<ManuallyDrop<Box<dyn Role>>>;

/// The count of changes outside the slot, `Core.changes` less `Passes.own`, and the phase at a pass mark.
type Pair = (u64, Phase);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Passing {
    #[default]
    Outside,
    Due,
    Spent,
}

#[derive(Debug, Default)]
struct Passes {
    passing: Passing,
    /// Subtracting `own` from `core.changes` keeps the change component of `at` stable when both counters advance
    /// together.
    own: u64,
    slack: Option<(Pair, Slack)>,
    scans: Option<(SourceId, PageLimit)>,
    unsure: Option<Leased>,
    current: CurrentPass,
    worker: WorkerHistory,
}

#[derive(Debug, Default)]
struct WorkerHistory {
    unbound: BTreeMap<EventId, Sweep>,
    holds_run: bool,
    reference: Option<Timestamp>,
    claim: Option<SeenClaim>,
    /// `held` retains the task ID and fencing token of the last lease `minted` detects between the slot's pass marks.
    held: Option<Leased>,
}

#[derive(Debug)]
struct SeenClaim {
    task: TaskId,
    /// `admitted` caches the `admits_claim` result per claim.
    admitted: Option<bool>,
    /// The first start of an admitted claim sets `start_paid` for the rest of that claim.
    start_paid: bool,
}

#[derive(Debug, Default)]
struct CurrentPass {
    /// The store's time at the pass's start mark.
    at: Option<Timestamp>,
    faulted: bool,
    read_intake: bool,
    seek_credited: bool,
    claimed: Option<TaskId>,
    reading: Option<Timestamp>,
    lease: Option<Leased>,
    /// At the start mark, `least` records `after(at, LEASE_TERM_MS)` when `due` is true.
    least: Option<Timestamp>,
    spared: Option<Timestamp>,
    kept: Vec<Leased>,
    woken: Vec<(Leased, Timestamp)>,
    unbound: Vec<EventId>,
    sweep: Sweep,
}

#[derive(Debug, Clone, Copy, Default)]
struct Sweep {
    passes: usize,
    pending: usize,
    position: u64,
}

const fn after(at: Timestamp, ms: u64) -> Timestamp {
    Timestamp::from_millis(at.as_millis().saturating_add(ms))
}

/// `most_claims` counts claim starts from time zero through the end of the claim window, inclusive. The claim
/// window spans one lease term followed by the maximum rest of `REST_CEILING_TERMS` lease terms.
fn most_claims() -> u32 {
    let (mut claims, mut at) = (0, 0);
    while at <= (REST_CEILING_TERMS + 1) * LEASE_TERM_MS {
        claims += 1;
        at += LEASE_TERM_MS;
        if claims >= RESTART_BOUND {
            at += rest_ms(claims);
        }
    }
    claims
}

struct Seat {
    ctx: SlotContext,
    roles: Roles,
    next: usize,
}

/// The engine's state behind its lock.
struct Core {
    plan: FaultPlan,
    report: Report,
    evidence: Vec<Arc<Mutex<Evidence>>>,
    phase: Phase,
    intake_cost: crate::liveness::IntakeCost,
    passes: BTreeMap<SlotId, Passes>,
    /// Port calls per phase that `Run::fail_at_bound` adds to `RUN_BOUND`.
    credit: [u32; 2],
    /// `landed_credit[phase]` sums `credited`'s calls less those that `credited_outside` moves to `passed_credit`.
    landed_credit: [u32; 2],
    passed_credit: [u32; 2],
    /// `rung_credit` counts the inserts into each flight's `first_reads`, up to `PASS_CREDIT`: a ladder rung's key and,
    /// when `over_bound` holds for the flight's verb, a `Key::Operation`. In either case, the key must identify the sole
    /// row in an `Asked::Row` reading.
    /// `Run::fail_at_bound` adds
    /// `rung_credit` to the run's cap; the liveness phase retains its own bound.
    rung_credit: u32,
    /// `refused_calls` accumulates `Flight::refused_calls` from flights that `end` removes, treating `None` as zero and
    /// saturating at `u32::MAX`.
    refused_calls: u32,
    passed_claims: [BTreeMap<TaskId, u32>; 2],
    /// `late_first[phase]` holds each task whose first claim in `passed_claims[phase]` was counted with `claiming_pass` false.
    late_first: [BTreeSet<TaskId>; 2],
    guarded: [Option<TaskId>; 2],
    /// Per slot, the count of its port calls that reached `before`.
    calls: Vec<u32>,
    /// Per phase, the port calls, and the role steps that acted with no port call.
    spent: [u32; 2],
    silent: [u32; 2],
    stack: Vec<SlotId>,
    flights: BTreeMap<SlotId, Flight>,
    workers: Vec<Option<WorkerId>>,
    grants: Vec<Grant>,
    /// Per slot, its last port call was a commit that applied.
    committed: Vec<bool>,
    /// `ahead[slot]` holds what the engine read of the store just before the slot's pending commit or
    /// acknowledgement reached its adapter.
    ahead: Vec<witness::Ahead>,
    acks: Acks,
    /// `first_claims` records the token and worker from each task's first grant, as `witness::grants` reads
    /// one.
    first_claims: BTreeMap<TaskId, (FencingToken, WorkerId)>,
    crashed: BTreeSet<WorkerId>,
    taken_over: BTreeSet<TaskId>,
    /// `behind_crash` holds every task that `taken_over` gained in this run.
    behind_crash: BTreeSet<TaskId>,
    /// `parked` retains each task's parker until `shown.grant` next names that task.
    parked: BTreeMap<TaskId, WorkerId>,
    paths: Paths,
    lost_send: Option<(OperationId, Option<WorkerId>)>,
    /// Each start mark of a slot drops the slot's held grounds; with the oracle on, a bind, a dispatch, a finishing
    /// step or a `CommitStep` with `destinations.len() + 2 > TRANSACTION_BOUND` then holds its own grounds and
    /// their windows.
    windows: BTreeMap<SlotId, Vec<Held>>,
    finishes: BTreeMap<SlotId, FinishWindow>,
    sought: BTreeMap<SlotId, Sought>,
    /// The slot and task of the last grant, as `witness::grants` reads one behind an applied commit of `claim`.
    /// Episode 2 clears it ahead of its nested claim and takes it behind that claim.
    granted: Option<(SlotId, TaskId)>,
    /// Episode 4 uses this slot to match the targeted `deliver` to its outcome.
    lost_answer: Option<SlotId>,
    stale: Option<StaleWatch>,
    last: Option<Arc<Snapshot>>,
    snapshots: u64,
    /// Applied commits, applied acknowledgements and deliveries that reached their adapter.
    effects: u64,
    /// The generation of the fault phase's idle marks: `effects` with pushes, store clock moves, refills, role
    /// steps that acted, top-level and nested, and crash grants returned to a wrapper.
    changes: u64,
    /// Whether this round and the last completed round changed a record version.
    round: (bool, Option<bool>),
    /// `probed_failures` counts `IntakeHealth` completions whose source cursor still holds a `last_failure` at completion.
    probed_failures: u64,
}

impl Core {
    fn phase_index(&self) -> usize {
        usize::from(self.phase == Phase::Liveness)
    }

    fn record(&mut self, slot: Option<SlotId>, kind: u16, value: u64) {
        if self.report.failure.is_some() {
            return;
        }
        let (slot, call) = slot.map_or_else(
            || {
                (
                    Decision::NO_SLOT,
                    self.spent[0].saturating_add(self.spent[1]),
                )
            },
            |slot| (slot.0, self.calls[usize::from(slot.0)]),
        );
        self.report.trace.push(Decision {
            kind,
            slot,
            call,
            value,
        });
    }

    fn drain(&mut self) {
        for choice in self.plan.take_choices() {
            self.record(choice.slot, choice.kind, choice.value);
        }
    }

    fn count(&mut self, name: &'static str) {
        add_all(&mut self.report.witnesses, [(name, 1)]);
    }

    fn changed(&mut self) {
        self.changes = self.changes.wrapping_add(1);
    }

    fn credited(&mut self, calls: u32) {
        let phase = self.phase_index();
        self.landed_credit[phase] = self.landed_credit[phase].saturating_add(calls);
        self.sum_credit(phase);
    }

    fn credited_outside(&mut self, landed: u32, term: u32) {
        let phase = self.phase_index();
        self.landed_credit[phase] = self.landed_credit[phase]
            .checked_sub(landed)
            .expect("a pass credited what it moves out of the landed sum");
        let moved = landed.saturating_add(term);
        self.passed_credit[phase] = self.passed_credit[phase].saturating_add(moved);
        self.sum_credit(phase);
    }

    fn sum_credit(&mut self, phase: usize) {
        let landed = self.landed_credit[phase].min(PASS_CREDIT);
        self.credit[phase] = landed.saturating_add(self.passed_credit[phase]);
    }

    /// `refused` includes verbs in flight. A flight with `refused_calls == None` contributes zero.
    fn refused(&self) -> u32 {
        let flights = self.flights.values().filter_map(|f| f.refused_calls);
        flights.fold(self.refused_calls, u32::saturating_add)
    }

    fn most_admitted(&self, phase: usize, task: TaskId) -> u32 {
        most_claims() + u32::from(self.late_first[phase].contains(&task))
    }

    fn admits_claim(&mut self, task: TaskId, claiming_pass: bool) -> bool {
        let phase = self.phase_index();
        let claims = self.passed_claims[phase].entry(task).or_insert(0);
        *claims = claims.saturating_add(1);
        if *claims == 1 && !claiming_pass {
            self.late_first[phase].insert(task);
        }
        let admitted = *claims <= self.most_admitted(phase, task);
        if !admitted {
            self.guarded[phase].get_or_insert(task);
            self.count(witness::GUARD_OVER);
        }
        admitted
    }

    fn observe_finishes(&mut self, records: &BTreeMap<Key, Versioned>) {
        for (slot, finish) in &mut self.finishes {
            if self.flights.contains_key(slot) {
                finish.take(records);
            }
        }
    }

    fn window(&self, slot: SlotId, stage: Stage) -> Option<Window> {
        if stage == Stage::Unseen {
            return self.finishes.get(&slot).map(|finish| finish.seen);
        }
        let cut = stage == Stage::Cut;
        let stage = if cut { Stage::Size } else { stage };
        let held = self.windows.get(&slot)?;
        let held = held.iter().find(|held| held.ground.stage() == stage)?;
        let [.., refused] = held.at;
        let passed = !refused;
        Some(if cut {
            Window { passed, refused }
        } else {
            held.window
        })
    }
}

/// A check that a unit test adds to every change: it reads the run's last snapshot, the new one and the new
/// one's ordinal.
#[cfg(test)]
pub(crate) type TestCheck = Box<dyn Fn(Option<&Snapshot>, &Snapshot, u64) -> Tally + Send + Sync>;

#[cfg(test)]
pub(crate) type TestHanded = Box<dyn Fn(&Mark, &Snapshot, &Snapshot) + Send + Sync>;

/// A unit test's view of each `after`, ahead of its snapshot: the slot, the call, the outcome and the stack.
#[cfg(test)]
pub(crate) type TestWatch = Box<dyn Fn(SlotId, &Call, &Outcome, &[SlotId]) + Send + Sync>;

/// A unit test's grant in place of the fault plan's at a port call, where it returns one.
#[cfg(test)]
pub(crate) type TestForce = Box<dyn Fn(SlotId, &Call) -> Option<Grant> + Send + Sync>;

/// A unit test's view of each grant that `before` returns to a call of the fault plan's answer.
#[cfg(test)]
pub(crate) type TestGrant = Box<dyn Fn(SlotId, &Call, Grant) + Send + Sync>;

/// A unit test's view of the stored instants that a call of the fault phase hands the fault plan.
#[cfg(test)]
pub(crate) type TestTimestamps = Box<dyn Fn(&[Timestamp]) + Send + Sync>;

#[cfg(test)]
type TestJudgment = Box<dyn Fn(&Run, &Point<'_>, &Report) + Send + Sync>;

/// `Run::judge` drops each violation of `rule` and `clause` at a task that `row` accepts, and adds it to `count`.
#[cfg(test)]
pub(crate) struct TestAside {
    pub(crate) rule: &'static str,
    pub(crate) clause: &'static str,
    pub(crate) row: Box<dyn Fn(&tod_core::records::Task) -> bool + Send + Sync>,
    pub(crate) count: Arc<AtomicU64>,
}

#[cfg(test)]
impl TestAside {
    fn takes(&self, found: &tod_core::predicates::Violation, after: &Snapshot) -> bool {
        let row = match found.concern {
            Concern::Key(Key::Task(id)) => after.task(id),
            _ => None,
        };
        let named = (found.function, found.clause) == (self.rule, self.clause);
        let taken = named && row.is_some_and(&self.row);
        self.count.fetch_add(u64::from(taken), Ordering::Relaxed);
        taken
    }
}

#[derive(Default)]
pub(crate) struct Hooks {
    #[cfg(test)]
    judgment: Option<TestJudgment>,
    #[cfg(test)]
    pub(crate) aside: Option<TestAside>,
    #[cfg(test)]
    pub(crate) check: Option<TestCheck>,
    #[cfg(test)]
    pub(crate) handed: Option<TestHanded>,
    #[cfg(test)]
    pub(crate) watch: Option<TestWatch>,
    #[cfg(test)]
    pub(crate) grant: Option<TestGrant>,
    #[cfg(test)]
    pub(crate) instants: Option<TestTimestamps>,
    /// The answer of episode 2's claim, in place of the kernel's.
    #[cfg(test)]
    pub(crate) ordered_claim: Option<tod_kernel::KernelError>,
    #[cfg(test)]
    pub(crate) forced: Option<TestForce>,
    /// Counts every snapshot that the world builds, for the oracle or for a role.
    #[cfg(test)]
    pub(crate) built: Option<Arc<AtomicU64>>,
    /// Counts the oracle's snapshots as `judge` builds them.
    #[cfg(test)]
    pub(crate) judged: Option<Arc<AtomicU64>>,
    /// Tests can upgrade the `Weak<Run>` before the run's first step.
    #[cfg(test)]
    pub(crate) run: Option<Arc<Mutex<Weak<Run>>>>,
}

/// The engine of one run: the one value behind every wrapper of the run's slots.
pub struct Run {
    /// Counts admitted clock and entropy calls. A recorded failure closes admission with `u32::MAX`.
    local: AtomicU32,
    core: Mutex<Core>,
    seats: Mutex<Vec<Option<Seat>>>,
    arrivals: Mutex<Vec<Option<ManuallyDrop<Push>>>>,
    world: Arc<World>,
    applied: Arc<AtomicU64>,
    /// Counts applied commits that put at least one record, each a change of a record version.
    written: Arc<AtomicU64>,
    expected: ExpectedWork,
    oracle: Oracle,
    schedule: InMemoryEntropy,
    slots: usize,
    planned_bound: u32,
    #[cfg_attr(not(test), allow(dead_code))]
    hooks: Hooks,
}

const CORE: &str = "the engine's state";
const SEATS: &str = "the engine's slot table";
const ARRIVALS: &str = "the engine's arrivals";

fn add_all(into: &mut Counts, from: impl IntoIterator<Item = (&'static str, u64)>) {
    for (name, count) in from {
        let total = into.entry(name).or_insert(0);
        *total = total.saturating_add(count);
    }
}

fn slot_index(slot: SlotId) -> usize {
    usize::from(slot.0)
}

/// A move onto `target` must leave the latest slot clock inside the ID timestamp range.
fn reachable(target: u64, offset: i128) -> bool {
    u64::try_from(i128::from(target) + offset)
        .ok()
        .and_then(|ahead| WorkerId::mint(Timestamp::from_millis(ahead), 0))
        .is_some()
}

/// A move past `at` must leave the latest slot clock inside the ID timestamp range.
fn reachable_past(at: Timestamp, offset: i128) -> bool {
    let past = at.as_millis().checked_add(1);
    past.is_some_and(|target| reachable(target, offset))
}

/// Writes the run's case and seed to standard error ahead of its first step. Outside unit tests the write drops
/// its error, so a refused standard error leaves the run's verdict as it is. Under `cfg(test)` the banner goes
/// through `eprintln!`, which libtest captures, and a refused write panics inside the run's catch.
fn banner(case: &str, seed: u64) {
    #[cfg(not(test))]
    {
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), "tod-sim: case {case} seed {seed}");
    }
    #[cfg(test)]
    eprintln!("tod-sim: case {case} seed {seed}");
}

/// The text of a caught panic's payload, which `panic_text` takes: a `&str` or `String` payload as it is, else a
/// fixed sentence. A text payload is dropped, and every other is leaked, since another type's destructor can
/// panic outside the catch.
pub(crate) fn panic_text(payload: Box<dyn Any + Send>) -> String {
    let text = if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        std::mem::forget(payload);
        return "a panic payload that is not text".to_owned();
    };
    drop(payload);
    text
}

/// Runs `scenario` as case `case` at `seed` and returns its report. The first failure ends the run, and a panic
/// inside a verb, also in a nested step, becomes a failed report: `dead-slot-bound` where its payload is the
/// dead-slot text of the wrappers, else `panic` with the payload text.
/// After a caught panic the engine releases its slot contexts but leaks any remaining scenario callbacks and
/// their captures. Resources owned by a leaked capture, including adapter handles, stay live. Dropping these
/// callbacks could replace the first panic or abort the process during unwinding.
/// The process aborts if a callback's own destructor panics during unwinding, or on the first panic when built
/// with `panic = "abort"`.
///
/// # Panics
///
/// `FaultPlan::new` panics if the slot count is zero or a profile episode falls outside `1..=4`. The slot count
/// conversion panics above `u16::MAX` slots.
pub fn run(scenario: Scenario, case: &'static str, seed: u64, oracle: Oracle) -> Report {
    execute(scenario, case, seed, oracle, Hooks::default()).0
}

/// `planted` runs `scenario` with the oracle enabled and `no_cause` set on every slot's gate.
pub(crate) fn planted(scenario: Scenario, case: &'static str, seed: u64) -> Report {
    launch(scenario, case, seed, Oracle::On, Hooks::default(), true).0
}

pub(crate) fn execute(
    scenario: Scenario,
    case: &'static str,
    seed: u64,
    oracle: Oracle,
    hooks: Hooks,
) -> (Report, Weak<Run>) {
    launch(scenario, case, seed, oracle, hooks, false)
}

fn launch(
    scenario: Scenario,
    case: &'static str,
    seed: u64,
    oracle: Oracle,
    hooks: Hooks,
    no_cause: bool,
) -> (Report, Weak<Run>) {
    let Scenario {
        slots,
        decisions,
        fixture,
        arrivals,
        expected,
        profile,
    } = scenario;
    let count = u16::try_from(slots.len()).expect("a scenario holds at most u16::MAX slots");
    let streams = Streams::new(case, seed, count);
    let mut world = World::new(streams.ports, STORE_START, fixture);
    world.no_cause = no_cause;
    #[cfg(test)]
    {
        world.snapshot_builds = hooks.built.clone();
    }
    let world = Arc::new(world);
    let plan = FaultPlan::new(seed, count, &profile, streams.fault, streams.clock);
    let sources: BTreeSet<usize> = arrivals.iter().map(|push| push.source).collect();
    let planned_bound = crate::liveness::bound(&expected, arrivals.len(), sources.len());
    let words = plan.enabled().clone();
    let n = slots.len();
    let mut core = Core {
        plan,
        report: Report::new(case, seed),
        evidence: Vec::with_capacity(n),
        phase: Phase::Fault,
        intake_cost: crate::liveness::IntakeCost::default(),
        passes: BTreeMap::new(),
        credit: [0; 2],
        landed_credit: [0; 2],
        passed_credit: [0; 2],
        rung_credit: 0,
        refused_calls: 0,
        passed_claims: Default::default(),
        late_first: Default::default(),
        guarded: [None; 2],
        calls: vec![0; n],
        spent: [0; 2],
        silent: [0; 2],
        stack: Vec::new(),
        flights: BTreeMap::new(),
        workers: vec![None; n],
        grants: vec![Grant::Proceed; n],
        committed: vec![false; n],
        ahead: (0..n).map(|_| witness::Ahead::default()).collect(),
        acks: Acks::default(),
        first_claims: BTreeMap::new(),
        crashed: BTreeSet::new(),
        taken_over: BTreeSet::new(),
        behind_crash: BTreeSet::new(),
        parked: BTreeMap::new(),
        paths: Paths::default(),
        lost_send: None,
        windows: BTreeMap::new(),
        finishes: BTreeMap::new(),
        sought: BTreeMap::new(),
        granted: None,
        lost_answer: None,
        stale: None,
        last: None,
        snapshots: 0,
        effects: 0,
        changes: 0,
        round: (false, None),
        probed_failures: 0,
    };
    for (kind, value) in decisions {
        core.record(None, kind, value);
    }
    let run = Arc::new(Run {
        local: AtomicU32::new(0),
        core: Mutex::new(core),
        seats: Mutex::new(Vec::new()),
        arrivals: Mutex::new(
            arrivals
                .into_iter()
                .map(|push| Some(ManuallyDrop::new(push)))
                .collect(),
        ),
        world,
        applied: Arc::new(AtomicU64::new(0)),
        written: Arc::new(AtomicU64::new(0)),
        expected,
        oracle,
        schedule: streams.schedule,
        slots: n,
        planned_bound,
        hooks,
    });
    #[cfg(test)]
    if let Some(handle) = &run.hooks.run {
        *hold(handle, "the test's run handle") = Arc::downgrade(&run);
    }
    let slots = slots
        .into_iter()
        .map(|roles| roles.into_iter().map(ManuallyDrop::new).collect())
        .collect();
    let driven = std::panic::catch_unwind(AssertUnwindSafe(|| {
        banner(case, seed);
        run.drive(slots, streams.workloads, words);
    }));
    if let Err(payload) = driven {
        let detail = panic_text(payload);
        let id = if detail == DEAD_SLOT_PANIC {
            FailureId::DeadSlotBound
        } else {
            FailureId::Panic
        };
        run.fail(Failure { id, detail });
    }
    let report = run.finish();
    let weak = Arc::downgrade(&run);
    drop(run);
    (report, weak)
}

impl Run {
    fn core(&self) -> MutexGuard<'_, Core> {
        hold(&self.core, CORE)
    }

    pub(crate) fn failed(&self) -> bool {
        self.local.load(Ordering::Relaxed) == u32::MAX
    }

    pub(crate) fn world(&self) -> &World {
        &self.world
    }

    pub(crate) const fn slots(&self) -> usize {
        self.slots
    }

    #[cfg(test)]
    pub(crate) fn liveness_bound(&self) -> u32 {
        self.phase_bound(&self.core())
    }

    fn phase_bound(&self, core: &Core) -> u32 {
        let tasked = !self.expected.tasks.is_empty();
        let bound = core.intake_cost.bound(self.planned_bound, tasked);
        bound.saturating_add(core.credit[1].saturating_add(core.refused()))
    }

    fn stands_moved(&self) -> bool {
        let to = &self.world.fixture().destinations;
        let stands = |row: &Record| matches!(row, Record::Scope(scope) if moved(scope, to));
        self.scan(RecordKind::Scope).iter().any(stands)
    }

    pub(crate) fn in_liveness(&self) -> bool {
        self.core().phase == Phase::Liveness
    }

    pub(crate) fn begin_round(&self, last: Option<bool>) {
        self.core().round = (false, last);
    }

    /// The liveness round in progress, as `begin_round` set it.
    pub(crate) fn round(&self) -> (bool, Option<bool>) {
        self.core().round
    }

    pub(crate) fn probed_failures(&self) -> u64 {
        self.core().probed_failures
    }

    pub(crate) fn fail(&self, failure: Failure) {
        self.local.store(u32::MAX, Ordering::Relaxed);
        self.core().report.failure.get_or_insert(failure);
    }

    pub(crate) fn record(&self, kind: u16, value: u64) {
        self.core().record(None, kind, value);
    }

    /// Checks both budgets from one read of the phase counters before admitting further work.
    pub(crate) fn fail_at_bound(&self) -> bool {
        use crate::liveness::RUN_BOUND;
        let core = self.core();
        if core.report.failure.is_some() {
            return true;
        }
        let [fault, liveness] = core.credit;
        let cap = RUN_BOUND
            .saturating_add(fault)
            .saturating_add(liveness)
            .saturating_add(core.rung_credit);
        let mut clipped = core.landed_credit.map(|landed| landed > PASS_CREDIT);
        let mut guarded = core.guarded;
        let mut detail = if core.spent[0].saturating_add(core.spent[1]) >= cap {
            format!("the run reached its cap of {cap} port calls across both phases")
        } else if core.phase == Phase::Liveness
            && core.spent[1].saturating_add(core.silent[1]) >= self.phase_bound(&core)
        {
            let (bound, intake) = (self.phase_bound(&core), core.intake_cost.calls());
            let refused = core.refused();
            let planned = self.planned_bound;
            let tasked = !self.expected.tasks.is_empty();
            let adds_intake = tasked && intake > 0;
            clipped[0] = false;
            guarded[0] = None;
            let terms = match (adds_intake, liveness) {
                (false, 0) if refused == 0 => String::new(),
                (true, 0) => {
                    format!(" {planned} planned and {intake} for the intake of its arrivals,")
                }
                (true, _) => format!(
                    " {planned} planned, {intake} for the intake of its arrivals and {liveness} for the passes of its workers,"
                ),
                (false, _) => {
                    let rest = core.intake_cost.bound(planned, tasked);
                    let term = if rest == planned {
                        "planned"
                    } else {
                        "for the intake of its arrivals with one call of headroom"
                    };
                    let passes = match liveness {
                        0 => String::new(),
                        _ => format!(" and {liveness} for the passes of its workers"),
                    };
                    format!(" {rest} {term}{passes},")
                }
            };
            let clause = match refused {
                0 => String::new(),
                calls => format!(
                    "; the bound holds {calls} port calls of binds and dispatches that applied no commit while a scope row stood paused or narrowed"
                ),
            };
            format!(
                "the liveness phase reached its bound of {bound} port calls,{terms} where a role step that acted with no port call counts one{clause}"
            )
        } else {
            return false;
        };
        for (at, phase) in ["fault", "liveness"].into_iter().enumerate() {
            if clipped[at] {
                detail += &format!(
                    "; the pass credit of the {phase} phase stopped at its ceiling of {PASS_CREDIT} port calls"
                );
            }
            if let Some(task) = guarded[at] {
                let most = most_claims();
                let claim = core.most_admitted(at, task) + 1;
                detail += &format!(
                    "; the credit outside the ceiling of the {phase} phase stopped at claim {claim} of the passed task {task:?}, where the restart rule grants a task that makes no step {most} claims inside one rest"
                );
                if core.late_first[at].contains(&task) {
                    detail += " and the guard admits one more where the task's first counted claim of the phase was counted behind its claiming pass";
                }
            }
        }
        drop(core);
        crate::liveness::conclude_bound(self, detail);
        true
    }

    #[cfg(test)]
    pub(crate) fn local_calls(&self) -> u32 {
        self.local.load(Ordering::Relaxed)
    }

    /// The port calls of the phase, with each role step of the phase that acted with no port call.
    pub(crate) fn spent(&self) -> u32 {
        let core = self.core();
        let at = core.phase_index();
        core.spent[at].saturating_add(core.silent[at])
    }

    fn drive(
        self: &Arc<Self>,
        slots: Vec<Roles>,
        streams: Vec<InMemoryEntropy>,
        words: BTreeSet<Word>,
    ) {
        let engine: Arc<dyn Engine> = Arc::<Self>::clone(self);
        let weak = Arc::downgrade(self);
        let shared = Shared {
            world: Arc::clone(&self.world),
            engine,
            applied: Arc::clone(&self.applied),
            written: Arc::clone(&self.written),
            words,
            decide: Arc::new(move |slot, kind, value| {
                if let Some(run) = weak.upgrade() {
                    run.core().record(Some(slot), kind, value);
                }
            }),
        };
        for (at, (roles, stream)) in slots.into_iter().zip(streams).enumerate() {
            let slot = SlotId(u16::try_from(at).expect("a slot number fits in u16"));
            let offset = self.offset(slot);
            let ctx = SlotContext::new(slot, shared.clone(), stream, offset);
            {
                let mut core = self.core();
                core.workers[at] = Some(ctx.worker());
                core.evidence.push(Arc::clone(&ctx.evidence));
            }
            let seat = Seat {
                ctx,
                roles,
                next: 0,
            };
            hold(&self.seats, SEATS).push(Some(seat));
        }
        drop(shared);
        // Before the first pick, the state functions judge the fixture as snapshot 1.
        if self.oracle == Oracle::On {
            self.judge(None, Rules::default());
        }
        self.fault_phase();
        crate::liveness::run(self);
        self.release();
    }

    fn offset(&self, slot: SlotId) -> i64 {
        let mut core = self.core();
        let offset = core.plan.fill_offset(slot);
        core.drain();
        offset
    }

    /// Fills a crashed slot again at the top frame, at the offset the fault plan draws.
    pub(crate) fn refill(&self, slot: SlotId) {
        let offset = self.offset(slot);
        let mut seat = self.take(slot);
        seat.ctx.refill(offset);
        let mut core = self.core();
        core.workers[slot_index(slot)] = Some(seat.ctx.worker());
        core.changed();
        drop(core);
        self.put(slot, seat);
    }

    fn take(&self, slot: SlotId) -> Seat {
        let mut seats = hold(&self.seats, SEATS);
        let seat = seats.get_mut(slot_index(slot)).and_then(Option::take);
        seat.expect("a slot that the engine enters or refills stands in the slot table")
    }

    fn put(&self, slot: SlotId, seat: Seat) {
        hold(&self.seats, SEATS)[slot_index(slot)] = Some(seat);
    }

    /// Moves the store clock to `at` and counts the move as a change.
    pub(crate) fn move_store(&self, at: Timestamp) {
        self.world.move_store(at);
        self.core().changed();
    }

    /// Runs one role step of `slot`: its roles in list order, starting behind the role that acted last, up to
    /// the first that acts. The slot's seat stays out of the slot table while the step runs. A step that acted
    /// counts as a change, with or without a port call, so every idle mark of the fault phase taken before it
    /// is stale.
    pub(crate) fn step(&self, slot: SlotId) -> Did {
        let at = slot_index(slot);
        let mut seat = self.take(slot);
        let calls = {
            let mut core = self.core();
            core.stack.push(slot);
            core.calls[at]
        };
        let count = seat.roles.len();
        let mut did = Did::Idle;
        for turn in 0..count {
            let role = (seat.next + turn) % count;
            let stepped = seat.roles[role].step(&mut seat.ctx);
            if seat.ctx.is_dead() || self.failed() {
                break;
            }
            match stepped {
                Ok(Did::Idle) if self.fail_at_bound() => break,
                Ok(Did::Idle) => {}
                Ok(Did::Acted) => {
                    seat.next = role + 1;
                    did = Did::Acted;
                    break;
                }
                Err(failure) => {
                    if !self.fail_at_bound() {
                        self.fail(failure);
                    }
                    break;
                }
            }
        }
        let words = seat.ctx.take_changed();
        let mut core = self.core();
        core.stack.pop();
        for word in words {
            core.plan.land(word);
        }
        if did == Did::Acted {
            core.changed();
            if let Some(passes) = core.passes.get_mut(&slot) {
                passes.own = passes.own.wrapping_add(1);
            }
            if core.calls[at] == calls {
                let phase = core.phase_index();
                core.silent[phase] = core.silent[phase].saturating_add(1);
            }
        }
        drop(core);
        self.put(slot, seat);
        did
    }

    /// The ordinals of the scenario's arrivals that the engine has not pushed, in the scenario's order.
    pub(crate) fn held_arrivals(&self) -> Vec<usize> {
        let arrivals = hold(&self.arrivals, ARRIVALS);
        (0..arrivals.len())
            .filter(|&at| arrivals[at].is_some())
            .collect()
    }

    /// The stored position of `source`'s cursor, 0 where the store holds no cursor of it.
    fn stored_position(&self, source: &SourceId) -> u64 {
        crate::roles::intake::cursor(&self.world, source).map_or(0, |cursor| cursor.position.get())
    }

    /// Pushes each held arrival whose condition holds, in the scenario's order, and returns how many it
    /// pushed. Each push is one trace record.
    pub(crate) fn push_ready(&self) -> usize {
        if self.failed() {
            return 0;
        }
        let mut arrivals = std::mem::take(&mut *hold(&self.arrivals, ARRIVALS));
        let in_flight: Vec<Mark> = {
            let core = self.core();
            core.flights
                .values()
                .map(|flight| flight.mark.clone())
                .collect()
        };
        let mut pushed = 0;
        let earlier = arrivals.iter().filter(|held| held.is_none()).count();
        for (ordinal, held) in arrivals.iter_mut().enumerate() {
            let Some(push) = held else { continue };
            let view = View {
                world: &self.world,
                pushed: earlier + pushed,
                in_flight: &in_flight,
            };
            if !(push.ready)(&view) {
                continue;
            }
            let arrival = (push.content)(&view);
            let registering = arrival.correlation_id().is_some_and(|id| {
                view.registering(id) && self.world.read(&Key::Wait(id)).is_none()
            });
            let starts_wave = self.in_liveness().then(|| {
                let source = &self.world.fixture().sources[push.source].source;
                self.unacked(source) == 0
            });
            self.world.push(push.source, arrival);
            let done = held.take().expect("the arrival just pushed");
            pushed += 1;
            {
                let mut core = self.core();
                if registering {
                    core.count(witness::PUSH_DURING_REGISTRATION);
                }
                if let Some(starts_wave) = starts_wave {
                    core.intake_cost.add(1, starts_wave);
                }
                core.changed();
                core.record(
                    None,
                    KIND_PUSH,
                    u64::try_from(ordinal).expect("an ordinal fits in u64"),
                );
            }
            // If a callback capture panics on drop, the engine retains the delivered arrival's KIND_PUSH record.
            Self::drop_arrival(done);
        }
        *hold(&self.arrivals, ARRIVALS) = arrivals;
        pushed
    }

    /// The fault phase: before each pick the engine pushes the arrivals that are ready and applies the fault
    /// plan's acts between steps. It ends at `FAULT_BOUND` port calls, or when every slot is live and idles on
    /// the current state.
    fn fault_phase(&self) {
        let mut idle: Vec<Option<u64>> = vec![None; self.slots];
        loop {
            if self.failed() {
                return;
            }
            self.push_ready();
            if self.spent() >= FAULT_BOUND {
                return;
            }
            let now = self.world.store_time();
            let acts = {
                let mut core = self.core();
                let flags: Vec<bool> = idle.iter().map(|at| *at == Some(core.changes)).collect();
                let acts = core.plan.between_steps(now, &flags);
                core.drain();
                acts
            };
            for &act in &acts {
                match act {
                    Between::Refill(slot) => {
                        idle[slot_index(slot)] = None;
                        self.refill(slot);
                    }
                    Between::Clock(at) => {
                        self.move_store(at);
                        self.core().count(witness::EPISODE_3);
                    }
                }
            }
            if !acts.is_empty() {
                self.push_ready();
            }
            let (live, changes) = {
                let core = self.core();
                let live: Vec<SlotId> = (0..self.slots)
                    .map(|at| SlotId(u16::try_from(at).expect("a slot number fits in u16")))
                    .filter(|slot| !core.plan.is_dead(*slot))
                    .collect();
                (live, core.changes)
            };
            if live.len() == self.slots && idle.iter().all(|at| *at == Some(changes)) {
                return;
            }
            let count = u64::try_from(live.len()).expect("a count fits in u64");
            let drawn = below(&self.schedule, count);
            let slot = live[usize::try_from(drawn).expect("a draw below the count fits")];
            self.record(KIND_PICK, (count << 32) | u64::from(slot.0));
            let did = self.step(slot);
            if self.fail_at_bound() {
                return;
            }
            idle[slot_index(slot)] = (did == Did::Idle).then_some(changes);
        }
    }

    fn scan(&self, kind: RecordKind) -> Vec<Record> {
        let rows = self.world.host().record_store().scan(kind);
        let rows = rows.expect("the in-memory store answers every read");
        rows.into_iter().map(Versioned::into_record).collect()
    }

    fn pending_completion(&self, id: CorrelationId, task: TaskId) -> bool {
        self.scan(RecordKind::Event).iter().any(|row| {
            matches!(row, Record::Event(event)
            if event.correlation_id == Some(id) && event.status == EventStatus::Pending
                && event.task.is_none_or(|owner| owner == task))
        })
    }

    /// Version one identifies a creation among the keys of an applied commit.
    fn created(&self, key: &Key) -> Option<Record> {
        let read = self.world.host().record_store().get(key);
        read.expect("the in-memory store answers every read")
            .filter(|row| row.version() == 1)
            .map(Versioned::into_record)
    }

    fn completion_order(&self, puts: &[Key]) -> (u64, bool) {
        let (mut early, mut late) = (0, false);
        for key in puts {
            if matches!(key, Key::Event(_))
                && let Some(Record::Event(event)) = self.created(key)
                && let Some(id) = event.correlation_id
            {
                match self.world.read(&Key::Wait(id)) {
                    None => early += 1,
                    Some(Record::Wait(wait)) => late |= wait.state != WaitState::Open,
                    _ => unreachable!(),
                }
            }
        }
        (early, late)
    }

    /// Returns the instants the store clock may move one millisecond past, then for the liveness phase the
    /// earliest `Open` wait deadline to move onto and the earliest one refused. Fault moves reserve room for a
    /// refill at maximum skew. After refills stop, the furthest-ahead slot sets the limit. An `Open` wait's
    /// deadline later than `now` that the clock can reach and cannot pass is the one to move onto, since the
    /// kernel times a wait out with the store's time on its deadline. One that no clock can reach, or that the
    /// clock stands on and cannot pass, is refused, and the liveness check reports `not-live` with it.
    pub(crate) fn instants(
        &self,
        phase: Phase,
        now: Timestamp,
    ) -> (Vec<Timestamp>, Option<Timestamp>, Option<Timestamp>) {
        let fault = phase == Phase::Fault;
        let kinds: &[RecordKind] = if fault {
            &[RecordKind::Task, RecordKind::Wait, RecordKind::SourceCursor]
        } else {
            &[RecordKind::Task, RecordKind::Wait]
        };
        let offset = if fault {
            i128::from(MAX_CLOCK_OFFSET_MS)
        } else {
            let latest = (0..self.slots)
                .map(|i| self.world.slot_time(slot_id(i)))
                .max()
                .expect("a scenario has at least one slot");
            i128::from(latest.as_millis()) - i128::from(now.as_millis())
        };
        let mut instants = Vec::new();
        let (mut onto, mut refused) = (None, None);
        let earlier =
            |held: Option<Timestamp>, at: Timestamp| Some(held.map_or(at, |old| old.min(at)));
        for kind in kinds {
            for record in self.scan(*kind) {
                let deadline = matches!(&record, Record::Wait(_));
                let instant = match record {
                    Record::Task(task) => {
                        let ended = matches!(task.state, TaskState::Done | TaskState::Cancelled);
                        let rest = if task.grants_since_step >= RESTART_BOUND {
                            rest_ms(task.grants_since_step)
                        } else {
                            0
                        };
                        let expiry = task.lease_expires_at.filter(|_| fault || !ended);
                        expiry.map(|at| Timestamp::from_millis(at.as_millis().saturating_add(rest)))
                    }
                    Record::Wait(wait) if wait.state == WaitState::Open => Some(wait.deadline),
                    Record::SourceCursor(cursor) => {
                        let since = cursor.checked_at.unwrap_or(cursor.created_at);
                        let bound = since.as_millis().checked_add(cursor.stale_after_ms);
                        bound.map(Timestamp::from_millis)
                    }
                    _ => None,
                };
                let Some(at) = instant else { continue };
                if reachable_past(at, offset) {
                    instants.push(at);
                } else if !fault && deadline && at > now && reachable(at.as_millis(), offset) {
                    onto = earlier(onto, at);
                } else if !fault && deadline && at >= now {
                    refused = earlier(refused, at);
                }
            }
        }
        (instants, onto, refused)
    }

    /// `cancel_planned` identifies `task` through the first row of a plan marked `cancelled`: the row's delivery
    /// must have exactly one event with `correlation_id == None` and `event.task == Some(task)`.
    fn cancel_planned(&self, task: TaskId) -> bool {
        let mut firsts = self
            .expected
            .tasks
            .iter()
            .filter(|planned| planned.cancelled)
            .filter_map(|planned| planned.rows.first())
            .peekable();
        if firsts.peek().is_none() {
            return false;
        }
        let events: Vec<_> = self
            .scan(RecordKind::Event)
            .into_iter()
            .filter_map(|record| match record {
                Record::Event(event) => Some(event),
                _ => None,
            })
            .collect();
        firsts.any(|row| {
            let mut matching = events
                .iter()
                .filter(|event| event.delivery_id == row.delivery);
            let first = matching.next();
            let lone = matching.next().is_none();
            first.is_some_and(|event| {
                lone && event.correlation_id.is_none() && event.task == Some(task)
            })
        })
    }

    fn unacked(&self, source: &SourceId) -> usize {
        let acked =
            usize::try_from(self.world.host().intake().acked(source).get()).unwrap_or(usize::MAX);
        self.world.pushed_on(source).saturating_sub(acked)
    }

    /// In episode 2, the engine runs the claim in `other`'s stack frame. The watch of row 13 starts where a
    /// commit of that claim was a grant of `task` to `other`, as `witness::grants` reads one.
    fn claim_for(&self, holder: SlotId, mark: Option<&Mark>, other: SlotId, task: TaskId) {
        let mut seat = self.take(other);
        {
            let mut core = self.core();
            core.granted = None;
            core.stack.push(other);
        }
        let claimed = seat.ctx.call(Verb::Claim(task), None, |kernel| {
            #[cfg(test)]
            if let Some(error) = &self.hooks.ordered_claim {
                return Err(error.clone());
            }
            kernel.claim(task)
        });
        self.core().stack.pop();
        match claimed {
            Ok(lease) => seat.ctx.keep_lease(lease),
            Err(error) => {
                let state = self.world.task(task).map(|held| held.state);
                let moved = matches!(state, Some(TaskState::Done | TaskState::Cancelled));
                if let Err(failure) = classify(&error, moved)
                    && !self.fail_at_bound()
                {
                    self.fail(failure);
                }
            }
        }
        self.put(other, seat);
        if self.core().granted.take() != Some((other, task)) {
            return;
        }
        let Some(mark) = mark else {
            return;
        };
        let counter = match &mark.verb {
            Verb::RegisterWait(_) => witness::ROW_13_REGISTER_WAIT,
            Verb::RequestEffect(_) => witness::ROW_13_REQUEST_EFFECT,
            Verb::Dispatch(_) => witness::ROW_13_DISPATCH,
            other => {
                panic!("episode 2 aims at register_wait, request_effect or dispatch: {other:?}")
            }
        };
        let lease = mark
            .lease
            .as_ref()
            .expect("episode 2 aims at a fenced verb, which holds its lease");
        self.core().stale = Some(StaleWatch {
            holder,
            counter,
            task: lease.task,
            token: lease.token,
        });
    }

    /// One applied `intake` commit of `slot` moved its cursor by `consumed` deliveries; `repeats` tells whether
    /// those deliveries repeat a key among themselves and whether one repeats a key pushed ahead of the read.
    /// Either repeat lands `duplicate` and counts `REPEAT_INSIDE` or `REPEAT_ACROSS`. A commit that moved the
    /// cursor after an earlier commit of the verb took exactly `COMMIT_BOUND` out of a larger backlog counts
    /// `SPLIT_READ`, once for the verb.
    fn consumed(core: &mut Core, slot: SlotId, consumed: u64, repeats: (bool, bool)) {
        let (inside, across) = repeats;
        if inside {
            core.count(witness::REPEAT_INSIDE);
        }
        if across {
            core.count(witness::REPEAT_ACROSS);
        }
        if inside || across {
            core.plan.land(Word::Duplicate);
        }
        let bound = u64::try_from(COMMIT_BOUND).unwrap_or(u64::MAX);
        let Some(flight) = core.flights.get_mut(&slot) else {
            return;
        };
        let split = consumed > 0 && flight.full && !flight.split;
        flight.split |= split;
        flight.full |= consumed == bound && flight.backlog > bound;
        if split {
            core.count(witness::SPLIT_READ);
        }
    }

    fn granted(
        core: &mut Core,
        slot: SlotId,
        call: &Call,
        grant: Grant,
        positions: &[(SourceId, u64)],
    ) {
        let at = slot_index(slot);
        let after_commit = std::mem::replace(&mut core.committed[at], false);
        core.grants[at] = grant;
        core.acks.refused.remove(&slot);
        core.plan.use_grant(slot, call.method, grant);
        if call.method == Method::Commit
            && let Some(flight) = core.flights.get_mut(&slot)
        {
            flight.commit_attempts = flight.commit_attempts.saturating_add(1);
        }
        let acked = positions.first().map_or(0, |(_, acked)| *acked);
        if call.method == Method::Read
            && let Some(passes) = core.passes.get_mut(&slot)
            && passes.passing == Passing::Due
        {
            passes.passing = Passing::Spent;
            passes.current.seek_credited = true;
            core.credited(PER_SEEK);
        }
        match (grant, call.method) {
            (Grant::Crash, method) => {
                core.crashed.extend(core.workers[at]);
                core.changed();
                if after_commit {
                    core.count(witness::CRASH_AFTER_COMMIT);
                }
                if method == Method::Ack && core.acks.cut(slot, acked) && after_commit {
                    core.count(witness::CRASH_BEFORE_ACK);
                }
            }
            (Grant::FailBefore, Method::Read) => core.count(witness::FAILED_SOURCE_READ),
            (Grant::FailBefore, Method::Ack) => {
                core.count(witness::FAILED_ACK);
                let _ = core.acks.cut(slot, acked);
            }
            (Grant::FailBefore, method)
                if method.port() == Port::RecordStore && method != Method::Commit =>
            {
                core.count(witness::FAILED_STORE_READ);
                let flight = core.flights.get(&slot);
                if flight.is_some_and(|flight| matches!(flight.mark.verb, Verb::Intake(_))) {
                    core.count(witness::FAILED_INTAKE_STORE_READ);
                }
            }
            _ => {}
        }
    }

    /// Builds the snapshot of a change, takes it as the run's last, and judges it through `evaluate`.
    fn judge(&self, fence: Option<(TaskId, FencingToken)>, rules: Rules) {
        #[cfg(test)]
        if let Some(judged) = &self.hooks.judged {
            judged.fetch_add(1, Ordering::Relaxed);
        }
        let after = Arc::new(self.world.snapshot());
        let (before, ordinal, paths, window) = {
            let mut core = self.core();
            core.snapshots = core.snapshots.wrapping_add(1);
            let before = core.last.replace(Arc::clone(&after));
            for held in core.windows.values_mut().flatten() {
                held.take(&after);
            }
            for sought in core.sought.values_mut() {
                sought.take(&after);
            }
            core.observe_finishes(after.records());
            let window = rules.finished.as_ref().and_then(|mark| {
                let finish = core.finishes.get(&mark.slot)?;
                Some(Window {
                    passed: finish.seen.passed && finish.unseen_now,
                    ..finish.seen
                })
            });
            (before, core.snapshots, core.paths.clone(), window)
        };
        // The registration rule judges the applied commit that creates a wait the mark names.
        let absent = |id: CorrelationId| before.as_deref().is_none_or(|b| b.wait(id).is_none());
        let registration = rules
            .registration
            .as_ref()
            .filter(|(mark, _)| match &mark.verb {
                Verb::RegisterWait(id) => absent(*id),
                Verb::CommitStep { waits, .. } => waits
                    .iter()
                    .any(|&id| absent(id) && after.wait(id).is_some()),
                _ => false,
            });
        let point = Point::Change {
            before: before.as_deref(),
            after: &after,
            fence,
            step: rules.step.as_ref(),
            registration: registration.map(|(mark, start)| (mark, &**start)),
            paths: Some(&paths),
        };
        let mut scratch = Report::new("", 0);
        let (_, mut tally) = point_tally(&point);
        if let Some(mark) = &rules.admitted {
            tally = tally.join(admitted(mark, &after));
        }
        if let Some(before) = before.as_deref() {
            tally = tally.join(woke(before, &after));
            tally = tally.join(rests(before, &after));
            if let Some(opened) = rules.opened {
                tally = tally.join(lease_floor(before, &after, opened));
            }
            if let Some((slot, guards)) = &rules.pass {
                let mut core = self.core();
                if let Some(passes) = core.passes.get_mut(slot) {
                    let held = &mut passes.worker.held;
                    tally = tally.join(pass_fence(*held, guards, before, &after));
                    *held = minted(before, &after).or(*held);
                }
            }
        }
        if let Some(mark) = &rules.finished {
            tally = tally.join(finished(mark, window));
        }
        #[cfg(test)]
        if let Some(aside) = &self.hooks.aside {
            tally.violations.retain(|found| !aside.takes(found, &after));
        }
        fold(&mut scratch, ordinal, &after, tally, Some(&point));
        #[cfg(test)]
        if let Some(observe) = &self.hooks.judgment {
            observe(self, &point, &scratch);
        }
        #[cfg(test)]
        if let Some(check) = &self.hooks.check {
            fold(
                &mut scratch,
                ordinal,
                &after,
                check(before.as_deref(), &after, ordinal),
                None,
            );
        }
        #[cfg(test)]
        if let (
            Some(handed),
            Point::Change {
                registration: Some((mark, start)),
                after,
                ..
            },
        ) = (&self.hooks.handed, &point)
        {
            handed(mark, start, after);
        }
        self.merge(scratch);
    }

    /// Folds a judgment's counts and failure into the run's report.
    pub(crate) fn merge(&self, scratch: Report) {
        let mut core = self.core();
        add_all(&mut core.report.premises, scratch.premises);
        add_all(&mut core.report.accepted, scratch.accepted);
        if let Some(failure) = scratch.failure {
            drop(core);
            self.fail(failure);
        }
    }

    /// The end of the run: the slots' counters join the report, and the slot table empties, so the run frees
    /// its adapters.
    fn finish(&self) -> Report {
        hold(&self.seats, SEATS).clear();
        let mut core = self.core();
        let mut report = std::mem::take(&mut core.report);
        for evidence in std::mem::take(&mut core.evidence) {
            let mut evidence = hold(&evidence, "the slot's evidence");
            add_all(
                &mut report.witnesses,
                std::mem::take(&mut evidence.counters),
            );
            for word in std::mem::take(&mut evidence.changed) {
                core.plan.land(word);
            }
        }
        report.words = core.plan.landed().clone();
        report.enabled_words = core.plan.enabled().clone();
        report.fault_calls = core.spent[0];
        report.liveness_calls = core.spent[1];
        drop(core);
        report
    }

    /// The attempts that the slots' memories hold as answered `Contended` on the current state, in slot order
    /// and then key order. The seats leave the slot table while their memories read the world.
    pub(crate) fn held_contended(&self) -> Vec<(SlotId, Attempt)> {
        let seats = std::mem::take(&mut *hold(&self.seats, SEATS));
        let mut held = Vec::new();
        for (at, seat) in seats.iter().enumerate() {
            for attempt in seat.iter().flat_map(|seat| seat.ctx.held_contended()) {
                held.push((slot_id(at), attempt));
            }
        }
        *hold(&self.seats, SEATS) = seats;
        held
    }

    /// Ends the fault phase: the plan stops every fault, each slot takes the liveness phase, and each crashed
    /// slot is refilled.
    pub(crate) fn stop_faults(&self) {
        for plan in &self.world.fixture().sources {
            let arrivals = self.unacked(&plan.source);
            if arrivals > 0 {
                self.core().intake_cost.add(arrivals, true);
            } else if self.world.needs_pump(&plan.source) {
                // A caught-up source with a stored read failure takes one empty chunk.
                self.core().intake_cost.add(0, true);
            }
        }
        let refills = {
            let mut core = self.core();
            let refills = core.plan.stop();
            core.drain();
            core.phase = Phase::Liveness;
            refills
        };
        for seat in hold(&self.seats, SEATS).iter_mut().flatten() {
            seat.ctx.set_phase(Phase::Liveness);
        }
        for slot in refills {
            self.refill(slot);
        }
    }

    /// With the oracle on, the run's final snapshot judged by the four end conditions with the expected work;
    /// with the oracle off `None`, and no snapshot is built.
    pub(crate) fn verdict(&self) -> Option<Report> {
        if self.oracle == Oracle::Off {
            return None;
        }
        let last = self.world.snapshot();
        let ordinal = self.core().snapshots.wrapping_add(1);
        let mut scratch = Report::new("", 0);
        let point = Point::End {
            last: &last,
            expected: &self.expected,
        };
        evaluate(&mut scratch, ordinal, &point);
        Some(scratch)
    }

    fn release(&self) {
        let seats = std::mem::take(&mut *hold(&self.seats, SEATS));
        for seat in seats.into_iter().flatten() {
            for role in seat.roles {
                drop(ManuallyDrop::into_inner(role));
            }
        }
        let arrivals = std::mem::take(&mut *hold(&self.arrivals, ARRIVALS));
        for arrival in arrivals.into_iter().flatten() {
            Self::drop_arrival(arrival);
        }
    }

    fn drop_arrival(arrival: ManuallyDrop<Push>) {
        let Push { ready, content, .. } = ManuallyDrop::into_inner(arrival);
        let content = ManuallyDrop::new(content);
        drop(ready);
        drop(ManuallyDrop::into_inner(content));
    }
}

/// The call rules a change carries: the `commit_step` mark whose first applied commit it is, and the mark whose
/// applied commit puts a wait the mark names, with the run's last snapshot at that mark. That mark is a
/// `register_wait` with its marked wait or a `commit_step` with a wait of its step. The registration rule
/// applies to the commit that creates such a wait.
/// `admitted` holds a `Dispatch(id)` mark whose applied call puts operation `id` with state `Dispatched`, or a
/// `Bind` mark whose applied call puts a task.
/// `finished` records the finishing step's mark when `done` is true and `self.world.judged()` returns `Some`.
/// `pass` records the slot and fence guards for an applied commit between the slot's pass marks when the slot has no
/// `Flight`. `pass_fence` checks those guards against the slot's held lease.
/// `opened` records the store's time at the start mark of an applied commit's `Claim` or pass.
#[derive(Default)]
struct Rules {
    step: Option<Mark>,
    registration: Option<(Mark, Arc<Snapshot>)>,
    admitted: Option<Mark>,
    finished: Option<Mark>,
    pass: Option<(SlotId, Vec<Leased>)>,
    opened: Option<Timestamp>,
}

fn minted(before: &Snapshot, after: &Snapshot) -> Option<Leased> {
    let mut leased = after
        .tasks()
        .filter(|task| task.state == TaskState::Running && task.lease_holder.is_some())
        .map(|task| (task.id, task.fencing_token));
    leased.find(|&(id, token)| before.task(id).is_none_or(|row| row.fencing_token != token))
}

/// `seen` records the stage outcomes observed during this finish. Its commit also requires the
/// unseen links to pass in the committing state, which `unseen_now` records.
struct FinishWindow {
    task: TaskId,
    seen: Window,
    unseen_now: bool,
}

impl FinishWindow {
    fn open(task: TaskId, records: &BTreeMap<Key, Versioned>) -> Self {
        let mut watch = Self {
            task,
            seen: Window::default(),
            unseen_now: false,
        };
        watch.take(records);
        watch
    }

    fn take(&mut self, records: &BTreeMap<Key, Versioned>) {
        let checks = link_checks(records, self.task);
        checks.observe(&mut self.seen);
        self.unseen_now = checks.unseen;
    }
}

/// `at[0]` holds the latest `ground.holds` result from `take`. `at[1]` captures `at[0]` when `read` first sees a
/// distinct `Reading`. `at[2]` holds the value of `at[1]` at entry to the last `read`.
#[derive(Debug)]
struct Held {
    ground: Ground,
    window: Window,
    at: [bool; 3],
    reads: Vec<Reading>,
}

impl Held {
    fn open(ground: Ground, state: &Snapshot) -> Self {
        let mut held = Self {
            ground,
            window: Window::default(),
            at: [false; 3],
            reads: Vec::new(),
        };
        held.take(state);
        held.at = [held.at[0]; 3];
        held
    }

    fn take(&mut self, state: &Snapshot) {
        self.at[0] = self.ground.holds(state);
        if self.at[0] {
            self.window.refused = true;
        } else {
            self.window.passed = true;
        }
    }

    fn read(&mut self, reading: &Reading) {
        self.at[2] = self.at[1];
        if !self.reads.contains(reading) {
            self.at[1] = self.at[0];
            self.reads.push(reading.clone());
        }
    }
}

/// The watch of a slot's leased `RequestEffect`, `RegisterWait` or `Dispatch`. `last` is `found` in the run's
/// last judged snapshot, and `fresh` is `last` at the call's last new reading.
#[derive(Debug)]
struct Sought {
    task: TaskId,
    token: FencingToken,
    verb: Verb,
    last: Option<Found>,
    fresh: Option<Found>,
    reads: Vec<Reading>,
}

impl Sought {
    fn open(lease: &Lease, verb: &Verb, view: &Snapshot) -> Self {
        let answer = found(view, lease.task, lease.token, verb);
        Self {
            task: lease.task,
            token: lease.token,
            verb: verb.clone(),
            last: answer,
            fresh: answer,
            reads: Vec::new(),
        }
    }

    fn take(&mut self, view: &Snapshot) {
        self.last = found(view, self.task, self.token, &self.verb);
    }

    fn read(&mut self, reading: Reading) {
        if !self.reads.contains(&reading) {
            self.fresh = self.last;
            self.reads.push(reading);
        }
    }
}

impl Engine for Run {
    fn window(&self, slot: SlotId, stage: Stage) -> Option<Window> {
        self.core().window(slot, stage)
    }

    fn reading(&self, slot: SlotId, read: &dyn Fn() -> Reading) {
        let core = &mut *self.core();
        let Some(flight) = core.flights.get_mut(&slot) else {
            return;
        };
        let ladders = self.world.ladders();
        let mut held = core.windows.get_mut(&slot).into_iter().flatten();
        let held = held.find(|held| held.ground.stage() == Stage::Size);
        let sought = core.sought.get_mut(&slot);
        let over = over_bound(&flight.mark.verb);
        if held.is_none() && sought.is_none() && ladders.is_empty() && !over {
            return;
        }
        let reading = read();
        // `Asked::Row` marks a `get`. A page can also return a single row, and its `asked` names the query.
        let credits = |key: &Key| match key {
            Key::Scope(scope) => ladders.iter().any(|rungs| rungs.contains(scope)),
            Key::Operation(_) => over,
            _ => false,
        };
        if reading.asked == crate::ports::Asked::Row
            && let [(key, _)] = reading.rows.as_slice()
            && credits(key)
            && flight.first_reads.insert(key.clone())
        {
            core.rung_credit = PASS_CREDIT.min(core.rung_credit + 1);
        }
        if let Some(held) = held {
            held.read(&reading);
        }
        if let Some(sought) = sought {
            sought.read(reading);
        }
    }

    fn found(&self, slot: SlotId) -> Option<Option<Found>> {
        self.core().sought.get(&slot).map(|sought| sought.fresh)
    }

    fn scans(&self, slot: SlotId, source: &SourceId, page: PageLimit) {
        let mut core = self.core();
        let passes = core.passes.entry(slot).or_default();
        passes.scans = Some((source.clone(), page));
        passes.worker = WorkerHistory::default();
    }

    fn pass(&self, slot: SlotId, mark: PassMark<'_>) {
        let mut core = self.core();
        let mut passes = core.passes.remove(&slot).unwrap_or_default();
        let at = (core.changes.wrapping_sub(passes.own), core.phase);
        drop(core);
        let earlier = passes.slack.filter(|(pair, _)| *pair == at);
        let earlier = earlier.map(|(_, slack)| slack);
        match mark {
            PassMark::Start { lease, kept } => {
                passes.current = self.at_start(&passes, lease, kept);
                passes.passing = if earlier == Some(Slack::Rested) {
                    Passing::Spent
                } else {
                    Passing::Due
                };
            }
            PassMark::End {
                started,
                slack,
                renewed,
                ended,
            } => {
                self.discharge(slot, &mut passes, renewed || ended);
                passes.worker.holds_run = started || passes.worker.holds_run && !ended;
                let scans = passes.scans.as_ref().filter(|_| slack);
                let sweeps = scans.map_or(0, |(source, page)| self.world.sweeps(source, *page));
                passes.passing = Passing::Outside;
                passes.slack = slack.then(|| (at, Slack::then(earlier, sweeps)));
                if started {
                    self.core().credited(PER_WAKE);
                }
                self.credit_passed(&mut passes, started, ended);
            }
        }
        self.core().passes.insert(slot, passes);
    }

    fn before(&self, slot: SlotId, call: &Call) -> Grant {
        if matches!(call.method, Method::Deliver | Method::Lookup) {
            self.core().sought.remove(&slot);
        }
        if self.fail_at_bound() {
            return Grant::Crash;
        }
        self.push_ready();
        let flight = self.core().flights.get(&slot).map(|f| f.completion_pending);
        let completion_pending = flight.unwrap_or(false);
        let mark = self
            .core()
            .flights
            .get(&slot)
            .map(|flight| flight.mark.clone());
        let verb = mark.as_ref().map(|mark| &mark.verb);
        let lease = mark.as_ref().and_then(|mark| mark.lease.as_ref());
        // The stopped plan answers every call of the liveness phase plainly, so its reads are made in the fault
        // phase alone.
        let faulting = !self.in_liveness();
        let stored = lease
            .filter(|_| faulting)
            .and_then(|lease| self.world.task(lease.task));
        let (delay, bounded) = {
            let core = self.core();
            let spent = core.spent[0].saturating_add(core.silent[0]);
            let bounded = core.phase == Phase::Fault && spent >= FAULT_BOUND;
            (core.plan.enabled().contains(&Word::Delay), bounded)
        };
        let delivery = matches!(verb, Some(Verb::Dispatch(_))) && call.method == Method::Deliver;
        let cancel_planned =
            faulting && delivery && lease.is_some_and(|lease| self.cancel_planned(lease.task));
        let defines = verb
            .zip(lease)
            .filter(|_| faulting)
            .and_then(|(verb, lease)| {
                witness::defines(
                    verb,
                    lease,
                    call,
                    &|key| self.world.stored(key),
                    completion_pending,
                )
            });
        let now = self.world.store_time();
        let instants = if faulting && delay {
            self.instants(Phase::Fault, now).0
        } else {
            Vec::new()
        };
        #[cfg(test)]
        let mut handed = None;
        let answer = {
            let mut core = self.core();
            let at = slot_index(slot);
            core.calls[at] = core.calls[at].saturating_add(1);
            let phase = core.phase_index();
            core.spent[phase] = core.spent[phase].saturating_add(1);
            if let Some(flight) = core.flights.get_mut(&slot) {
                flight.refused_calls = flight.refused_calls.map(|calls| calls.saturating_add(1));
            }
            if bounded {
                // Once the fault phase's spent and silent counts total at least FAULT_BOUND, each fault-phase
                // call still counts against the budget and receives Answer::PLAIN.
                Answer::PLAIN
            } else {
                let first_claim = lease.and_then(|lease| core.first_claims.get(&lease.task));
                let first_holder = first_claim
                    .zip(lease)
                    .is_some_and(|((token, _), lease)| *token == lease.token);
                let holder = lease.zip(stored.as_ref()).and_then(|(lease, task)| {
                    let expiry = task
                        .lease_expires_at
                        .filter(|at| reachable_past(*at, i128::from(MAX_CLOCK_OFFSET_MS)))?;
                    Some(Holder {
                        lease,
                        stored_token: Some(task.fencing_token),
                        stored_expiry: expiry,
                        cancelled: task.state == TaskState::Cancelled,
                        first_holder,
                    })
                });
                let Core { plan, stack, .. } = &mut *core;
                let ctx = CallContext {
                    slot,
                    call,
                    verb,
                    holder,
                    cancel_planned,
                    defines,
                    stack,
                    now,
                    instants: &instants,
                };
                #[cfg(test)]
                if faulting && delay {
                    handed = Some(ctx.instants.to_vec());
                }
                let fired = plan.fired();
                let answer = plan.choose(&ctx);
                core.drain();
                let episode_1 = core.plan.episode() == Some(Episode::CrashBeforeDeliver);
                if !fired
                    && core.plan.fired()
                    && episode_1
                    && let Keys::Operation(operation, _) = &call.keys
                {
                    core.lost_send = Some((*operation, core.workers[at]));
                }
                let episode_4 = core.plan.episode() == Some(Episode::LostAnswer);
                if !fired && core.plan.fired() && episode_4 {
                    core.lost_answer = Some(slot);
                }
                answer
            }
        };
        #[cfg(test)]
        if let (Some(seen), Some(instants)) = (&self.hooks.instants, &handed) {
            seen(instants);
        }
        #[cfg(test)]
        let answer = match self
            .hooks
            .forced
            .as_ref()
            .and_then(|forced| forced(slot, call))
        {
            Some(grant) => Answer { grant, ..answer },
            None => answer,
        };
        // A nested step's `ack` reads `refused`, so the mark stands before `answer.order` runs.
        if call.method == Method::Ack && matches!(answer.grant, Grant::FailBefore | Grant::Crash) {
            self.core().acks.refused.insert(slot);
        }
        if let Some(at) = answer.clock {
            self.move_store(at);
        }
        match answer.order {
            Some(Order::Step(target)) => {
                self.step(target);
            }
            Some(Order::Claim(other, task)) => self.claim_for(slot, mark.as_ref(), other, task),
            None => {}
        }
        if (answer.order.is_some() && self.fail_at_bound()) || self.failed() {
            return Grant::Crash;
        }
        let reading = (call.method == Method::Now).then(|| self.world.store_time());
        let ahead = witness::Ahead::read(&self.world, mark.as_ref(), call, now);
        let backlog = match (verb, &call.keys) {
            (Some(Verb::Intake(_)), Keys::Source(source)) if call.method == Method::Read => {
                let stored = self.stored_position(source);
                let pushed = u64::try_from(self.world.pushed_on(source)).unwrap_or(u64::MAX);
                Some(pushed.saturating_sub(stored))
            }
            _ => None,
        };
        #[cfg(test)]
        if let Some(seen) = &self.hooks.grant {
            seen(slot, call, answer.grant);
        }
        let mut core = self.core();
        Self::granted(&mut core, slot, call, answer.grant, ahead.positions());
        if let Some(Passes { current, .. }) = core.passes.get_mut(&slot) {
            current.faulted |= answer.grant != Grant::Proceed;
            current.read_intake |= call.method == Method::Read;
            current.reading = current.reading.or(reading);
        }
        if let (Some(backlog), Some(flight)) = (backlog, core.flights.get_mut(&slot)) {
            flight.backlog = backlog;
        }
        core.ahead[slot_index(slot)] = ahead;
        answer.grant
    }

    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome) {
        if self.failed() {
            return;
        }
        #[cfg(test)]
        if let Some(watch) = &self.hooks.watch {
            let stack = self.core().stack.clone();
            watch(slot, call, outcome, &stack);
        }
        let at = slot_index(slot);
        let applied = call.method == Method::Commit && *outcome == Outcome::Done;
        let acked = call.method == Method::Ack && *outcome == Outcome::Done;
        let changed = applied || acked || call.method == Method::Deliver;
        let puts: &[Key] = match &call.keys {
            Keys::Puts(puts) => puts,
            _ => &[],
        };
        let wrote = applied && !puts.is_empty();
        if applied {
            self.applied.fetch_add(1, Ordering::Relaxed);
        }
        if wrote {
            self.written.fetch_add(1, Ordering::Relaxed);
        }
        if call.method == Method::Deliver && self.core().lost_answer == Some(slot) {
            let held = matches!(&call.keys, Keys::Operation(id, _) if matches!(
                self.world.read(&Key::Operation(*id)),
                Some(Record::Operation(held)) if self.world.holds_write(&held)
            ));
            let mut core = self.core();
            core.lost_answer = None;
            let lost =
                core.grants[at] == Grant::ApplyAndFail && matches!(outcome, Outcome::Failed(_));
            if held && lost {
                core.count(witness::EPISODE_4);
            }
        }
        let (mark, first, ahead, worker, passing) = {
            let mut core = self.core();
            let flight = core.flights.get(&slot);
            (
                flight.map(|f| f.mark.clone()),
                applied && flight.is_some_and(|f| !f.has_applied),
                std::mem::take(&mut core.ahead[at]),
                core.workers[at],
                (core.passes.get(&slot)).is_some_and(|p| p.passing != Passing::Outside),
            )
        };
        let starts = if passing && applied {
            self.starts(puts)
        } else {
            Vec::new()
        };
        let verb = mark.as_ref().map(|mark| &mark.verb);
        let intake = matches!(verb, Some(Verb::Intake(_))) && applied;
        let (early, late) = if intake {
            self.completion_order(puts)
        } else {
            (0, false)
        };
        let put = ahead.lone_put().filter(|_| passing && applied);
        let claimed = put.and_then(|(id, token)| {
            let task = self.world.task(id)?;
            let hired = task
                .lease_holder
                .is_some_and(|holder| Some(holder) != worker);
            let granted = task.state == TaskState::Running && task.fencing_token > token;
            (granted && hired).then_some(id)
        });
        let intake_host = self.world.host().intake();
        let facts: Vec<_> = ahead
            .positions()
            .iter()
            .map(|(source, then)| {
                let now = witness::position(&self.world, source, call.method);
                let advance = now.saturating_sub(*then);
                let repeats = if intake && usize::try_from(advance).is_ok_and(|n| n >= puts.len()) {
                    self.world.repeats(source, now - advance, now)
                } else {
                    (false, false)
                };
                let adapter_acked = intake_host.acked(source).get();
                (source.clone(), now, adapter_acked, advance, repeats)
            })
            .collect();
        let shown = if applied || acked {
            witness::Applied::read(&self.world, ahead, mark.as_ref(), call, worker, first)
        } else {
            witness::Applied::default()
        };
        let created_wait = match verb {
            Some(Verb::RegisterWait(id)) if applied && puts.contains(&Key::Wait(*id)) => {
                self.created(&Key::Wait(*id)).is_some()
            }
            _ => false,
        };
        let (fence, rules) = {
            let mut core = self.core();
            core.plan.outcome(slot, outcome);
            core.round.0 |= wrote;
            if early > 0 {
                add_all(&mut core.report.witnesses, [(ROW_5_EARLY, early)]);
            }
            if (early > 0 || late) && core.plan.enabled().contains(&Word::Reorder) {
                core.plan.land(Word::Reorder);
            }
            if changed {
                core.effects = core.effects.wrapping_add(1);
                core.changed();
                if let Some(passes) = core.passes.get_mut(&slot).filter(|_| passing) {
                    passes.own = passes.own.wrapping_add(1);
                    passes.current.claimed = claimed.or(passes.current.claimed);
                }
                if core.stack.len() > 1 {
                    core.plan.land(Word::Reorder);
                }
            }
            if applied && core.stack.len() > 1 && core.stack.last() == Some(&slot) {
                core.count(witness::NESTED_COMMIT);
            }
            if applied && core.grants[at] == Grant::ApplyAndFail {
                core.count(witness::APPLIED_UNAVAILABLE);
            }
            core.committed[at] = applied;
            if applied {
                core.sought.remove(&slot);
            }
            for _ in shown.advanced {
                if acked {
                    core.count(witness::ROW_1_ACKED);
                } else {
                    core.count(witness::ROW_1_STORED);
                }
            }
            for (source, now, adapter_acked, advance, repeats) in facts {
                let moved = *outcome == Outcome::Done && advance > 0;
                if call.method == Method::Ack {
                    let held = core.flights.get(&slot).and_then(|flight| flight.stored);
                    let again = core
                        .acks
                        .answered(slot, &source, moved.then_some(now), held);
                    if again {
                        core.count(witness::ACK_AGAIN);
                    }
                    continue;
                }
                if intake && moved {
                    core.acks
                        .committed(slot, source.clone(), now, adapter_acked);
                    if core.grants[at] == Grant::ApplyAndFail {
                        let _ = core.acks.cut(slot, adapter_acked);
                    }
                    Self::consumed(&mut core, slot, advance, repeats);
                }
            }
            if shown.lone {
                core.count(witness::ROW_7);
            }
            let mut outcomes = call
                .operations
                .iter()
                .filter(|put| witness::stores_an_outcome(put));
            if applied && outcomes.any(|put| core.behind_crash.contains(&put.task)) {
                core.count(witness::FACT_AFTER_TAKEOVER);
            }
            if let Some((task, claimant, predecessor)) = &shown.grant {
                core.granted = Some((slot, task.id));
                let first = (task.fencing_token, *claimant);
                let (_, first_worker) = *core.first_claims.entry(task.id).or_insert(first);
                let crashed = core.crashed.contains(&first_worker);
                if *predecessor == Some(first_worker) && *claimant != first_worker && crashed {
                    core.taken_over.insert(task.id);
                    core.behind_crash.insert(task.id);
                }
                let parker = core.parked.remove(&task.id);
                if shown.pending
                    && parker.is_some_and(|by| *predecessor == Some(by) && *claimant != by)
                {
                    core.count(witness::WAIT_RESUMED_ELSEWHERE);
                }
            }
            if let Some(task) = shown.done
                && core.taken_over.remove(&task)
            {
                core.count(witness::ROW_9);
            }
            if let (Keys::Operation(operation, _), Some((lost, worker))) =
                (&call.keys, core.lost_send)
                && *operation == lost
                && call.method == Method::Deliver
                && core.workers[at] != worker
            {
                core.count(witness::ROW_11);
                core.lost_send = None;
            }
            Self::watch_stale(&mut core, slot, call, outcome);
            let Some(flight) = core.flights.get_mut(&slot) else {
                for (task, event) in starts {
                    core.paths.starts.entry(task).or_insert(event);
                }
                let opened = core.passes.get(&slot).and_then(|passes| passes.current.at);
                drop(core);
                let fence = call.fences.first().copied().filter(|_| passing);
                let pass = (passing && applied).then(|| (slot, call.fences.clone()));
                let rules = Rules {
                    opened: pass.as_ref().and(opened),
                    pass,
                    ..Rules::default()
                };
                self.judged(changed, fence, rules);
                return;
            };
            flight.has_applied |= applied;
            if applied {
                flight.refused_calls = None;
            }
            let dispatched = |put: &OperationPut| put.state == OperationState::Dispatched;
            let mut sent = false;
            if applied
                && let Verb::Dispatch(id) = &flight.mark.verb
                && call
                    .operations
                    .iter()
                    .any(|put| put.id == *id && dispatched(put))
            {
                flight.marked = Some(*id);
                sent = true;
            }
            let stale = flight.stale;
            let mark = flight.mark.clone();
            let start = flight.start.clone();
            let mut rules = Rules::default();
            match &mark.verb {
                Verb::Claim(_) if applied => rules.opened = Some(flight.at),
                Verb::Bind(event) if applied => {
                    for key in puts {
                        if let Key::Task(task) = key {
                            core.paths.starts.entry(*task).or_insert(*event);
                        }
                    }
                }
                Verb::CommitStep { then, waits, .. } => {
                    if let (StepEnd::Park, Some(lease), Some(worker)) = (then, &mark.lease, worker)
                        && applied
                        && puts.contains(&Key::Task(lease.task))
                    {
                        core.parked.insert(lease.task, worker);
                    }
                    if first {
                        if shown.step_work {
                            core.count(witness::ROW_2);
                        }
                        rules.step = Some(mark.clone());
                    }
                    if applied && waits.iter().any(|id| puts.contains(&Key::Wait(*id))) {
                        rules.registration = start.map(|start| (mark.clone(), start));
                    }
                }
                Verb::RegisterWait(correlation)
                    if applied && puts.contains(&Key::Wait(*correlation)) =>
                {
                    if flight.pending_completion && created_wait {
                        core.count(ROW_5_REGISTER);
                    }
                    rules.registration = start.map(|start| (mark.clone(), start));
                }
                Verb::CancelTask(_) if shown.cancels && flight.commit_attempts == 1 => {
                    core.count(witness::ROW_14)
                }
                _ => {}
            }
            let fenced_out = mark.lease.as_ref().is_some_and(|lease| {
                let refused = witness::refusal(call, outcome, lease.task, lease.token);
                refused == Some(witness::Refusal::Fenced)
            });
            if fenced_out && stale {
                core.count(witness::ROW_10);
            }
            let on_scope = matches!(
                outcome,
                Outcome::Refused(CommitError::Conflict(Key::Scope(_)))
            );
            let on_store = matches!(
                outcome,
                Outcome::Refused(CommitError::Conflict(Key::Scope(ScopeId::STORE)))
            );
            if on_store && matches!(mark.verb, Verb::Dispatch(_) | Verb::Bind(_)) {
                core.count(witness::STORE_REFUSED);
            }
            match &mark.verb {
                Verb::Dispatch(_) if on_scope => core.count(witness::MARK_REFUSED),
                Verb::Bind(_) if on_scope => core.count(witness::BIND_REFUSED),
                Verb::Dispatch(_) if sent => rules.admitted = Some(mark.clone()),
                Verb::CommitStep { .. } if on_scope => core.count(witness::STEP_REFUSED),
                Verb::CommitStep {
                    then: StepEnd::Finish,
                    ..
                } if applied => {
                    let task = mark.lease.as_ref().map(|lease| Key::Task(lease.task));
                    let done = task.is_some_and(|task| puts.contains(&task));
                    if done && self.world.judged().is_some() {
                        rules.finished = Some(mark.clone());
                        let entries = call.fences.len() + call.checks.len() + puts.len();
                        let counted = |(key, _): &(Key, _)| matches!(key, Key::Link(_));
                        if call.checks.iter().any(counted) {
                            core.count(witness::FINISH_COUNTED);
                        }
                        if entries >= TRANSACTION_BOUND {
                            core.count(witness::FINISH_FULL);
                        }
                    }
                }
                Verb::Bind(_) if applied && !call.tasks.is_empty() => {
                    rules.admitted = Some(mark.clone());
                }
                _ => {}
            }
            (mark.lease.map(|lease| (lease.task, lease.token)), rules)
        };
        self.judged(changed, fence, rules);
    }

    fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>) {
        if self.failed() {
            return;
        }
        let stale = lease.is_some_and(|lease| {
            self.world
                .task(lease.task)
                .is_none_or(|task| task.fencing_token != lease.token)
        });
        let at = self.world.store_time();
        let position = match verb {
            Verb::Intake(source) => Some(self.stored_position(source)),
            _ => None,
        };
        let pending_completion = matches!((verb, lease), (Verb::RegisterWait(id), Some(lease))
            if self.world.read(&Key::Wait(*id)).is_none() && self.pending_completion(*id, lease.task));
        let completion_pending = match (verb, lease) {
            (Verb::RegisterWait(wait), Some(lease)) => {
                witness::pending_completion(&self.world, *wait, lease)
            }
            _ => false,
        };
        let counted = matches!(verb, Verb::Bind(_) | Verb::Dispatch(_))
            && self.in_liveness()
            && self.stands_moved();
        let judged = self.world.judged().is_some();
        let finishing = lease.filter(|_| {
            judged
                && matches!(
                    verb,
                    Verb::CommitStep {
                        then: StepEnd::Finish,
                        ..
                    }
                )
        });
        let (held, finish) = if opens(verb) && self.oracle == Oracle::On {
            let state = self.world.snapshot();
            let grounds = grounds(verb, lease, &state, judged).into_iter();
            let held: Vec<_> = grounds.map(|ground| Held::open(ground, &state)).collect();
            (
                held,
                finishing.map(|lease| FinishWindow::open(lease.task, state.records())),
            )
        } else {
            (
                Vec::new(),
                finishing.map(|lease| FinishWindow::open(lease.task, &self.world.finish_rows())),
            )
        };
        let mut core = self.core();
        core.finishes.remove(&slot);
        if let Some(finish) = finish {
            core.finishes.insert(slot, finish);
        }
        core.windows.remove(&slot);
        if !held.is_empty() {
            core.windows.insert(slot, held);
        }
        core.sought.remove(&slot);
        if watched(verb)
            && self.oracle == Oracle::On
            && let Some(lease) = lease
            && let Some(last) = core.last.clone()
        {
            core.sought.insert(slot, Sought::open(lease, verb, &last));
        }
        let flight = Flight {
            mark: Mark {
                slot,
                verb: verb.clone(),
                lease: lease.cloned(),
            },
            start: core.last.clone(),
            at,
            has_applied: false,
            pending_completion,
            commit_attempts: 0,
            stale,
            stored: position,
            full: false,
            split: false,
            backlog: 0,
            marked: None,
            completion_pending,
            first_reads: BTreeSet::new(),
            refused_calls: counted.then_some(0),
        };
        core.flights.insert(slot, flight);
    }

    fn local(&self, _slot: SlotId) -> bool {
        use crate::liveness::LOCAL_BOUND;
        match self
            .local
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < LOCAL_BOUND).then(|| n + 1)
            }) {
            Ok(_) => true,
            Err(LOCAL_BOUND) => {
                crate::liveness::fail_local(self);
                false
            }
            Err(_) => false,
        }
    }

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
        let cursor = |source| crate::roles::intake::cursor(&self.world, source);
        let failed = |source| cursor(source).is_some_and(|held| held.last_failure.is_some());
        // A role's hold may wait for the probe of a failed source, so that probe's end counts as a change: the
        // fault phase asks the slots that idled once more.
        let probed_failure = matches!(verb, Verb::IntakeHealth(source) if failed(source));
        let (last, marked) = {
            let mut core = self.core();
            if probed_failure {
                core.changed();
                core.probed_failures = core.probed_failures.wrapping_add(1);
            }
            let flight = core.flights.remove(&slot);
            let counted = flight.as_ref().and_then(|flight| flight.refused_calls);
            core.refused_calls = core.refused_calls.saturating_add(counted.unwrap_or(0));
            core.acks.ended(slot);
            if core
                .stale
                .as_ref()
                .is_some_and(|watch| watch.holder == slot)
            {
                core.stale = None;
            }
            (core.last.clone(), flight.and_then(|flight| flight.marked))
        };
        if let Some(id) = marked
            && matches!(self.world.read(&Key::Operation(id)),
                Some(Record::Operation(held)) if held.state == OperationState::Dispatched)
        {
            self.core().paths.open.insert(id);
        }
        if self.failed() || self.oracle == Oracle::Off {
            return;
        }
        let (Verb::IntakeHealth(source), Some(probe), Some(last)) = (verb, probe, last) else {
            return;
        };
        if !probe.judged {
            return;
        }
        let at = last.stamped(self.world.store_time());
        let ordinal = self.core().snapshots;
        let mut scratch = Report::new("", 0);
        let point = Point::Probe {
            at: &at,
            source,
            answer: &probe.answer,
        };
        evaluate(&mut scratch, ordinal, &point);
        self.merge(scratch);
    }
}

impl Run {
    fn credit_passed(&self, passes: &mut Passes, started: bool, ended: bool) {
        let current = &passes.current;
        let claims = current.claimed.is_some();
        let seen = &mut passes.worker.claim;
        if let Some(task) = current.claimed {
            *seen = Some(SeenClaim {
                task,
                admitted: None,
                start_paid: false,
            });
        }
        if (claims || started || ended)
            && let Some(claim) = seen
            && let Some(unknowns) = passed_unknowns(&self.world, claim.task, &self.expected)
        {
            let mut core = self.core();
            let task = claim.task;
            let admitted = *claim
                .admitted
                .get_or_insert_with(|| core.admits_claim(task, claims));
            if claims && admitted {
                let landed = u32::from(current.seek_credited) * PER_SEEK;
                core.credited_outside(landed, PER_GRANT);
            }
            if started && admitted && !claim.start_paid {
                claim.start_paid = true;
                core.credited_outside(PER_WAKE, unknowns.saturating_mul(PER_UNKNOWN));
            }
            if ended && admitted && !started {
                core.credited_outside(0, PER_END);
            }
        }
        if ended {
            *seen = None;
        }
    }

    fn stands(&self, (task, token): Leased, state: TaskState) -> Option<Timestamp> {
        let held = self.world.task(task)?;
        let stands = held.state == state && held.fencing_token == token;
        held.lease_expires_at.filter(|_| stands)
    }

    fn at_start(&self, passes: &Passes, lease: Option<Leased>, kept: &[Leased]) -> CurrentPass {
        let at = self.world.store_time();
        let page = passes.scans.as_ref().map_or(kept.len(), |(_, p)| p.get());
        let last = kept.iter().rev().take(page);
        let woken =
            last.filter_map(|&entry| Some((entry, self.stands(entry, TaskState::Pending)?)));
        let mut start = CurrentPass {
            at: Some(at),
            lease,
            kept: kept.to_vec(),
            woken: woken.collect(),
            ..CurrentPass::default()
        };
        if let Some(expiry) = lease.and_then(|lease| self.stands(lease, TaskState::Running)) {
            let due = after(at, RENEW_BY_MS) >= expiry;
            let early = after(at, RENEW_FROM_MS) < expiry && lease != passes.unsure;
            start.least = due.then(|| after(at, LEASE_TERM_MS));
            start.spared = early.then_some(expiry);
        }
        if let Some((source, _)) = &passes.scans {
            let pending = self.world.pending_events(source);
            start.sweep.pending = pending.len();
            start.sweep.position = self.stored_position(source);
            let unbound = pending.into_iter();
            let unbound = unbound.filter(|e| e.task.is_none() && e.correlation_id.is_none());
            start.unbound = unbound.map(|event| event.id).collect();
        }
        start
    }

    /// `discharge` keeps the first violated rule in `rules` order.
    fn discharge(&self, slot: SlotId, passes: &mut Passes, take_in_exempt: bool) {
        let at = self.world.store_time();
        let bind_met = self.count_sweeps(passes);
        let resume_met = self.resumed(passes, at);
        let (current, worker) = (&passes.current, &passes.worker);
        let (lease, faulted) = (current.lease, current.faulted);
        let expiry = lease.and_then(|lease| self.stands(lease, TaskState::Running));
        let least = current.least.filter(|_| !faulted).zip(expiry);
        let renewal_met = least.map(|(least, expiry)| expiry >= least);
        let spared = current
            .spared
            .filter(|read| after(at, RENEW_FROM_MS) < *read);
        let spared_met = spared.zip(expiry).map(|(read, expiry)| expiry == read);
        let times = current.reading.zip(worker.reference);
        let due = times.is_some_and(|(reading, last)| {
            reading.as_millis().saturating_sub(last.as_millis()) >= TAKE_IN_BY_MS
        });
        let owed = due && worker.holds_run && !faulted && !take_in_exempt;
        let take_in_met = owed.then_some(current.read_intake);
        let rules = [
            (witness::BIND_OWED, "bind.late", bind_met),
            (witness::RESUME_OWED, "resume.late", resume_met),
            (witness::RENEWAL_OWED, "renewal.late", renewal_met),
            (witness::RENEWAL_SPARED, "renewal.early", spared_met),
            (witness::TAKE_IN_OWED, "take_in.late", take_in_met),
        ];
        for (premise, rule, met) in rules {
            let Some(met) = met else { continue };
            self.core().count(premise);
            if !met && self.oracle == Oracle::On {
                let (slot, ms) = (slot.0, at.as_millis());
                self.fail(Failure {
                    id: FailureId::Clause(rule.to_owned()),
                    detail: format!("a pass of slot {slot} ended at {ms} ms with {passes:?}"),
                });
            }
        }
        passes.unsure = lease.filter(|_| faulted);
        if faulted {
            passes.worker.reference = Some(at);
        } else if passes.current.read_intake {
            passes.worker.reference = passes.current.reading;
        }
    }

    fn resumed(&self, passes: &Passes, at: Timestamp) -> Option<bool> {
        let again = passes.current.kept.iter().any(|&(task, token)| {
            let held = self.world.task(task);
            held.is_some_and(|held| held.state == TaskState::Running && held.fencing_token != token)
        });
        let waits = |entry| self.stands(entry, TaskState::Pending).is_some();
        let mut woken = passes.current.woken.iter();
        let owed = woken.any(|&(entry, expiry)| expiry >= at && (again || waits(entry)));
        (owed && !passes.current.faulted).then_some(again)
    }

    fn count_sweeps(&self, passes: &mut Passes) -> Option<bool> {
        let (source, page) = passes.scans.as_ref()?;
        let (current, counts) = (&passes.current, &mut passes.worker.unbound);
        let pending = self.world.pending_events(source);
        let stands = |id: &EventId| pending.iter().any(|e| e.id == *id && e.task.is_none());
        counts.retain(|id, _| stands(id));
        if current.faulted {
            counts.values_mut().for_each(|s| s.passes = 0);
        }
        if current.faulted || !current.read_intake {
            return None;
        }
        for id in current.unbound.iter().filter(|id| stands(id)) {
            counts.entry(*id).or_insert(current.sweep);
        }
        let end = Sweep {
            passes: 0,
            pending: pending.len(),
            position: self.stored_position(source),
        };
        let mut met = true;
        for sweep in counts.values_mut() {
            if sweep.position == end.position {
                sweep.passes += 1;
                met &= sweep.passes < 2 * sweep.pending.div_ceil(page.get());
            } else {
                *sweep = end;
            }
        }
        (end.position == current.sweep.position && !current.unbound.is_empty()).then_some(met)
    }

    fn judged(&self, changed: bool, fence: Option<(TaskId, FencingToken)>, rules: Rules) {
        if !changed {
            return;
        }
        if self.oracle == Oracle::On {
            self.judge(fence, rules);
        } else if self.world.judged().is_some() {
            let watching = {
                let core = self.core();
                core.finishes
                    .keys()
                    .any(|slot| core.flights.contains_key(slot))
            };
            if watching {
                let rows = self.world.finish_rows();
                self.core().observe_finishes(&rows);
            }
        }
    }

    fn starts(&self, puts: &[Key]) -> Vec<(TaskId, EventId)> {
        if !puts.iter().any(|key| matches!(key, Key::Task(_))) {
            return Vec::new();
        }
        let bound = |key: &Key| {
            let Key::Event(id) = key else { return None };
            match self.world.read(key)? {
                Record::Event(event) => Some((event.task?, *id)),
                _ => None,
            }
        };
        let bound: Vec<_> = puts.iter().filter_map(bound).collect();
        let start = |key: &Key| {
            let Key::Task(task) = key else { return None };
            let mut events = bound.iter().filter(|(of, _)| of == task);
            let start = *events.next()?;
            events.next().is_none().then_some(start)
        };
        puts.iter().filter_map(start).collect()
    }

    /// Episode 2's witness of row 13: after the other slot's grant, the holder's verb meets a commit that
    /// `witness::refusal` reads as `Fenced` under the watched lease, with only commits it reads as `Conflict`
    /// ahead of it. Any other commit outcome of the holder ends the watch.
    fn watch_stale(core: &mut Core, slot: SlotId, call: &Call, outcome: &Outcome) {
        let Some(watch) = core.stale.as_ref().filter(|watch| watch.holder == slot) else {
            return;
        };
        if call.method != Method::Commit {
            return;
        }
        match witness::refusal(call, outcome, watch.task, watch.token) {
            Some(witness::Refusal::Fenced) => {
                let counter = watch.counter;
                core.stale = None;
                core.count(counter);
            }
            Some(witness::Refusal::Conflict) => {}
            None => core.stale = None,
        }
    }
}

/// A point of the run at which the oracle judges: a change with the run's last snapshot before it, a judged
/// probe over the last snapshot stamped with the store's time at the probe, or the run's end.
pub enum Point<'a> {
    Change {
        before: Option<&'a Snapshot>,
        after: &'a Snapshot,
        /// The task and token of the lease of the calling slot's fenced verb in flight.
        /// Between a slot's pass marks, `fence` is the first entry of the commit's `Call.fences`.
        fence: Option<(TaskId, FencingToken)>,
        /// The `commit_step` mark whose first applied commit made the change.
        step: Option<&'a Mark>,
        /// The `register_wait` or `commit_step` mark whose applied commit created a wait the mark names in this
        /// change, with the run's last snapshot at the mark.
        registration: Option<(&'a Mark, &'a Snapshot)>,
        /// When `paths` is `Some(paths)`, the oracle evaluates `fact_paths(after, paths)`, even if `paths` is empty.
        paths: Option<&'a Paths>,
    },
    Probe {
        at: &'a Snapshot,
        source: &'a SourceId,
        answer: &'a IntakeHealth,
    },
    End {
        last: &'a Snapshot,
        expected: &'a ExpectedWork,
    },
}

/// The oracle's one evaluation entry. A change runs the four state functions on `after`; where a stored record
/// or its version differs from `before`, the four step functions and, where `fence` is `Some`, `i6_c`; then the
/// call rules it carries and, with its `paths`, `fact_paths`. A probe runs `i5_e`, and the end the four end
/// conditions. `evaluate` adds the counts to `report` and keeps the first violation across evaluations as the
/// report's failure. The failure detail lists each violation at that point alongside the corresponding snapshot
/// state. Returns whether the point held a violation.
pub fn evaluate(report: &mut Report, ordinal: u64, point: &Point<'_>) -> bool {
    let (at, tally) = point_tally(point);
    fold(report, ordinal, at, tally, Some(point))
}

fn point_tally<'a>(point: &Point<'a>) -> (&'a Snapshot, Tally) {
    match point {
        Point::Change {
            before,
            after,
            fence,
            step,
            registration: rule,
            paths,
        } => {
            let mut tally = check_state(after);
            if let Some(before) = before
                && before.records() != after.records()
            {
                tally = tally.join(check_step(before, after));
                if let Some((task, token)) = fence {
                    tally = tally.join(i6_c(before, after, *task, *token));
                }
            }
            if let Some(mark) = step {
                tally = tally.join(commit_step(mark, after));
            }
            if let Some((mark, start)) = rule {
                tally = tally.join(registration(mark, start, after));
            }
            if let Some(paths) = paths {
                tally = tally.join(fact_paths(after, paths));
            }
            (*after, tally)
        }
        Point::Probe { at, source, answer } => (*at, i5_e(at, source, answer)),
        Point::End { last, expected } => (*last, check_end(last, expected)),
    }
}

fn fold(
    report: &mut Report,
    ordinal: u64,
    at: &Snapshot,
    tally: Tally,
    point: Option<&Point<'_>>,
) -> bool {
    add_all(&mut report.premises, tally.premises);
    add_all(&mut report.accepted, tally.accepted);
    let Some(first) = tally.violations.first() else {
        return false;
    };
    if report.failure.is_some() {
        return true;
    }
    let id = if matches!(point, Some(Point::End { .. })) {
        let mut clauses: Vec<String> = Vec::new();
        let own = tally
            .violations
            .iter()
            .filter(|v| v.function == first.function);
        for violation in own {
            if !clauses.iter().any(|clause| clause == violation.clause) {
                clauses.push(violation.clause.to_owned());
            }
        }
        FailureId::End {
            name: first.function.to_owned(),
            clauses,
        }
    } else {
        FailureId::Clause(first.clause.to_owned())
    };
    let mut detail = format!(
        "{} violation(s) at snapshot {ordinal}, store time {} ms",
        tally.violations.len(),
        at.at().as_millis()
    );
    for violation in &tally.violations {
        let state = match &violation.concern {
            Concern::Key(key) => at
                .records()
                .get(key)
                .map_or_else(|| format!("{key:?} absent"), |held| format!("{held:?}")),
            Concern::Source(source) => match point {
                Some(Point::Probe { answer, .. }) => format!(
                    "source: {source:?}, answer: {answer:?}, cursor: {:?}",
                    at.cursor(source.clone())
                ),
                _ => format!("{:?}", at.sources().get(source)),
            },
            Concern::Delivery(delivery) => format!("{delivery:?}"),
            Concern::Planned(ordinal) => format!("planned task {ordinal}"),
        };
        let _ = write!(
            detail,
            "\n  {} {}: {state}",
            violation.function, violation.clause
        );
    }
    report.failure = Some(Failure { id, detail });
    true
}

#[cfg(test)]
mod tests;
