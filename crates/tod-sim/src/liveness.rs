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
/// When `expected.tasks` is empty, `MIN_ARRIVALS` gives the liveness phase a budget of at least 24 port calls.
pub const MIN_ARRIVALS: usize = 2;

fn times(count: usize, each: u32) -> u32 {
    u32::try_from(count)
        .unwrap_or(u32::MAX)
        .saturating_mul(each)
}

/// `bound` returns the liveness phase's port-call budget.
#[must_use]
pub fn bound(expected: &ExpectedWork, arrivals: usize) -> u32 {
    let sum = if expected.tasks.is_empty() {
        times(arrivals.max(MIN_ARRIVALS), PER_ARRIVAL)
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

/// `next_move` targets one millisecond past the earliest supplied instant at or after `now`. It returns `None`
/// when all instants precede `now` or the nearest eligible instant is `u64::MAX`.
fn next_move(now: Timestamp, instants: &[Timestamp]) -> Option<u64> {
    let nearest = instants.iter().filter(|at| **at >= now).min()?;
    nearest.as_millis().checked_add(1)
}

/// The liveness phase and the verdict. A round takes each slot in slot order and runs its role steps until it
/// has nothing enabled. After a round that applied no commit and pushed no arrival, the engine pushes each held
/// arrival whose condition holds; where none is pushed and a task that is neither `Done` nor `Cancelled` stores
/// a lease expiry, or an `Open` wait a deadline, that the store's time has not passed, the store clock moves one
/// millisecond past the nearest; else the phase ends. `exhausted` checks the phase's spend against its bound at
/// every port call and after every step. A run that ends with an attempt whose last answer was `Contended` and
/// that nothing has moved since fails as `not-live`. With the oracle on, the end conditions run once on the
/// final snapshot.
pub(crate) fn run(engine: &Run) {
    if engine.failed() {
        return;
    }
    engine.stop_faults();
    let mut last = None;
    loop {
        let (applied, pushed) = (engine.applied(), engine.pushed());
        engine.begin_round(applied, last);
        if exhausted(engine) {
            return;
        }
        for at in 0..engine.slots() {
            loop {
                engine.push_ready();
                let did = engine.step(slot_id(at));
                if engine.failed() || exhausted(engine) {
                    return;
                }
                if did == Did::Idle {
                    break;
                }
            }
        }
        let changed = engine.applied() != applied;
        last = Some(changed);
        if changed || engine.push_ready() > 0 || engine.pushed() != pushed {
            continue;
        }
        let now = engine.world().store_time();
        let Some(next) = next_move(now, &engine.instants(Phase::Liveness)) else {
            break;
        };
        engine.record(KIND_LIVENESS_CLOCK, next);
        engine.move_store(Timestamp::from_millis(next));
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

/// In the liveness phase, `true` where the phase's port calls, with each role step that acted with no port
/// call, reached the bound; the first time it fails the run with `liveness-bound`. The engine asks it at every
/// port call before the call reaches its adapter, so a verb that keeps calling stops at the bound.
pub(crate) fn exhausted(engine: &Run) -> bool {
    if !engine.in_liveness() || engine.failed() {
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

/// Fails the run with `id`. With the oracle on, the end conditions run once on the final snapshot: their
/// premise and accepted counts join the report and their violation joins `detail`.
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
        // 2 * (2 * 8 + 1 * 31 + 2 * 20): the arrivals do not count where tasks are planned.
        assert_eq!(bound(&plan, 3), 174);
        assert_eq!(bound(&plan, 40), 174);
        let swapped = ExpectedWork::new(vec![PlannedTask::new(
            vec![row(wait()), row(wait()), row(RowKind::Effect(to(0)))],
            false,
        )]);
        // 2 * (8 + 2 * 31 + 20).
        assert_eq!(bound(&swapped, 0), 180);
        let none = ExpectedWork::new(Vec::new());
        assert_eq!(bound(&none, 5), 60, "2 * 5 * 6");
        assert_eq!(bound(&none, 50), 600, "the burst plan's largest size");
        assert_eq!(bound(&none, 1), 24, "one arrival counts as two");
        assert_eq!(
            bound(&none, 0),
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
        assert_eq!(next_move(at(0), &[at(u64::MAX)]), None);
        assert_eq!(next_move(at(0), &[]), None);
    }
}
