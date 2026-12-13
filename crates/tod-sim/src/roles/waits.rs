//! The wait-row actions of the host and run steps: registration, park, and settlement by a completion or a
//! timeout.

use tod_core::predicates::Snapshot;
use tod_core::records::{EventId, EventStatus, WaitState};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd};
use tod_kernel::KernelError;

use crate::plan_tasks::{MAX_ROWS, RowPlan, TaskPlan, completion};
use crate::plan_waits::{Arrives, WaitRow};
use crate::ports::Verb;
use crate::report::Failure;
use crate::roles::tasks::{self, changed_again, class_after, event_at, not_running, ordinal};
use crate::roles::{Class, Did, attempt, classify, fenced, step_verb};
use crate::slot::{Attempt, Phase, SlotContext};

/// The witness counters of the wait rows, counted at the outcome through the slot context.
pub mod witness {
    pub const ROW_5_EARLY: &str = "row5.early";
    pub const ROW_5_UNREGISTERED: &str = "row5.unregistered";
    pub const ROW_5_REGISTRATION: &str = "row5.registration";
    pub const ROW_6: &str = "row6";
    pub const ROW_12_STORE: &str = "row12.store";
    pub const ROW_12_CLOCK: &str = "row12.clock";
    /// A registration answered `Ok` whose completion's event was stored inside the call.
    pub const RACING: &str = "wait.racing";
}

pub const KIND_SETTLE: u16 = 0x0510;
pub const KIND_TIMEOUT: u16 = 0x0511;

/// Each wait row of the plan, with its plan ordinal and its row.
fn wait_rows(plan: &TaskPlan) -> impl Iterator<Item = (usize, usize, WaitRow)> + '_ {
    plan.tasks.iter().enumerate().flat_map(|(at, task)| {
        task.rows
            .iter()
            .enumerate()
            .filter_map(move |(row, kind)| match kind {
                RowPlan::Wait(wait) => Some((at, row, *wait)),
                RowPlan::Effect(_) => None,
            })
    })
}

/// An early completion holds its wait's registration back until the completion's event is stored.
pub(crate) fn held_back(snapshot: &Snapshot, (at, row): (usize, usize), wait: &WaitRow) -> bool {
    let stored = event_at(snapshot, &completion(at, row)).is_some();
    wait.arrives == Arrives::Early && !stored && snapshot.wait(wait.correlation).is_none()
}

/// The row's completion is stored `Pending` and no wait of its correlation id is stored.
fn early(snapshot: &Snapshot, (at, row): (usize, usize), wait: &WaitRow) -> bool {
    let event = event_at(snapshot, &completion(at, row));
    let pending = event.is_some_and(|event| event.status == EventStatus::Pending);
    pending && snapshot.wait(wait.correlation).is_none()
}

/// Counts what a registration answered `Ok` shows: `row5.early` where its completion was stored `Pending` with no
/// wait stored at its start, and `wait.racing` where the completion's event was stored inside the call.
fn registered(ctx: &mut SlotContext, rule: (usize, usize), found: bool, absent: bool) {
    if found {
        ctx.count(witness::ROW_5_EARLY);
    }
    let stored = event_at(&ctx.world().snapshot(), &completion(rule.0, rule.1)).is_some();
    if absent && stored {
        ctx.count(witness::RACING);
    }
}

/// The step for a wait row, which carries the row's wait also where it was registered ahead of it.
pub(crate) fn step(
    ctx: &mut SlotContext,
    snapshot: &Snapshot,
    lease: &Lease,
    rule: (usize, usize),
    wait: WaitRow,
    event: EventId,
) -> Result<Did, Failure> {
    let found = early(snapshot, rule, &wait);
    let absent = event_at(snapshot, &completion(rule.0, rule.1)).is_none();
    let named = snapshot.wait(wait.correlation).is_some();
    let request = wait.request(ctx.world().store_time());
    let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Continue);
    let task = lease.task;
    attempt(ctx, Attempt("step", rule.0, rule.1), |ctx| {
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(Ok(())) => {
                registered(ctx, rule, found, absent);
                if named {
                    ctx.count(tasks::witness::NAMED_STORED);
                }
                Ok(None)
            }
            Some(Err(error)) => class_after(ctx, &error, not_running(task)),
            None => Ok(None),
        }
    })
}

/// `register_wait` for the row, ahead of its step or, with `again`, once more for a wait that is stored.
pub(crate) fn register(
    ctx: &mut SlotContext,
    snapshot: &Snapshot,
    lease: &Lease,
    rule: (usize, usize),
    wait: WaitRow,
    again: bool,
) -> Result<Did, Failure> {
    let found = early(snapshot, rule, &wait);
    let absent = event_at(snapshot, &completion(rule.0, rule.1)).is_none();
    let request = wait.request(ctx.world().store_time());
    let task = lease.task;
    let name = if again { "again" } else { "register" };
    attempt(ctx, Attempt(name, rule.0, rule.1), |ctx| {
        let before = ctx.stamp();
        let verb = Verb::RegisterWait(wait.correlation);
        match fenced(ctx, verb, |kernel, lease| {
            kernel.register_wait(lease, request)
        }) {
            Some(Ok(_)) => {
                changed_again(ctx, again, before);
                registered(ctx, rule, found, absent);
                if found && !again {
                    ctx.count(witness::ROW_5_REGISTRATION);
                }
                Ok(None)
            }
            Some(Err(error)) => class_after(ctx, &error, not_running(task)),
            None => Ok(None),
        }
    })
}

/// Parks the lease's task once every row's event is handled and a wait of the task is `Open`. The lease value
/// is dropped when the park answers `Ok`.
pub(crate) fn park(ctx: &mut SlotContext, plan: &TaskPlan) -> Result<Did, Failure> {
    let Some(lease) = ctx.lease().cloned() else {
        return Ok(Did::Idle);
    };
    let snapshot = ctx.world().snapshot();
    let Some(at) = ordinal(&snapshot, plan, lease.task) else {
        return Ok(Did::Idle);
    };
    let handled = (0..plan.tasks[at].rows.len()).all(|row| {
        let event = event_at(&snapshot, &crate::plan_tasks::delivery(at, row));
        event.is_some_and(|event| {
            event.status == EventStatus::Handled && event.task == Some(lease.task)
        })
    });
    let open = |snapshot: &Snapshot| {
        let mut waits = snapshot.waits();
        waits.any(|wait| wait.task == lease.task && wait.state == WaitState::Open)
    };
    if !handled || !open(&snapshot) {
        return Ok(Did::Idle);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
    attempt(ctx, Attempt("park", at, 0), |ctx| {
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(Ok(())) => {
                ctx.drop_lease();
                Ok(None)
            }
            Some(Err(error)) => {
                let moved =
                    |snapshot: &Snapshot| not_running(lease.task)(snapshot) || !open(snapshot);
                class_after(ctx, &error, moved)
            }
            None => Ok(None),
        }
    })
}

/// `settle_wait` with a completion for a `Pending` completion of a wait row whose wait is stored, and in the
/// fault phase also where no wait is stored.
pub(crate) fn settle_completion(ctx: &mut SlotContext, plan: &TaskPlan) -> Result<Did, Failure> {
    let snapshot = ctx.world().snapshot();
    let mut candidates = Vec::new();
    for (at, row, wait) in wait_rows(plan) {
        let event = event_at(&snapshot, &completion(at, row));
        let Some(event) = event.filter(|event| event.status == EventStatus::Pending) else {
            continue;
        };
        let stored = snapshot.wait(wait.correlation).is_some();
        let key = Attempt("settle", at, row);
        if (stored || ctx.phase() == Phase::Fault) && !ctx.tried(key) {
            candidates.push((at * MAX_ROWS + row, (key, wait.correlation, event.id)));
        }
    }
    let Some((key, correlation, event)) = ctx.pick(KIND_SETTLE, candidates) else {
        return Ok(Did::Idle);
    };
    attempt(ctx, key, |ctx| {
        let settlement = Settlement::Completion(event);
        let verb = Verb::SettleWait(correlation, settlement);
        match ctx.call(verb, None, |kernel| {
            kernel.settle_wait(correlation, settlement)
        }) {
            Ok(SettleOutcome::NotRegistered) => ctx.count(witness::ROW_5_UNREGISTERED),
            Ok(SettleOutcome::AlreadySettled(_)) => ctx.count(witness::ROW_6),
            Ok(_) => {}
            Err(error) => return classify(&error, false).map(Some),
        }
        Ok(None)
    })
}

/// `settle_wait` with a timeout for an `Open` wait at or past its deadline by the store's time. In the fault
/// phase also an attempt that a correct kernel refuses: one millisecond before the deadline, or while the slot's
/// own clock stands at or past it.
pub(crate) fn settle_timeout(ctx: &mut SlotContext, plan: &TaskPlan) -> Result<Did, Failure> {
    let snapshot = ctx.world().snapshot();
    let (now, own) = (snapshot.at(), ctx.clock());
    let mut candidates = Vec::new();
    for (at, row, wait) in wait_rows(plan) {
        let Some(stored) = snapshot.wait(wait.correlation) else {
            continue;
        };
        let deadline = stored.deadline;
        let before =
            now.as_millis().checked_add(1) == Some(deadline.as_millis()) || own >= deadline;
        let early = ctx.phase() == Phase::Fault && now < deadline && before;
        let key = Attempt("timeout", at, row);
        if stored.state == WaitState::Open && (now >= deadline || early) && !ctx.tried(key) {
            candidates.push((at * MAX_ROWS + row, (key, wait.correlation, deadline)));
        }
    }
    let Some((key, correlation, deadline)) = ctx.pick(KIND_TIMEOUT, candidates) else {
        return Ok(Did::Idle);
    };
    attempt(ctx, key, |ctx| {
        let own = ctx.clock();
        let verb = Verb::SettleWait(correlation, Settlement::Timeout);
        let settled = ctx.call(verb, None, |kernel| {
            kernel.settle_wait(correlation, Settlement::Timeout)
        });
        match settled {
            Ok(SettleOutcome::AlreadySettled(_)) => ctx.count(witness::ROW_6),
            Ok(_) => {}
            Err(KernelError::NotDue) if ctx.world().store_time() < deadline => {
                ctx.count(witness::ROW_12_STORE);
                if own >= deadline {
                    ctx.count(witness::ROW_12_CLOCK);
                }
                return Ok(Some(Class::NotDue));
            }
            Err(error) => return classify(&error, false).map(Some),
        }
        Ok(None)
    })
}
