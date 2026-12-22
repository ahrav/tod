//! `Stepper` drives a `tod_kernel::Worker` through the slot's ports.

use std::sync::Arc;

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{Event, EventStatus, OperationState, TaskId, TaskState, WorkerId};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Step, StepEnd};
use tod_kernel::{PassKind, RunLimits, Worker};

use crate::plan_tasks::{RowPlan, TaskPlan, delivery, request, source};
use crate::report::Failure;
use crate::roles::tasks::{event_at, open_wait, operation_at, ordinal};
use crate::roles::waits::request_in;
use crate::roles::{Did, Role, RowState, handled, live_progress};
use crate::slot::{SlotContext, Stamp};
use crate::world::World;

pub const PAGE: PageLimit = PageLimit::new(4).expect("the bound admits a page of 4");
const DEADLINE_MS: u64 = 1 << 40;

pub mod witness {
    pub const IDLE: &str = "pass.idle";
    pub const CLAIMED: &str = "pass.claimed";
    pub const STARTED: &str = "pass.started";
    pub const QUIET: &str = "pass.quiet";
    pub const RELAYED: &str = "pass.relayed";
    pub const ENDED: &str = "pass.ended";
    pub const SWEPT: &str = "pass.swept";
}

struct Peer {
    world: Arc<World>,
    plan: Arc<TaskPlan>,
    task: TaskId,
}

fn intent(to: usize) -> EffectRequest {
    request(to, b"relay".to_vec())
}

impl Peer {
    fn ask(&self) -> Option<RunRequest> {
        let view = self.world.snapshot();
        let at = ordinal(&view, &self.plan, self.task)?;
        let rows = &self.plan.tasks[at].rows;
        let event = |row| event_at(&view, &delivery(at, row));
        let is_handled = |row| event(row).is_some_and(|event| handled(event, self.task));
        let next = (0..rows.len()).find(|&row| !is_handled(row));
        let ready =
            |event: &&Event| event.task == Some(self.task) && event.status == EventStatus::Pending;
        if let Some(row) = next
            && let Some(event) = event(row).filter(ready)
        {
            let (waits, effects) = match rows[row] {
                RowPlan::Wait(wait) => (vec![request_in(&self.world, &wait, false)], Vec::new()),
                RowPlan::Effect(to) => (Vec::new(), vec![intent(to)]),
            };
            let step = Step::new(vec![event.id], waits, effects, StepEnd::Continue);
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
        end(StepEnd::Finish).filter(|_| next.is_none() && confirmed)
    }
}

impl ScriptedPeer for Peer {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.ask().map_or(PeerMove::Exit, PeerMove::Ask)
    }
}

struct Hand {
    made_for: WorkerId,
    worker: Worker,
    seeks: bool,
    rested: Option<Stamp>,
    swept: Option<(Stamp, usize)>,
}

pub struct Stepper {
    plan: Arc<TaskPlan>,
    hand: Option<Hand>,
}

fn hired(plan: &Arc<TaskPlan>, ctx: &SlotContext) -> Option<Hand> {
    ctx.scans(&source(), PAGE);
    let runner = InMemoryRunner::dropping_ended_logs();
    let (world, plan) = (ctx.shared_world(), Arc::clone(plan));
    runner.on_submit(Box::new(move |task| {
        let (world, plan) = (Arc::clone(&world), Arc::clone(&plan));
        Box::new(Peer { world, plan, task })
    }));
    let limits = RunLimits::new(u32::MAX, DEADLINE_MS, PAGE);
    let worker = Worker::new(ctx.ports(), Arc::new(runner), vec![source()], limits);
    Some(Hand {
        made_for: ctx.worker(),
        worker: worker.ok()?,
        seeks: true,
        rested: None,
        swept: None,
    })
}

/// `Stepper::step` returns `Did::Idle` before `ctx.pass` when `held_back` returns true.
fn held_back(plan: &TaskPlan, world: &World) -> bool {
    let mut left = false;
    for planned in &plan.expected.tasks {
        let first = planned.rows.first();
        let first = first.and_then(|row| world.unique_event(&row.delivery));
        let task = first.as_ref().and_then(|event| world.task(event.task?));
        let (Some(first), Some(task)) = (first, task) else {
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
        Self { plan, hand: None }
    }
}

impl Role for Stepper {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.is_dead() {
            return Ok(Did::Idle);
        }
        let made_for = self.hand.as_ref().map(|hand| hand.made_for);
        if made_for != Some(ctx.worker()) {
            self.hand = hired(&self.plan, ctx);
        }
        let Some(hand) = &mut self.hand else {
            return Ok(Did::Idle);
        };
        let before = ctx.stamp();
        if hand.rested == Some(before) || held_back(&self.plan, ctx.world()) {
            return Ok(Did::Idle);
        }
        let pass = ctx.pass(&mut hand.worker);
        let after = ctx.stamp();
        let (counter, slack, seeks) = match pass.did {
            PassKind::Idle => (witness::IDLE, true, true),
            PassKind::Quiet => (witness::QUIET, true, hand.seeks),
            PassKind::Claimed => (witness::CLAIMED, false, false),
            PassKind::Started => (witness::STARTED, false, false),
            PassKind::Relayed(_) => (witness::RELAYED, false, false),
            PassKind::Ended(_) => (witness::ENDED, false, true),
        };
        ctx.count(counter);
        hand.seeks = seeks;
        let swept = hand.swept.take().filter(|(at, _)| *at == before);
        if !slack && after != before {
            return Ok(Did::Acted);
        }
        let row = 1 + swept.map_or(0, |(_, row)| row);
        if seeks && row <= ctx.world().sweeps(&source(), PAGE) {
            ctx.count(witness::SWEPT);
            hand.swept = Some((after, row));
            return Ok(Did::Acted);
        }
        hand.rested = Some(after);
        Ok(Did::Idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liveness::{PER_SEEK, PER_WAKE};
    use crate::ports::Grant;
    use crate::roles::fixture::before_calls;
    use crate::roles::tasks::Slot;
    use crate::scenarios::View;
    use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_WORKER};
    use crate::world::testing::{A, Rig, START, rig};
    use tod_core::records::Timestamp;

    struct Stage {
        rig: Rig,
        slot: SlotContext,
        role: Stepper,
    }

    impl Stage {
        fn new() -> Self {
            let plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
            let rig = rig();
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

        fn arrive(&self) {
            let first = self.role.plan.arrivals().remove(0);
            let world = &self.rig.shared.world;
            let view = View {
                world,
                pushed: 0,
                in_flight: &[],
            };
            world.push(first.source, (first.content)(&view));
        }

        fn tick(&self) {
            let next = Timestamp::from_millis(START.as_millis() + 1);
            self.rig.shared.world.move_store(next);
        }

        fn count(&self, name: &str) -> u64 {
            self.slot.counters().get(name).copied().unwrap_or(0)
        }
    }

    #[test]
    fn a_seeking_round_and_a_run_s_start_make_the_port_calls_of_the_liveness_terms() {
        let mut stage = Stage::new();
        assert_eq!(stage.step(), (Did::Idle, PER_SEEK), "a new worker");
        assert_eq!(stage.step(), (Did::Idle, 0), "at rest");
        stage.tick();
        let walked = PER_SEEK - 2;
        assert_eq!(stage.step(), (Did::Idle, walked), "behind a clock move");
        assert_eq!(stage.step(), (Did::Idle, 0), "at rest again");
        assert_eq!(stage.count(witness::IDLE), 2);
        stage.arrive();
        assert_eq!(stage.step().0, Did::Acted);
        assert_eq!(stage.count(witness::CLAIMED), 1);
        assert_eq!(stage.step(), (Did::Acted, PER_WAKE), "a run's start");
        assert_eq!(stage.count(witness::STARTED), 1);
        stage.rig.engine.release();
    }

    #[test]
    fn a_slack_pass_beside_an_untaken_arrival_is_stepped_again_for_two_sweeps() {
        let mut stage = Stage::new();
        stage.arrive();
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
    fn a_worker_s_plan_takes_the_pump_the_bind_and_the_settlement_from_its_slots() {
        use crate::plan_waits::{completion, correlation};
        use crate::world::testing::arrival;
        for (stored, completes) in [(false, false), (true, false), (true, true)] {
            for (worker, did) in [(false, Did::Acted), (true, Did::Idle)] {
                let mut stage = Stage::new();
                let world = Arc::clone(&stage.rig.shared.world);
                if completes {
                    let done = arrival(completion(0, 0).key().as_str());
                    world.push(0, done.with_correlation_id(correlation(0, 0)));
                } else {
                    stage.arrive();
                }
                if stored {
                    let id = WorkerId::mint(START, 99).expect("an id");
                    let host = tod_kernel::Kernel::new(world.host().ports(), id);
                    let taken = host.intake(&source(), 1).expect("an intake");
                    assert_eq!(taken.stored.len(), 1);
                }
                let plan = (*stage.role.plan).clone();
                let plan = Arc::new(TaskPlan { worker, ..plan });
                let slot = &mut Slot::all(&plan)[0];
                let at = format!("stored {stored}, completes {completes}, worker {worker}");
                assert_eq!(slot.step(&mut stage.slot), Ok(did), "{at}");
                let calls = before_calls(&stage.rig, A);
                assert_eq!(calls == 0, worker, "{at}: {calls} port calls");
                stage.rig.engine.release();
            }
        }
    }
}
