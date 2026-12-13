//! The wait-row actions of the host and run steps: registration, park, and settlement by a completion or a
//! timeout.

use tod_core::predicates::Snapshot;
use tod_core::records::{EventId, EventStatus, Key, TaskId, Timestamp, WaitState};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use crate::plan_tasks::{MAX_ROWS, RowPlan, TaskPlan, completion};
use crate::plan_waits::{Arrives, WaitRow};
use crate::ports::Verb;
use crate::report::{Failure, FailureId, Word};
use crate::roles::tasks::witness::NAMED_STORED;
use crate::roles::tasks::{changed_again, class_after, event_at, not_running, version};
use crate::roles::{Did, attempt, classify, fenced, step_verb};
use crate::slot::{Attempt, Phase, SlotContext};

/// The witness counters of the wait rows, counted at the outcome through the slot context.
pub mod witness {
    pub const ROW_5_EARLY: &str = "row5.early";
    pub const ROW_5_UNREGISTERED: &str = "row5.unregistered";
    pub const ROW_5_REGISTRATION: &str = "row5.registration";
    /// A second settlement of one wait answered as already settled: a completion after a timeout, or a due
    /// timeout after a completion.
    pub const ROW_6: &str = "row6";
    pub const ROW_12_STORE: &str = "row12.store";
    pub const ROW_12_CLOCK: &str = "row12.clock";
    /// A timeout answered `NotDue` whose store's time stood one millisecond before the deadline.
    pub const ROW_12_MINUS_ONE: &str = "row12.minus_one";
    /// A timeout settled with the store's time on the deadline at the offer and after the call.
    pub const AT_DEADLINE: &str = "wait.timeout_at_deadline";
    /// A park answered `Ok`.
    pub const PARK: &str = "wait.park";
    /// A registration made again of a settled wait answered `Ok`.
    pub const AGAIN: &str = "wait.again";
    /// A registration answered `Ok` that started with neither its wait nor its completion stored and ended with
    /// both stored.
    pub const RACING: &str = "wait.racing";
}

pub const KIND_SETTLE: u16 = 0x0510;
pub const KIND_TIMEOUT: u16 = 0x0511;

/// The store's time `now` stands one millisecond before `deadline`.
fn minus_one(now: Timestamp, deadline: Timestamp) -> bool {
    now.as_millis().checked_add(1) == Some(deadline.as_millis())
}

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

/// The request of a registration made again: the row's request at `now`, with its deadline moved to the next
/// millisecond, or to the one before at the largest timestamp, where it equals `stored`, the deadline of the
/// stored wait. The fault table's `duplicate` repeats a registration with new bytes.
fn again_request(wait: &WaitRow, now: Timestamp, stored: Timestamp) -> WaitRequest {
    let mut request = wait.request(now);
    if request.deadline == stored {
        let at = stored.as_millis();
        let other = at.checked_add(1).unwrap_or(at - 1);
        request.deadline = Timestamp::from_millis(other);
    }
    request
}

/// How the run step registers a row's wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Registration {
    /// The step that handles the row's event and carries the wait, also where it was registered ahead of it.
    Step(EventId),
    /// `register_wait` ahead of the row's step.
    Ahead,
    /// `register_wait` once more for a stored wait of the lease's task, with a deadline of its own.
    Again,
}

/// Registers wait row `(at, row)` in `form`. Where it answers `Ok` it counts `row5.early` and reports `reorder`
/// for a call that started with its completion stored `Pending` and no wait stored, `wait.racing` for a call
/// that creates the wait while its completion's event is stored inside the call, `row5.registration` for such
/// an early `register_wait` ahead of the step, `step.named_stored` for a step that names a stored wait, and
/// `wait.again` for a registration made again of a settled wait. A refusal counts as a move where the task is
/// not `Running` after the call.
pub(crate) fn register(
    ctx: &mut SlotContext,
    snapshot: &Snapshot,
    lease: &Lease,
    (at, row): (usize, usize),
    wait: WaitRow,
    form: Registration,
) -> Result<Did, Failure> {
    let key = completion(at, row);
    let event = event_at(snapshot, &key);
    let stored = snapshot.wait(wait.correlation);
    let pending = event.is_some_and(|event| event.status == EventStatus::Pending);
    let (found, absent) = (pending && stored.is_none(), event.is_none());
    let now = ctx.world().store_time();
    let request = match stored {
        Some(stored) if form == Registration::Again => again_request(&wait, now, stored.deadline),
        _ => wait.request(now),
    };
    let task = lease.task;
    let name = match form {
        Registration::Step(_) => "step",
        Registration::Ahead => "register",
        Registration::Again => "again",
    };
    attempt(ctx, Attempt(name, at, row), |ctx| {
        let wait_key = Key::Wait(wait.correlation);
        let before = version(ctx, &wait_key);
        let answer = if let Registration::Step(event) = form {
            let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Continue);
            fenced(ctx, step_verb(&step), |kernel, lease| {
                kernel.commit_step(lease, step)
            })
        } else {
            let verb = Verb::RegisterWait(wait.correlation);
            let answer = fenced(ctx, verb, |kernel, lease| {
                kernel.register_wait(lease, request)
            });
            answer.map(|answer| answer.map(|_| ()))
        };
        match answer {
            Some(Ok(())) => {
                changed_again(ctx, form == Registration::Again, &wait_key, before);
                if found {
                    ctx.changed(Word::Reorder);
                }
                let racing = absent && stored.is_none() && {
                    let after = ctx.world().snapshot();
                    event_at(&after, &key).is_some() && after.wait(wait.correlation).is_some()
                };
                let settled = stored.is_some_and(|stored| stored.state != WaitState::Open);
                let counters = [
                    (found, witness::ROW_5_EARLY),
                    (racing, witness::RACING),
                    (
                        found && form == Registration::Ahead,
                        witness::ROW_5_REGISTRATION,
                    ),
                    (
                        stored.is_some() && matches!(form, Registration::Step(_)),
                        NAMED_STORED,
                    ),
                    (settled && form == Registration::Again, witness::AGAIN),
                ];
                for (_, counter) in counters.into_iter().filter(|(counted, _)| *counted) {
                    ctx.count(counter);
                }
                Ok(None)
            }
            Some(Err(error)) => class_after(ctx, &error, not_running(task)),
            None => Ok(None),
        }
    })
}

/// Parks task `task` of plan ordinal `at` once a wait of the task is `Open`; the run step checks first that
/// every row's event is handled. The lease value is dropped when the park answers `Ok`, which counts
/// `wait.park`.
pub(crate) fn park(
    ctx: &mut SlotContext,
    snapshot: &Snapshot,
    task: TaskId,
    at: usize,
) -> Result<Did, Failure> {
    let open = |snapshot: &Snapshot| {
        let mut waits = snapshot.waits();
        waits.any(|wait| wait.task == task && wait.state == WaitState::Open)
    };
    if !open(snapshot) {
        return Ok(Did::Idle);
    }
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
    attempt(ctx, Attempt("park", at, 0), |ctx| {
        let verb = step_verb(&step);
        match fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step)) {
            Some(Ok(())) => {
                ctx.drop_lease();
                ctx.count(witness::PARK);
                Ok(None)
            }
            Some(Err(error)) => {
                let moved = |snapshot: &Snapshot| not_running(task)(snapshot) || !open(snapshot);
                class_after(ctx, &error, moved)
            }
            None => Ok(None),
        }
    })
}

/// `settle_wait` with a completion for a `Pending` completion of a wait row whose wait is stored, and in the
/// fault phase also where no wait is stored. The snapshot enables the offer; the kernel answers by the wait and
/// the event it reads inside the call, which a nested step or a clock move can change. `NotRegistered` counts
/// `row5.unregistered`, and a loss to a timeout counts `row6`.
pub(crate) fn settle_completion(ctx: &mut SlotContext, plan: &TaskPlan) -> Result<Did, Failure> {
    if wait_rows(plan).next().is_none() {
        return Ok(Did::Idle);
    }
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
            Ok(SettleOutcome::AlreadySettled(WaitState::TimedOut)) => ctx.count(witness::ROW_6),
            Ok(_) => {}
            Err(error) => return classify(&error, false).map(Some),
        }
        Ok(None)
    })
}

/// `settle_wait` with a timeout for an `Open` wait at or past its deadline by the store's time. In the fault
/// phase also an attempt one millisecond before the deadline, or while the slot's own clock stands at or past it:
/// the snapshot enables the offer, and the kernel judges the deadline by the store's time it reads inside the
/// call, which a clock move can change. A due attempt that loses to a completion counts `row6`; `NotDue` while
/// the store's time stays below the deadline counts `row12.store`, with `row12.clock` where the slot's clock was
/// at or past it and `row12.minus_one` where the store's time stood one millisecond before it; a timeout
/// settled with the store's time on the deadline at the offer and after the call counts
/// `wait.timeout_at_deadline`. `NotDue` for a timeout due by the store's time at the offer is an unclassified
/// error, since the store's clock never moves back.
pub(crate) fn settle_timeout(ctx: &mut SlotContext, plan: &TaskPlan) -> Result<Did, Failure> {
    if wait_rows(plan).next().is_none() {
        return Ok(Did::Idle);
    }
    let snapshot = ctx.world().snapshot();
    let (now, own) = (snapshot.at(), ctx.clock());
    let mut candidates = Vec::new();
    for (at, row, wait) in wait_rows(plan) {
        let Some(stored) = snapshot.wait(wait.correlation) else {
            continue;
        };
        let deadline = stored.deadline;
        let premature =
            ctx.phase() == Phase::Fault && (minus_one(now, deadline) || own >= deadline);
        let key = Attempt("timeout", at, row);
        if stored.state == WaitState::Open && (now >= deadline || premature) && !ctx.tried(key) {
            candidates.push((at * MAX_ROWS + row, (key, wait.correlation, deadline)));
        }
    }
    let Some((key, correlation, deadline)) = ctx.pick(KIND_TIMEOUT, candidates) else {
        return Ok(Did::Idle);
    };
    attempt(ctx, key, |ctx| {
        let verb = Verb::SettleWait(correlation, Settlement::Timeout);
        let settled = ctx.call(verb, None, |kernel| {
            kernel.settle_wait(correlation, Settlement::Timeout)
        });
        match &settled {
            Ok(SettleOutcome::AlreadySettled(WaitState::Completed)) if now >= deadline => {
                ctx.count(witness::ROW_6);
            }
            Ok(SettleOutcome::Settled)
                if now == deadline && ctx.world().store_time() == deadline =>
            {
                ctx.count(witness::AT_DEADLINE);
            }
            Err(KernelError::NotDue) if now >= deadline => {
                let detail =
                    format!("NotDue for a timeout due at the offer ({now:?}, {deadline:?})");
                let id = FailureId::UnclassifiedError;
                return Err(Failure { id, detail });
            }
            Err(KernelError::NotDue) if ctx.world().store_time() < deadline => {
                ctx.count(witness::ROW_12_STORE);
                if own >= deadline {
                    ctx.count(witness::ROW_12_CLOCK);
                }
                if minus_one(now, deadline) {
                    ctx.count(witness::ROW_12_MINUS_ONE);
                }
            }
            _ => {}
        }
        settled.map_or_else(|error| classify(&error, false).map(Some), |_| Ok(None))
    })
}

#[cfg(test)]
mod tests {
    use tod_core::records::{CorrelationId, Timestamp};

    use super::again_request;
    use crate::engine::STORE_START;
    use crate::plan_waits::{Arrives, WaitRow};

    #[test]
    fn a_registration_made_again_carries_a_deadline_other_than_the_stored_one() {
        let correlation = CorrelationId::mint(STORE_START, 7).expect("an id");
        let row = |after_ms| WaitRow {
            correlation,
            after_ms,
            arrives: Arrives::Late,
        };
        for after_ms in [5_000, u64::MAX] {
            let wait = row(after_ms);
            let stored = wait.request(STORE_START).deadline;
            let again = again_request(&wait, STORE_START, stored);
            assert_eq!(again.correlation_id, correlation);
            assert_ne!(again.deadline, stored, "{after_ms}");
        }
        let later = Timestamp::from_millis(STORE_START.as_millis() + 1);
        let wait = row(5_000);
        let stored = wait.request(STORE_START).deadline;
        assert_eq!(
            again_request(&wait, later, stored).deadline,
            wait.request(later).deadline
        );
    }
}
