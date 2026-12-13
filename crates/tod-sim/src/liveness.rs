//! The liveness phase: faults stop, crashed slots are refilled, and the store clock moves past each expiry and
//! deadline that still holds work back. Then the verdict: the four end conditions on the final snapshot.

use tod_core::predicates::{ExpectedWork, RowKind};
use tod_core::records::Timestamp;

use crate::engine::{KIND_LIVENESS_CLOCK, Run};
use crate::faults::slot_id;
use crate::report::{Failure, FailureId};
use crate::roles::Did;
use crate::slot::Phase;

/// The liveness bound's port calls for each planned task.
pub const PER_TASK: u32 = 8;
/// The liveness bound's port calls for each wait row.
pub const PER_WAIT_ROW: u32 = 31;
/// The liveness bound's port calls for each effect row.
pub const PER_EFFECT_ROW: u32 = 20;
/// The liveness bound's port calls for each arrival, where the scenario plans no task.
pub const PER_ARRIVAL: u32 = 6;
/// For a taskless scenario, each source that receives an arrival contributes `MIN_ARRIVALS` to the aggregate
/// arrival floor.
pub const MIN_ARRIVALS: usize = 2;
/// Decision 14's time budget: one case and seed makes at most this many port calls, across both phases.
pub const RUN_BOUND: u32 = 1_200;
/// The run's local-call budget covers `Clock::now` and `Entropy::next_u128`.
pub const LOCAL_BOUND: u32 = RUN_BOUND;

fn times(count: usize, each: u32) -> u32 {
    u32::try_from(count)
        .unwrap_or(u32::MAX)
        .saturating_mul(each)
}

/// `bound` doubles the base port-call budget for the liveness phase. For a nonempty `expected.tasks`, the base is
/// `PER_TASK` per task, `PER_WAIT_ROW` per wait row, and `PER_EFFECT_ROW` per effect row. For an empty
/// `expected.tasks`, the base is `PER_ARRIVAL` times the greater of `arrivals` and
/// `MIN_ARRIVALS.saturating_mul(sources.max(1))`.
#[must_use]
pub fn bound(expected: &ExpectedWork, arrivals: usize, sources: usize) -> u32 {
    let sum = if expected.tasks.is_empty() {
        let floor = MIN_ARRIVALS.saturating_mul(sources.max(1));
        times(arrivals.max(floor), PER_ARRIVAL)
    } else {
        let rows = expected.tasks.iter().flat_map(|task| &task.rows);
        let waits = rows
            .clone()
            .filter(|row| matches!(row.kind, RowKind::Wait(_)));
        let effects = rows.filter(|row| matches!(row.kind, RowKind::Effect(_)));
        times(expected.tasks.len(), PER_TASK)
            .saturating_add(times(waits.count(), PER_WAIT_ROW))
            .saturating_add(times(effects.count(), PER_EFFECT_ROW))
    };
    sum.saturating_mul(2)
}

/// `next_move` targets one millisecond past the earliest supplied instant at or after `now`, or `u64::MAX` for
/// an instant at `u64::MAX`. It returns `None` when all instants precede `now` or the target is not past `now`.
fn next_move(now: Timestamp, instants: &[Timestamp]) -> Option<u64> {
    let nearest = instants.iter().filter(|at| **at >= now).min()?;
    let target = nearest.as_millis().saturating_add(1);
    (target > now.as_millis()).then_some(target)
}

/// The liveness phase and the verdict. A round takes each slot in slot order and runs its role steps until it
/// has nothing enabled. A round that applied a commit starts another round. After one that applied none, the
/// engine pushes each held arrival whose condition holds, and a push made at any point of the round, this
/// closing sweep included, starts another round. Where none was made and a task that is neither `Done` nor
/// `Cancelled` stores a lease expiry, or an `Open` wait a deadline, that the store's time has not passed, the
/// store clock moves one millisecond past the nearest, which also starts another round; else the phase ends.
/// A round in which `engine.probed_failures()` moved starts another round ahead of the push sweep, because a pump's hold may wait on that probe.
/// `fail_at_bound` checks the phase's spend against its bound at every port call that reaches the engine and
/// after every step. A phase that ends at quiescence with a planned arrival unpushed fails as `arrival-held`
/// ahead of the verdict, so a workload that stood short of its plan never passes on the end conditions; with the
/// oracle on, the failure's detail adds the end conditions' finding on the final snapshot. A phase that ends at
/// its bound fails as `liveness-bound`, whose diagnostic end conditions may read a workload short of its plan.
/// With every arrival pushed, a slot that still holds an attempt last answered `Contended` on the final state
/// fails the run as `not-live`, ahead of the verdict. Else, with the oracle on, the end conditions run once on
/// the final snapshot.
pub(crate) fn run(engine: &Run) {
    if engine.failed() {
        return;
    }
    engine.stop_faults();
    let mut last = None;
    loop {
        let (applied, pushed) = (engine.applied(), engine.world().pushed());
        let probed = engine.probed_failures();
        engine.begin_round(applied, last);
        for at in 0..engine.slots() {
            loop {
                engine.push_ready();
                let did = engine.step(slot_id(at));
                if fail_at_bound(engine) {
                    return;
                }
                if did == Did::Idle {
                    break;
                }
            }
        }
        let changed = engine.applied() != applied;
        last = Some(changed);
        if changed || engine.probed_failures() != probed {
            continue;
        }
        engine.push_ready();
        if engine.world().pushed() != pushed {
            continue;
        }
        let now = engine.world().store_time();
        let Some(next) = next_move(now, &engine.instants(Phase::Liveness)) else {
            break;
        };
        engine.record(KIND_LIVENESS_CLOCK, next);
        engine.move_store(Timestamp::from_millis(next));
    }
    let held = engine.held_arrivals();
    if !held.is_empty() {
        let detail = format!(
            "the run ended with {} planned arrival(s) unpushed, their conditions never holding: ordinals {held:?}",
            held.len()
        );
        conclude(engine, FailureId::ArrivalHeld, detail);
        return;
    }
    if let Some((slot, attempt)) = engine.held_contended().into_iter().next() {
        let detail = format!(
            "slot {}: the attempt {} {} {} was last answered Contended, and nothing has moved since up to the \
             run's end",
            slot.0, attempt.0, attempt.1, attempt.2
        );
        conclude(engine, FailureId::NotLive, detail);
        return;
    }
    if let Some(verdict) = engine.verdict() {
        engine.merge(verdict);
    }
}

fn yes(changed: bool) -> &'static str {
    if changed { "yes" } else { "no" }
}

/// A run whose port calls reach `RUN_BOUND`, in either phase, fails with `liveness-bound` ahead of the next
/// call's adapter; in the liveness phase, each port call and each role step that acts with no port call costs
/// one unit of the phase's bound.
pub(crate) fn fail_at_bound(engine: &Run) -> bool {
    if engine.failed() {
        return true;
    }
    if engine.calls() >= RUN_BOUND {
        let detail = format!(
            "the run reached its cap of {RUN_BOUND} port calls across both phases (decision 14), where a verb \
             kept calling a port"
        );
        conclude(engine, FailureId::LivenessBound, detail);
        return true;
    }
    if !engine.in_liveness() {
        return false;
    }
    let bound = engine.liveness_bound();
    if engine.spent() < bound {
        return false;
    }
    let (applied, last) = engine.round();
    let last = last.map_or("none", yes);
    let detail = format!(
        "the liveness phase reached its bound of {bound} port calls, where a role step that acted with no port \
         call counts one; the round in progress changed a record version: {}; the last completed round changed \
         a record version: {last}",
        yes(engine.applied() != applied)
    );
    conclude(engine, FailureId::LivenessBound, detail);
    true
}

/// When clock and entropy calls together reach `LOCAL_BOUND`, the run preserves an existing failure or records
/// `liveness-bound`.
pub(crate) fn fail_local(engine: &Run) {
    if engine.failed() {
        return;
    }
    let detail = format!(
        "the run reached its bound of {LOCAL_BOUND} clock and entropy calls, counted apart from its port calls \
         (decision 14's figure), where a verb kept calling the clock or the entropy port"
    );
    conclude(engine, FailureId::LivenessBound, detail);
}

/// With the oracle enabled, the end conditions run once on the final snapshot.
fn conclude(engine: &Run, id: FailureId, mut detail: String) {
    let Some(mut verdict) = engine.verdict() else {
        engine.fail(Failure { id, detail });
        return;
    };
    let found = verdict.failure.take().map_or_else(
        || "none".to_owned(),
        |failure| format!("{}: {}", failure.id, failure.detail),
    );
    detail.push_str("\nend conditions: ");
    detail.push_str(&found);
    engine.fail(Failure { id, detail });
    engine.merge(verdict);
}

#[cfg(test)]
mod tests {
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{CorrelationId, DeliveryId, DeliveryKey, Timestamp};

    use super::{bound, next_move};
    use crate::world::testing::{source, to};

    fn row(kind: RowKind) -> Row {
        let key = DeliveryKey::new("k").expect("a valid key");
        Row::new(DeliveryId::new(source(0), key), kind)
    }

    fn wait() -> RowKind {
        let at = Timestamp::from_millis(1_000_000);
        RowKind::Wait(CorrelationId::mint(at, 1).expect("a time inside the id range"))
    }

    #[test]
    fn the_bound_counts_tasks_wait_rows_and_effect_rows_or_arrivals_with_a_floor() {
        let plan = ExpectedWork::new(vec![
            PlannedTask::new(vec![row(wait()), row(RowKind::Effect(to(0)))], false),
            PlannedTask::new(vec![row(RowKind::Effect(to(1)))], true),
        ]);
        assert_eq!(bound(&plan, 3, 1), 174);
        assert_eq!(bound(&plan, 40, 2), 174);
        let swapped = ExpectedWork::new(vec![PlannedTask::new(
            vec![row(wait()), row(wait()), row(RowKind::Effect(to(0)))],
            false,
        )]);
        assert_eq!(bound(&swapped, 0, 0), 180);
        let none = ExpectedWork::new(Vec::new());
        assert_eq!(bound(&none, 5, 1), 60, "2 * 5 * 6");
        assert_eq!(
            bound(&none, 5, 2),
            60,
            "2 * 5 * 6, above two for each of two sources"
        );
        assert_eq!(bound(&none, 50, 2), 600, "the burst plan's largest size");
        assert_eq!(bound(&none, 20, 2), 240, "the burst plan's smallest size");
        assert_eq!(bound(&none, 1, 1), 24, "one arrival counts as two");
        assert_eq!(
            bound(&none, 2, 2),
            48,
            "one arrival on each of two sources counts as four"
        );
        assert_eq!(
            bound(&none, 0, 0),
            24,
            "a scenario with nothing planned has a bound above 0"
        );
    }

    #[test]
    fn the_clock_moves_past_an_instant_equal_to_the_store_time_and_never_back() {
        let at = Timestamp::from_millis;
        assert_eq!(next_move(at(100), &[at(100), at(300)]), Some(101));
        assert_eq!(next_move(at(101), &[at(100), at(300)]), Some(301));
        assert_eq!(next_move(at(301), &[at(100), at(300)]), None);
        assert_eq!(
            next_move(at(0), &[at(u64::MAX)]),
            Some(u64::MAX),
            "a deadline at the end of the range is reached on itself"
        );
        assert_eq!(next_move(at(u64::MAX), &[at(u64::MAX)]), None);
        assert_eq!(next_move(at(0), &[]), None);
    }
}
