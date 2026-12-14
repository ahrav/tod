//! The engine: the loop that picks a slot and runs one role step, the nested steps inside a granted port call,
//! the oracle after each change and the fault phase.
//!
//! One thread runs a run. The engine holds its lock for one decision or one record, and releases it before a
//! role step, an adapter call, a snapshot or a predicate. A slot on the stack stands outside the slot table, and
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
use tod_core::ports::record_store::{CommitError, Record, RecordKind, RecordStore, Versioned};
use tod_core::predicates::{
    Concern, ExpectedWork, RecordDiff, Snapshot, Tally, check_end, check_state, check_step, i5_e,
    i6_c,
};
use tod_core::records::{
    CorrelationId, DestinationId, EventStatus, FencingToken, Key, OperationId, OperationState,
    SourceId, TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease};

use crate::faults::{
    Answer, Between, CallContext, Episode, FaultPlan, Holder, MAX_CLOCK_OFFSET_MS, Order, slot_id,
};
use crate::ports::{
    Call, DEAD_SLOT_PANIC, Engine, Grant, Keys, Method, Outcome, Port, Probe, SlotId, Verb, hold,
};
use crate::report::{Counts, Decision, Failure, FailureId, Oracle, Report, Word};
use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};
use crate::roles::{Did, Role, classify};
use crate::scenarios::{Push, Scenario, View};
use crate::seed::{Streams, below};
use crate::slot::{Attempt, Evidence, Mark, Phase, Shared, SlotContext, commit_step, registration};
use crate::world::World;

pub const KIND_PICK: u16 = 0x0300;
pub const KIND_PUSH: u16 = 0x0301;
pub const KIND_LIVENESS_CLOCK: u16 = 0x0302;

pub const FAULT_BOUND: u32 = 600;
pub const STORE_START: Timestamp = Timestamp::from_millis(MAX_CLOCK_OFFSET_MS + 1);

pub mod witness {
    /// An applied commit advances a source's stored cursor to or before its last push, so the advance covers a
    /// delivery.
    pub const ROW_1_STORED: &str = "row1.stored";
    pub const ROW_1_ACKED: &str = "row1.acked";
    pub const ROW_2: &str = "row2";
    pub const PUSH_DURING_REGISTRATION: &str = "wait.push_during_registration";
    pub const ROW_7: &str = "row7";
    pub const ROW_9: &str = "row9";
    pub const ROW_10: &str = "row10";
    pub const ROW_11: &str = "row11";
    pub const ROW_13_REGISTER_WAIT: &str = "row13.register_wait";
    pub const ROW_13_REQUEST_EFFECT: &str = "row13.request_effect";
    pub const ROW_13_DISPATCH: &str = "row13.dispatch";
    pub const ROW_14: &str = "row14";
    pub const EPISODE_3: &str = "episode3";
    /// Episode 4's lost answer, counted at the port call where the fault plan fires it.
    pub const EPISODE_4: &str = "episode4";
    pub const NESTED_COMMIT: &str = "fault.nested_commit";
    pub const APPLIED_UNAVAILABLE: &str = "fault.applied_unavailable";
    pub const CRASH_AFTER_COMMIT: &str = "fault.crash_after_commit";
    /// The slot crashes after its `intake` commit applies and before it acknowledges the source.
    pub const CRASH_BEFORE_ACK: &str = "fault.crash_before_ack";
    pub const FAILED_STORE_READ: &str = "fault.failed_store_read";
    pub const FAILED_INTAKE_STORE_READ: &str = "fault.failed_store_read.intake";
    pub const FAILED_SOURCE_READ: &str = "fault.failed_source_read";
    pub const FAILED_ACK: &str = "fault.failed_ack";
    pub const ACK_AGAIN: &str = "fault.ack_again";
    /// An `intake` commit that moved its cursor after an earlier commit of the same verb took exactly
    /// `COMMIT_BOUND` deliveries out of a backlog of more than `COMMIT_BOUND` at its read; counted once a verb.
    pub const SPLIT_READ: &str = "workload.split_read";
    /// An applied `intake` commit whose consumed deliveries repeat a key among themselves, one count a commit.
    pub const REPEAT_INSIDE: &str = "workload.repeat_read.inside";
    /// An applied `intake` commit that consumed a delivery whose key a push ahead of its read holds, one count a
    /// commit.
    pub const REPEAT_ACROSS: &str = "workload.repeat_read.across";
}

/// The verb in flight of a slot, recorded at its start mark and cleared at its end mark.
struct Flight {
    mark: Mark,
    /// The run's last snapshot at the start mark.
    start: Option<Arc<Snapshot>>,
    has_applied: bool,
    /// A completion eligible for the marked registration was pending at the verb's start.
    pending_completion: bool,
    opened: Vec<CorrelationId>,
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
    /// Per slot, the source positions its pending call may move: stored for a commit, acknowledged for an `ack`.
    positions: Vec<Vec<(SourceId, u64)>>,
    acks: Acks,
    /// `predecessors[slot]` holds the stored holder and token of the marked task, read just before a pending
    /// commit of `claim` that puts that task.
    predecessors: Vec<Option<(Option<WorkerId>, FencingToken)>>,
    /// `live_cancels[slot]` flags a pending commit that puts the marked `CancelTask` target while the store holds
    /// that task in a state other than `Cancelled`.
    live_cancels: Vec<bool>,
    /// For a pending commit of a `CommitStep`, `free[slot]` lists the marked destinations at which the store
    /// holds no operation of the lease's task before the commit.
    free: Vec<Vec<DestinationId>>,
    /// `first_claims` records the token and worker from each task's first applied claim: the commit behind
    /// which the stored task names the claiming slot's worker under a token above the one read before it.
    first_claims: BTreeMap<TaskId, (FencingToken, WorkerId)>,
    crashed: BTreeSet<WorkerId>,
    taken_over: BTreeSet<TaskId>,
    lost_send: Option<(OperationId, Option<WorkerId>)>,
    /// The slot and task of the last observed grant: an applied commit of `claim` behind which the stored task
    /// names the claiming slot's worker under a token above the one read before it. Episode 2 clears it ahead
    /// of its nested claim and takes it behind that claim.
    granted: Option<(SlotId, TaskId)>,
    stale: Option<StaleWatch>,
    last: Option<Arc<Snapshot>>,
    snapshots: u64,
    /// Applied commits, applied acknowledgements and deliveries that reached their adapter.
    effects: u64,
    /// The generation of the fault phase's idle marks: `effects` with pushes, store clock moves, refills and
    /// role steps that acted, top-level and nested.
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
}

/// A check that a unit test adds to every change: it reads the run's last snapshot, the new one and the new
/// one's ordinal.
#[cfg(test)]
pub(crate) type TestCheck = Box<dyn Fn(Option<&Snapshot>, &Snapshot, u64) -> Tally + Send + Sync>;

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

#[derive(Default)]
pub(crate) struct Hooks {
    #[cfg(test)]
    judgment: Option<TestJudgment>,
    #[cfg(test)]
    pub(crate) check: Option<TestCheck>,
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

pub(crate) fn execute(
    scenario: Scenario,
    case: &'static str,
    seed: u64,
    oracle: Oracle,
    hooks: Hooks,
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
    let world = World::new(streams.ports, STORE_START, fixture);
    #[cfg(test)]
    let world = {
        let mut world = world;
        world.snapshot_builds = hooks.built.clone();
        world
    };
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
        calls: vec![0; n],
        spent: [0; 2],
        silent: [0; 2],
        stack: Vec::new(),
        flights: BTreeMap::new(),
        workers: vec![None; n],
        grants: vec![Grant::Proceed; n],
        committed: vec![false; n],
        positions: vec![Vec::new(); n],
        acks: Acks::default(),
        predecessors: vec![None; n],
        live_cancels: vec![false; n],
        free: vec![Vec::new(); n],
        first_claims: BTreeMap::new(),
        crashed: BTreeSet::new(),
        taken_over: BTreeSet::new(),
        lost_send: None,
        granted: None,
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
    let driven = capture_panic(|| {
        banner(case, seed);
        run.drive(slots, streams.workloads, words);
    });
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

pub(crate) fn capture_panic<T>(run: impl FnOnce() -> T) -> Result<T, Box<dyn Any + Send>> {
    std::panic::catch_unwind(AssertUnwindSafe(run))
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
        self.core().intake_cost.bound(self.planned_bound)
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
        let detail = if core.spent[0].saturating_add(core.spent[1]) >= RUN_BOUND {
            format!("the run reached its cap of {RUN_BOUND} port calls across both phases")
        } else if core.phase == Phase::Liveness
            && core.spent[1].saturating_add(core.silent[1])
                >= core.intake_cost.bound(self.planned_bound)
        {
            format!(
                "the liveness phase reached its bound of {} port calls, where a role step that acted with no port call counts one",
                core.intake_cost.bound(self.planned_bound)
            )
        } else {
            return false;
        };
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
            let starts_wave = (self.expected.tasks.is_empty() && self.in_liveness()).then(|| {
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
                        task.lease_expires_at.filter(|_| fault || !ended)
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

    /// The source positions that the call may move, read just before it reaches its adapter.
    fn positions(&self, call: &Call) -> Vec<(SourceId, u64)> {
        let entry = |source: &SourceId| (source.clone(), self.position(source, call.method));
        match &call.keys {
            Keys::Puts(puts) => puts
                .iter()
                .filter_map(|key| match key {
                    Key::SourceCursor(source) => Some(entry(source)),
                    _ => None,
                })
                .collect(),
            Keys::Source(source) if call.method == Method::Ack => vec![entry(source)],
            _ => Vec::new(),
        }
    }

    fn position(&self, source: &SourceId, method: Method) -> u64 {
        if method == Method::Ack {
            return self.world.host().intake().acked(source).get();
        }
        match self.world.read(&Key::SourceCursor(source.clone())) {
            Some(Record::SourceCursor(cursor)) => cursor.position.get(),
            _ => 0,
        }
    }

    fn unacked(&self, source: &SourceId) -> usize {
        let acked =
            usize::try_from(self.world.host().intake().acked(source).get()).unwrap_or(usize::MAX);
        self.world.pushed_on(source).saturating_sub(acked)
    }

    /// In episode 2, the engine runs the claim in `other`'s stack frame. The watch of row 13 starts where the
    /// engine observed the grant: a commit of that claim behind which the stored task names `other`'s worker
    /// under a raised token.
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
        match (grant, call.method) {
            (Grant::Crash, method) => {
                core.crashed.extend(core.workers[at]);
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
    fn judge(&self, fence: Option<Lease>, rules: Rules) {
        #[cfg(test)]
        if let Some(judged) = &self.hooks.judged {
            judged.fetch_add(1, Ordering::Relaxed);
        }
        let after = Arc::new(self.world.snapshot());
        let (before, ordinal) = {
            let mut core = self.core();
            core.snapshots = core.snapshots.wrapping_add(1);
            (core.last.replace(Arc::clone(&after)), core.snapshots)
        };
        // The registration rule judges the applied commit that creates the marked wait.
        let registration = rules
            .registration
            .as_ref()
            .filter(|(mark, _)| match &mark.verb {
                Verb::RegisterWait(id) => before.as_deref().is_none_or(|b| b.wait(*id).is_none()),
                _ => false,
            });
        let creation = rules
            .step
            .as_ref()
            .or_else(|| registration.map(|(mark, _)| mark));
        if let (Some(mark), Some(before), Some(lease)) =
            (creation, before.as_deref(), fence.as_ref())
        {
            let waits = match &mark.verb {
                Verb::RegisterWait(id) => std::slice::from_ref(id),
                Verb::CommitStep { waits, .. } => waits.as_slice(),
                _ => unreachable!(),
            };
            let opened = waits
                .iter()
                .copied()
                .filter(|&id| {
                    before.wait(id).is_none()
                        && after
                            .wait(id)
                            .is_some_and(|w| w.task == lease.task && w.state == WaitState::Open)
                })
                .collect();
            self.core()
                .flights
                .get_mut(&mark.slot)
                .expect("the creating verb is in flight")
                .opened = opened;
        }
        let fence = fence
            .filter(|lease| {
                rules.opened.is_empty()
                    || !before.as_deref().is_some_and(|before| {
                        settles_opened_wait(lease.task, &rules.opened, before, &after)
                    })
            })
            .map(|lease| (lease.task, lease.token));
        let point = Point::Change {
            before: before.as_deref(),
            after: &after,
            fence,
            step: rules.step.as_ref(),
            registration: registration.map(|(mark, start)| (mark, &**start)),
        };
        let mut scratch = Report::new("", 0);
        evaluate(&mut scratch, ordinal, &point);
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
        if self.expected.tasks.is_empty() {
            for plan in &self.world.fixture().sources {
                let arrivals = self.unacked(&plan.source);
                if arrivals > 0 {
                    self.core().intake_cost.add(arrivals, true);
                } else if self.world.needs_pump(&plan.source) {
                    // A caught-up source with a stored read failure takes one empty chunk.
                    self.core().intake_cost.add(0, true);
                }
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

/// The call rules a change carries: the `commit_step` mark whose first applied commit it is, and the
/// `register_wait` mark whose applied commit puts the marked wait, with the run's last snapshot at that mark.
/// The registration rule applies to the commit that creates the marked wait.
#[derive(Default)]
struct Rules {
    step: Option<Mark>,
    registration: Option<(Mark, Arc<Snapshot>)>,
    opened: Vec<CorrelationId>,
}

fn settles_opened_wait(
    task: TaskId,
    opened: &[CorrelationId],
    before: &Snapshot,
    after: &Snapshot,
) -> bool {
    let diff = RecordDiff::between(before, after);
    let keys = diff.keys();
    let Some(event) = keys.iter().find_map(|k| match k {
        Key::Event(id) => before.event(*id),
        _ => None,
    }) else {
        return false;
    };
    let Some(id) = event.correlation_id.filter(|id| opened.contains(id)) else {
        return false;
    };
    let Some(wait) = before.wait(id).filter(|w| w.task == task) else {
        return false;
    };
    if event.status != EventStatus::Pending || event.task.is_some_and(|owner| owner != task) {
        return false;
    }
    let mut handled = event.clone();
    handled.status = EventStatus::Handled;
    handled.task = Some(task);
    if after.event(event.id) != Some(&handled) {
        return false;
    }
    if wait.state != WaitState::Open {
        return keys.len() == 1;
    }
    let mut completed = wait.clone();
    completed.state = WaitState::Completed;
    if after.wait(id) != Some(&completed) {
        return false;
    }
    if let Some(waiting) = before.task(task).filter(|t| t.state == TaskState::Waiting) {
        let mut woken = waiting.clone();
        woken.state = TaskState::Pending;
        return keys.len() == 3 && after.task(task) == Some(&woken);
    }
    keys.len() == 2
}

impl Engine for Run {
    fn before(&self, slot: SlotId, call: &Call) -> Grant {
        if self.fail_at_bound() {
            return Grant::Crash;
        }
        self.push_ready();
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
        let puts: &[Key] = match &call.keys {
            Keys::Puts(puts) => puts,
            _ => &[],
        };
        let from_intended = match (verb, lease) {
            (Some(Verb::Dispatch(operation)), Some(lease))
                if faulting && call.method == Method::Commit =>
            {
                let sends = (*operation, lease.task, OperationState::Dispatched);
                let proposed = call.operations.iter();
                proposed
                    .map(|(id, task, state, _)| (*id, *task, *state))
                    .any(|put| put == sends)
                    && matches!(
                        self.world.read(&Key::Operation(*operation)),
                        Some(Record::Operation(held))
                            if held.state == OperationState::Intended && held.task == lease.task
                    )
            }
            _ => false,
        };
        let wait_absent = match verb {
            Some(Verb::RegisterWait(wait))
                if faulting
                    && call.method == Method::Commit
                    && puts.contains(&Key::Wait(*wait)) =>
            {
                self.world.read(&Key::Wait(*wait)).is_none()
            }
            _ => false,
        };
        let now = self.world.store_time();
        let instants = if faulting && delay {
            self.instants(Phase::Fault, now).0
        } else {
            Vec::new()
        };
        #[cfg(test)]
        if let Some(seen) = self.hooks.instants.as_ref().filter(|_| faulting && delay) {
            seen(&instants);
        }
        let answer = {
            let mut core = self.core();
            let at = slot_index(slot);
            core.calls[at] = core.calls[at].saturating_add(1);
            let phase = core.phase_index();
            core.spent[phase] = core.spent[phase].saturating_add(1);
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
                    from_intended,
                    wait_absent,
                    stack,
                    now,
                    instants: &instants,
                };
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
                    core.count(witness::EPISODE_4);
                }
                answer
            }
        };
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
        let positions = self.positions(call);
        let backlog = match (verb, &call.keys) {
            (Some(Verb::Intake(_)), Keys::Source(source)) if call.method == Method::Read => {
                let stored = self.stored_position(source);
                let pushed = u64::try_from(self.world.pushed_on(source)).unwrap_or(u64::MAX);
                Some(pushed.saturating_sub(stored))
            }
            _ => None,
        };
        let predecessor = match verb {
            Some(Verb::Claim(task))
                if call.method == Method::Commit && puts.contains(&Key::Task(*task)) =>
            {
                let held = self.world.task(*task);
                held.map(|held| (held.lease_holder, held.fencing_token))
            }
            _ => None,
        };
        let live_cancel = match verb {
            Some(Verb::CancelTask(task))
                if call.method == Method::Commit && puts.contains(&Key::Task(*task)) =>
            {
                let stored = self.world.task(*task);
                stored.is_some_and(|held| held.state != TaskState::Cancelled)
            }
            _ => false,
        };
        let free = match (verb, lease) {
            (Some(Verb::CommitStep { destinations, .. }), Some(lease))
                if call.method == Method::Commit && !destinations.is_empty() =>
            {
                let held = self.world.task_operations(lease.task);
                let free = |to: &&DestinationId| held.iter().all(|op| op.destination != **to);
                destinations.iter().filter(free).cloned().collect()
            }
            _ => Vec::new(),
        };
        #[cfg(test)]
        if let Some(seen) = &self.hooks.grant {
            seen(slot, call, answer.grant);
        }
        let mut core = self.core();
        Self::granted(&mut core, slot, call, answer.grant, &positions);
        if let (Some(backlog), Some(flight)) = (backlog, core.flights.get_mut(&slot)) {
            flight.backlog = backlog;
        }
        core.positions[slot_index(slot)] = positions;
        core.predecessors[slot_index(slot)] = predecessor;
        core.live_cancels[slot_index(slot)] = live_cancel;
        core.free[slot_index(slot)] = free;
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
        let (mark, first, mut positions, live_cancel, free, prior, worker) = {
            let mut core = self.core();
            let flight = core.flights.get(&slot);
            (
                flight.map(|f| f.mark.clone()),
                applied && flight.is_some_and(|f| !f.has_applied),
                std::mem::take(&mut core.positions[at]),
                std::mem::take(&mut core.live_cancels[at]),
                std::mem::take(&mut core.free[at]),
                core.predecessors[at].take(),
                core.workers[at],
            )
        };
        let verb = mark.as_ref().map(|mark| &mark.verb);
        let lease_task = mark
            .as_ref()
            .and_then(|mark| mark.lease.as_ref())
            .map(|lease| lease.task);
        let claimed = match (verb, prior) {
            (Some(Verb::Claim(task)), Some((predecessor, token))) if applied => {
                let raised = |held: &tod_core::records::Task| {
                    held.lease_holder.is_some()
                        && held.lease_holder == worker
                        && held.fencing_token > token
                };
                let held = self.world.task(*task).filter(raised);
                held.zip(worker)
                    .map(|(held, worker)| (held, worker, predecessor))
            }
            _ => None,
        };
        let cancels = match verb {
            Some(Verb::CancelTask(task)) if applied && live_cancel => {
                let stored = self.world.task(*task);
                stored.is_some_and(|held| held.state == TaskState::Cancelled)
            }
            _ => false,
        };
        let done = lease_task
            .filter(|_| applied)
            .and_then(|task| self.world.task(task))
            .filter(|task| task.state == TaskState::Done);
        let intake = matches!(verb, Some(Verb::Intake(_))) && applied;
        let (early, late) = if intake {
            self.completion_order(puts)
        } else {
            (0, false)
        };
        let lone = intake
            && puts.iter().any(|key| matches!(key, Key::Event(_)))
            && self.scan(RecordKind::Task).is_empty();
        let intake_host = self.world.host().intake();
        let facts: Vec<_> = positions
            .iter()
            .map(|(source, then)| {
                let now = self.position(source, call.method);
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
        positions.retain(|(source, then)| {
            if !applied && !acked {
                return false;
            }
            let now = self.position(source, call.method);
            *then < now
                && (acked || usize::try_from(now).is_ok_and(|n| n <= self.world.pushed_on(source)))
        });
        let carries_step_work = match verb {
            Some(Verb::CommitStep { waits, .. }) if first => puts.iter().any(|key| match key {
                Key::Wait(id) if waits.contains(id) => matches!(self.world.read(key), Some(Record::Wait(wait)) if Some(wait.task) == lease_task),
                Key::Operation(_) => matches!(self.world.read(key), Some(Record::Operation(op)) if Some(op.task) == lease_task && free.contains(&op.destination)),
                _ => false,
            }),
            _ => false,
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
            for _ in positions {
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
            if lone {
                core.count(witness::ROW_7);
            }
            if let Some((task, claimant, predecessor)) = &claimed {
                core.granted = Some((slot, task.id));
                let first = (task.fencing_token, *claimant);
                let (_, first_worker) = *core.first_claims.entry(task.id).or_insert(first);
                let crashed = core.crashed.contains(&first_worker);
                if *predecessor == Some(first_worker) && *claimant != first_worker && crashed {
                    core.taken_over.insert(task.id);
                }
            }
            if let Some(task) = &done
                && core.taken_over.remove(&task.id)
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
                drop(core);
                self.judged(changed, None, Rules::default());
                return;
            };
            flight.has_applied |= applied;
            let fenced_out = matches!(outcome, Outcome::Refused(CommitError::Fenced(_)));
            let stale = flight.stale;
            let mark = flight.mark.clone();
            let start = flight.start.clone();
            let mut rules = Rules::default();
            if applied && !first && call.fences.is_empty() {
                rules.opened.clone_from(&flight.opened);
            }
            match &mark.verb {
                Verb::CommitStep { .. } if first => {
                    if carries_step_work {
                        core.count(witness::ROW_2);
                    }
                    rules.step = Some(mark.clone());
                }
                Verb::RegisterWait(correlation)
                    if applied && puts.contains(&Key::Wait(*correlation)) =>
                {
                    if flight.pending_completion && created_wait {
                        core.count(ROW_5_REGISTER);
                    }
                    rules.registration = start.map(|start| (mark.clone(), start));
                }
                Verb::CancelTask(_) if cancels && flight.commit_attempts == 1 => {
                    core.count(witness::ROW_14)
                }
                _ => {}
            }
            if fenced_out && stale {
                core.count(witness::ROW_10);
            }
            (mark.lease, rules)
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
        let position = match verb {
            Verb::Intake(source) => Some(self.stored_position(source)),
            _ => None,
        };
        let pending_completion = matches!((verb, lease), (Verb::RegisterWait(id), Some(lease))
            if self.world.read(&Key::Wait(*id)).is_none() && self.pending_completion(*id, lease.task));
        let mut core = self.core();
        let flight = Flight {
            mark: Mark {
                slot,
                verb: verb.clone(),
                lease: lease.cloned(),
            },
            start: core.last.clone(),
            has_applied: false,
            pending_completion,
            opened: Vec::new(),
            commit_attempts: 0,
            stale,
            stored: position,
            full: false,
            split: false,
            backlog: 0,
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
        let last = {
            let mut core = self.core();
            if probed_failure {
                core.changed();
                core.probed_failures = core.probed_failures.wrapping_add(1);
            }
            core.flights.remove(&slot);
            core.acks.ended(slot);
            if core
                .stale
                .as_ref()
                .is_some_and(|watch| watch.holder == slot)
            {
                core.stale = None;
            }
            core.last.clone()
        };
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
    fn judged(&self, changed: bool, fence: Option<Lease>, rules: Rules) {
        if changed && self.oracle == Oracle::On {
            self.judge(fence, rules);
        }
    }

    /// Episode 2's witness of row 13: after the other slot's claim applied, the holder's verb meets a commit
    /// answered `Fenced` on the lease's task, with only commits answered `Conflict` on that task, each carrying
    /// the lease's fence, ahead of it. Any other commit outcome of the holder ends the watch.
    fn watch_stale(core: &mut Core, slot: SlotId, call: &Call, outcome: &Outcome) {
        let Some(watch) = core.stale.as_ref().filter(|watch| watch.holder == slot) else {
            return;
        };
        if call.method != Method::Commit {
            return;
        }
        let (task, fence) = (watch.task, (watch.task, watch.token));
        match outcome {
            Outcome::Refused(CommitError::Fenced(fenced)) if *fenced == task => {
                let counter = watch.counter;
                core.stale = None;
                core.count(counter);
            }
            Outcome::Refused(CommitError::Conflict(Key::Task(conflict)))
                if *conflict == task && call.fences.contains(&fence) => {}
            _ => core.stale = None,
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
        fence: Option<(TaskId, FencingToken)>,
        /// The `commit_step` mark whose first applied commit made the change.
        step: Option<&'a Mark>,
        /// The `register_wait` mark whose applied commit created the marked wait in this change, with the run's
        /// last snapshot at the mark.
        registration: Option<(&'a Mark, &'a Snapshot)>,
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

/// The oracle's one evaluation entry. A change runs the three state functions on `after`; where a stored record
/// or its version differs from `before`, the four step functions and, under a fenced verb, `i6_c`; then the
/// call rules it carries. A probe runs `i5_e`, and the end the four end conditions. The counts join `report`,
/// and the first violation, where `report` holds no failure yet, becomes its failure, whose detail names every
/// violation with the state the snapshot holds at its concern. Returns whether the point held a violation.
pub fn evaluate(report: &mut Report, ordinal: u64, point: &Point<'_>) -> bool {
    let (at, tally) = match point {
        Point::Change {
            before,
            after,
            fence,
            step,
            registration: rule,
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
            (*after, tally)
        }
        Point::Probe { at, source, answer } => (*at, i5_e(at, source, answer)),
        Point::End { last, expected } => (*last, check_end(last, expected)),
    };
    fold(report, ordinal, at, tally, Some(point))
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
