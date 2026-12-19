//! The role steps over waits: registration, completion and settlement.

use std::collections::BTreeSet;

use tod_core::ports::record_store::Record;
use tod_core::predicates::Snapshot;
use tod_core::records::{
    CancelRule, CorrelationId, EventId, EventStatus, Key, TaskState, Timestamp, Trigger, WaitState,
};
use tod_core::verbs::{SettleOutcome, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use crate::plan_tasks::{MAX_ROWS, RowPlan};
use crate::plan_waits::{Class, WaitRow, completion};
use crate::ports::Verb;
use crate::report::{Failure, FailureId, Word};
use crate::roles::tasks::{Held, Host, class_of, event_at, not_running, step_form};
use crate::roles::{
    Class as Answer, Did, attempt, classify, closed, fenced, found, planned, step_verb,
    unclassified,
};
use crate::slot::{Attempt, Found, Phase, SlotContext};

/// Settle form 0 offers the row's completion, 1 a due timeout, 2 a timeout one millisecond before the
/// deadline, and 3 a due timeout to a completed wait.
pub const KIND_SETTLE: u16 = 0x0510;

pub mod witness {
    pub const ROW_5_EARLY: &str = "row5.early";
    pub const ROW_5_NO_WAIT: &str = "row5.no_wait";
    pub const ROW_5_REGISTER: &str = "row5.register";
    pub const ROW_6_AFTER_TIMEOUT: &str = "row6.after_timeout";
    pub const ROW_6_AFTER_COMPLETION: &str = "row6.after_completion";
    pub const ROW_12_STORE: &str = "row12.store";
    pub const ROW_12_SLOT_CLOCK: &str = "row12.slot_clock";
    pub const PARK_NO_OPEN_WAIT: &str = "park.no_open_wait";
    pub const PARK_BESIDE_REFUSED: &str = "park.beside_refused";
    pub const PARK_BESIDE_TAKEN: &str = "park.beside_taken";
    pub const PARK_WOKEN: &str = "park.woken";
    pub const PARK_ASLEEP: &str = "park.asleep";
    pub const WAIT_AGAIN: &str = "wait.again";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Completion(EventId),
    Due,
    /// A timeout offered one millisecond before the wait's deadline, which the variant holds.
    Early(Timestamp),
    Settled,
}

const FORMS: usize = 4;

impl Offer {
    const fn form(self) -> (usize, &'static str) {
        match self {
            Self::Completion(_) => (0, "complete"),
            Self::Due => (1, "timeout"),
            Self::Early(_) => (2, "early"),
            Self::Settled => (3, "settled"),
        }
    }
}

fn pending(view: &Snapshot, at: usize, row: usize) -> Option<&tod_core::records::Event> {
    let event = event_at(view, &completion(at, row));
    event.filter(|event| event.status == EventStatus::Pending)
}

fn offers(view: &Snapshot, at: usize, row: usize, wait: &WaitRow, fault: bool) -> Vec<Offer> {
    let now = view.at().as_millis();
    let stored = view.wait(wait.correlation);
    let mut offers = Vec::new();
    if let Some(event) = pending(view, at, row).filter(|_| stored.is_some() || fault) {
        offers.push(Offer::Completion(event.id));
    }
    if let Some(held) = stored {
        let (deadline, due) = (held.deadline, now >= held.deadline.as_millis());
        match held.state {
            WaitState::Open if due => offers.push(Offer::Due),
            WaitState::Open if fault && now.checked_add(1) == Some(deadline.as_millis()) => {
                offers.push(Offer::Early(deadline));
            }
            WaitState::Completed if fault && due => offers.push(Offer::Settled),
            _ => {}
        }
    }
    offers
}

fn not_due(offer: Offer, key: Attempt, error: &KernelError) -> Result<(), Failure> {
    if matches!(error, KernelError::NotDue) && !matches!(offer, Offer::Early(_)) {
        return Err(Failure {
            id: FailureId::UnclassifiedError,
            detail: format!("NotDue to {key:?}, a completion or a timeout due at the pick"),
        });
    }
    Ok(())
}

fn has_waits(host: &Host) -> bool {
    let mut rows = host.plan.tasks.iter().flat_map(|task| &task.rows);
    rows.any(|kind| matches!(kind, RowPlan::Wait(_)))
}

pub(crate) fn settle(host: &mut Host, ctx: &mut SlotContext) -> Result<Did, Failure> {
    if !has_waits(host) {
        return Ok(Did::Idle);
    }
    let snapshot = ctx.world().snapshot();
    let fault = ctx.phase() == Phase::Fault;
    let mut candidates = Vec::new();
    for (at, planned) in host.plan.tasks.iter().enumerate() {
        for (row, kind) in planned.rows.iter().enumerate() {
            let RowPlan::Wait(wait) = *kind else { continue };
            for offer in offers(&snapshot, at, row, &wait, fault) {
                let (form, name) = offer.form();
                let key = Attempt(name, at, row);
                if !ctx.tried(key) {
                    let ordinal = (at * MAX_ROWS + row) * FORMS + form;
                    candidates.push((ordinal, (key, wait.correlation, offer)));
                }
            }
        }
    }
    let Some((key, id, offer)) = ctx.pick(KIND_SETTLE, candidates) else {
        return Ok(Did::Idle);
    };
    let clock = ctx.clock();
    attempt(ctx, key, |ctx| {
        let settlement = match offer {
            Offer::Completion(event) => Settlement::Completion(event),
            Offer::Due | Offer::Early(_) | Offer::Settled => Settlement::Timeout,
        };
        let verb = Verb::SettleWait(id, settlement);
        let answer = ctx.call(verb, None, |kernel| kernel.settle_wait(id, settlement));
        closed(ctx, &answer)?;
        answered(ctx, (key, offer), clock, answer)
    })
}

fn answered(
    ctx: &mut SlotContext,
    (key, offer): (Attempt, Offer),
    clock: Timestamp,
    answer: Result<SettleOutcome, KernelError>,
) -> Result<Option<Answer>, Failure> {
    let completing = matches!(offer, Offer::Completion(_));
    let due = matches!(offer, Offer::Due | Offer::Settled);
    let error = match answer {
        Ok(SettleOutcome::NotRegistered) if completing => {
            ctx.count(witness::ROW_5_NO_WAIT);
            return Ok(None);
        }
        Ok(SettleOutcome::AlreadySettled(WaitState::TimedOut)) if completing => {
            ctx.count(witness::ROW_6_AFTER_TIMEOUT);
            return Ok(None);
        }
        Ok(SettleOutcome::AlreadySettled(WaitState::Completed)) if due => {
            ctx.count(witness::ROW_6_AFTER_COMPLETION);
            return Ok(None);
        }
        Ok(_) => return Ok(None),
        Err(error) => error,
    };
    not_due(offer, key, &error)?;
    let Offer::Early(deadline) = offer else {
        return classify(&error, false).map(Some);
    };
    let below = ctx.world().store_time() < deadline;
    if matches!(error, KernelError::NotDue) && below {
        ctx.count(witness::ROW_12_STORE);
        if clock >= deadline {
            ctx.count(witness::ROW_12_SLOT_CLOCK);
        }
    }
    classify(&error, false).map(Some)
}

pub(crate) fn request(ctx: &SlotContext, wait: &WaitRow, again: bool) -> WaitRequest {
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
    let Some(step) = step_form(ctx, (at, row), event, ("register", wait.ahead), stored) else {
        return Ok(Did::Idle);
    };
    register(ctx, held, row, wait, step, None)
}

fn deadline_of(ctx: &SlotContext, id: CorrelationId) -> Option<Timestamp> {
    match ctx.world().read(&Key::Wait(id)) {
        Some(Record::Wait(wait)) => Some(wait.deadline),
        _ => None,
    }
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
    let before = held
        .view
        .wait(wait.correlation)
        .map(|stored| stored.deadline);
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
                match answer {
                    Some(Ok(state)) => {
                        found(ctx, Found::Stored(state))?;
                        Some(Ok(()))
                    }
                    Some(Err(error)) => Some(Err(error)),
                    None => None,
                }
            }
        };
        match answer {
            Some(Ok(())) => {
                if let Some(again) = again {
                    ctx.count(witness::WAIT_AGAIN);
                    if deadline_of(ctx, wait.correlation) != before {
                        ctx.changed(Word::Duplicate);
                    }
                    again.insert((at, row));
                }
                Ok(None)
            }
            Some(Err(error)) => class_of(ctx, &error, true, not_running(task)),
            None => Ok(None),
        }
    })
}

/// In `Phase::Fault`, `park_beside` probes how the kernel handles a park request for an unregistered wait
/// whose completion is already pending.
pub(crate) fn park_beside(
    ctx: &mut SlotContext,
    held: &Held,
    row: usize,
    wait: WaitRow,
    event: EventId,
) -> Result<Option<Did>, Failure> {
    let (at, task) = (held.at, held.lease.task);
    let unregistered =
        |view: &Snapshot| view.wait(wait.correlation).is_none() && pending(view, at, row).is_some();
    let key = Attempt("park_beside", at, row);
    if ctx.phase() != Phase::Fault || !unregistered(&held.view) || ctx.tried(key) {
        return Ok(None);
    }
    let request = request(ctx, &wait, false);
    let did = attempt(ctx, key, |ctx| {
        let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Park);
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(Ok(())) => {
                ctx.count(witness::PARK_BESIDE_TAKEN);
                ctx.drop_lease();
                Ok(None)
            }
            Some(Err(error)) => {
                let stands = unregistered(&ctx.world().snapshot());
                if stands && error == KernelError::IllegalTransition {
                    ctx.count(witness::PARK_BESIDE_REFUSED);
                }
                class_of(ctx, &error, true, |view| stands || not_running(task)(view))
            }
            None => Ok(None),
        }
    })?;
    Ok(Some(did))
}

/// `first_look` returns `Some(ahead_settled(view, rows))` when `view` contains every wait preceding the first
/// `Reply` in `rows`, and `None` otherwise.
pub(crate) fn first_look(view: &Snapshot, rows: &[RowPlan]) -> Option<bool> {
    let stored = ahead(rows).iter().all(|kind| match kind {
        RowPlan::Wait(wait) => view.wait(wait.correlation).is_some(),
        RowPlan::Effect(_) => true,
    });
    stored.then(|| ahead_settled(view, rows))
}

fn ahead(rows: &[RowPlan]) -> &[RowPlan] {
    let reply = |kind: &RowPlan| matches!(kind, RowPlan::Wait(wait) if wait.class == Class::Reply);
    rows.iter()
        .position(reply)
        .map_or(&[][..], |at| &rows[..at])
}

/// `ahead_settled` is true when `rows` holds no `Reply` row, or when `view` holds every wait row before the
/// first `Reply` row as settled.
pub(crate) fn ahead_settled(view: &Snapshot, rows: &[RowPlan]) -> bool {
    ahead(rows).iter().all(|kind| match kind {
        RowPlan::Wait(wait) => view
            .wait(wait.correlation)
            .is_some_and(|wait| wait.state != WaitState::Open),
        RowPlan::Effect(_) => true,
    })
}

pub(crate) fn held_back(
    ctx: &mut SlotContext,
    held: &Held,
    rows: &[RowPlan],
    row: usize,
) -> Option<Result<Did, Failure>> {
    let reply = row.checked_sub(1)?;
    if !matches!(rows[reply], RowPlan::Wait(wait) if wait.class == Class::Reply) {
        return None;
    }
    let did = park(ctx, held, rows);
    if did.is_ok() && ctx.lease().is_none() {
        let stored = ctx.world().task(held.lease.task);
        let token = held.lease.token;
        match stored.map(|task| (task.state, task.fencing_token)) {
            Some((TaskState::Pending, at)) if at == token => ctx.count(witness::PARK_WOKEN),
            Some((TaskState::Waiting, _)) if ahead_settled(&ctx.world().snapshot(), rows) => {
                ctx.count(witness::PARK_ASLEEP);
            }
            _ => {}
        }
    }
    Some(did)
}

pub(crate) fn park(ctx: &mut SlotContext, held: &Held, rows: &[RowPlan]) -> Result<Did, Failure> {
    let task = held.lease.task;
    let open = |view: &Snapshot| {
        rows.iter().any(|kind| match kind {
            RowPlan::Wait(wait) => view
                .wait(wait.correlation)
                .is_some_and(|wait| wait.task == task && wait.state == WaitState::Open),
            RowPlan::Effect(_) => false,
        })
    };
    let waiting = open(&held.view);
    if !waiting && ctx.phase() != Phase::Fault {
        return Ok(Did::Idle);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
    attempt(ctx, Attempt("park", held.at, 0), |ctx| {
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(answer) if !waiting => refused(ctx, held, answer),
            Some(Ok(())) => {
                ctx.drop_lease();
                Ok(None)
            }
            Some(Err(error)) => class_of(ctx, &error, true, |view| {
                not_running(task)(view) || !open(view)
            }),
            None => Ok(None),
        }
    })
}

/// In `Phase::Fault`, a park attempt with zero `Open` waits tests the kernel's rejection of that transition.
/// An applied park stores the task `Waiting`, or `Pending` where the task's `woken` bit was set. A stored
/// `Pending` is the park's own where `held.view` read the task `Running` and the stored token is the lease's.
fn refused(
    ctx: &mut SlotContext,
    held: &Held,
    answer: Result<(), KernelError>,
) -> Result<Option<Answer>, Failure> {
    let task = held.lease.task;
    let stored = ctx.world().task(task);
    let state = stored.as_ref().map(|stored| stored.state);
    let ran = matches!(held.view.task(task), Some(read) if read.state == TaskState::Running);
    let woken = ran
        && matches!(&stored, Some(stored) if stored.state == TaskState::Pending
            && stored.fencing_token == held.lease.token);
    let parked = state == Some(TaskState::Waiting) || woken;
    let Some(error) = answer.err().filter(|_| !parked) else {
        return Err(Failure {
            id: FailureId::UnclassifiedError,
            detail: format!("a park of {task:?} admitted with no wait of the task Open"),
        });
    };
    let illegal = matches!(error, KernelError::IllegalTransition);
    if illegal && state == Some(TaskState::Running) {
        ctx.count(witness::PARK_NO_OPEN_WAIT);
    }
    if planned(ctx, &error, true) == Some(false) {
        return Err(unclassified(&error));
    }
    classify(&error, illegal).map(Some)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{Key, TaskId, TaskState, WaitState, WorkerId};
    use tod_kernel::Kernel;

    use super::*;
    use crate::plan_tasks::{Closing, PlanTask, TaskPlan, delivery};
    use crate::plan_waits::{completion, correlation};
    use crate::ports::scripted::{Scripted, Seen};
    use crate::ports::{Grant, Method, hold};
    use crate::roles::fixture::{another, before_calls, past};
    use crate::roles::tasks::{Run, Sending, version};
    use crate::roles::{Role, claim};
    use crate::world::World;
    use crate::world::testing::{A, Rig, START, arrival, rig, source};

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
        planned_with(wait, offset, &[])
    }

    fn planned_with(
        wait: WaitRow,
        offset: i64,
        words: &[Word],
    ) -> (Rig, SlotContext, Arc<TaskPlan>, TaskId) {
        let mut rig = rig();
        rig.shared.words = words.iter().copied().collect();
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
            bulk: false,
            bulk_named: false,
            park_early: false,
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

    fn settles(rig: &Rig) -> Vec<u64> {
        let picks = rig.decisions().into_iter();
        let picks = picks.filter(|pick| pick.1 == KIND_SETTLE);
        picks.map(|pick| pick.2).collect()
    }

    /// Among slot `A`'s next 16 port calls, `act` runs before the first call matching `method`, if any.
    fn ahead_of(rig: &Rig, method: Method, act: impl FnOnce() + Send + 'static) {
        at_first(rig, method, move |_, _| act());
    }

    /// Before the first call matching `method` among slot `A`'s next 16 port calls, `at_first` passes the engine
    /// and the call's ordinal to `act`.
    fn at_first(rig: &Rig, method: Method, act: impl FnOnce(&Scripted, u32) + Send + 'static) {
        type Act = Box<dyn FnOnce(&Scripted, u32) + Send>;
        let act: Act = Box::new(act);
        let act = Arc::new(Mutex::new(Some(act)));
        let first = before_calls(rig, A);
        for nth in first..first + 16 {
            let (engine, act) = (Arc::downgrade(&rig.engine), Arc::clone(&act));
            rig.engine.nest(A, nth, move || {
                let engine = engine.upgrade().expect("the rig is running");
                let seen = engine.seen();
                let due =
                    matches!(seen.last(), Some(Seen::Before(_, call)) if call.method == method);
                let act = due.then(|| hold(&act, "the act").take()).flatten();
                if let Some(act) = act {
                    act(&engine, nth);
                }
            });
        }
    }

    fn outsider(world: &World) -> Kernel {
        let worker = WorkerId::mint(START, 99).expect("an id");
        Kernel::new(world.host().ports(), worker)
    }

    fn row_status(slot: &SlotContext) -> Option<EventStatus> {
        let view = slot.world().snapshot();
        let event = view.events().find(|e| e.delivery_id == delivery(0, 0));
        event.map(|e| e.status)
    }

    fn row_event(slot: &SlotContext) -> EventId {
        let view = slot.world().snapshot();
        let event = view.events().find(|e| e.delivery_id == delivery(0, 0));
        event.expect("the row's event").id
    }

    fn stored_state(slot: &SlotContext) -> Option<WaitState> {
        let held = slot.world().read(&Key::Wait(correlation(0, 0)));
        held.and_then(|record| match record {
            tod_core::ports::record_store::Record::Wait(wait) => Some(wait.state),
            _ => None,
        })
    }

    fn completion_of(slot: &SlotContext) -> Option<(EventStatus, Option<TaskId>)> {
        let view = slot.world().snapshot();
        let event = view.events().find(|e| e.delivery_id == completion(0, 0));
        event.map(|e| (e.status, e.task))
    }

    #[test]
    fn an_early_registration_ahead_finds_its_pending_completion() {
        let wait = wait_row(Class::Early, 20_000, true);
        let (rig, mut slot, plan, task) = planned_with(wait, 0, &[Word::Reorder]);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let event = row_event(&slot);
        let view = held(&slot);
        assert_eq!(step_row(&mut slot, &view, 0, wait, event), Ok(Did::Idle));
        complete(&rig, &mut slot, task);
        let _ = slot.take_changed();
        let view = held(&slot);
        assert_eq!(step_row(&mut slot, &view, 0, wait, event), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(
            completion_of(&slot),
            Some((EventStatus::Handled, Some(task))),
            "the registration takes the completion"
        );
        assert_eq!(count(&slot, witness::ROW_5_EARLY), 0);
        assert_eq!(count(&slot, witness::ROW_5_REGISTER), 0);
        assert!(slot.take_changed().is_empty());
        let view = held(&slot);
        assert_eq!(
            step_row(&mut slot, &view, 0, wait, event),
            Ok(Did::Acted),
            "the step names the wait"
        );
        assert_eq!(
            count(&slot, witness::ROW_5_EARLY),
            0,
            "the wait was stored before the step"
        );
        assert_eq!(row_status(&slot), Some(EventStatus::Handled));
        rig.engine.release();
    }

    #[test]
    fn a_step_that_registers_an_early_wait_completes_it() {
        let wait = wait_row(Class::Early, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        complete(&rig, &mut slot, task);
        let _ = slot.take_changed();
        let (view, event) = (held(&slot), row_event(&slot));
        assert_eq!(stored_state(&slot), None);
        assert_eq!(
            register(&mut slot, &view, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(count(&slot, witness::ROW_5_EARLY), 0);
        assert_eq!(count(&slot, witness::ROW_5_REGISTER), 0);
        assert!(
            slot.take_changed().is_empty(),
            "a run without reorder reports no reorder"
        );
        rig.engine.release();
    }

    #[test]
    fn a_timeout_before_its_deadline_is_refused_and_a_late_completion_finds_it_settled() {
        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, plan, task) = planned_with(wait, 10_000, &[Word::Reorder]);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        let mut host = Host::new(Arc::clone(&plan));
        slot.set_phase(Phase::Liveness);
        assert_eq!(
            settle(&mut host, &mut slot),
            Ok(Did::Idle),
            "the liveness phase"
        );
        slot.set_phase(Phase::Fault);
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
        let _ = slot.take_changed();
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::TimedOut));
        assert_eq!(count(&slot, witness::ROW_6_AFTER_TIMEOUT), 1);
        assert!(slot.take_changed().is_empty());
        assert_eq!(
            settles(&rig),
            [(1 << 32) | 2, (1 << 32) | 1, 1 << 32],
            "the early timeout, the due timeout, the completion"
        );
        let handled = slot
            .world()
            .snapshot()
            .events()
            .any(|e| e.delivery_id == completion(0, 0) && e.status == EventStatus::Handled);
        assert!(handled, "the late completion ends handled");
        rig.engine.release();
    }

    #[test]
    fn a_timeout_refused_to_a_slot_whose_clock_is_short_counts_the_store_witness_alone() {
        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, plan, _) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        assert_eq!(count(&slot, witness::ROW_12_STORE), 1);
        assert_eq!(count(&slot, witness::ROW_12_SLOT_CLOCK), 0);
        rig.engine.release();
    }

    #[test]
    fn an_early_timeout_that_meets_a_completed_wait_counts_no_row_6() {
        use tod_core::records::WorkerId;
        use tod_kernel::Kernel;

        use crate::roles::fixture::before_calls;
        use crate::world::testing::START;

        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        let key = completion(0, 0).key().as_str().to_owned();
        let late = arrival(&key)
            .with_correlation_id(correlation(0, 0))
            .with_task(task);
        rig.shared.world.push(0, late);
        let world = Arc::clone(&rig.shared.world);
        rig.engine.nest(A, before_calls(&rig, A), move || {
            let worker = WorkerId::mint(START, 99).expect("an id");
            let kernel = Kernel::new(world.host().ports(), worker);
            assert!(kernel.intake(&source(0), 4).is_ok());
            let view = world.snapshot();
            let event = view.events().find(|e| e.delivery_id == completion(0, 0));
            let event = event.expect("the completion").id;
            let settled = kernel.settle_wait(correlation(0, 0), Settlement::Completion(event));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        });
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty(), "the nested completion ran");
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(count(&slot, witness::ROW_6_AFTER_COMPLETION), 0);
        assert_eq!(count(&slot, witness::ROW_12_STORE), 0);
        rig.engine.release();
    }

    #[test]
    fn not_due_fails_each_offer_but_the_early_timeout() {
        let event = EventId::mint(Timestamp::from_millis(1), 1).expect("an id");
        let deadline = Timestamp::from_millis(5);
        for offer in [Offer::Completion(event), Offer::Due, Offer::Settled] {
            let key = Attempt(offer.form().1, 0, 0);
            let failed = not_due(offer, key, &KernelError::NotDue).expect_err("NotDue");
            assert_eq!(failed.id, FailureId::UnclassifiedError, "{offer:?}");
            assert!(failed.detail.contains(offer.form().1), "{}", failed.detail);
            assert_eq!(not_due(offer, key, &KernelError::Unavailable), Ok(()));
        }
        let early = Offer::Early(deadline);
        let key = Attempt("early", 0, 0);
        assert_eq!(not_due(early, key, &KernelError::NotDue), Ok(()));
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

    #[test]
    fn a_task_parks_behind_its_open_wait_and_its_settlement_makes_it_claimable() {
        let wait = wait_row(Class::Late, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (view, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &view, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        assert_eq!(row_status(&slot), Some(EventStatus::Handled));
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        let view = held(&slot);
        let expiry = view.lease.expires_at;
        assert_eq!(park(&mut slot, &view, &plan.tasks[0].rows), Ok(Did::Acted));
        assert!(slot.lease().is_none(), "the park drops the lease value");
        let state = |slot: &SlotContext| slot.world().task(task).map(|held| held.state);
        assert_eq!(state(&slot), Some(TaskState::Waiting));
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Idle));
        complete(&rig, &mut slot, task);
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(state(&slot), Some(TaskState::Pending));
        assert_eq!(
            slot.counters(),
            crate::report::Counts::new(),
            "a completion that settles its wait is no witness"
        );
        slot.world().move_store(past(expiry));
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        assert_eq!(slot.lease().map(|lease| lease.task), Some(task));
        rig.engine.release();
    }

    #[test]
    fn a_repeated_registration_keeps_the_stored_wait_and_marks_its_row() {
        let wait = wait_row(Class::Late, 20_000, true);
        let (rig, mut slot, plan, _) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        let key = Key::Wait(wait.correlation);
        let (before, stored) = (version(&slot, &key), slot.world().read(&key));
        let _ = slot.take_changed();
        let mut again = BTreeSet::new();
        let first = request(&slot, &wait, false).deadline.as_millis();
        assert_eq!(request(&slot, &wait, true).deadline.as_millis(), first + 1);
        let view = held(&slot);
        assert_eq!(
            count(&slot, witness::WAIT_AGAIN),
            0,
            "the first registration"
        );
        let repeated = register(&mut slot, &view, 0, wait, None, Some(&mut again));
        assert_eq!(repeated, Ok(Did::Acted));
        assert_eq!(again, [(0, 0)].into());
        assert_eq!(count(&slot, witness::WAIT_AGAIN), 1);
        assert_eq!(
            (version(&slot, &key), slot.world().read(&key)),
            (before, stored)
        );
        assert!(
            slot.take_changed().is_empty(),
            "a correct kernel changes nothing"
        );
        rig.engine.release();
    }

    #[test]
    fn a_repeated_registration_sends_a_deadline_one_millisecond_past_the_first_requests() {
        let wait = wait_row(Class::Late, 20_000, true);
        let (rig, mut slot, plan, _) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(stored_state(&slot), None);
        let _ = slot.take_changed();
        let now = slot.world().store_time().as_millis();
        let mut again = BTreeSet::new();
        let repeated = register(&mut slot, &view, 0, wait, None, Some(&mut again));
        assert_eq!(repeated, Ok(Did::Acted));
        assert_eq!(slot.world().store_time().as_millis(), now);
        assert_eq!(
            deadline_of(&slot, wait.correlation).map(Timestamp::as_millis),
            Some(now + wait.deadline_ms + 1),
            "the stored deadline is the one the repeated call sent"
        );
        assert_eq!(again, [(0, 0)].into());
        assert_eq!(
            slot.take_changed(),
            [Word::Duplicate].into(),
            "a stored deadline other than the held view's reports duplicate"
        );
        rig.engine.release();
    }

    #[test]
    fn a_due_timeout_offered_to_a_completed_wait_counts_row_6_in_the_fault_phase() {
        let wait = wait_row(Class::Late, 0, true);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        complete(&rig, &mut slot, task);
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        let mut host = Host::new(Arc::clone(&plan));
        slot.set_phase(Phase::Liveness);
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Idle));
        slot.set_phase(Phase::Fault);
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        assert_eq!(count(&slot, witness::ROW_6_AFTER_COMPLETION), 1);
        assert_eq!(settles(&rig), [(1 << 32) | 3], "the settled form");
        rig.engine.release();
    }

    #[test]
    fn a_park_whose_wait_settles_first_is_refused_and_the_task_stays_running() {
        for method in [Method::Get, Method::Commit] {
            let wait = wait_row(Class::Never, 0, false);
            let (rig, mut slot, plan, task) = planned(wait, 0);
            assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
            let (view, event) = (held(&slot), row_event(&slot));
            assert_eq!(
                register(&mut slot, &view, 0, wait, Some(event), None),
                Ok(Did::Acted)
            );
            assert_eq!(stored_state(&slot), Some(WaitState::Open));
            let view = held(&slot);
            let world = Arc::clone(&rig.shared.world);
            ahead_of(&rig, method, move || {
                let settled = outsider(&world).settle_wait(correlation(0, 0), Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            });
            assert_eq!(
                park(&mut slot, &view, &plan.tasks[0].rows),
                Ok(Did::Acted),
                "{method:?}"
            );
            assert_eq!(
                stored_state(&slot),
                Some(WaitState::TimedOut),
                "{method:?}: the nested timeout ran"
            );
            let state = slot.world().task(task).map(|held| held.state);
            assert_eq!(state, Some(TaskState::Running), "{method:?}");
            assert!(slot.lease().is_some(), "{method:?}: the lease value stays");
            rig.engine.release();
        }
    }

    /// The first timeout sets `woken` on the running task. The second timeout settles the wait that the park
    /// read as its witness before the park commits.
    #[test]
    fn a_park_whose_witness_a_second_settlement_overtakes_is_refused_and_the_task_stays_running() {
        let first = wait_row(Class::Never, 0, false);
        let second = WaitRow {
            correlation: correlation(0, 1),
            ..first
        };
        let (rig, mut slot, plan, task) = planned(first, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (view, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &view, 0, first, Some(event), None),
            Ok(Did::Acted)
        );
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 1, second, None, None),
            Ok(Did::Acted)
        );
        let wait_state = |slot: &SlotContext, id| match slot.world().read(&Key::Wait(id)) {
            Some(Record::Wait(wait)) => Some(wait.state),
            _ => None,
        };
        let open = Some(WaitState::Open);
        assert_eq!(wait_state(&slot, first.correlation), open);
        assert_eq!(wait_state(&slot, second.correlation), open);
        let timeout = |world: &World, id| outsider(world).settle_wait(id, Settlement::Timeout);
        let settled = timeout(&rig.shared.world, first.correlation);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
        let stored = |slot: &SlotContext| {
            let held = slot.world().task(task).expect("the task");
            (held.state, held.woken, version(slot, &Key::Task(task)))
        };
        let read = stored(&slot);
        assert_eq!(
            (read.0, read.1),
            (TaskState::Running, true),
            "the first settlement sets the bit of the running task"
        );
        let view = held(&slot);
        let world = Arc::clone(&rig.shared.world);
        ahead_of(&rig, Method::Commit, move || {
            let settled = timeout(&world, correlation(0, 1));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        });
        let rows = [RowPlan::Wait(first), RowPlan::Wait(second)];
        assert_eq!(park(&mut slot, &view, &rows), Ok(Did::Acted));
        assert_eq!(
            wait_state(&slot, second.correlation),
            Some(WaitState::TimedOut),
            "the nested timeout ran"
        );
        assert_eq!(
            stored(&slot),
            read,
            "the task's row stands as the park read it: Running, woken, at one version"
        );
        assert!(slot.lease().is_some(), "the lease value stays");
        rig.engine.release();
    }

    #[test]
    fn the_run_step_parks_once_its_rows_are_handled_behind_an_open_wait() {
        let wait = wait_row(Class::Late, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (view, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &view, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        let mut run = Run::new(Arc::clone(&plan), Sending::default());
        assert_eq!(run.step(&mut slot), Ok(Did::Acted));
        let state = slot.world().task(task).map(|held| held.state);
        assert_eq!(state, Some(TaskState::Waiting));
        assert!(slot.lease().is_none(), "the park drops the lease value");
        assert_eq!(run.step(&mut slot), Ok(Did::Idle));
        rig.engine.release();
    }

    #[test]
    fn a_park_with_no_open_wait_is_offered_in_the_fault_phase_alone_and_refused() {
        let wait = wait_row(Class::Never, 0, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (view, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &view, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::TimedOut));
        let rows = &plan.tasks[0].rows;
        let view = held(&slot);
        slot.set_phase(Phase::Liveness);
        let calls = before_calls(&rig, A);
        assert_eq!(park(&mut slot, &view, rows), Ok(Did::Idle));
        assert_eq!(
            before_calls(&rig, A),
            calls,
            "the liveness phase calls nothing"
        );
        slot.set_phase(Phase::Fault);
        assert_eq!(park(&mut slot, &view, rows), Ok(Did::Acted));
        let state = slot.world().task(task).map(|held| held.state);
        assert_eq!(state, Some(TaskState::Running));
        assert!(slot.lease().is_some(), "the lease value stays");
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 1);
        assert_eq!(
            park(&mut slot, &view, rows),
            Ok(Did::Idle),
            "the refusal changed nothing, so the attempt rests"
        );
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 1);
        rig.engine.release();
    }

    #[test]
    fn a_park_admitted_where_the_slot_read_no_open_wait_fails_the_step() {
        let wait = wait_row(Class::Late, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (before, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &before, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        let failure = park(&mut slot, &before, &plan.tasks[0].rows).expect_err("an admitted park");
        assert_eq!(failure.id, FailureId::UnclassifiedError);
        assert_eq!(
            failure.detail,
            format!("a park of {task:?} admitted with no wait of the task Open")
        );
        let state = slot.world().task(task).map(|held| held.state);
        assert_eq!(
            state,
            Some(TaskState::Waiting),
            "the kernel parked the task"
        );
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 0);
        rig.engine.release();
    }

    #[test]
    fn a_park_refused_behind_a_task_that_another_kernel_cancelled_counts_no_witness() {
        let wait = wait_row(Class::Never, 0, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let illegal = || Err(KernelError::IllegalTransition);
        let state = |slot: &SlotContext| slot.world().task(task).map(|held| held.state);
        assert_eq!(state(&slot), Some(TaskState::Running));
        let view = held(&slot);
        assert_eq!(
            refused(&mut slot, &view, illegal()),
            Ok(Some(Answer::Moved))
        );
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 1);
        assert_eq!(outsider(&rig.shared.world).cancel_task(task), Ok(()));
        assert_eq!(state(&slot), Some(TaskState::Cancelled));
        assert_eq!(
            refused(&mut slot, &view, illegal()),
            Ok(Some(Answer::Moved)),
            "a refusal behind a task that left Running is an ordinary answer"
        );
        assert_eq!(
            count(&slot, witness::PARK_NO_OPEN_WAIT),
            1,
            "the witness counts a refusal behind a Running task alone"
        );
        rig.engine.release();
    }

    #[test]
    fn a_park_applied_with_its_reply_lost_fails_the_step_where_the_slot_read_no_open_wait() {
        let wait = wait_row(Class::Late, 20_000, false);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (before, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &before, 0, wait, Some(event), None),
            Ok(Did::Acted)
        );
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        let lost = Arc::new(Mutex::new(None));
        let at = Arc::clone(&lost);
        at_first(&rig, Method::Commit, move |engine, nth| {
            engine.grant(A, nth, Grant::ApplyAndFail);
            *hold(&at, "the commit") = Some(nth);
        });
        let failure = park(&mut slot, &before, &plan.tasks[0].rows)
            .expect_err("a park applied with its reply lost");
        assert_eq!(failure.id, FailureId::UnclassifiedError);
        assert_eq!(
            failure.detail,
            format!("a park of {task:?} admitted with no wait of the task Open")
        );
        let nth = hold(&lost, "the commit").expect("the park reached a commit");
        assert!(
            !rig.engine.unused().contains(&(A, nth)),
            "the grant was taken at the park's commit"
        );
        let mut answers = rig.engine.seen().into_iter().filter_map(|seen| match seen {
            Seen::After(_, call, outcome) if call.method == Method::Commit => Some(outcome),
            _ => None,
        });
        assert_eq!(
            answers.next_back(),
            Some(crate::ports::Outcome::Done),
            "the park's commit applied"
        );
        let state = slot.world().task(task).map(|held| held.state);
        assert_eq!(state, Some(TaskState::Waiting));
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 0);
        rig.engine.release();
    }

    /// The first wait's timeout sets `woken` on the running task, so the park that applies behind the second
    /// wait stores the task `Pending` with the bit clear.
    #[test]
    fn a_woken_park_applied_with_its_reply_lost_fails_the_step_where_the_slot_read_no_open_wait() {
        let first = wait_row(Class::Never, 0, false);
        let second = WaitRow {
            correlation: correlation(0, 1),
            ..first
        };
        let (rig, mut slot, plan, task) = planned(first, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let (before, event) = (held(&slot), row_event(&slot));
        assert_eq!(
            register(&mut slot, &before, 0, first, Some(event), None),
            Ok(Did::Acted)
        );
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 1, second, None, None),
            Ok(Did::Acted)
        );
        let settled =
            outsider(&rig.shared.world).settle_wait(first.correlation, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
        let stored = |slot: &SlotContext| {
            let held = slot.world().task(task).expect("the task");
            (held.state, held.woken, held.fencing_token)
        };
        let token = before.lease.token;
        assert_eq!(
            stored(&slot),
            (TaskState::Running, true, token),
            "the settlement sets the bit of the running task"
        );
        let lost = Arc::new(Mutex::new(None));
        let at = Arc::clone(&lost);
        at_first(&rig, Method::Commit, move |engine, nth| {
            engine.grant(A, nth, Grant::ApplyAndFail);
            *hold(&at, "the commit") = Some(nth);
        });
        let rows = [RowPlan::Wait(first), RowPlan::Wait(second)];
        let failure = park(&mut slot, &before, &rows)
            .expect_err("a park of a woken task applied with its reply lost");
        assert_eq!(failure.id, FailureId::UnclassifiedError);
        assert_eq!(
            failure.detail,
            format!("a park of {task:?} admitted with no wait of the task Open")
        );
        let nth = hold(&lost, "the commit").expect("the park reached a commit");
        assert!(
            !rig.engine.unused().contains(&(A, nth)),
            "the grant was taken at the park's commit"
        );
        let mut answers = rig.engine.seen().into_iter().filter_map(|seen| match seen {
            Seen::After(_, call, outcome) if call.method == Method::Commit => Some(outcome),
            _ => None,
        });
        assert_eq!(
            answers.next_back(),
            Some(crate::ports::Outcome::Done),
            "the park's commit applied"
        );
        assert_eq!(
            stored(&slot),
            (TaskState::Pending, false, token),
            "the applied park stores the woken task Pending under the lease's token"
        );
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 0);

        // When the view reads `Pending` under the holder's token, the slot retains its lease after the kernel
        // refuses the park.
        let parked = held(&slot);
        assert_eq!(park(&mut slot, &parked, &rows[..1]), Ok(Did::Acted));
        assert_eq!(stored(&slot), (TaskState::Pending, false, token));
        assert!(slot.lease().is_some(), "the lease value stays");

        rig.shared.world.move_store(past(before.lease.expires_at));
        let other = outsider(&rig.shared.world);
        let lease = other.claim(task).expect("a takeover");
        let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
        assert_eq!(other.commit_step(&lease, step), Ok(()));
        let settled = other.settle_wait(second.correlation, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
        assert_ne!(lease.token, token);
        let woke = (TaskState::Pending, false, lease.token);
        assert_eq!(
            stored(&slot),
            woke,
            "Pending under the second holder's token"
        );
        assert_eq!(
            park(&mut slot, &before, &rows),
            Ok(Did::Acted),
            "the first holder's park behind the view that read Running is fenced"
        );
        assert!(
            slot.lease().is_none(),
            "the fenced park drops the lease value"
        );
        assert_eq!(stored(&slot), woke);
        assert_eq!(count(&slot, witness::PARK_NO_OPEN_WAIT), 0);
        rig.engine.release();
    }

    #[test]
    fn a_repeated_registration_beside_its_pending_completion_leaves_the_wait_open() {
        let wait = wait_row(Class::Late, 20_000, true);
        let (rig, mut slot, plan, task) = planned(wait, 0);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        complete(&rig, &mut slot, task);
        let mut again = BTreeSet::new();
        let view = held(&slot);
        let repeated = register(&mut slot, &view, 0, wait, None, Some(&mut again));
        assert_eq!(repeated, Ok(Did::Acted));
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        assert_eq!(count(&slot, witness::ROW_5_EARLY), 0);
        assert_eq!(count(&slot, witness::ROW_5_REGISTER), 0);
        rig.engine.release();
    }

    #[test]
    fn an_answer_of_not_due_fails_each_offer_but_the_early_timeout() {
        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, _, _) = planned(wait, 0);
        let event = EventId::mint(Timestamp::from_millis(1), 1).expect("an id");
        let clock = slot.clock();
        for offer in [Offer::Completion(event), Offer::Due, Offer::Settled] {
            let key = Attempt(offer.form().1, 0, 0);
            let failed = answered(&mut slot, (key, offer), clock, Err(KernelError::NotDue));
            assert_eq!(
                failed.map_err(|failure| failure.id),
                Err(FailureId::UnclassifiedError),
                "{offer:?}"
            );
        }
        let deadline = Timestamp::from_millis(slot.world().store_time().as_millis() + 1);
        let place = (Attempt("early", 0, 0), Offer::Early(deadline));
        let early = answered(&mut slot, place, clock, Err(KernelError::NotDue));
        assert_eq!(early, Ok(Some(Answer::NotDue)));
        assert_eq!(count(&slot, witness::ROW_12_STORE), 1);
        assert_eq!(count(&slot, witness::ROW_12_SLOT_CLOCK), 0);
        let reached = (
            Attempt("early", 0, 0),
            Offer::Early(slot.world().store_time()),
        );
        let late = answered(&mut slot, reached, clock, Err(KernelError::NotDue));
        assert_eq!(late, Ok(Some(Answer::NotDue)));
        assert_eq!(
            count(&slot, witness::ROW_12_STORE),
            1,
            "the store's time stands at the deadline"
        );
        rig.engine.release();
    }

    #[test]
    fn an_early_timeout_answered_unavailable_counts_no_row_12() {
        let wait = wait_row(Class::Late, 1, true);
        let (rig, mut slot, plan, _) = planned(wait, 10_000);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        rig.engine
            .grant(A, before_calls(&rig, A), Grant::FailBefore);
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty(), "the grant was taken");
        assert_eq!(settles(&rig), [(1 << 32) | 2], "the early timeout");
        assert_eq!(stored_state(&slot), Some(WaitState::Open));
        assert_eq!(count(&slot, witness::ROW_12_STORE), 0);
        assert_eq!(count(&slot, witness::ROW_12_SLOT_CLOCK), 0);
        rig.engine.release();
    }

    #[test]
    fn a_completion_that_meets_its_wait_completed_by_another_settler_counts_no_row_6() {
        let wait = wait_row(Class::Late, 20_000, true);
        let (rig, mut slot, plan, task) = planned_with(wait, 0, &[Word::Reorder]);
        assert_eq!(claim(&mut slot, &plan.expected), Ok(Did::Acted));
        let view = held(&slot);
        assert_eq!(
            register(&mut slot, &view, 0, wait, None, None),
            Ok(Did::Acted)
        );
        complete(&rig, &mut slot, task);
        let _ = slot.take_changed();
        let world = Arc::clone(&rig.shared.world);
        rig.engine.nest(A, before_calls(&rig, A), move || {
            let view = world.snapshot();
            let event = view.events().find(|e| e.delivery_id == completion(0, 0));
            let first = Settlement::Completion(event.expect("the completion").id);
            let settled = outsider(&world).settle_wait(correlation(0, 0), first);
            assert_eq!(settled, Ok(SettleOutcome::Settled));
        });
        let mut host = Host::new(Arc::clone(&plan));
        assert_eq!(settle(&mut host, &mut slot), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty(), "the nested completion ran");
        assert_eq!(settles(&rig), [1 << 32], "the completion");
        assert_eq!(stored_state(&slot), Some(WaitState::Completed));
        for name in [
            witness::ROW_5_NO_WAIT,
            witness::ROW_6_AFTER_TIMEOUT,
            witness::ROW_6_AFTER_COMPLETION,
        ] {
            assert_eq!(count(&slot, name), 0, "{name}");
        }
        assert!(slot.take_changed().is_empty(), "no word");
        rig.engine.release();
    }
}
