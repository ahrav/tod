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
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{CommitError, Record, RecordKind, RecordStore, Versioned};
use tod_core::predicates::{
    Concern, ExpectedWork, Snapshot, Tally, check_end, check_state, check_step, i5_e, i6_c,
};
use tod_core::records::{
    FencingToken, Key, OperationId, OperationState, Position, SourceId, Task, TaskId, TaskState,
    Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease};

use crate::faults::{
    Answer, Between, CallContext, Episode, FaultPlan, Holder, MAX_CLOCK_OFFSET_MS, Order, slot_id,
};
use crate::ports::{
    Call, DEAD_SLOT_PANIC, Engine, Grant, Keys, Method, Outcome, Port, Probe, SlotId, Verb, hold,
};
use crate::report::{Counts, Decision, Failure, FailureId, Oracle, Report, Word};
use crate::roles::{Did, Role, classify};
use crate::scenarios::{Push, Scenario, View};
use crate::seed::{Streams, below};
use crate::slot::{Attempt, Mark, Phase, Shared, SlotContext, commit_step, registration};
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
    pub const ROW_7: &str = "row7";
    pub const ROW_9: &str = "row9";
    pub const ROW_10: &str = "row10";
    pub const ROW_11: &str = "row11";
    pub const ROW_13_REGISTER_WAIT: &str = "row13.register_wait";
    pub const ROW_13_REQUEST_EFFECT: &str = "row13.request_effect";
    pub const ROW_13_DISPATCH: &str = "row13.dispatch";
    pub const ROW_14: &str = "row14";
    pub const EPISODE_3: &str = "episode3";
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
    /// The slot's own commits that applied inside the verb.
    applied: u32,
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
/// and has yet to acknowledge.
#[derive(Default)]
struct Acks {
    lost: BTreeMap<SourceId, BTreeSet<u64>>,
    pending: BTreeMap<SlotId, (SourceId, u64)>,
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
    /// retired one.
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
        let peer = self
            .pending
            .values()
            .any(|(pending, at)| pending == source && *at >= highest);
        held.is_some_and(|held| now <= held) && !peer
    }

    /// `ended` clears `slot`'s pending position when its verb ends.
    fn ended(&mut self, slot: SlotId) {
        self.pending.remove(&slot);
    }
}

/// Episode 2's watch over the stale holder's verb, from the other slot's claim to the verb's end.
struct StaleWatch {
    holder: SlotId,
    counter: &'static str,
    task: TaskId,
    token: FencingToken,
}

struct Seat {
    ctx: SlotContext,
    roles: Vec<Box<dyn Role>>,
    next: usize,
}

/// The engine's state behind its lock.
struct Core {
    plan: FaultPlan,
    report: Report,
    phase: Phase,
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
    /// `predecessors` records the prior task holder for each slot's pending claim.
    predecessors: Vec<Option<WorkerId>>,
    /// `first_claims` records the token and worker from each task's first applied claim.
    first_claims: BTreeMap<TaskId, (FencingToken, WorkerId)>,
    crashed: BTreeSet<WorkerId>,
    taken_over: BTreeSet<TaskId>,
    lost_send: Option<(OperationId, Option<WorkerId>)>,
    stale: Option<StaleWatch>,
    last: Option<Arc<Snapshot>>,
    snapshots: u64,
    /// Applied commits, applied acknowledgements and deliveries that reached their adapter.
    effects: u64,
    /// `effects` with pushes, store clock moves and refills.
    changes: u64,
    /// The liveness round in progress: the applied commits at its start, and whether the last completed round
    /// changed a record version, `None` before one completed.
    round: (u64, Option<bool>),
    /// `local` counts `Clock::now` and `Entropy::next_u128` calls through wrappers for both live and dead slots.
    local: u32,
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

    fn fail(&mut self, failure: Failure) {
        if self.report.failure.is_none() {
            self.report.failure = Some(failure);
        }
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

#[derive(Default)]
pub(crate) struct Hooks {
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
    /// Counts the oracle's snapshots as the engine builds them.
    #[cfg(test)]
    pub(crate) built: Option<Arc<AtomicU64>>,
    /// Tests can upgrade the `Weak<Run>` before the run's first step.
    #[cfg(test)]
    pub(crate) run: Option<Arc<Mutex<Weak<Run>>>>,
}

/// The engine of one run: the one value behind every wrapper of the run's slots.
pub struct Run {
    core: Mutex<Core>,
    seats: Mutex<Vec<Option<Seat>>>,
    arrivals: Mutex<Vec<Option<Push>>>,
    world: Arc<World>,
    applied: Arc<AtomicU64>,
    expected: ExpectedWork,
    oracle: Oracle,
    schedule: InMemoryEntropy,
    slots: usize,
    liveness_bound: u32,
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

/// The store clock may move one millisecond past `at`: a slot clock ahead of the store by the fault plan's
/// largest offset then still mints a worker id at a refill.
fn reachable_past(at: Timestamp) -> bool {
    at.as_millis()
        .checked_add(1 + MAX_CLOCK_OFFSET_MS)
        .and_then(|ahead| WorkerId::mint(Timestamp::from_millis(ahead), 0))
        .is_some()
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
    let world = Arc::new(World::new(streams.ports, STORE_START, fixture));
    let plan = FaultPlan::new(seed, count, &profile, streams.fault, streams.clock);
    let sources: BTreeSet<usize> = arrivals.iter().map(|push| push.source).collect();
    let liveness_bound = crate::liveness::bound(&expected, arrivals.len(), sources.len());
    let words = plan.enabled().clone();
    let n = slots.len();
    let mut core = Core {
        plan,
        report: Report::new(case, seed),
        phase: Phase::Fault,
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
        first_claims: BTreeMap::new(),
        crashed: BTreeSet::new(),
        taken_over: BTreeSet::new(),
        lost_send: None,
        stale: None,
        last: None,
        snapshots: 0,
        effects: 0,
        changes: 0,
        round: (0, None),
        local: 0,
    };
    for (kind, value) in decisions {
        core.record(None, kind, value);
    }
    let run = Arc::new(Run {
        core: Mutex::new(core),
        seats: Mutex::new(Vec::new()),
        arrivals: Mutex::new(arrivals.into_iter().map(Some).collect()),
        world,
        applied: Arc::new(AtomicU64::new(0)),
        expected,
        oracle,
        schedule: streams.schedule,
        slots: n,
        liveness_bound,
        hooks,
    });
    #[cfg(test)]
    if let Some(handle) = &run.hooks.run {
        *hold(handle, "the test's run handle") = Arc::downgrade(&run);
    }
    let driven = capture_panic(|| {
        // If `eprintln!` fails to write the banner to stderr, the report records `FailureId::Panic`.
        eprintln!("tod-sim: case {case} seed {seed}");
        run.drive(slots, streams.workloads, words);
    });
    if let Err(payload) = driven {
        let detail = panic_text(payload);
        let id = if detail == DEAD_SLOT_PANIC {
            FailureId::DeadSlotBound
        } else {
            FailureId::Panic
        };
        run.core().fail(Failure { id, detail });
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
        self.core().report.failure.is_some()
    }

    pub(crate) fn world(&self) -> &World {
        &self.world
    }

    pub(crate) const fn slots(&self) -> usize {
        self.slots
    }

    pub(crate) const fn liveness_bound(&self) -> u32 {
        self.liveness_bound
    }

    pub(crate) fn in_liveness(&self) -> bool {
        self.core().phase == Phase::Liveness
    }

    /// Starts a liveness round: `applied` is the count of applied commits at its start, and `last` says whether
    /// the last completed round changed a record version.
    pub(crate) fn begin_round(&self, applied: u64, last: Option<bool>) {
        self.core().round = (applied, last);
    }

    /// The liveness round in progress, as `begin_round` set it.
    pub(crate) fn round(&self) -> (u64, Option<bool>) {
        self.core().round
    }

    pub(crate) fn applied(&self) -> u64 {
        self.applied.load(Ordering::Relaxed)
    }

    pub(crate) fn fail(&self, failure: Failure) {
        self.core().fail(failure);
    }

    pub(crate) fn record(&self, kind: u16, value: u64) {
        self.core().record(None, kind, value);
    }

    /// The port calls of the whole run that reached `before`.
    pub(crate) fn calls(&self) -> u32 {
        let core = self.core();
        core.spent[0].saturating_add(core.spent[1])
    }

    #[cfg(test)]
    pub(crate) fn local_calls(&self) -> u32 {
        self.core().local
    }

    /// The port calls of the phase, with each role step of the phase that acted with no port call.
    pub(crate) fn spent(&self) -> u32 {
        let core = self.core();
        let at = core.phase_index();
        core.spent[at].saturating_add(core.silent[at])
    }

    fn drive(
        self: &Arc<Self>,
        slots: Vec<Vec<Box<dyn Role>>>,
        streams: Vec<InMemoryEntropy>,
        words: BTreeSet<Word>,
    ) {
        let engine: Arc<dyn Engine> = Arc::<Self>::clone(self);
        let weak = Arc::downgrade(self);
        let shared = Shared {
            world: Arc::clone(&self.world),
            engine,
            applied: Arc::clone(&self.applied),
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
            self.core().workers[at] = Some(ctx.worker());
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
    /// the first that acts. The slot's seat stays out of the slot table while the step runs.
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
                Ok(Did::Idle) if crate::liveness::fail_at_bound(self) => break,
                Ok(Did::Idle) => {}
                Ok(Did::Acted) => {
                    seat.next = role + 1;
                    did = Did::Acted;
                    break;
                }
                Err(failure) => {
                    self.fail(failure);
                    break;
                }
            }
        }
        let mut core = self.core();
        core.stack.pop();
        for word in seat.ctx.take_changed() {
            core.plan.land(word);
        }
        if did == Did::Acted && core.calls[at] == calls {
            let phase = core.phase_index();
            core.silent[phase] = core.silent[phase].saturating_add(1);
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
            self.world.push(push.source, arrival);
            *held = None;
            pushed += 1;
            let mut core = self.core();
            core.changed();
            core.record(
                None,
                KIND_PUSH,
                u64::try_from(ordinal).expect("an ordinal fits in u64"),
            );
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
            idle[slot_index(slot)] = (did == Did::Idle).then_some(changes);
        }
    }

    fn read(&self, key: &Key) -> Option<Record> {
        let row = self.world.host().record_store().get(key);
        row.expect("the in-memory store answers every read")
            .map(Versioned::into_record)
    }

    fn task(&self, task: TaskId) -> Option<Task> {
        match self.read(&Key::Task(task)) {
            Some(Record::Task(held)) => Some(held),
            _ => None,
        }
    }

    fn scan(&self, kind: RecordKind) -> Vec<Record> {
        let rows = self.world.host().record_store().scan(kind);
        let rows = rows.expect("the in-memory store answers every read");
        rows.into_iter().map(Versioned::into_record).collect()
    }

    /// The stored instants that `phase` reads, each where `reachable_past` accepts it. For `Phase::Fault`, the
    /// fault plan's set: every stored lease expiry and staleness bound, and the deadline of each `Open` wait.
    /// For `Phase::Liveness`, the set that holds work back: the lease expiry of each task that is neither `Done`
    /// nor `Cancelled`, and the deadline of each `Open` wait.
    pub(crate) fn instants(&self, phase: Phase) -> Vec<Timestamp> {
        let fault = phase == Phase::Fault;
        let kinds: &[RecordKind] = if fault {
            &[RecordKind::Task, RecordKind::Wait, RecordKind::SourceCursor]
        } else {
            &[RecordKind::Task, RecordKind::Wait]
        };
        let mut instants = Vec::new();
        for kind in kinds {
            for record in self.scan(*kind) {
                match record {
                    Record::Task(task) => {
                        let ended = matches!(task.state, TaskState::Done | TaskState::Cancelled);
                        if fault || !ended {
                            instants.extend(task.lease_expires_at);
                        }
                    }
                    Record::Wait(wait) if wait.state == WaitState::Open => {
                        instants.push(wait.deadline);
                    }
                    Record::SourceCursor(cursor) => {
                        let since = cursor.checked_at.unwrap_or(cursor.created_at);
                        let bound = since.as_millis().checked_add(cursor.stale_after_ms);
                        instants.extend(bound.map(Timestamp::from_millis));
                    }
                    _ => {}
                }
            }
        }
        instants.retain(|at| reachable_past(*at));
        instants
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

    /// The in-memory intake numbers each source's pushes from 1, so the delivery count through `position` equals
    /// `position` exactly when that push exists.
    fn delivered(&self, source: &SourceId, position: u64) -> bool {
        let Some(at) = Position::new(position) else {
            return false;
        };
        let through = self.world.host().intake().delivered_through(source, at);
        u64::try_from(through.len()).is_ok_and(|count| count == position)
    }

    /// The source positions that the call may move, read just before it reaches its adapter.
    fn positions(&self, call: &Call) -> Vec<(SourceId, u64)> {
        match &call.keys {
            Keys::Puts(puts) => puts
                .iter()
                .filter_map(|key| match key {
                    Key::SourceCursor(source) => {
                        let position = match self.read(key) {
                            Some(Record::SourceCursor(cursor)) => cursor.position.get(),
                            _ => 0,
                        };
                        Some((source.clone(), position))
                    }
                    _ => None,
                })
                .collect(),
            Keys::Source(source) if call.method == Method::Ack => {
                vec![(
                    source.clone(),
                    self.world.host().intake().acked(source).get(),
                )]
            }
            _ => Vec::new(),
        }
    }

    /// In episode 2, the engine runs the claim in `other`'s stack frame.
    fn claim_for(&self, holder: SlotId, mark: Option<&Mark>, other: SlotId, task: TaskId) {
        let before = self.applied();
        let mut seat = self.take(other);
        self.core().stack.push(other);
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
                let state = self.task(task).map(|held| held.state);
                let moved = matches!(state, Some(TaskState::Done | TaskState::Cancelled));
                if let Err(failure) = classify(&error, moved) {
                    self.fail(failure);
                }
            }
        }
        self.put(other, seat);
        if self.applied() == before {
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
        let acked = positions.first().map_or(0, |(_, acked)| *acked);
        match (grant, call.method) {
            (Grant::Crash, method) => {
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
        if let Some(built) = &self.hooks.built {
            built.fetch_add(1, Ordering::Relaxed);
        }
        let after = Arc::new(self.world.snapshot());
        let (before, ordinal) = {
            let mut core = self.core();
            core.snapshots = core.snapshots.wrapping_add(1);
            (core.last.replace(Arc::clone(&after)), core.snapshots)
        };
        let fence = fence.map(|lease| (lease.task, lease.token));
        let registration = rules.registration.as_ref();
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
        if let Some(check) = &self.hooks.check {
            fold(
                &mut scratch,
                ordinal,
                &after,
                check(before.as_deref(), &after, ordinal),
                false,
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
            core.fail(failure);
        }
    }

    /// The end of the run: the slots' counters join the report, and the slot table empties, so the run frees
    /// its adapters.
    fn finish(&self) -> Report {
        self.release();
        let mut core = self.core();
        let mut report = std::mem::take(&mut core.report);
        report.words = core.plan.landed().clone();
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

    /// Folds the counters of the seats in the table into the report, then drops the seats and the held
    /// arrivals. `drive` calls it inside the run's catch, so a destructor's panic there fails the run.
    fn release(&self) {
        let seats = std::mem::take(&mut *hold(&self.seats, SEATS));
        {
            let mut core = self.core();
            for seat in seats.iter().flatten() {
                let counters = seat
                    .ctx
                    .counters()
                    .iter()
                    .map(|(&name, &count)| (name, count));
                add_all(&mut core.report.witnesses, counters);
            }
        }
        drop(seats);
        let arrivals = std::mem::take(&mut *hold(&self.arrivals, ARRIVALS));
        drop(arrivals);
    }
}

/// The call rules a change carries: the `commit_step` mark whose first applied commit it is, and the
/// `register_wait` mark whose own commit it is, with the run's last snapshot at that mark.
#[derive(Default)]
struct Rules {
    step: Option<Mark>,
    registration: Option<(Mark, Arc<Snapshot>)>,
}

impl Engine for Run {
    fn before(&self, slot: SlotId, call: &Call) -> Grant {
        if crate::liveness::fail_at_bound(self) {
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
            .and_then(|lease| self.task(lease.task));
        let (delay, bounded) = {
            let core = self.core();
            let spent = core.spent[0].saturating_add(core.silent[0]);
            let bounded = core.phase == Phase::Fault && spent >= FAULT_BOUND;
            (core.plan.enabled().contains(&Word::Delay), bounded)
        };
        let delivery = matches!(verb, Some(Verb::Dispatch(_))) && call.method == Method::Deliver;
        let cancel_planned =
            faulting && delivery && lease.is_some_and(|lease| self.cancel_planned(lease.task));
        let from_intended = match verb {
            Some(Verb::Dispatch(operation)) if faulting && call.method == Method::Commit => {
                matches!(
                    self.read(&Key::Operation(*operation)),
                    Some(Record::Operation(held)) if held.state == OperationState::Intended
                )
            }
            _ => false,
        };
        let now = self.world.store_time();
        let instants = if faulting && delay {
            self.instants(Phase::Fault)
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
                    let expiry = task.lease_expires_at.filter(|at| reachable_past(*at))?;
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
                    stack,
                    now,
                    instants: &instants,
                };
                let fired = plan.fired();
                let answer = plan.at_call(&ctx);
                core.drain();
                let episode_1 = core.plan.episode() == Some(Episode::CrashBeforeDeliver);
                if !fired
                    && core.plan.fired()
                    && episode_1
                    && let Keys::Operation(operation, _) = &call.keys
                {
                    core.lost_send = Some((*operation, core.workers[at]));
                }
                if answer.grant == Grant::Crash
                    && let Some(worker) = core.workers[at]
                {
                    core.crashed.insert(worker);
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
        if self.failed() {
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
            Some(Verb::Claim(task)) if call.method == Method::Commit => {
                self.task(*task).and_then(|held| held.lease_holder)
            }
            _ => None,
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
        if applied {
            self.applied.fetch_add(1, Ordering::Relaxed);
        }
        let mark = self
            .core()
            .flights
            .get(&slot)
            .map(|flight| flight.mark.clone());
        let verb = mark.as_ref().map(|mark| &mark.verb);
        let lease_task = mark
            .as_ref()
            .and_then(|mark| mark.lease.as_ref())
            .map(|lease| lease.task);
        let puts: &[Key] = match &call.keys {
            Keys::Puts(puts) => puts,
            _ => &[],
        };
        let claimed = match verb {
            Some(Verb::Claim(task)) if applied => self.task(*task),
            _ => None,
        };
        let done = lease_task
            .filter(|_| applied)
            .and_then(|task| self.task(task))
            .filter(|task| task.state == TaskState::Done);
        let intake = matches!(verb, Some(Verb::Intake(_))) && applied;
        let lone = intake
            && puts.iter().any(|key| matches!(key, Key::Event(_)))
            && self.scan(RecordKind::Task).is_empty();
        let positions = self.positions(call);
        let intake_host = self.world.host().intake();
        let facts: Vec<(u64, bool)> = positions
            .iter()
            .map(|(source, now)| {
                let delivered = call.method != Method::Ack && self.delivered(source, *now);
                (intake_host.acked(source).get(), delivered)
            })
            .collect();
        let earlier = if intake {
            self.core().positions[at].clone()
        } else {
            Vec::new()
        };
        let repeats: Vec<(bool, bool)> = positions
            .iter()
            .map(|(source, now)| {
                let then = earlier.iter().find(|(seen, _)| seen == source);
                let Some(&(_, then)) = then.filter(|(_, then)| then < now) else {
                    return (false, false);
                };
                let ordinal = |at: u64| usize::try_from(at).unwrap_or(usize::MAX);
                self.world.repeats(source, ordinal(then), ordinal(*now))
            })
            .collect();
        let (fence, rules) = {
            let mut core = self.core();
            core.plan.outcome(slot, outcome);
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
            let earlier = std::mem::take(&mut core.positions[at]);
            for (((source, now), (adapter_acked, delivered)), repeats) in
                positions.into_iter().zip(facts).zip(repeats)
            {
                let then = earlier
                    .iter()
                    .find(|(seen, _)| *seen == source)
                    .map(|(_, then)| *then);
                let succeeded = matches!(outcome, Outcome::Done);
                let moved = succeeded && then.is_some_and(|then| then < now);
                if call.method == Method::Ack {
                    let held = core.flights.get(&slot).and_then(|flight| flight.stored);
                    let again = core
                        .acks
                        .answered(slot, &source, moved.then_some(now), held);
                    if moved {
                        core.count(witness::ROW_1_ACKED);
                    }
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
                    let consumed = now.saturating_sub(then.unwrap_or(now));
                    Self::consumed(&mut core, slot, consumed, repeats);
                }
                if moved && delivered {
                    core.count(witness::ROW_1_STORED);
                }
            }
            if lone {
                core.count(witness::ROW_7);
            }
            if let (Some(task), Some(Verb::Claim(id)), Some(claimant)) =
                (&claimed, verb, core.workers[at])
            {
                let predecessor = core.predecessors[at].take();
                let first = (task.fencing_token, claimant);
                let (_, first_worker) = *core.first_claims.entry(*id).or_insert(first);
                let crashed = core.crashed.contains(&first_worker);
                if predecessor == Some(first_worker) && claimant != first_worker && crashed {
                    core.taken_over.insert(*id);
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
            let first = applied && flight.applied == 0;
            flight.applied = flight.applied.saturating_add(u32::from(applied));
            let fenced_out = matches!(outcome, Outcome::Refused(CommitError::Fenced(_)));
            let stale = flight.stale;
            let mark = flight.mark.clone();
            let start = flight.start.clone();
            let mut rules = Rules::default();
            match &mark.verb {
                Verb::CommitStep {
                    waits,
                    destinations,
                    ..
                } if first => {
                    let carried = |key: &Key| {
                        matches!(key, Key::Wait(id) if waits.contains(id))
                            || matches!(key, Key::Operation(_)) && !destinations.is_empty()
                    };
                    if puts.iter().any(carried) {
                        core.count(witness::ROW_2);
                    }
                    rules.step = Some(mark.clone());
                }
                Verb::RegisterWait(correlation)
                    if applied && puts.contains(&Key::Wait(*correlation)) =>
                {
                    rules.registration = start.map(|start| (mark.clone(), start));
                }
                Verb::CancelTask(_) if first => core.count(witness::ROW_14),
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
            self.task(lease.task)
                .is_none_or(|task| task.fencing_token != lease.token)
        });
        let position = match verb {
            Verb::Intake(source) => Some(self.stored_position(source)),
            _ => None,
        };
        let mut core = self.core();
        let flight = Flight {
            mark: Mark {
                slot,
                verb: verb.clone(),
                lease: lease.cloned(),
            },
            start: core.last.clone(),
            applied: 0,
            stale,
            stored: position,
            full: false,
            split: false,
            backlog: 0,
        };
        core.flights.insert(slot, flight);
    }

    fn local(&self, _slot: SlotId) -> bool {
        let within = {
            let mut core = self.core();
            let within = core.local < crate::liveness::LOCAL_BOUND;
            core.local = core.local.saturating_add(u32::from(within));
            within
        };
        if !within {
            crate::liveness::fail_local(self);
        }
        within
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
        /// The `register_wait` mark whose own commit made the change, with the run's last snapshot at the mark.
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
    let end = matches!(point, Point::End { .. });
    fold(report, ordinal, at, tally, end)
}

fn fold(report: &mut Report, ordinal: u64, at: &Snapshot, tally: Tally, end: bool) -> bool {
    add_all(&mut report.premises, tally.premises);
    add_all(&mut report.accepted, tally.accepted);
    let Some(first) = tally.violations.first() else {
        return false;
    };
    if report.failure.is_some() {
        return true;
    }
    let id = if end {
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
            Concern::Source(source) => format!("{:?}", at.sources().get(source)),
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
