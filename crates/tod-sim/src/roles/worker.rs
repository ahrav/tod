//! `Stepper` drives a `tod_kernel::Worker` through the slot's ports.

use std::sync::Arc;

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::predicates::PlannedTask;
use tod_core::records::{Event, OperationState, Task, TaskId, TaskState};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Step, StepEnd};
use tod_kernel::{DenialKind, EndCause, KernelError, PassKind, RequestKind, RunLimits};

use crate::liveness::{PER_CALL, PER_HOLD};
use crate::plan_tasks::{RowPlan, TaskPlan, request, source};
use crate::ports::{Leased, Slack};
use crate::report::Failure;
use crate::roles::tasks::{NextRow, next_row, operation_at, ordinal};
use crate::roles::waits::request_in;
use crate::roles::{Did, Role, RowState, live_progress};
use crate::slot::{SlotContext, Stamp, is_slack, open_wait};
use crate::world::World;

const PAGE: PageLimit = PageLimit::new(4).expect("the bound admits a page of 4");
const DEADLINE_MS: u64 = 1 << 40;
/// The body lengths of the provider calls that a run makes ahead of its first step.
pub(crate) const CALLS: [usize; 2] = [64, 128];

pub mod witness {
    pub const IDLE: &str = "pass.idle";
    pub const CLAIMED: &str = "pass.claimed";
    pub const STARTED: &str = "pass.started";
    pub const QUIET: &str = "pass.quiet";
    pub const RELAYED: &str = "pass.relayed";
    pub const ENDED: &str = "pass.ended";
    pub const SWEPT: &str = "pass.swept";
    pub const CAPPED: &str = "call.capped";
}

struct Peer {
    world: Arc<World>,
    plan: Arc<TaskPlan>,
    task: TaskId,
    calls: std::slice::Iter<'static, usize>,
}

fn intent(to: usize) -> EffectRequest {
    request(to, b"relay".to_vec())
}

impl Peer {
    fn ask(&mut self) -> Option<RunRequest> {
        let view = self.world.snapshot();
        let at = ordinal(&view, &self.plan, self.task)?;
        if let Some(&len) = self.calls.next() {
            return Some(RunRequest::ProviderCall(vec![b'c'; len]));
        }
        let rows = &self.plan.tasks[at].rows;
        let next = next_row(&view, at, rows.len(), self.task);
        if let NextRow::Ready(row, event) = next {
            let (waits, effects) = match rows[row] {
                RowPlan::Wait(wait) => (vec![request_in(&self.world, &wait, false)], Vec::new()),
                RowPlan::Effect(to) => (Vec::new(), vec![intent(to)]),
            };
            let step = Step::new(vec![event], waits, effects, StepEnd::Continue);
            return Some(RunRequest::CommitStep(step));
        }
        let state = |to| operation_at(&view, self.task, to).map(|operation| operation.state);
        let mut effects = rows.iter().filter_map(|row| match *row {
            RowPlan::Effect(to) => Some((to, state(to))),
            RowPlan::Wait(_) => None,
        });
        let unsent = |state| {
            use OperationState::{Dispatched, Intended};
            matches!(state, Some(Intended | Dispatched))
        };
        if let Some((to, _)) = effects.clone().find(|&(_, state)| unsent(state)) {
            return Some(RunRequest::RequestEffect(intent(to)));
        }
        let end = |then| {
            let step = Step::new(Vec::new(), Vec::new(), Vec::new(), then);
            Some(RunRequest::CommitStep(step))
        };
        if open_wait(&view, self.task, None) {
            return end(StepEnd::Park);
        }
        let confirmed = effects.all(|(_, state)| state == Some(OperationState::Confirmed));
        end(StepEnd::Finish).filter(|_| next == NextRow::AllHandled && confirmed)
    }
}

impl ScriptedPeer for Peer {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.ask().map_or(PeerMove::Exit, PeerMove::Ask)
    }
}

pub struct Stepper {
    plan: Arc<TaskPlan>,
    page: PageLimit,
    seeks: bool,
    slack: Option<(Stamp, Slack)>,
    lease: Option<Leased>,
    /// `kept` stores the worker's parked leases, oldest first. `follow` sets `kept` to `None` when it finds zero or
    /// multiple newly claimed tasks.
    kept: Option<Vec<Leased>>,
    /// The provider calls that the held run still makes, and the port calls to ask the engine for ahead of the next pass.
    calls: usize,
    room: u32,
    /// `again` is true behind a quiet pass: the next pass is for the same ask.
    again: bool,
}

pub(super) fn first_task(planned: &PlannedTask, world: &World) -> Option<(Event, Task)> {
    let first = world.unique_event(&planned.rows.first()?.delivery)?;
    let task = world.task(first.task?)?;
    Some((first, task))
}

fn leases(plan: &TaskPlan, world: &World) -> Vec<(TaskState, Leased)> {
    let planned = plan.expected.tasks.iter();
    let tasks = planned.filter_map(|planned| Some(first_task(planned, world)?.1));
    let leases = tasks.map(|task| (task.state, (task.id, task.fencing_token)));
    leases.collect()
}

fn planned_calls(plan: &TaskPlan) -> &'static [usize] {
    plan.calls.map_or(&[], |_| &CALLS)
}

fn runner_of(plan: &Arc<TaskPlan>, ctx: &SlotContext) -> InMemoryRunner {
    let runner = InMemoryRunner::dropping_ended_logs();
    let (world, plan) = (ctx.shared_world(), Arc::clone(plan));
    runner.on_submit(Box::new(move |task| {
        let (world, plan) = (Arc::clone(&world), Arc::clone(&plan));
        let calls = planned_calls(&plan).iter();
        Box::new(Peer {
            world,
            plan,
            task,
            calls,
        })
    }));
    runner
}

/// `Stepper::step` returns `Did::Idle` before `ctx.pass` when `held_back` returns true.
fn held_back(plan: &TaskPlan, world: &World) -> bool {
    let mut left = false;
    for planned in &plan.expected.tasks {
        let Some((first, task)) = first_task(planned, world) else {
            return false;
        };
        if matches!(task.state, TaskState::Done | TaskState::Cancelled) {
            continue;
        }
        if live_progress(world, task.id, planned, &first) != RowState::Passed {
            return false;
        }
        left = true;
    }
    left && !world.needs_pump(&source())
}

impl Stepper {
    #[must_use]
    pub(crate) const fn new(plan: Arc<TaskPlan>) -> Self {
        Self::paged(plan, PAGE)
    }

    #[must_use]
    pub(crate) const fn paged(plan: Arc<TaskPlan>, page: PageLimit) -> Self {
        Self {
            plan,
            page,
            seeks: true,
            slack: None,
            lease: None,
            kept: Some(Vec::new()),
            calls: 0,
            room: 0,
            again: false,
        }
    }

    fn follow(&mut self, did: &PassKind, before: &[(TaskState, Leased)], world: &World) {
        match did {
            PassKind::Claimed if self.kept.is_some() => {
                let mut claimed = leases(&self.plan, world);
                claimed.retain(|(state, lease)| {
                    *state == TaskState::Running && before.iter().all(|(_, stood)| stood != lease)
                });
                if let [(_, lease)] = claimed[..] {
                    self.lease = Some(lease);
                } else {
                    (self.lease, self.kept) = (None, None);
                }
            }
            PassKind::Idle | PassKind::Ended(_) => {
                let ended = self.lease.take();
                if let (PassKind::Ended(EndCause::Parked), Some(kept)) = (did, &mut self.kept) {
                    kept.extend(ended);
                }
            }
            _ => {}
        }
    }
}

impl Role for Stepper {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.is_dead() {
            return Ok(Did::Idle);
        }
        if !ctx.is_hired() {
            *self = Self::paged(Arc::clone(&self.plan), self.page);
            let limits = RunLimits::new(u32::MAX, DEADLINE_MS, self.page);
            ctx.hire(runner_of(&self.plan, ctx), source(), limits);
        }
        let before = ctx.stamp();
        let earlier = self.slack.filter(|(at, _)| *at == before);
        let earlier = earlier.map(|(_, slack)| slack);
        if earlier == Some(Slack::Rested) || held_back(&self.plan, ctx.world()) {
            return Ok(Did::Idle);
        }
        let kept = self.kept.as_deref().filter(|_| self.seeks);
        let before_pass = leases(&self.plan, ctx.world());
        ctx.room(self.room, self.again);
        let Some(pass) = ctx.pass(self.lease, kept.unwrap_or_default()) else {
            return Ok(Did::Idle);
        };
        self.follow(&pass.did, &before_pass, ctx.world());
        let mut called = false;
        if let PassKind::Relayed(turn) = &pass.did {
            called = turn.request == RequestKind::ProviderCall;
            if turn.refused == Some(KernelError::Denied(DenialKind::Budget)) {
                ctx.count(witness::CAPPED);
            }
        }
        self.again = pass.did == PassKind::Quiet;
        self.calls = match &pass.did {
            PassKind::Started => planned_calls(&self.plan).len(),
            PassKind::Relayed(_) => self.calls.saturating_sub(1),
            PassKind::Quiet => self.calls,
            _ => 0,
        };
        self.room = match &pass.did {
            PassKind::Claimed => PER_HOLD.saturating_mul(ctx.world().open_holds()),
            PassKind::Quiet => self.room,
            _ if self.calls > 0 => PER_CALL,
            _ => 0,
        };
        let after = ctx.stamp();
        let (counter, seeks) = match pass.did {
            PassKind::Idle => (witness::IDLE, true),
            PassKind::Quiet => (witness::QUIET, self.seeks),
            PassKind::Claimed => (witness::CLAIMED, false),
            PassKind::Started => (witness::STARTED, false),
            PassKind::Relayed(_) => (witness::RELAYED, false),
            PassKind::Ended(_) => (witness::ENDED, true),
        };
        ctx.count(counter);
        self.seeks = seeks;
        if ctx.is_dead() {
            return Ok(Did::Idle);
        }
        let lost = pass.did == PassKind::Ended(EndCause::LeaseLost);
        if lost || called || !is_slack(&pass.did) && after != before {
            return Ok(Did::Acted);
        }
        let sweeps = if seeks {
            ctx.world().sweeps(&source(), self.page)
        } else {
            0
        };
        let next = Slack::then(earlier, sweeps);
        self.slack = Some((after, next));
        if next == Slack::Rested {
            return Ok(Did::Idle);
        }
        ctx.count(witness::SWEPT);
        Ok(Did::Acted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveness::{PER_END, PER_GRANT, PER_SEEK, PER_UNKNOWN, PER_WAKE};
    use crate::plan_waits::{WaitRow, completion, correlation};
    use crate::ports::Grant;
    use crate::roles::faults::grant_delivery;
    use crate::roles::fixture::{
        another, before_calls, methods_since, past, planned, step_and_dispatch,
    };
    use crate::roles::tasks::Slot;
    use crate::roles::{claim, passed_unknowns};
    use crate::scenarios::View;
    use crate::scenarios::waits::{CAPS, I6_CRASH_SHAPE, I6_WORKER};
    use crate::world::testing::{A, Rig, START, arrival, fixture, rig_with, to};
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::predicates::{ExpectedWork, PlannedTask};
    use tod_core::records::{Cost, EffectKind, OperationId, Serves, Timestamp, WorkerId};
    use tod_core::verbs::{LEASE_TERM_MS, SettleOutcome, Settlement};
    use tod_kernel::Kernel;

    struct Stage {
        rig: Rig,
        slot: SlotContext,
        role: Stepper,
    }

    impl Stage {
        fn new() -> Self {
            Self::paying(None)
        }

        fn paying(calls: Option<u64>) -> Self {
            let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
            plan.calls = calls.map(Cost::from_billionths);
            let mut fixture = fixture();
            fixture.sources[0].cap = Cost::from_billionths(calls.unwrap_or(0));
            let rig = rig_with(fixture);
            Self {
                slot: rig.slot(A, 0),
                role: Stepper::new(Arc::new(plan)),
                rig,
            }
        }

        fn step(&mut self) -> (Did, u32) {
            let before = before_calls(&self.rig, A);
            let did = self.role.step(&mut self.slot).expect("no failure");
            (did, before_calls(&self.rig, A) - before)
        }

        fn host(&self) -> Kernel {
            let id = WorkerId::mint(START, 99).expect("an id");
            Kernel::new(self.rig.shared.world.host().ports(), id)
        }

        fn arrive(&self, row: usize) {
            let push = self.role.plan.arrivals().remove(row);
            let world = &self.rig.shared.world;
            let view = View {
                world,
                pushed: 0,
                in_flight: &[],
            };
            world.push(push.source, (push.content)(&view));
        }

        fn tick(&self) {
            self.rig.shared.world.move_store(past(START));
        }

        fn count(&self, name: &str) -> u64 {
            self.slot.counters().get(name).copied().unwrap_or(0)
        }

        fn step_until(&mut self, kind: &str, count: u64) {
            for _ in 0..8 {
                if self.count(kind) == count {
                    return;
                }
                assert_eq!(self.step().0, Did::Acted, "ahead of {count} {kind}");
            }
            panic!("eight steps reach no {count} {kind}");
        }

        fn grant_next(&self, calls: u32, grant: Grant) {
            let first = before_calls(&self.rig, A);
            (first..first + calls).for_each(|nth| self.rig.engine.grant(A, nth, grant));
        }
    }

    type Marked = (Option<Leased>, Vec<Leased>);

    impl Stage {
        fn mark_of(&mut self, kind: &str) -> Marked {
            self.mark_in(kind, "")
        }

        fn mark_in(&mut self, kind: &str, leg: &str) -> Marked {
            let before = self.count(kind);
            self.rig.engine.take_starts();
            self.role.step(&mut self.slot).expect("no failure");
            assert_eq!(self.count(kind), before + 1, "a pass of kind {kind} {leg}");
            let mut starts = self.rig.engine.take_starts();
            assert_eq!(starts.len(), 1, "one start mark: {starts:?} {leg}");
            starts.remove(0)
        }

        fn stored(&self) -> Leased {
            let planned = &self.role.plan.expected.tasks[0];
            let first = first_task(planned, &self.rig.shared.world);
            let (_, task) = first.expect("the first task");
            (task.id, task.fencing_token)
        }

        fn wait(&self, ms: u64) {
            let world = &self.rig.shared.world;
            world.move_store(Timestamp::from_millis(world.store_time().as_millis() + ms));
        }

        fn held(&self) -> Vec<u64> {
            let store = self.rig.shared.world.host().record_store();
            let rows = store.scan(RecordKind::Spend).expect("a read").into_iter();
            let holds = rows.flat_map(|row| match row.into_record() {
                Record::Spend(row) => row.holds,
                _ => Vec::new(),
            });
            holds.map(|hold| hold.amount.billionths()).collect()
        }
    }

    #[test]
    fn a_stepper_hands_its_run_s_lease_and_the_leases_it_parked_to_the_start_marks() {
        let mut stage = Stage::new();
        stage.arrive(0);
        assert_eq!(stage.mark_of(witness::CLAIMED), (None, vec![]));
        let first = stage.stored();
        assert_eq!(stage.mark_of(witness::STARTED), (Some(first), vec![]));
        stage.grant_next(1, Grant::FailBefore);
        assert_eq!(stage.mark_of(witness::QUIET), (Some(first), vec![]));
        stage.wait(1);
        assert_eq!(stage.mark_of(witness::RELAYED), (Some(first), vec![]));
        assert_eq!(stage.mark_of(witness::ENDED), (Some(first), vec![]));
        assert_eq!(stage.mark_of(witness::IDLE), (None, vec![first]));
        stage.wait(50_000);
        assert_eq!(stage.mark_of(witness::CLAIMED), (None, vec![first]));
        let second = stage.stored();
        assert_eq!(first.0, second.0);
        assert_ne!(first.1, second.1, "the task's second run");
        assert_eq!(stage.mark_of(witness::STARTED), (Some(second), vec![]));
        assert_eq!(stage.mark_of(witness::ENDED), (Some(second), vec![]));
        let task = stage.rig.shared.world.task(second.0).expect("the task");
        assert_eq!(task.state, TaskState::Running, "an end without a park");
        stage.wait(1);
        assert_eq!(stage.mark_of(witness::IDLE), (None, vec![first]));
        stage.slot.refill(0);
        assert_eq!(stage.mark_of(witness::IDLE), (None, vec![]));
        stage.wait(50_000);
        assert_eq!(stage.mark_of(witness::CLAIMED), (None, vec![]));
        let third = stage.stored();
        assert_eq!(stage.mark_of(witness::STARTED), (Some(third), vec![]));
        let world = Arc::clone(&stage.rig.shared.world);
        stage.role.follow(&PassKind::Idle, &[], &world);
        assert_eq!(stage.role.lease, None, "an idle pass");
        stage.rig.engine.release();
    }

    #[test]
    fn a_claim_that_leaves_no_task_or_two_newly_claimed_stops_the_tracking_until_the_next_hire() {
        use crate::plan_waits::completions;
        for two in [false, true] {
            let leg = &format!("two newly claimed: {two}");
            let mut stage = Stage::new();
            stage.arrive(0);
            assert_eq!(
                stage.mark_in(witness::CLAIMED, leg),
                (None, vec![]),
                "{leg}"
            );
            let first = stage.stored();
            let world = Arc::clone(&stage.rig.shared.world);
            let plan = Arc::clone(&stage.role.plan);
            if two {
                let rows = &plan.tasks[0].rows;
                stage.arrive(rows.len() + completions(0, rows).len());
                let host = stage.host();
                let taken = host.intake(&source(), 1).expect("an intake");
                let task = host.bind(taken.stored[0]).expect("a bind");
                host.claim(task.expect("a new task")).expect("a claim");
            }
            let mut before = leases(&plan, &world);
            assert_eq!(before.len(), 1 + usize::from(two), "{leg}");
            before.retain(|_| !two);
            stage.role.follow(&PassKind::Claimed, &before, &world);
            assert_eq!((stage.role.lease, &stage.role.kept), (None, &None), "{leg}");
            let mut before = leases(&plan, &world);
            before.retain(|(_, lease)| *lease != first);
            stage.role.follow(&PassKind::Claimed, &before, &world);
            assert_eq!(
                (stage.role.lease, &stage.role.kept),
                (None, &None),
                "a later claim of one task, {leg}"
            );
            assert_eq!(
                stage.mark_in(witness::STARTED, leg),
                (None, vec![]),
                "{leg}"
            );
            stage.slot.refill(0);
            stage.wait(50_000);
            assert_eq!(
                stage.mark_in(witness::CLAIMED, leg),
                (None, vec![]),
                "{leg}"
            );
            assert!(stage.role.lease.is_some(), "the next worker's claim, {leg}");
            assert_eq!(stage.role.kept, Some(vec![]), "{leg}");
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_seeking_round_and_a_run_s_start_make_the_port_calls_of_the_liveness_terms() {
        let mut stage = Stage::new();
        assert_eq!(stage.step(), (Did::Idle, PER_SEEK), "a new worker");
        assert_eq!(stage.step(), (Did::Idle, 0), "at rest");
        stage.tick();
        let walked = PER_SEEK - 4;
        assert_eq!(stage.step(), (Did::Idle, walked), "behind a clock move");
        assert_eq!(stage.step(), (Did::Idle, 0), "at rest again");
        assert_eq!(stage.count(witness::IDLE), 2);
        stage.arrive(0);
        assert_eq!(stage.step().0, Did::Acted);
        assert_eq!(stage.count(witness::CLAIMED), 1);
        assert_eq!(stage.step(), (Did::Acted, PER_WAKE), "a run's start");
        assert_eq!(stage.count(witness::STARTED), 1);
        stage.rig.engine.release();
        for (cap, calls) in [(CAPS[0], [PER_CALL; 4]), (CAPS[1], [PER_CALL, 21, 20, 20])] {
            let mut stage = Stage::paying(Some(cap));
            stage.arrive(0);
            for (run, calls) in [1, 2].into_iter().zip(calls.chunks(2)) {
                stage.step_until(witness::ENDED, run - 1);
                stage.wait(50_000);
                stage.step_until(witness::STARTED, run);
                assert_eq!(stage.rig.engine.take_room(), 0, "{cap}, the start of {run}");
                for &sent in calls {
                    let step = (stage.step(), stage.rig.engine.take_room());
                    assert_eq!(step, ((Did::Acted, sent), PER_CALL), "{cap}, run {run}");
                }
            }
            stage.role.step(&mut stage.slot).expect("no failure");
            assert_eq!(stage.rig.engine.take_room(), 0, "{cap}, behind the calls");
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_start_beside_the_hold_of_a_call_cut_at_any_port_call_makes_at_most_the_calls_of_its_term()
    {
        let started = |nth| {
            let mut stage = Stage::paying(Some(CAPS[0]));
            stage.arrive(0);
            stage.step_until(witness::STARTED, 1);
            let first = before_calls(&stage.rig, A);
            stage.rig.engine.grant(A, first + nth, Grant::Crash);
            stage.role.step(&mut stage.slot).expect("no failure");
            let holds = stage.rig.shared.world.open_holds();
            stage.slot.refill(0);
            stage.wait(60_001);
            stage.step_until(witness::CLAIMED, 2);
            stage.rig.engine.take_room();
            let calls = stage.step().1;
            let room = stage.rig.engine.take_room();
            assert_eq!(room, holds * PER_HOLD, "call {nth}");
            assert_eq!(stage.count(witness::STARTED), 2, "call {nth}");
            assert_eq!(stage.rig.shared.world.open_holds(), 0, "call {nth}");
            stage.rig.engine.release();
            assert_eq!(holds == 0, calls == PER_WAKE, "call {nth}");
            calls
        };
        let most = (0..PER_CALL).map(started).max();
        assert_eq!(most, Some(PER_WAKE + PER_HOLD));
    }

    #[test]
    fn each_run_sends_the_two_written_requests_and_holds_and_pays_their_written_prices() {
        let prices =
            [[320_000, 192_000], [384_000, 256_000]].map(|of| of.map(Cost::from_billionths));
        for (nth, [quote, _]) in (0..).zip(prices) {
            let held = |call| {
                let mut stage = Stage::paying(Some(1_000_000_000));
                stage.arrive(0);
                stage.step_until(witness::STARTED, 1);
                stage.step_until(witness::RELAYED, nth);
                let first = before_calls(&stage.rig, A);
                stage.rig.engine.grant(A, first + call, Grant::Crash);
                stage.role.step(&mut stage.slot).expect("no failure");
                stage.rig.engine.release();
                stage.held()
            };
            let held: Vec<_> = (0..PER_CALL).flat_map(held).collect();
            assert!(!held.is_empty(), "a cut leaves the hold of call {nth}");
            let whole = quote.billionths();
            assert!(held.iter().all(|&amount| amount == whole), "{held:?}");
        }
        let mut stage = Stage::paying(Some(1_000_000_000));
        stage.arrive(0);
        stage.step_until(witness::RELAYED, 2);
        let sent = stage.rig.shared.world.host().model_access().forwards();
        let sent = sent.iter().map(|call| (call.body.len(), call.max_output));
        assert_eq!(sent.collect::<Vec<_>>(), [(64, 64), (128, 64)]);
        let sends = stage.rig.engine.sends();
        let costs = sends.iter().map(|(_, costs, lost)| (*costs, *lost));
        assert_eq!(costs.collect::<Vec<_>>(), prices.map(|of| (of, false)));
        stage.rig.engine.release();
    }

    #[test]
    fn one_ask_is_given_its_room_once_and_a_run_that_ended_leaves_none_to_the_next_pass() {
        let started = || {
            let mut stage = Stage::paying(Some(CAPS[0]));
            stage.arrive(0);
            stage.step_until(witness::STARTED, 1);
            stage.rig.engine.take_room();
            stage
        };
        let mut stage = started();
        stage.grant_next(1, Grant::FailBefore);
        for kind in [witness::QUIET, witness::QUIET, witness::RELAYED] {
            stage.mark_of(kind);
            stage.wait(1);
            let quiet = stage.count(witness::QUIET);
            stage.grant_next(u32::from(quiet == 1), Grant::FailBefore);
        }
        let room = stage.rig.engine.take_room();
        assert_eq!(room, PER_CALL, "two quiet passes and the call behind them");
        stage.rig.engine.release();
        let mut stage = started();
        stage.wait(LEASE_TERM_MS + 1);
        let next = stage.host().claim(stage.stored().0);
        next.expect("the task's next lease");
        stage.mark_of(witness::ENDED);
        assert_eq!(stage.rig.engine.take_room(), PER_CALL, "the first ask");
        stage.mark_of(witness::IDLE);
        assert_eq!(stage.rig.engine.take_room(), 0, "behind the end of the run");
        stage.rig.engine.release();
    }

    #[test]
    fn a_claim_a_start_and_an_end_of_a_passed_task_s_run_make_the_port_calls_of_its_terms() {
        use crate::ports::Method::{Commit, Get, Lookup, Now};
        for unknowns in [1, 2] {
            let mut stage = Stage::new();
            let (mut work, task) = planned(&stage.rig, &mut stage.slot);
            assert_eq!(claim(&mut stage.slot, &work), Ok(Did::Acted));
            grant_delivery(&stage.rig, Grant::FailBefore);
            let row = work.tasks[0].rows[0].clone();
            let sent = step_and_dispatch(&stage.rig, &mut stage.slot, task, &row);
            assert_eq!(sent, OperationState::Unknown);
            let world = Arc::clone(&stage.rig.shared.world);
            if unknowns == 2 {
                let mut second = world.task_operations(task).remove(0);
                let (home, kind) = (
                    second.compartment,
                    EffectKind::new("send").expect("a label"),
                );
                second.id = OperationId::derive(home, task, Serves::Goal, &kind, &to(1));
                second.destination = to(1);
                let put = Transaction::new().put(Record::Operation(second), Expect::Absent);
                let store = world.host().record_store();
                store.commit(put).expect("a second operation");
            }
            let plan = (*stage.role.plan).clone();
            work.tasks.push(plan.expected.tasks[0].clone());
            assert_eq!(passed_unknowns(&world, task, &work), Some(unknowns));
            stage.role = Stepper::new(Arc::new(TaskPlan {
                expected: work,
                ..plan
            }));
            let start = PER_WAKE + unknowns * PER_UNKNOWN;
            let rows = [
                (witness::CLAIMED, PER_SEEK + PER_GRANT),
                (witness::STARTED, start),
                (witness::ENDED, PER_END),
            ];
            for nth in 1..=3 {
                stage.wait(LEASE_TERM_MS + 1);
                let sent = rows.map(|(kind, calls)| {
                    let leg = format!("{kind}, {unknowns} unknown, claim {nth}");
                    let first = before_calls(&stage.rig, A);
                    assert_eq!(stage.step().1, calls, "{leg}");
                    assert_eq!(stage.count(kind), nth, "{leg}");
                    methods_since(&stage.rig, A, first).collect::<Vec<_>>()
                });
                assert!(sent[0].ends_with(&[Get, Get, Now, Commit]), "{sent:?}");
                let lookups = sent[1].iter().filter(|method| **method == Lookup);
                assert_eq!(u32::try_from(lookups.count()), Ok(unknowns), "{sent:?}");
                assert_eq!(sent[2], [Now]);
            }
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_stepper_s_page_bounds_the_chunk_that_its_worker_takes_in() {
        for (page, stored) in [(1, 1), (2, 2), (4, 3)] {
            let mut stage = Stage::new();
            let page = PageLimit::new(page).expect("a page of rows");
            stage.role = Stepper::paged(Arc::clone(&stage.role.plan), page);
            let world = Arc::clone(&stage.rig.shared.world);
            for key in ["k1", "k2", "k3"] {
                world.push(0, arrival(key));
            }
            assert_eq!(stage.step().0, Did::Acted, "{page:?}");
            let taken = world.pending_events(&source());
            assert_eq!(taken.len(), stored, "{page:?}");
            for key in ["k4", "k5", "k6"] {
                world.push(0, arrival(key));
            }
            stage.slot.refill(0);
            assert_eq!(stage.step().0, Did::Acted, "{page:?}, a second hire");
            let taken = world.pending_events(&source());
            assert_eq!(taken.len(), 2 * stored, "{page:?}, a second hire");
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_stepper_s_page_sets_the_count_of_its_slack_passes() {
        for (page, swept) in [(1, 8), (2, 6), (4, 4)] {
            let mut stage = Stage::new();
            let page = PageLimit::new(page).expect("a page of rows");
            stage.role = Stepper::paged(Arc::clone(&stage.role.plan), page);
            for key in ["k1", "k2", "k3"] {
                stage.rig.shared.world.push(0, arrival(key));
            }
            stage.host().intake(&source(), 3).expect("an intake");
            for nth in 0..=swept {
                stage.rig.engine.grant(A, nth, Grant::FailBefore);
            }
            for nth in 0..=swept {
                let did = if nth < swept { Did::Acted } else { Did::Idle };
                assert_eq!(stage.step(), (did, 1), "{page:?}, pass {nth}");
            }
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_slack_pass_beside_an_untaken_arrival_is_stepped_again_for_two_sweeps() {
        let mut stage = Stage::new();
        stage.arrive(0);
        for nth in 0..3 {
            stage.rig.engine.grant(A, nth, Grant::FailBefore);
        }
        let steps = [(); 4].map(|()| stage.step());
        let (acted, idle) = (Did::Acted, Did::Idle);
        assert_eq!(steps, [(acted, 1), (acted, 1), (idle, 1), (idle, 0)]);
        let world = Arc::clone(&stage.rig.shared.world);
        assert!(world.needs_pump(&source()), "the arrival stands untaken");
        stage.tick();
        assert_eq!(stage.step().0, Did::Acted);
        assert!(!world.needs_pump(&source()), "the arrival is taken in");
        assert_eq!(stage.count(witness::SWEPT), 2);
        stage.rig.engine.release();
    }

    #[test]
    fn a_worker_that_does_not_seek_rests_at_its_first_slack_pass_beside_an_untaken_arrival() {
        for kind in [witness::CLAIMED, witness::STARTED, witness::RELAYED] {
            let mut stage = Stage::new();
            stage.arrive(0);
            stage.step_until(kind, 1);
            stage.arrive(1);
            stage.grant_next(1, Grant::FailBefore);
            assert_eq!(stage.step(), (Did::Idle, 1), "behind {kind}");
            assert_eq!(stage.count(witness::QUIET), 1, "behind {kind}");
            assert_eq!(stage.count(witness::SWEPT), 0, "behind {kind}");
            assert_eq!(stage.step(), (Did::Idle, 0), "at rest behind {kind}");
            assert!(stage.rig.shared.world.needs_pump(&source()), "{kind}");
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_quiet_pass_behind_an_idle_one_beside_an_untaken_arrival_is_swept() {
        let mut stage = Stage::new();
        assert_eq!(stage.step(), (Did::Idle, PER_SEEK), "an idle pass");
        assert_eq!(stage.count(witness::IDLE), 1);
        stage.arrive(0);
        stage.grant_next(1, Grant::FailBefore);
        assert_eq!(stage.step(), (Did::Acted, 1), "the first sweep");
        assert_eq!(stage.count(witness::QUIET), 1);
        assert_eq!(stage.count(witness::SWEPT), 1);
        stage.rig.engine.release();
    }

    #[test]
    fn a_run_goes_on_behind_a_clock_move_and_ends_at_no_deadline() {
        let mut stage = Stage::new();
        stage.arrive(0);
        stage.step_until(witness::STARTED, 1);
        stage.tick();
        assert_eq!(stage.step().0, Did::Acted);
        assert_eq!(stage.count(witness::RELAYED), 1, "the run's first turn");
        assert_eq!(stage.count(witness::ENDED), 0);
        stage.rig.engine.release();
    }

    #[test]
    fn a_refill_drops_the_worker_and_the_next_one_seeks_with_all_its_sweeps() {
        let mut stage = Stage::new();
        assert_eq!(stage.step(), (Did::Idle, PER_SEEK));
        assert_eq!(stage.step(), (Did::Idle, 0), "at rest");
        let at = stage.slot.stamp();
        stage.slot.refill(0);
        assert!(!stage.slot.is_hired(), "a refilled slot");
        assert_eq!(stage.slot.stamp(), at);
        assert_ne!(stage.step().1, 0, "the next worker's pass");
        stage.rig.engine.release();
        for (claims, sweeps) in [(false, 2), (true, 4)] {
            let mut stage = Stage::new();
            if claims {
                stage.arrive(0);
                stage.step_until(witness::CLAIMED, 1);
            }
            stage.arrive(usize::from(claims));
            if !claims {
                stage.grant_next(1, Grant::FailBefore);
                assert_eq!(stage.step(), (Did::Acted, 1), "the first sweep");
            }
            stage.grant_next(1, Grant::Crash);
            assert_eq!(stage.step(), (Did::Idle, 1));
            assert!(stage.slot.is_dead());
            let (at, swept) = (stage.slot.stamp(), stage.count(witness::SWEPT));
            stage.slot.refill(0);
            assert!(!stage.slot.is_hired(), "claims {claims}");
            stage.grant_next(sweeps + 1, Grant::FailBefore);
            for nth in 0..sweeps {
                assert_eq!(stage.step(), (Did::Acted, 1), "claims {claims}: {nth}");
            }
            assert_eq!(stage.step(), (Did::Idle, 1), "claims {claims}");
            assert_eq!(stage.step(), (Did::Idle, 0), "claims {claims}");
            let now = stage.count(witness::SWEPT);
            assert_eq!(now - swept, u64::from(sweeps), "claims {claims}");
            assert_eq!(stage.slot.stamp(), at, "claims {claims}");
            stage.rig.engine.release();
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Beside {
        Nothing,
        CancelledTask,
        DoneTask,
        UntakenArrival,
        UnstoredTask,
        OpenTask,
        CancelledAlone,
        DoneAndCancelled,
    }

    fn finish(stage: &Stage, planned: &PlannedTask, task: TaskId) {
        let (host, world) = (stage.host(), &stage.rig.shared.world);
        let event = world.unique_event(&planned.rows[0].delivery);
        let event = event.expect("the row's event").id;
        let lease = host.claim(task).expect("a claim");
        let step = |handled, effects, then| {
            let step = Step::new(handled, Vec::new(), effects, then);
            assert_eq!(host.commit_step(&lease, step), Ok(()));
        };
        step(vec![event], vec![intent(1)], StepEnd::Continue);
        let id = host.request_effect(&lease, intent(1)).expect("the intent");
        assert_eq!(host.dispatch(&lease, id), Ok(OperationState::Confirmed));
        step(Vec::new(), Vec::new(), StepEnd::Finish);
        let state = world.task(task).map(|task| task.state);
        assert_eq!(state, Some(TaskState::Done));
        let work = ExpectedWork::new(vec![planned.clone()]);
        assert_eq!(passed_unknowns(world, task, &work), None, "closed rows");
    }

    #[test]
    fn a_held_back_task_rests_the_role_with_no_pass_until_other_work_stands() {
        let states = [
            (Beside::Nothing, true),
            (Beside::CancelledTask, true),
            (Beside::DoneTask, true),
            (Beside::UntakenArrival, false),
            (Beside::UnstoredTask, false),
            (Beside::OpenTask, false),
            (Beside::CancelledAlone, false),
            (Beside::DoneAndCancelled, false),
        ];
        for (beside, rests) in states {
            let mut stage = Stage::new();
            let (mut work, task) = planned(&stage.rig, &mut stage.slot);
            assert_eq!(claim(&mut stage.slot, &work), Ok(Did::Acted));
            grant_delivery(&stage.rig, Grant::FailBefore);
            let row = work.tasks[0].rows[0].clone();
            let sent = step_and_dispatch(&stage.rig, &mut stage.slot, task, &row);
            assert_eq!(sent, OperationState::Unknown);
            let cancel = |stage: &Stage, task| {
                assert_eq!(stage.host().cancel_task(task), Ok(()));
            };
            let mut second = |stage: &mut Stage| {
                let (second, other) = another(&stage.rig, &mut stage.slot, "k2", 1);
                work.tasks.push(second.clone());
                (second, other)
            };
            match beside {
                Beside::Nothing => {}
                Beside::CancelledTask => {
                    let (_, other) = second(&mut stage);
                    cancel(&stage, other);
                }
                Beside::DoneTask => {
                    let (planned, other) = second(&mut stage);
                    finish(&stage, &planned, other);
                }
                Beside::UntakenArrival => {
                    stage.rig.shared.world.push(0, arrival("k2"));
                }
                Beside::UnstoredTask => {
                    let unstored = stage.role.plan.expected.tasks[0].clone();
                    work.tasks.push(unstored);
                }
                Beside::OpenTask => {
                    second(&mut stage);
                }
                Beside::CancelledAlone => cancel(&stage, task),
                Beside::DoneAndCancelled => {
                    let (planned, other) = second(&mut stage);
                    finish(&stage, &planned, other);
                    cancel(&stage, task);
                }
            }
            let plan = (*stage.role.plan).clone();
            stage.role = Stepper::new(Arc::new(TaskPlan {
                expected: work,
                ..plan
            }));
            let counts = stage.slot.counters();
            let (did, calls) = stage.step();
            assert_eq!(calls == 0, rests, "{beside:?}: {calls} port calls");
            assert_eq!(stage.slot.counters() == counts, rests, "{beside:?}");
            assert!(!rests || did == Did::Idle, "{beside:?}");
            stage.rig.engine.release();
        }
    }

    #[test]
    fn a_pass_in_which_the_slot_dies_counts_its_kind_and_no_sweep() {
        let mut stage = Stage::new();
        stage.arrive(0);
        stage.rig.engine.grant(A, 0, Grant::Crash);
        assert_eq!(stage.step(), (Did::Idle, 1));
        assert!(stage.slot.is_dead());
        assert_eq!(stage.count(witness::QUIET), 1);
        assert_eq!(stage.count(witness::SWEPT), 0);
        let counts = stage.slot.counters();
        assert_eq!(stage.step(), (Did::Idle, 0), "a dead slot");
        assert_eq!(stage.slot.counters(), counts);
        stage.rig.engine.release();
    }

    #[test]
    fn a_run_that_ends_on_an_unmoved_stamp_beside_an_untaken_arrival_is_stepped_on() {
        let mut stage = Stage::new();
        let mut plan = (*stage.role.plan).clone();
        plan.tasks[0].rows = vec![RowPlan::Effect(0); 2];
        stage.role = Stepper::new(Arc::new(plan));
        stage.arrive(0);
        let world = Arc::clone(&stage.rig.shared.world);
        stage.step_until(witness::RELAYED, 2);
        world.push(0, arrival("k2"));
        let before = stage.slot.stamp();
        assert_eq!(stage.step().0, Did::Acted, "the run's end");
        assert_eq!(stage.count(witness::ENDED), 1);
        assert_eq!(stage.slot.stamp(), before);
        assert_eq!(stage.count(witness::SWEPT), 1);
        assert!(world.needs_pump(&source()), "the arrival stands untaken");
        assert_eq!(stage.step().0, Did::Acted);
        assert!(!world.needs_pump(&source()), "the arrival is taken in");
        stage.rig.engine.release();
    }

    #[test]
    fn a_pass_that_ends_by_a_lost_lease_is_followed_by_the_next_pass_on_an_unmoved_stamp() {
        let mut stage = Stage::new();
        stage.arrive(0);
        stage.step_until(witness::CLAIMED, 1);
        let (task, first) = stage.stored();
        stage.wait(LEASE_TERM_MS + 1);
        let taken = stage.host().claim(task).expect("another worker's claim");
        stage.wait(LEASE_TERM_MS + 1);
        let before = stage.slot.stamp();
        assert_eq!(stage.step().0, Did::Acted, "the lost lease");
        assert_eq!(stage.count(witness::ENDED), 1);
        assert_eq!(stage.slot.stamp(), before);
        assert_eq!(stage.count(witness::SWEPT), 0);
        assert_eq!(stage.stored(), (task, taken.token));
        assert_eq!(stage.step().0, Did::Acted, "the next pass");
        assert_eq!(stage.count(witness::CLAIMED), 2);
        assert!(first < taken.token && taken.token < stage.stored().1);
        stage.rig.engine.release();
    }

    #[test]
    fn a_slot_that_dies_in_a_pass_that_ends_by_a_lost_lease_answers_idle() {
        let lost = |crash: Option<u32>| {
            let mut stage = Stage::new();
            stage.arrive(0);
            stage.step_until(witness::CLAIMED, 1);
            let (task, _) = stage.stored();
            stage.wait(LEASE_TERM_MS + 1);
            stage.host().claim(task).expect("another worker's claim");
            stage.wait(LEASE_TERM_MS + 1);
            if let Some(nth) = crash {
                let first = before_calls(&stage.rig, A);
                stage.rig.engine.grant(A, first + nth, Grant::Crash);
            }
            let (did, calls) = stage.step();
            let seen = (did, stage.count(witness::ENDED), stage.slot.is_dead());
            stage.rig.engine.release();
            (seen, calls)
        };
        let (seen, calls) = lost(None);
        assert_eq!(seen, (Did::Acted, 1, false));
        assert!(calls > 1, "the pass sends calls behind its first");
        for nth in 0..calls {
            let ended = u64::from(nth > 0);
            assert_eq!(lost(Some(nth)).0, (Did::Idle, ended, true), "call {nth}");
        }
    }

    #[test]
    fn a_worker_s_plan_takes_the_pump_the_bind_the_settlement_and_the_run_from_its_slots() {
        let states = [
            ("an untaken arrival", false, false, false),
            ("an unbound event", false, true, false),
            ("a completion", true, true, false),
            ("a bound task", false, true, true),
        ];
        for (state, completes, stored, binds) in states {
            for (worker, did) in [(false, Did::Acted), (true, Did::Idle)] {
                let mut stage = Stage::new();
                if completes {
                    let done = arrival(completion(0, 0).key().as_str());
                    let done = done.with_correlation_id(correlation(0, 0));
                    stage.rig.shared.world.push(0, done);
                } else {
                    stage.arrive(0);
                }
                let host = stage.host();
                if stored {
                    let taken = host.intake(&source(), 1).expect("an intake");
                    let [event] = taken.stored[..] else {
                        panic!("one stored event: {taken:?}");
                    };
                    if binds {
                        assert!(matches!(host.bind(event), Ok(Some(_))));
                    }
                }
                let plan = (*stage.role.plan).clone();
                let plan = Arc::new(TaskPlan { worker, ..plan });
                let slot = &mut Slot::all(&plan)[0];
                let at = format!("{state}, worker {worker}");
                assert_eq!(slot.step(&mut stage.slot), Ok(did), "{at}");
                let calls = before_calls(&stage.rig, A);
                assert_eq!(calls == 0, worker, "{at}: {calls} port calls");
                stage.rig.engine.release();
            }
        }
    }

    #[test]
    fn a_peer_asks_for_each_row_s_step_then_its_effect_then_a_park_and_a_finish() {
        use crate::plan_tasks::destination;
        use tod_core::records::{CancelRule, EffectKind, Trigger};
        use tod_core::verbs::WaitRequest;

        let stage = Stage::new();
        let world = &stage.rig.shared.world;
        let host = stage.host();
        let mut plan = (*stage.role.plan).clone();
        plan.tasks[0].rows.truncate(2);
        plan.expected.tasks[0].rows.truncate(2);
        let [RowPlan::Wait(wait), RowPlan::Effect(to)] = plan.tasks[0].rows[..] else {
            panic!("a wait row and an effect row: {:?}", plan.tasks[0]);
        };
        let take = |row| {
            stage.arrive(row);
            let taken = host.intake(&source(), 1).expect("an intake");
            (taken.stored[0], host.bind(taken.stored[0]).expect("a bind"))
        };
        let (first, task) = take(0);
        let task = task.expect("a new task");
        let mut peer = Peer {
            world: Arc::clone(world),
            plan: Arc::new(plan),
            task,
            calls: [].iter(),
        };
        let step = |handled, waits, effects, then| {
            PeerMove::Ask(RunRequest::CommitStep(Step::new(
                handled, waits, effects, then,
            )))
        };
        let end = |then| step(Vec::new(), Vec::new(), Vec::new(), then);
        let lease = host.claim(task).expect("a claim");
        let commit = |asked: PeerMove| match asked {
            PeerMove::Ask(RunRequest::CommitStep(step)) => host.commit_step(&lease, step),
            other => panic!("a step: {other:?}"),
        };
        let deadline = Timestamp::from_millis(world.store_time().as_millis() + wait.deadline_ms);
        let wanted = WaitRequest::new(
            wait.correlation,
            Trigger::CompletionEvent,
            deadline,
            CancelRule::WithTask,
        );
        let asked = peer.next(None);
        let waits = step(vec![first], vec![wanted], Vec::new(), StepEnd::Continue);
        assert_eq!(asked, waits);
        assert_eq!(commit(asked), Ok(()));
        assert_eq!(peer.next(None), end(StepEnd::Park), "the open wait");
        let (second, _) = take(1);
        let asked = peer.next(None);
        let expected = EffectRequest::new(
            EffectKind::new("send").expect("a valid kind"),
            destination(to),
            b"relay".to_vec(),
        );
        let sends = step(
            vec![second],
            Vec::new(),
            vec![expected.clone()],
            StepEnd::Continue,
        );
        assert_eq!(asked, sends);
        assert_eq!(commit(asked), Ok(()));
        let effect = PeerMove::Ask(RunRequest::RequestEffect(expected.clone()));
        assert_eq!(peer.next(None), effect, "the intent ahead of the park");
        let id = host.request_effect(&lease, expected).expect("the intent");
        assert_eq!(host.dispatch(&lease, id), Ok(OperationState::Confirmed));
        assert_eq!(peer.next(None), end(StepEnd::Park));
        world.move_store(deadline);
        let settled = host.settle_wait(wait.correlation, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
        assert_eq!(peer.next(None), end(StepEnd::Finish));
        assert_eq!(commit(end(StepEnd::Finish)), Ok(()));
        peer.task = TaskId::mint(START, 7).expect("an id");
        assert_eq!(peer.next(None), PeerMove::Exit, "a task of no plan");
        world.push(0, arrival("zz"));
        let taken = host.intake(&source(), 1).expect("an intake");
        let other = host.bind(taken.stored[0]).expect("a bind");
        let other = other.expect("a new task");
        let held = host.claim(other).expect("a claim");
        let unplanned = WaitRow {
            correlation: correlation(7, 0),
            ..wait
        };
        let waits = vec![request_in(world, &unplanned, false)];
        let step = Step::new(vec![taken.stored[0]], waits, Vec::new(), StepEnd::Continue);
        assert_eq!(host.commit_step(&held, step), Ok(()));
        peer.task = other;
        let asked = peer.next(None);
        assert_eq!(
            asked,
            PeerMove::Exit,
            "a stored task of no plan with an open wait"
        );
    }
}
