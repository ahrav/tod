//! The liveness phase: faults stop, crashed slots are refilled, and the store clock moves past each expiry and
//! deadline that still holds work back. Then the verdict: the four end conditions on the final snapshot.

use tod_core::predicates::{ExpectedWork, RowKind};

use crate::engine::{KIND_LIVENESS_CLOCK, Run};
use crate::ports::SlotId;
use crate::report::{Failure, FailureId, Oracle};
use crate::roles::Did;

/// The liveness bound's port calls for each planned task.
pub const PER_TASK: u32 = 8;
/// The liveness bound's port calls for each wait row.
pub const PER_WAIT_ROW: u32 = 31;
/// The liveness bound's port calls for each effect row.
pub const PER_EFFECT_ROW: u32 = 20;
/// The liveness bound's port calls for each arrival, where the scenario plans no task.
pub const PER_ARRIVAL: u32 = 6;

fn times(count: usize, each: u32) -> u32 {
    u32::try_from(count)
        .unwrap_or(u32::MAX)
        .saturating_mul(each)
}

/// Twice the sum of `PER_TASK` for each planned task, `PER_WAIT_ROW` for each wait row and `PER_EFFECT_ROW`
/// for each effect row, or of `PER_ARRIVAL` for each arrival where the expected work plans no task.
#[must_use]
pub fn bound(expected: &ExpectedWork, arrivals: usize) -> u32 {
    let sum = if expected.tasks.is_empty() {
        times(arrivals, PER_ARRIVAL)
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

fn slot_id(at: usize) -> SlotId {
    SlotId(u16::try_from(at).expect("a slot number fits in u16"))
}

/// The liveness phase and the verdict. A round takes each slot in slot order and runs its role steps until it
/// has nothing enabled. After a round that changed no record version, the engine pushes each held arrival whose
/// condition holds; where none is pushed and a task that is neither `Done` nor `Cancelled` stores a lease expiry,
/// or an `Open` wait a deadline, that the store's time has not passed, the store clock moves one millisecond past
/// the nearest; else the phase ends. A run whose port calls reach `bound` fails with `liveness-bound`, with the
/// end conditions' violations and whether its last round changed a record version. A run that ends with a
/// planned arrival unpushed fails as `arrival-held`, so an end condition never reads a workload that stood
/// short of its plan. A run that ends with an attempt answered `Contended` at its last opportunity fails as
/// `not-live`.
pub(crate) fn run(engine: &Run) {
    if engine.failed() {
        return;
    }
    engine.stop_faults();
    let bound = engine.liveness_bound();
    loop {
        let before = engine.applied();
        for at in 0..engine.slots() {
            loop {
                if engine.failed() {
                    return;
                }
                engine.push_ready();
                if engine.spent() >= bound {
                    reached(engine, bound, engine.applied() != before);
                    return;
                }
                if engine.step(slot_id(at)) == Did::Idle {
                    break;
                }
            }
        }
        if engine.applied() != before || engine.push_ready() > 0 {
            continue;
        }
        let now = engine.world().store_time();
        let nearest = engine
            .instants(true)
            .into_iter()
            .filter(|at| *at > now)
            .min();
        let Some(next) = nearest.and_then(|at| at.as_millis().checked_add(1)) else {
            break;
        };
        engine.record(KIND_LIVENESS_CLOCK, next);
        engine.move_store(tod_core::records::Timestamp::from_millis(next));
    }
    let held = engine.held_arrivals();
    if !held.is_empty() {
        let detail = format!(
            "the run ended with {} planned arrival(s) unpushed, their conditions never holding: ordinals {held:?}",
            held.len()
        );
        engine.fail(Failure {
            id: FailureId::ArrivalHeld,
            detail,
        });
        return;
    }
    if let Some((slot, attempt)) = engine.held_contended().into_iter().next() {
        let detail = format!(
            "slot {}: the attempt {} {} {} was answered Contended at every opportunity up to the run's end",
            slot.0, attempt.0, attempt.1, attempt.2
        );
        engine.fail(Failure {
            id: FailureId::NotLive,
            detail,
        });
        return;
    }
    if engine.oracle() == Oracle::On {
        let verdict = engine.verdict();
        engine.merge(verdict);
    }
}

fn reached(engine: &Run, bound: u32, changed: bool) {
    let changed = if changed { "yes" } else { "no" };
    let mut detail = format!(
        "the liveness phase reached its bound of {bound} port calls; the last round changed a record version: \
         {changed}"
    );
    if engine.oracle() == Oracle::On {
        let verdict = engine.verdict();
        let found = verdict.failure.map_or_else(
            || "none".to_owned(),
            |failure| format!("{}: {}", failure.id, failure.detail),
        );
        detail.push_str("\nend conditions: ");
        detail.push_str(&found);
    }
    engine.fail(Failure {
        id: FailureId::LivenessBound,
        detail,
    });
}
