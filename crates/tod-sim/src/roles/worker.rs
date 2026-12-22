//! `Stepper` steps one worker of the kernel over its slot's wrapped ports, with a runner whose peer plays the
//! plan's rows.

use std::collections::BTreeMap;
use std::sync::Arc;

use tod_core::ports::record_store::{PageLimit, Record};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::records::{
    CancelRule, CorrelationId, EventId, EventStatus, FencingToken, Key, OperationState, TaskId,
    TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
use tod_kernel::{EndCause, PassKind, RunLimits, Worker};

use crate::plan_tasks::{RowPlan, TaskPlan, delivery, request, source};
use crate::plan_waits::completion;
use crate::report::Failure;
use crate::roles::tasks::{event_at, operation_at, ordinal};
use crate::roles::{Did, Role, held_back};
use crate::slot::{SlotContext, Stamp};
use crate::world::World;

pub mod witness {
    pub const MADE: &str = "pass.worker_made";
    pub const IDLE: &str = "pass.idle";
    pub const CLAIMED: &str = "pass.claimed";
    pub const STARTED: &str = "pass.started";
    pub const QUIET: &str = "pass.quiet";
    pub const RELAYED: &str = "pass.relayed";
    pub const ENDED: &str = "pass.ended";
    pub const RENEWED: &str = "pass.renewed";
    pub const HELD_BACK: &str = "pass.held_back";
    pub const SWEPT: &str = "pass.swept";
}

const TURNS: u32 = u32::MAX;
const DEADLINE_MS: u64 = 1 << 40;
const PAGE: usize = 4;
/// With `SHORT_PAGE`, reading three or more pending events from one source requires multiple passes.
pub const SHORT_PAGE: usize = 2;

struct Peer {
    world: Arc<World>,
    plan: Arc<TaskPlan>,
    task: TaskId,
}

fn ask(handled: Vec<EventId>, then: StepEnd) -> Step {
    Step::new(handled, Vec::new(), Vec::new(), then)
}

impl ScriptedPeer for Peer {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        let view = self.world.snapshot();
        let task = self.task;
        let Some(at) = ordinal(&view, &self.plan, task) else {
            return PeerMove::Exit;
        };
        let step = |step: Step| PeerMove::Ask(RunRequest::CommitStep(step));
        let rows = &self.plan.tasks[at].rows;
        let mut all = true;
        for (row, kind) in rows.iter().enumerate() {
            let event = event_at(&view, &delivery(at, row));
            let bound = event.filter(|event| event.task == Some(task));
            if bound.is_some_and(|event| event.status == EventStatus::Handled) {
                continue;
            }
            let Some(event) = bound.filter(|event| event.status == EventStatus::Pending) else {
                all = false;
                break;
            };
            let mut next = ask(vec![event.id], StepEnd::Continue);
            match *kind {
                RowPlan::Effect(to) => next.effects.push(request(to, b"relay".to_vec())),
                RowPlan::Wait(wait) => {
                    let now = self.world.store_time().as_millis();
                    let deadline = Timestamp::from_millis(now.saturating_add(wait.deadline_ms));
                    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                    let named = WaitRequest::new(wait.correlation, trigger, deadline, rule);
                    next.waits.push(named);
                }
            }
            return step(next);
        }
        let mut confirmed = true;
        for kind in rows {
            let RowPlan::Effect(to) = *kind else { continue };
            match operation_at(&view, task, to).map(|held| held.state) {
                Some(OperationState::Intended | OperationState::Dispatched) => {
                    let effect = request(to, b"relay".to_vec());
                    return PeerMove::Ask(RunRequest::RequestEffect(effect));
                }
                Some(OperationState::Confirmed) => {}
                _ => confirmed = false,
            }
        }
        let open = |wait: &Wait| wait.task == task && wait.state == WaitState::Open;
        if view.waits().any(open) {
            return step(ask(Vec::new(), StepEnd::Park));
        }
        if all && confirmed {
            return step(ask(Vec::new(), StepEnd::Finish));
        }
        PeerMove::Exit
    }
}

pub struct Stepper {
    plan: Arc<TaskPlan>,
    worker: Option<(WorkerId, Worker)>,
    rested: Option<Stamp>,
    seen: BTreeMap<CorrelationId, Timestamp>,
    /// On `PassKind::Claimed`, `Stepper` records the first `(TaskId, FencingToken)` pair newly held by the worker.
    lease: Option<(TaskId, FencingToken)>,
    parked: Vec<(TaskId, FencingToken)>,
    seeking: bool,
    blind: bool,
    /// `swept` pairs the stamp at the end of the last counted slack pass with the consecutive pass count.
    swept: Option<(Stamp, usize)>,
    page: usize,
}

impl Stepper {
    #[must_use]
    pub(crate) const fn new(plan: Arc<TaskPlan>) -> Self {
        Self::paged(plan, PAGE)
    }

    #[must_use]
    pub(crate) const fn paged(plan: Arc<TaskPlan>, page: usize) -> Self {
        Self {
            plan,
            worker: None,
            rested: None,
            seen: BTreeMap::new(),
            lease: None,
            parked: Vec::new(),
            seeking: true,
            blind: false,
            swept: None,
            page,
        }
    }

    fn sweeps(&mut self, ctx: &SlotContext, before: Stamp) -> bool {
        let sweeps = ctx.world().sweeps(&source(), self.page);
        let so_far = self.swept.take().filter(|held| held.0 == before);
        let count = so_far.map_or(0, |held| held.1) + 1;
        if count > sweeps {
            return false;
        }
        self.swept = Some((ctx.stamp(), count));
        true
    }

    fn leases(&self, ctx: &SlotContext) -> Vec<(TaskId, FencingToken)> {
        let world = ctx.world();
        let rows = self.plan.expected.tasks.iter().filter_map(|planned| {
            let first = world.unique_event(&planned.rows.first()?.delivery)?;
            world.task(first.task?)
        });
        let held = rows.filter(|task| task.state == TaskState::Running);
        held.map(|task| (task.id, task.fencing_token)).collect()
    }

    fn make(&self, ctx: &SlotContext) -> Option<Worker> {
        let runner = InMemoryRunner::dropping_ended_logs();
        let (world, plan) = (ctx.shared_world(), Arc::clone(&self.plan));
        runner.on_submit(Box::new(move |task| {
            let (world, plan) = (Arc::clone(&world), Arc::clone(&plan));
            Box::new(Peer { world, plan, task })
        }));
        let runner: Arc<dyn Runner> = Arc::new(runner);
        let page = PageLimit::new(self.page).expect("a page inside the store's limit");
        let limits = RunLimits::new(TURNS, DEADLINE_MS, page);
        ctx.scans(source(), self.page);
        Worker::new(ctx.ports(), runner, vec![source()], limits).ok()
    }

    fn due(&mut self, ctx: &SlotContext) -> Vec<CorrelationId> {
        let (world, now) = (ctx.world(), ctx.world().store_time());
        let mut due = Vec::new();
        for (at, task) in self.plan.tasks.iter().enumerate() {
            for (row, kind) in task.rows.iter().enumerate() {
                let RowPlan::Wait(wait) = kind else { continue };
                let done = completion(at, row);
                if !world.pushed_key(&done) || world.unique_event(&done).is_some() {
                    continue;
                }
                let first = *self.seen.entry(wait.correlation).or_insert(now);
                let open = |held: &Wait| held.state == WaitState::Open && first < held.deadline;
                let stored = world.read(&Key::Wait(wait.correlation));
                if matches!(stored, Some(Record::Wait(held)) if open(&held)) {
                    due.push(wait.correlation);
                }
            }
        }
        due
    }

    fn at_rest(&self, ctx: &SlotContext) -> bool {
        let world = ctx.world();
        let mut any = false;
        for planned in &self.plan.expected.tasks {
            let first = planned.rows.first();
            let first = first.and_then(|row| world.unique_event(&row.delivery));
            let task = first.as_ref().and_then(|event| world.task(event.task?));
            let (Some(first), Some(task)) = (first, task) else {
                return false;
            };
            if matches!(task.state, TaskState::Done | TaskState::Cancelled) {
                continue;
            }
            if !held_back(world, task.id, planned, &first) {
                return false;
            }
            any = true;
        }
        any && !world.needs_pump(&source())
    }
}

impl Role for Stepper {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.is_dead() {
            return Ok(Did::Idle);
        }
        let seat = ctx.worker();
        if self.worker.as_ref().is_none_or(|(of, _)| *of != seat) {
            let Some(made) = self.make(ctx) else {
                return Ok(Did::Idle);
            };
            ctx.count(witness::MADE);
            self.worker = Some((seat, made));
            self.lease = None;
            self.parked.clear();
            (self.seeking, self.blind) = (true, false);
            self.swept = None;
        }
        let before = ctx.stamp();
        if self.rested == Some(before) {
            return Ok(Did::Idle);
        }
        if self.at_rest(ctx) {
            ctx.count(witness::HELD_BACK);
            self.rested = Some(before);
            return Ok(Did::Idle);
        }
        let due = self.due(ctx);
        let ahead = self.leases(ctx);
        let lease = self.lease;
        let kept = if self.seeking && !self.blind {
            self.parked.clone()
        } else {
            Vec::new()
        };
        let Some((_, worker)) = self.worker.as_mut() else {
            return Ok(Did::Idle);
        };
        let pass = ctx.pass(due, lease, kept, worker);
        self.seeking = match pass.did {
            PassKind::Idle | PassKind::Ended(_) => true,
            PassKind::Claimed | PassKind::Started | PassKind::Relayed(_) => false,
            PassKind::Quiet => self.seeking,
        };
        if let (PassKind::Ended(EndCause::Parked), Some(held)) = (&pass.did, lease) {
            self.parked.push(held);
        }
        self.lease = match pass.did {
            PassKind::Idle | PassKind::Ended(_) => None,
            PassKind::Claimed => {
                let granted = self.leases(ctx);
                let mut granted = granted.into_iter().filter(|held| !ahead.contains(held));
                let granted = granted.next().filter(|_| granted.next().is_none());
                self.blind |= granted.is_none();
                granted
            }
            PassKind::Started | PassKind::Quiet | PassKind::Relayed(_) => lease,
        };
        if pass.renewed {
            ctx.count(witness::RENEWED);
        }
        ctx.count(match pass.did {
            PassKind::Idle => witness::IDLE,
            PassKind::Claimed => witness::CLAIMED,
            PassKind::Started => witness::STARTED,
            PassKind::Quiet => witness::QUIET,
            PassKind::Relayed(_) => witness::RELAYED,
            PassKind::Ended(_) => witness::ENDED,
        });
        let slack = matches!(pass.did, PassKind::Idle | PassKind::Quiet);
        let moved = ctx.stamp() != before;
        let sweeping = self.seeking && (slack || !moved) && self.sweeps(ctx, before);
        if sweeping {
            ctx.count(witness::SWEPT);
        }
        self.rested = ((slack || !moved) && !sweeping).then_some(ctx.stamp());
        Ok(if (moved && !slack) || sweeping {
            Did::Acted
        } else {
            Did::Idle
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tod_core::ports::intake::Arrival;
    use tod_core::records::{EventKind, Timestamp};

    use super::{Stepper, witness};
    use crate::liveness::{PER_SEEK, PER_WAKE};
    use crate::plan_tasks::{TaskPlan, delivery};
    use crate::ports::Grant;
    use crate::ports::scripted::Seen;
    use crate::roles::{Did, Role};
    use crate::scenarios::waits::I6_CRASH_SHAPE;
    use crate::slot::SlotContext;
    use crate::world::testing::{A, rig};

    /// The liveness bound counts `PER_SEEK` port calls for a full seeking round and `PER_WAKE` for the pass that
    /// starts a run.
    #[test]
    fn a_seeking_round_and_a_run_s_start_make_the_port_calls_of_the_liveness_terms() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, "sim::worker::terms", 0);
        plan.worker = true;
        let mut stepper = Stepper::new(Arc::new(plan));
        let world = Arc::clone(&rig.shared.world);
        let calls = || {
            let seen = rig.engine.seen();
            seen.iter()
                .filter(|seen| matches!(seen, Seen::Before(..)))
                .count()
        };
        let later = |ms: u64| {
            let at = world.store_time().as_millis() + ms;
            world.move_store(Timestamp::from_millis(at));
        };
        let pass = |stepper: &mut Stepper, slot: &mut SlotContext| {
            let before = calls();
            let did = stepper.step(slot).expect("a pass fails no line");
            (did, calls() - before)
        };
        let seek = usize::try_from(PER_SEEK).expect("a small count");
        let wake = usize::try_from(PER_WAKE).expect("a small count");
        assert_eq!(
            pass(&mut stepper, &mut slot),
            (Did::Idle, seek),
            "the first round reads the open-call walk's scope row and page"
        );
        let rests = pass(&mut stepper, &mut slot);
        assert_eq!(rests, (Did::Idle, 0), "the role rests");
        later(1);
        let second = pass(&mut stepper, &mut slot);
        assert_eq!(second, (Did::Idle, seek - 2), "the walk rests");
        let kind = EventKind::new("request").expect("a valid label");
        let subjects = vec![world.subject(0)];
        let first = Arrival::new(delivery(0, 0).key().clone(), kind, subjects, b"p".to_vec());
        world.push(0, first);
        let (did, _) = pass(&mut stepper, &mut slot);
        assert_eq!(
            did,
            Did::Acted,
            "the pass takes the arrival in and claims its task"
        );
        assert_eq!(slot.counters().get(witness::CLAIMED), Some(&1));
        assert_eq!(pass(&mut stepper, &mut slot), (Did::Acted, wake));
        assert_eq!(slot.counters().get(witness::STARTED), Some(&1));
    }

    #[test]
    fn a_slack_pass_beside_an_untaken_arrival_is_stepped_again_for_two_sweeps() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, "sim::worker::rest", 0);
        plan.worker = true;
        let mut stepper = Stepper::new(Arc::new(plan));
        let world = Arc::clone(&rig.shared.world);
        let calls = || {
            let seen = rig.engine.seen();
            seen.iter()
                .filter(|seen| matches!(seen, Seen::Before(..)))
                .count()
        };
        let kind = EventKind::new("request").expect("a valid label");
        let subjects = vec![world.subject(0)];
        let first = Arrival::new(delivery(0, 0).key().clone(), kind, subjects, b"p".to_vec());
        world.push(0, first);
        for nth in 0..3 {
            rig.engine.grant(A, nth, Grant::FailBefore);
        }
        let mut pass = || {
            let before = calls();
            let did = stepper.step(&mut slot).expect("a pass fails no line");
            (did, calls() - before)
        };
        assert_eq!(pass(), (Did::Acted, 1), "the first sweep's pass");
        assert_eq!(pass(), (Did::Acted, 1), "the second sweep's pass");
        assert_eq!(pass(), (Did::Idle, 1), "two sweeps are spent");
        assert_eq!(pass(), (Did::Idle, 0), "the role rests");
        let at = world.store_time().as_millis() + 1;
        world.move_store(Timestamp::from_millis(at));
        let (did, _) = pass();
        assert_eq!(did, Did::Acted, "the pass takes the arrival in");
        assert_eq!(slot.counters().get(witness::CLAIMED), Some(&1));
        assert_eq!(slot.counters().get(witness::SWEPT), Some(&2));
    }
}
