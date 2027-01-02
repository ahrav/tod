//! The liveness phase: faults stop, crashed slots are refilled, and the store clock moves past each expiry and
//! deadline that still holds work back, or onto a deadline at the clock's reach. Then the verdict: the four end
//! conditions on the final snapshot.

use std::fmt::Write as _;

use tod_core::predicates::{ExpectedWork, RowKind};
use tod_core::records::Timestamp;

use crate::engine::{KIND_LIVENESS_CLOCK, Run};
use crate::faults::slot_id;
use crate::report::{Failure, FailureId};
use crate::roles::Did;
use crate::roles::worker::CALLS;
use crate::slot::Phase;

/// The liveness bound's port calls for each planned task.
pub const PER_TASK: u32 = 8;
/// The liveness bound's port calls for each wait row.
pub const PER_WAIT_ROW: u32 = 31;
/// The liveness bound's port calls for each effect row.
pub const PER_EFFECT_ROW: u32 = 20;
/// The liveness bound's port calls for each arrival, where the scenario plans no task.
pub const PER_ARRIVAL: u32 = 6;
pub const PER_FLOOR_ARRIVAL: u32 = 7;
pub const PER_SEEK: u32 = 16;
pub const PER_WAKE: u32 = 28;
/// `PER_GRANT` is the count of port calls of a granted claim beyond `PER_SEEK`.
pub const PER_GRANT: u32 = 4;
/// The first `started` end mark at which `passed_unknowns` returns `Some(unknowns)` for an admitted claim's task
/// credits `unknowns.saturating_mul(PER_UNKNOWN)`.
pub const PER_UNKNOWN: u32 = 2;
/// An end mark with `ended` and without `started` credits `PER_END` where `passed_unknowns` returns `Some` for an
/// admitted claim's task.
pub const PER_END: u32 = 1;
/// The port calls of a pass that relays one answered provider call.
pub const PER_CALL: u32 = 30;
/// The most port calls that a run's start makes for one dead hold.
pub const PER_HOLD: u32 = 11;
/// `sum_credit` takes at most `PASS_CREDIT` of each phase's `landed_credit` into `credit`.
pub const PASS_CREDIT: u32 = RUN_BOUND;
/// For a taskless scenario, each source that receives an arrival contributes `MIN_ARRIVALS` to the aggregate
/// arrival floor.
pub const MIN_ARRIVALS: usize = 2;
/// Decision 14's time budget: one case and seed makes at most this many port calls, across both phases.
pub const RUN_BOUND: u32 = 1_200;
/// The run's local-call budget covers `Clock::now`, `Entropy::next_u128` and `RecordStore::max_version`.
pub const LOCAL_BOUND: u32 = RUN_BOUND;

fn times(count: usize, each: u32) -> u32 {
    u32::try_from(count)
        .unwrap_or(u32::MAX)
        .saturating_mul(each)
}

/// Calculates the planned liveness budget. Taskless runs use the greater of this budget and the cost of
/// draining arrivals that remain unacknowledged at the phase boundary or become ready during liveness.
#[must_use]
pub fn bound(expected: &ExpectedWork, arrivals: usize, sources: usize) -> u32 {
    let sum = if expected.tasks.is_empty() {
        let floor = MIN_ARRIVALS.saturating_mul(sources.max(1));
        times(arrivals, PER_ARRIVAL).max(times(floor, PER_FLOOR_ARRIVAL))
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

/// `claims` is the most claims of a task between two of its steps. Each planned row takes one step.
pub(crate) fn most_room(expected: &ExpectedWork, claims: u32) -> u32 {
    let rows = expected.tasks.iter().map(|task| task.rows.len()).sum();
    times(rows, claims).saturating_mul(times(CALLS.len(), PER_CALL + PER_HOLD))
}

#[derive(Default)]
pub(crate) struct IntakeCost(u32);

impl IntakeCost {
    /// A batch of one costs up to eight calls per delivery. Each wave can also end with a six-call empty chunk.
    pub(crate) fn add(&mut self, arrivals: usize, starts_wave: bool) {
        self.0 = self.0.saturating_add(times(arrivals, 8));
        if starts_wave {
            self.0 = self.0.saturating_add(6);
        }
    }

    /// The intake cost in port calls.
    pub(crate) const fn calls(&self) -> u32 {
        self.0
    }

    /// When `tasked` is true, `planned` budgets for task work. When `tasked` is false, `planned` budgets for
    /// the intake.
    pub(crate) fn bound(&self, planned: u32, tasked: bool) -> u32 {
        if tasked {
            planned.saturating_add(self.0)
        } else {
            // Reaching the bound fails the run, so the last call needs one unit of headroom.
            planned.max(self.0.saturating_add(1))
        }
    }
}

/// `next_move` targets one millisecond past the earliest supplied instant at or after `now`, and returns `None`
/// where every instant precedes `now` or the nearest is `u64::MAX`. The liveness phase supplies the instants that
/// `reachable_past` accepts, so the store clock can move past each. An `Open` wait's deadline that the clock
/// can reach and cannot pass is a target of its own: the phase moves to the earlier of the two.
fn next_move(now: Timestamp, instants: &[Timestamp]) -> Option<u64> {
    let nearest = instants.iter().filter(|at| **at >= now).min()?;
    nearest.as_millis().checked_add(1)
}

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
    if engine.fail_at_bound() {
        return;
    }
    engine.stop_faults();
    let mut last = None;
    loop {
        let pushed = engine.world().pushed();
        let probed = engine.probed_failures();
        engine.begin_round(last);
        let mut acted = false;
        for at in 0..engine.slots() {
            loop {
                engine.push_ready();
                let did = engine.step(slot_id(at));
                if engine.fail_at_bound() {
                    return;
                }
                if did == Did::Idle {
                    break;
                }
                acted = true;
            }
        }
        let (changed, _) = engine.round();
        last = Some(changed);
        // A step that acted may have enabled an earlier slot through state the engine does not observe.
        if changed || acted || engine.probed_failures() != probed {
            continue;
        }
        engine.push_ready();
        if engine.world().pushed() != pushed {
            continue;
        }
        let now = engine.world().store_time();
        let (instants, onto, refused) = engine.instants(Phase::Liveness, now);
        let past = next_move(now, &instants);
        let Some(next) = past.into_iter().chain(onto.map(Timestamp::as_millis)).min() else {
            if let Some(at) = refused {
                let detail = format!(
                    "an open wait is due at {} ms, where the store clock stands with the wait still open or \
                     which it cannot reach",
                    at.as_millis()
                );
                conclude(engine, FailureId::NotLive, detail);
                return;
            }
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

/// When clock and entropy calls together reach `LOCAL_BOUND`, the run preserves an existing failure or records
/// `liveness-bound`.
pub(crate) fn fail_local(engine: &Run) {
    let detail = format!(
        "the run reached its bound of {LOCAL_BOUND} clock and entropy calls and version queries, counted apart \
         from its port calls (decision 14's figure), where a verb kept calling the clock, the entropy port or \
         the store's version query"
    );
    conclude_bound(engine, detail);
}

pub(crate) fn conclude_bound(engine: &Run, mut detail: String) {
    if engine.in_liveness() {
        let (changed, last) = engine.round();
        write!(detail, "; the round in progress changed a record version: {}; the last completed round changed a record version: {}", yes(changed), last.map_or("none", yes)).expect("writing to a String succeeds");
    }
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

    use super::{IntakeCost, bound, next_move};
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
        assert_eq!(bound(&none, 1, 1), 28, "one arrival counts as two");
        assert_eq!(
            bound(&none, 2, 2),
            56,
            "one arrival on each of two sources counts as four"
        );
        assert_eq!(
            bound(&none, 0, 0),
            28,
            "a scenario with nothing planned has a bound above 0"
        );
    }

    #[test]
    fn the_intake_cost_adds_to_a_tasked_plan_and_is_compared_with_a_taskless_one() {
        let mut cost = IntakeCost::default();
        assert_eq!(cost.bound(56, true), 56, "the planned figure is the floor");
        assert_eq!(cost.bound(24, false), 24);
        cost.add(8, true);
        assert_eq!(
            cost.calls(),
            70,
            "eight for each arrival and six for the wave"
        );
        assert_eq!(cost.bound(56, true), 126);
        assert_eq!(cost.bound(56, false), 71, "one call of headroom");
        assert_eq!(cost.bound(600, false), 600);
        cost.add(1, false);
        assert_eq!(cost.bound(56, true), 134);
        assert_eq!(cost.bound(u32::MAX, true), u32::MAX);
    }

    #[test]
    fn the_clock_moves_past_an_instant_equal_to_the_store_time_and_never_back() {
        let at = Timestamp::from_millis;
        assert_eq!(next_move(at(100), &[at(100), at(300)]), Some(101));
        assert_eq!(next_move(at(101), &[at(100), at(300)]), Some(301));
        assert_eq!(next_move(at(301), &[at(100), at(300)]), None);
        assert_eq!(
            next_move(at(0), &[at(u64::MAX)]),
            None,
            "no millisecond follows the end of the range, and `reachable_past` refuses such an instant"
        );
        assert_eq!(next_move(at(u64::MAX), &[at(u64::MAX)]), None);
        assert_eq!(next_move(at(0), &[]), None);
    }
}
