//! The role steps over waits: registration, completion and settlement.

use std::collections::BTreeSet;

use tod_core::predicates::Snapshot;
use tod_core::records::{
    CancelRule, CorrelationId, EventId, EventStatus, Key, Timestamp, Trigger, WaitState,
};
use tod_core::verbs::{SettleOutcome, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use crate::plan_tasks::{MAX_ROWS, RowPlan};
use crate::plan_waits::{Class, WaitRow, completion};
use crate::ports::Verb;
use crate::report::Failure;
use crate::roles::tasks::{
    Held, Host, KIND_AHEAD, changed_again, class_after, event_at, not_running, version,
};
use crate::roles::{Did, attempt, classify, fenced, step_verb};
use crate::slot::{Attempt, Phase, SlotContext};

pub const KIND_SETTLE: u16 = 0x0510;

pub mod witness {
    pub const ROW_5_EARLY: &str = "row5.early";
    pub const ROW_5_NO_WAIT: &str = "row5.no_wait";
    pub const ROW_5_REGISTER: &str = "row5.register";
    pub const ROW_6: &str = "row6";
    pub const ROW_12_STORE: &str = "row12.store";
    pub const ROW_12_SLOT_CLOCK: &str = "row12.slot_clock";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Completion(EventId),
    Due,
    Early,
}

pub(crate) fn settle(host: &mut Host, ctx: &mut SlotContext) -> Result<Did, Failure> {
    let snapshot = ctx.world().snapshot();
    let now = ctx.world().store_time().as_millis();
    let fault = ctx.phase() == Phase::Fault;
    let mut candidates = Vec::new();
    for (at, planned) in host.plan.tasks.iter().enumerate() {
        for (row, kind) in planned.rows.iter().enumerate() {
            let RowPlan::Wait(wait) = *kind else { continue };
            let stored = snapshot.wait(wait.correlation);
            let pending = event_at(&snapshot, &completion(at, row));
            let pending = pending.filter(|event| event.status == EventStatus::Pending);
            let mut offers = Vec::new();
            if let Some(event) = pending.filter(|_| stored.is_some() || fault) {
                offers.push((0, "complete", Offer::Completion(event.id)));
            }
            let open = stored.filter(|held| held.state == WaitState::Open);
            let deadline = open.map_or(Timestamp::from_millis(0), |held| held.deadline);
            if open.is_some() && now >= deadline.as_millis() {
                offers.push((1, "timeout", Offer::Due));
            } else if open.is_some() && fault && now.checked_add(1) == Some(deadline.as_millis()) {
                offers.push((2, "early", Offer::Early));
            }
            for (form, name, offer) in offers {
                let key = Attempt(name, at, row);
                if !ctx.tried(key) {
                    let ordinal = (at * MAX_ROWS + row) * 3 + form;
                    candidates.push((ordinal, (key, wait.correlation, offer, deadline)));
                }
            }
        }
    }
    let Some((key, id, offer, deadline)) = ctx.pick(KIND_SETTLE, candidates) else {
        return Ok(Did::Idle);
    };
    let clock = ctx.clock();
    attempt(ctx, key, |ctx| {
        let settlement = match offer {
            Offer::Completion(event) => Settlement::Completion(event),
            Offer::Due | Offer::Early => Settlement::Timeout,
        };
        let verb = Verb::SettleWait(id, settlement);
        let answer = ctx.call(verb, None, |kernel| kernel.settle_wait(id, settlement));
        let completing = matches!(offer, Offer::Completion(_));
        match answer {
            Ok(SettleOutcome::NotRegistered) if completing => ctx.count(witness::ROW_5_NO_WAIT),
            Ok(SettleOutcome::AlreadySettled(state)) => {
                let crossed = match state {
                    WaitState::TimedOut => completing,
                    WaitState::Completed => offer == Offer::Due,
                    _ => false,
                };
                if crossed {
                    ctx.count(witness::ROW_6);
                }
            }
            Ok(_) => {}
            Err(KernelError::NotDue) if offer == Offer::Early => {
                if ctx.world().store_time() < deadline {
                    ctx.count(witness::ROW_12_STORE);
                    if clock >= deadline {
                        ctx.count(witness::ROW_12_SLOT_CLOCK);
                    }
                }
                return classify(&KernelError::NotDue, false).map(Some);
            }
            Err(error) => return classify(&error, false).map(Some),
        }
        Ok(None)
    })
}

fn request(ctx: &SlotContext, wait: &WaitRow, again: bool) -> WaitRequest {
    let now = ctx.world().store_time().as_millis();
    let at = now
        .saturating_add(wait.deadline_ms)
        .saturating_add(u64::from(again));
    let deadline = Timestamp::from_millis(at);
    WaitRequest::new(
        wait.correlation,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    )
}

fn early(view: &Snapshot, at: usize, row: usize, id: CorrelationId) -> bool {
    let pending = event_at(view, &completion(at, row));
    pending.is_some_and(|event| event.status == EventStatus::Pending) && view.wait(id).is_none()
}

pub(crate) fn step_row(
    ctx: &mut SlotContext,
    held: &Held,
    row: usize,
    wait: WaitRow,
    event: EventId,
) -> Result<Did, Failure> {
    let at = held.at;
    let stored = held.view.wait(wait.correlation).is_some();
    let arrived = event_at(&held.view, &completion(at, row)).is_some();
    if wait.class == Class::Early && !stored && !arrived {
        return Ok(Did::Idle);
    }
    let step = !ctx.tried(Attempt("step", at, row)) && (stored || !wait.ahead);
    let ahead = !stored && !ctx.tried(Attempt("register", at, row));
    let forms = [(step, (0, Some(event))), (ahead, (1, None))];
    let forms = forms
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, form)| form);
    let Some(step) = ctx.pick(KIND_AHEAD, forms.collect()) else {
        return Ok(Did::Idle);
    };
    register(ctx, held, row, wait, step, None)
}

pub(crate) fn register(
    ctx: &mut SlotContext,
    held: &Held,
    row: usize,
    wait: WaitRow,
    step: Option<EventId>,
    again: Option<&mut BTreeSet<(usize, usize)>>,
) -> Result<Did, Failure> {
    let (at, task) = (held.at, held.lease.task);
    let request = request(ctx, &wait, again.is_some());
    let early = early(&held.view, at, row, wait.correlation);
    let target = Key::Wait(wait.correlation);
    let before = version(ctx, &target);
    let name = if step.is_some() { "step" } else { "register" };
    attempt(ctx, Attempt(name, at, row), |ctx| {
        let answer = match step {
            Some(event) => {
                let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Continue);
                let verb = step_verb(&step);
                fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
            }
            None => {
                let verb = Verb::RegisterWait(wait.correlation);
                let answer = fenced(ctx, verb, |kernel, lease| {
                    kernel.register_wait(lease, request)
                });
                answer.map(|answer| answer.map(|_| ()))
            }
        };
        match answer {
            Some(Ok(())) => {
                if early {
                    ctx.count(witness::ROW_5_EARLY);
                    if step.is_none() {
                        ctx.count(witness::ROW_5_REGISTER);
                    }
                }
                changed_again(ctx, again.is_some(), &target, before);
                if let Some(again) = again {
                    again.insert((at, row));
                }
                Ok(None)
            }
            Some(Err(error)) => class_after(ctx, &error, not_running(task)),
            None => Ok(None),
        }
    })
}

pub(crate) fn park(ctx: &mut SlotContext, held: &Held, rows: &[RowPlan]) -> Result<Did, Failure> {
    let task = held.lease.task;
    let waits: Vec<CorrelationId> = rows
        .iter()
        .filter_map(|kind| match kind {
            RowPlan::Wait(wait) => Some(wait.correlation),
            RowPlan::Effect(_) => None,
        })
        .collect();
    let open = |view: &Snapshot| {
        let open = |id: &CorrelationId| {
            view.wait(*id)
                .is_some_and(|wait| wait.task == task && wait.state == WaitState::Open)
        };
        waits.iter().any(open)
    };
    if !open(&held.view) {
        return Ok(Did::Idle);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
    attempt(ctx, Attempt("park", held.at, 0), |ctx| {
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(Ok(())) => {
                ctx.drop_lease();
                Ok(None)
            }
            Some(Err(error)) => {
                class_after(ctx, &error, |view| not_running(task)(view) || !open(view))
            }
            None => Ok(None),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{Key, TaskId, WaitState};

    use super::*;
    use crate::plan_tasks::{Closing, PlanTask, TaskPlan, delivery};
    use crate::plan_waits::{completion, correlation};
    use crate::roles::claim;
    use crate::roles::fixture::another;
    use crate::world::testing::{A, Rig, arrival, rig, source};

    fn wait_row(class: Class, deadline_ms: u64, ahead: bool) -> WaitRow {
        let correlation = correlation(0, 0);
        WaitRow {
            correlation,
            class,
            deadline_ms,
            ahead,
        }
    }

    fn planned(wait: WaitRow, offset: i64) -> (Rig, SlotContext, Arc<TaskPlan>, TaskId) {
        let rig = rig();
        let mut slot = rig.slot(A, offset);
        let (_, task) = another(&rig, &mut slot, "t0r0", 0);
        let row = Row::new(delivery(0, 0), RowKind::Wait(wait.correlation));
        let plan = Arc::new(TaskPlan {
            slots: 2,
            tasks: vec![PlanTask {
                finding: None,
                rows: vec![RowPlan::Wait(wait)],
                cancelled: false,
            }],
            closing: Closing::Reconcile,
            findings: 0,
            expected: ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]),
            ahead: false,
        });
        (rig, slot, plan, task)
    }

    fn complete(rig: &Rig, slot: &mut SlotContext, task: TaskId) {
        let key = completion(0, 0).key().as_str().to_owned();
        let arrival = arrival(&key)
            .with_correlation_id(correlation(0, 0))
            .with_task(task);
        rig.shared.world.push(0, arrival);
        let taken = slot.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 4));
        assert_eq!(taken.expect("an intake").stored.len(), 1);
    }

    fn held(slot: &SlotContext) -> Held {
        let lease = slot.lease().expect("a lease value").clone();
        Held {
            lease,
            at: 0,
            view: slot.world().snapshot(),
        }
    }

    fn count(slot: &SlotContext, name: &str) -> u64 {
        slot.counters().get(name).copied().unwrap_or(0)
    }

    fn stored_state(slot: &SlotContext) -> Option<WaitState> {
        let held = slot.world().read(&Key::Wait(correlation(0, 0)));
        held.and_then(|record| match record {
            tod_core::ports::record_store::Record::Wait(wait) => Some(wait.state),
            _ => None,
        })
    }

    #[test]
    fn an_early_registration_ahead_finds_its_pending_completion() {
        let (rig, mut slot, plan, task) = planned(wait_row(Class::Early, 20_000, true), 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let event = held(&slot)
            .view
            .events()
            .find(|e| e.delivery_id == delivery(0, 0))
            .map(|e| e.id);
        let event = event.expect("the row's event");
        let view = held(&slot);
        let early = wait_row(Class::Early, 20_000, true);
        assert_eq!(step_row(&mut slot, &view, 0, early, event), Ok(Did::Idle));
        complete(&rig, &mut slot, task);
        let wait = wait_row(Class::Early, 20_000, true);
        let view = held(&slot);
        assert_eq!(step_row(&mut slot, &view, 0, wait, event), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(count(&slot, witness::ROW_5_EARLY), 1);
        assert_eq!(count(&slot, witness::ROW_5_REGISTER), 1);
        let view = held(&slot);
        assert_eq!(
            step_row(&mut slot, &view, 0, wait, event),
            Ok(Did::Acted),
            "the step names the wait"
        );
        assert_eq!(
            count(&slot, witness::ROW_5_EARLY),
            1,
            "the wait was stored before the step"
        );
        rig.engine.release();
    }

    #[test]
    fn a_timeout_before_its_deadline_is_refused_and_a_late_completion_finds_it_settled() {
        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, plan, task) = planned(wait, 10_000);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        assert_eq!(count(&slot, witness::ROW_12_STORE), 1);
        assert_eq!(count(&slot, witness::ROW_12_SLOT_CLOCK), 1);
        assert_eq!(
            settle(&mut host, &mut slot),
            Ok(Did::Idle),
            "held on the unchanged state"
        );
        let now = slot.world().store_time().as_millis();
        slot.world().move_store(Timestamp::from_millis(now + 1));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::TimedOut));
        complete(&rig, &mut slot, task);
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::TimedOut));
        assert_eq!(count(&slot, witness::ROW_6), 1);
        let handled = slot
            .world()
            .snapshot()
            .events()
            .any(|e| e.delivery_id == completion(0, 0) && e.status == EventStatus::Handled);
        assert!(handled, "the late completion ends handled");
        rig.engine.release();
    }

    #[test]
    fn a_completion_with_no_wait_is_offered_in_the_fault_phase_alone() {
        let wait = wait_row(Class::Early, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        complete(&rig, &mut slot, task);
        let mut host = Host::new(Arc::clone(&plan));
        slot.set_phase(Phase::Liveness);
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Idle));
        slot.set_phase(Phase::Fault);
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(count(&slot, witness::ROW_5_NO_WAIT), 1);
        assert_eq!(stored_state(&slot), None);
        let pending = slot
            .world()
            .snapshot()
            .events()
            .any(|e| e.delivery_id == completion(0, 0) && e.status == EventStatus::Pending);
        assert!(pending, "a correct kernel leaves the completion pending");
        rig.engine.release();
    }
}
