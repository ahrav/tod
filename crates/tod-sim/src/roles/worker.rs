//! `Stepper` steps one worker of the kernel over its slot's wrapped ports, with a runner whose peer plays the
//! plan's rows.

use std::collections::BTreeMap;
use std::sync::Arc;

use tod_core::ports::record_store::{PageLimit, Record};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::records::{
    CancelRule, CorrelationId, EventId, EventStatus, Key, OperationState, TaskId, TaskState,
    Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
use tod_kernel::{PassKind, RunLimits, Worker};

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
}

const TURNS: u32 = u32::MAX;
const DEADLINE_MS: u64 = 1 << 40;
const PAGE: usize = 4;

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
}

impl Stepper {
    #[must_use]
    pub(crate) const fn new(plan: Arc<TaskPlan>) -> Self {
        Self {
            plan,
            worker: None,
            rested: None,
            seen: BTreeMap::new(),
        }
    }

    fn make(&self, ctx: &SlotContext) -> Option<Worker> {
        let runner = InMemoryRunner::dropping_ended_logs();
        let (world, plan) = (ctx.shared_world(), Arc::clone(&self.plan));
        runner.on_submit(Box::new(move |task| {
            let (world, plan) = (Arc::clone(&world), Arc::clone(&plan));
            Box::new(Peer { world, plan, task })
        }));
        let runner: Arc<dyn Runner> = Arc::new(runner);
        let page = PageLimit::new(PAGE).expect("a page inside the store's limit");
        let limits = RunLimits::new(TURNS, DEADLINE_MS, page);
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
        let Some((_, worker)) = self.worker.as_mut() else {
            return Ok(Did::Idle);
        };
        let pass = ctx.pass(due, worker);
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
        self.rested = (slack || !moved).then_some(ctx.stamp());
        Ok(if moved && !slack {
            Did::Acted
        } else {
            Did::Idle
        })
    }
}
