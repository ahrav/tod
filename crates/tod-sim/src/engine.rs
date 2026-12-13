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
use tod_core::ports::record_store::{CommitError, Record, RecordKind, RecordStore};
use tod_core::predicates::{
    Concern, ExpectedWork, RecordDiff, Snapshot, Tally, check_end, check_state, check_step, i5_e,
    i6_c,
};
use tod_core::records::{
    FencingToken, Key, OperationId, OperationState, SourceId, Task, TaskId, TaskState, Timestamp,
    WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease};

use crate::faults::{
    Between, CallContext, Episode, FaultPlan, Holder, KIND_STEP_CLOCK, MAX_CLOCK_OFFSET_MS, Order,
    slot_id,
};
use crate::ports::{
    Call, DEAD_SLOT_PANIC, Engine, Grant, Keys, Method, Outcome, Port, Probe, SlotId, Verb, hold,
};
use crate::report::{Counts, Decision, Failure, FailureId, Oracle, Report, Word};
use crate::roles::{Did, Role};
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
    pub const FAILED_STORE_READ: &str = "fault.failed_store_read";
    pub const FAILED_SOURCE_READ: &str = "fault.failed_source_read";
    pub const FAILED_ACK: &str = "fault.failed_ack";
    pub const ACK_AGAIN: &str = "fault.ack_again";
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
    /// For a claim, the task's stored holder at the start mark.
    prior: Option<WorkerId>,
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
    total: u32,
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
    lost_acks: BTreeSet<SourceId>,
    first_tokens: BTreeMap<TaskId, FencingToken>,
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
    pushed: usize,
    /// The liveness round in progress: the applied commits at its start, and whether the last completed round
    /// changed a record version, `None` before one completed.
    round: (u64, Option<bool>),
}

impl Core {
    fn phase_index(&self) -> usize {
        usize::from(self.phase == Phase::Liveness)
    }

    fn record(&mut self, slot: Option<SlotId>, kind: u16, value: u64) {
        if self.report.failure.is_some() {
            return;
        }
        let (slot, call) = slot.map_or((Decision::NO_SLOT, self.total), |slot| {
            (slot.0, self.calls[usize::from(slot.0)])
        });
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

#[derive(Default)]
pub(crate) struct Hooks {
    #[cfg(test)]
    pub(crate) check: Option<TestCheck>,
    #[cfg(test)]
    pub(crate) watch: Option<TestWatch>,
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

fn text(payload: &(dyn Any + Send)) -> String {
    payload.downcast_ref::<&str>().map_or_else(
        || {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_else(|| "a panic payload that is not text".to_owned())
        },
        |text| (*text).to_owned(),
    )
}

/// Runs `scenario` as case `case` at `seed` and returns its report. The first failure ends the run, and a panic
/// inside a verb, also in a nested step, becomes a failed report: `dead-slot-bound` where its payload is the
/// dead-slot text of the wrappers, else `panic` with the payload text.
///
/// # Panics
///
/// Ahead of the run's catch, where the scenario holds no slot or more than `u16::MAX - 1` slots, where its
/// profile lists an episode outside 1 to 4, and where its fixture lists a source twice.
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
    eprintln!("tod-sim: case {case} seed {seed}");
    let Scenario {
        slots,
        fixture,
        arrivals,
        expected,
        profile,
    } = scenario;
    let count = u16::try_from(slots.len()).expect("a scenario holds fewer than u16::MAX slots");
    let streams = Streams::new(case, seed, count);
    let world = Arc::new(World::new(streams.ports, STORE_START, fixture));
    let plan = FaultPlan::new(seed, count, &profile, streams.fault, streams.clock);
    let sources: BTreeSet<usize> = arrivals.iter().map(|push| push.source).collect();
    let liveness_bound = crate::liveness::bound(&expected, arrivals.len(), sources.len());
    let words = plan.enabled().clone();
    let n = slots.len();
    let core = Core {
        plan,
        report: Report::new(case, seed),
        phase: Phase::Fault,
        calls: vec![0; n],
        total: 0,
        spent: [0; 2],
        silent: [0; 2],
        stack: Vec::new(),
        flights: BTreeMap::new(),
        workers: vec![None; n],
        grants: vec![Grant::Proceed; n],
        committed: vec![false; n],
        positions: vec![Vec::new(); n],
        lost_acks: BTreeSet::new(),
        first_tokens: BTreeMap::new(),
        crashed: BTreeSet::new(),
        taken_over: BTreeSet::new(),
        lost_send: None,
        stale: None,
        last: None,
        snapshots: 0,
        effects: 0,
        changes: 0,
        pushed: 0,
        round: (0, None),
    };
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
    let driven = std::panic::catch_unwind(AssertUnwindSafe(|| {
        run.drive(slots, streams.workloads, words);
    }));
    if let Err(payload) = driven {
        let detail = text(payload.as_ref());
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

    /// `true` in the liveness phase.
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
        if self.oracle == Oracle::On {
            self.judge(None, Rules::default());
        }
        self.fault_phase();
        crate::liveness::run(self);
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
            match seat.roles[role].step(&mut seat.ctx) {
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
        for (ordinal, held) in arrivals.iter_mut().enumerate() {
            let Some(push) = held else { continue };
            let already = self.core().pushed;
            let view = View {
                world: &self.world,
                pushed: already,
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
            core.pushed += 1;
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
            let acts = {
                let mut core = self.core();
                let now = self.world.store_time();
                let flags: Vec<bool> = idle.iter().map(|at| *at == Some(core.changes)).collect();
                let acts = core.plan.between_steps(now, &flags);
                let choices = core.plan.take_choices();
                let episode_3 = choices.iter().any(|choice| choice.kind == KIND_STEP_CLOCK);
                for choice in choices {
                    core.record(choice.slot, choice.kind, choice.value);
                }
                (acts, episode_3)
            };
            let (acts, episode_3) = acts;
            for act in &acts {
                let act = *act;
                match act {
                    Between::Refill(slot) => {
                        idle[slot_index(slot)] = None;
                        self.refill(slot);
                    }
                    Between::Clock(at) => self.move_store(at),
                }
            }
            if episode_3 && acts.iter().any(|act| matches!(act, Between::Clock(_))) {
                self.core().count(witness::EPISODE_3);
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
            idle[slot_index(slot)] = (did == Did::Idle).then(|| self.core().changes);
        }
    }

    fn read(&self, key: &Key) -> Option<Record> {
        let row = self.world.host().record_store().get(key);
        row.expect("the in-memory store answers every read")
            .map(|row| row.record().clone())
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
        rows.into_iter().map(|row| row.record().clone()).collect()
    }

    /// The stored instants that `phase` reads. For `Phase::Fault`, the fault plan's set: every stored lease
    /// expiry and staleness bound, and the deadline of each `Open` wait. For `Phase::Liveness`, the set that
    /// holds work back: the lease expiry of each task that is neither `Done` nor `Cancelled`, and the deadline of
    /// each `Open` wait.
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
        instants
    }

    /// The workload plan cancels the task: the first row's event of a planned task with `cancelled` is bound
    /// to it.
    fn cancel_planned(&self, task: TaskId) -> bool {
        let store = self.world.host().record_store();
        let cancelled = self
            .expected
            .tasks
            .iter()
            .filter(|planned| planned.cancelled);
        let firsts = cancelled.filter_map(|planned| planned.rows.first());
        firsts.into_iter().any(|row| {
            let event = store.event_by_delivery(&row.delivery);
            let event = event.expect("the in-memory store answers every read");
            matches!(event.map(|row| row.record().clone()), Some(Record::Event(event)) if event.task == Some(task))
        })
    }

    /// The source positions that the call may move, read just before it reaches its adapter.
    fn positions(&self, call: &Call) -> Vec<(SourceId, u64)> {
        match &call.keys {
            Keys::Puts(puts) => puts
                .iter()
                .filter_map(|key| match (key, self.read(key)) {
                    (Key::SourceCursor(source), Some(Record::SourceCursor(cursor))) => {
                        Some((source.clone(), cursor.position.get()))
                    }
                    (Key::SourceCursor(source), _) => Some((source.clone(), 0)),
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

    /// Runs `target`'s next role step inside the running call, and lands `reorder` where it changed an event.
    fn nest(&self, target: SlotId) {
        let before = self.core().effects;
        self.step(target);
        let mut core = self.core();
        if core.effects != before {
            core.plan.land(Word::Reorder);
        }
    }

    /// Episode 2: `other` claims `task` as a frame of its own on the stack and keeps the lease. The engine then
    /// watches the holder's verb for the witness of row 13, where the claim applied.
    fn claim_for(&self, holder: SlotId, other: SlotId, task: TaskId) {
        let before = self.applied();
        let mut seat = self.take(other);
        self.core().stack.push(other);
        let claimed = seat
            .ctx
            .call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        self.core().stack.pop();
        if let Ok(lease) = claimed {
            seat.ctx.keep_lease(lease);
        }
        self.put(other, seat);
        let mut core = self.core();
        if self.applied() == before {
            return;
        }
        core.plan.land(Word::Reorder);
        let Some(Flight { mark, .. }) = core.flights.get(&holder) else {
            return;
        };
        let counter = match mark.verb {
            Verb::RegisterWait(_) => witness::ROW_13_REGISTER_WAIT,
            Verb::RequestEffect(_) => witness::ROW_13_REQUEST_EFFECT,
            _ => witness::ROW_13_DISPATCH,
        };
        let Some(lease) = mark.lease.as_ref() else {
            return;
        };
        let (task, token) = (lease.task, lease.token);
        core.stale = Some(StaleWatch {
            holder,
            counter,
            task,
            token,
        });
    }

    /// Counts what the grant of the slot's call shows, and records the call's first effects on the engine's
    /// state: a crash's worker, a failed or cut acknowledgement.
    fn granted(core: &mut Core, slot: SlotId, call: &Call, grant: Grant) {
        let at = slot_index(slot);
        let after_commit = std::mem::replace(&mut core.committed[at], false);
        core.grants[at] = grant;
        let source = match &call.keys {
            Keys::Source(source) => Some(source.clone()),
            _ => None,
        };
        match (grant, call.method) {
            (Grant::Crash, method) => {
                if after_commit {
                    core.count(witness::CRASH_AFTER_COMMIT);
                }
                if let Some(worker) = core.workers[at] {
                    core.crashed.insert(worker);
                }
                if method == Method::Ack {
                    core.lost_acks.extend(source);
                }
            }
            (Grant::FailBefore, Method::Read) => core.count(witness::FAILED_SOURCE_READ),
            (Grant::FailBefore, Method::Ack) => {
                core.count(witness::FAILED_ACK);
                core.lost_acks.extend(source);
            }
            (Grant::FailBefore, method)
                if method.port() == Port::RecordStore && method != Method::Commit =>
            {
                core.count(witness::FAILED_STORE_READ);
            }
            _ => {}
        }
    }

    /// Builds the snapshot of a change, takes it as the run's last, and judges it through `evaluate`.
    fn judge(&self, fence: Option<Lease>, rules: Rules) {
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
        let seats = std::mem::take(&mut *hold(&self.seats, SEATS));
        let mut core = self.core();
        for seat in seats.iter().flatten() {
            let counters = seat
                .ctx
                .counters()
                .iter()
                .map(|(&name, &count)| (name, count));
            add_all(&mut core.report.witnesses, counters);
        }
        let mut report = std::mem::take(&mut core.report);
        report.words = core.plan.landed().clone();
        report.fault_calls = core.spent[0];
        report.liveness_calls = core.spent[1];
        drop(core);
        drop(seats);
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
        let own = match verb {
            Some(Verb::Claim(task) | Verb::CancelTask(task)) => Some(*task),
            _ => lease.map(|lease| lease.task),
        };
        let cancel_planned = faulting && own.is_some_and(|task| self.cancel_planned(task));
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
        let instants = if faulting {
            self.instants(Phase::Fault)
        } else {
            Vec::new()
        };
        let answer = {
            let mut core = self.core();
            let at = slot_index(slot);
            core.calls[at] = core.calls[at].saturating_add(1);
            core.total = core.total.saturating_add(1);
            let phase = core.phase_index();
            core.spent[phase] = core.spent[phase].saturating_add(1);
            let first_holder =
                lease.is_some_and(|lease| core.first_tokens.get(&lease.task) == Some(&lease.token));
            let holder = lease.map(|lease| Holder {
                lease,
                stored_token: stored.as_ref().map(|task| task.fencing_token),
                stored_expiry: stored
                    .as_ref()
                    .and_then(|task| task.lease_expires_at)
                    .unwrap_or(lease.expires_at),
                cancelled: stored
                    .as_ref()
                    .is_some_and(|task| task.state == TaskState::Cancelled),
                first_holder,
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
            answer
        };
        if let Some(at) = answer.clock {
            self.move_store(at);
        }
        match answer.order {
            Some(Order::Step(target)) => self.nest(target),
            Some(Order::Claim(other, task)) => self.claim_for(slot, other, task),
            None => {}
        }
        if self.failed() {
            return Grant::Crash;
        }
        let positions = self.positions(call);
        let mut core = self.core();
        Self::granted(&mut core, slot, call, answer.grant);
        core.positions[slot_index(slot)] = positions;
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
        let (fence, rules) = {
            let mut core = self.core();
            core.plan.outcome(slot, outcome);
            if changed {
                core.effects = core.effects.wrapping_add(1);
                core.changed();
            }
            if applied && core.stack.len() > 1 && core.stack.last() == Some(&slot) {
                core.count(witness::NESTED_COMMIT);
            }
            if applied && core.grants[at] == Grant::ApplyAndFail {
                core.count(witness::APPLIED_UNAVAILABLE);
            }
            core.committed[at] = applied;
            let earlier = std::mem::take(&mut core.positions[at]);
            for (source, now) in positions {
                let moved = earlier
                    .iter()
                    .any(|(seen, then)| *seen == source && *then < now);
                if !moved || !matches!(outcome, Outcome::Done) {
                    continue;
                }
                if call.method == Method::Ack {
                    core.count(witness::ROW_1_ACKED);
                    if core.lost_acks.remove(&source) {
                        core.count(witness::ACK_AGAIN);
                    }
                } else {
                    core.count(witness::ROW_1_STORED);
                }
            }
            if lone {
                core.count(witness::ROW_7);
            }
            if let (Some(task), Some(Verb::Claim(id))) = (&claimed, verb) {
                core.first_tokens.entry(*id).or_insert(task.fencing_token);
                let prior = core.flights.get(&slot).and_then(|flight| flight.prior);
                if prior.is_some_and(|worker| core.crashed.contains(&worker)) {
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
        let stored = |task: TaskId| self.task(task);
        let stale = lease.is_some_and(|lease| {
            stored(lease.task).is_none_or(|task| task.fencing_token != lease.token)
        });
        let prior = match verb {
            Verb::Claim(task) => stored(*task).and_then(|task| task.lease_holder),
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
            prior,
        };
        core.flights.insert(slot, flight);
    }

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
        let last = {
            let mut core = self.core();
            core.flights.remove(&slot);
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

/// The oracle's one evaluation entry. A change runs the three state functions on `after`; where the record
/// difference from `before` is not empty, the four step functions and, under a fenced verb, `i6_c`; then the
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
                && !RecordDiff::between(before, after).is_empty()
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
    fold(report, ordinal, at, tally)
}

fn fold(report: &mut Report, ordinal: u64, at: &Snapshot, tally: Tally) -> bool {
    add_all(&mut report.premises, tally.premises);
    add_all(&mut report.accepted, tally.accepted);
    let Some(first) = tally.violations.first() else {
        return false;
    };
    if report.failure.is_some() {
        return true;
    }
    let id = if first.function.starts_with("end_") {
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
