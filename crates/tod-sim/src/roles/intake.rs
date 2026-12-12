//! The pump and probe role steps: `intake` and `intake_health`.

use std::ops::RangeInclusive;

use crate::ports::Verb;
use crate::report::Failure;
use crate::roles::{Did, Role, attempt, classify};
use crate::slot::{Attempt, SlotContext};

/// The decision kind of the pump's pick: the candidate count and the chosen source's fixture ordinal.
pub const PUMP: u16 = 0x0201;
/// The decision kind of the pump's batch: the drawn batch size.
pub const BATCH: u16 = 0x0202;

/// `intake` on a source that is unread, unacknowledged or failed, for a batch size drawn from `batch`: at least
/// 1 and at most the range's end, or 1 where the end is 0, and an inverted range takes its end. The pick of the
/// source is recorded under `PUMP` and the drawn size under `BATCH`. The step rests while `hold` holds.
pub struct Pump {
    pub batch: RangeInclusive<usize>,
    pub hold: Box<dyn Fn(&SlotContext) -> bool + Send>,
}

impl Role for Pump {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if (self.hold)(ctx) {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        let mut candidates = Vec::new();
        for (ordinal, plan) in ctx.world().fixture().sources.iter().enumerate() {
            let key = Attempt("pump", ordinal, 0);
            let log = &snapshot.sources()[&plan.source];
            let cursor = snapshot.cursor(plan.source.clone());
            let failed = cursor.is_some_and(|cursor| cursor.last_failure.is_some());
            let enabled = log.pushed.len() > log.stored || log.acked < log.stored || failed;
            if enabled && !ctx.tried(key) {
                candidates.push((ordinal, (key, plan.source.clone())));
            }
        }
        let Some((key, source)) = ctx.pick(PUMP, candidates) else {
            return Ok(Did::Idle);
        };
        let high = (*self.batch.end()).max(1);
        let low = (*self.batch.start()).clamp(1, high);
        let span = u64::try_from(high - low).expect("a batch fits in u64");
        let max = low + usize::try_from(ctx.draw(span + 1)).expect("a draw fits");
        ctx.decide(BATCH, u64::try_from(max).expect("a batch fits in u64"));
        attempt(ctx, key, |ctx| {
            let verb = Verb::Intake(source.clone());
            let taken = ctx.call(verb, None, |kernel| kernel.intake(&source, max));
            taken.err().map(|error| classify(&error, false)).transpose()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{IntakeFailure, Key, Position, SourceCursor};

    use super::Pump;
    use crate::ports::Verb;
    use crate::ports::scripted::Seen;
    use crate::roles::{Did, Role};
    use crate::world::testing::{A, arrival, rig, source};

    #[test]
    fn the_pump_stores_and_acknowledges_three_deliveries_then_has_nothing_enabled() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let resting = Arc::new(AtomicBool::new(true));
        let held = Arc::clone(&resting);
        let mut pump = Pump {
            batch: 1..=2,
            hold: Box::new(move |_| held.load(Ordering::Relaxed)),
        };
        for key in ["k1", "k2", "k3"] {
            rig.shared.world.push(0, arrival(key));
        }
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Idle),
            "the pump rests under its hold"
        );
        let intakes = || {
            let seen = rig.engine.seen();
            let intake = |entry: &&Seen| matches!(entry, Seen::Start(_, Verb::Intake(_), _));
            seen.iter().filter(intake).count()
        };
        assert_eq!(intakes(), 0);
        resting.store(false, Ordering::Relaxed);
        let mut steps = 0;
        while pump.step(&mut slot) == Ok(Did::Acted) {
            steps += 1;
            assert!(steps <= 3, "each step takes one delivery at least");
        }
        assert_eq!(intakes(), steps);
        assert!(
            steps >= 2,
            "a batch of at most two takes three deliveries in two intakes"
        );
        let snapshot = rig.shared.world.snapshot();
        let log = &snapshot.sources()[&source(0)];
        assert_eq!((log.pushed.len(), log.stored, log.acked), (3, 3, 3));
        assert_eq!(snapshot.events().count(), 3);
        assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
    }

    fn cursor(world: &crate::world::World, change: impl FnOnce(&mut SourceCursor)) {
        let store = world.host().record_store();
        let key = Key::SourceCursor(source(0));
        let row = store.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under its key");
        };
        change(&mut cursor);
        let put =
            Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(row.version()));
        store.commit(put).expect("the cursor changes");
    }

    fn always() -> Pump {
        Pump {
            batch: 0..=0,
            hold: Box::new(|_| false),
        }
    }

    #[test]
    fn the_pump_takes_up_a_failed_or_an_unacknowledged_source() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut pump = always();
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Idle),
            "a source with nothing to do"
        );
        let reason = PortError::new(PortErrorKind::Unavailable, "a failed read");
        let at = rig.shared.world.store_time();
        cursor(&rig.shared.world, |cursor| {
            cursor.last_failure = Some(IntakeFailure::new(at, reason))
        });
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted), "a failed source");
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Idle),
            "a good read clears the failure"
        );
        let cleared = rig.shared.world.snapshot().cursor(source(0)).cloned();
        let cleared = cleared.expect("the cursor");
        assert!(
            cleared.last_failure.is_none(),
            "the stored failure is cleared"
        );
        rig.shared.world.push(0, arrival("k1"));
        cursor(&rig.shared.world, |cursor| {
            cursor.position = Position::new(1).expect("a position")
        });
        let log = |rig: &crate::world::testing::Rig| {
            rig.shared.world.snapshot().sources()[&source(0)].clone()
        };
        assert_eq!((log(&rig).stored, log(&rig).acked), (1, 0));
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Acted),
            "an unacknowledged source, with a batch of at least one"
        );
        assert_eq!((log(&rig).stored, log(&rig).acked), (1, 1));
        assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
    }

    fn stored_after_one_step(batch: std::ops::RangeInclusive<usize>) -> (usize, Vec<u64>) {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        for key in ["k1", "k2", "k3", "k4", "k5"] {
            rig.shared.world.push(0, arrival(key));
        }
        let mut pump = Pump {
            batch,
            hold: Box::new(|_| false),
        };
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        let stored = rig.shared.world.snapshot().sources()[&source(0)].stored;
        let values = rig.decisions().iter().map(|&(_, _, value)| value).collect();
        assert_eq!(
            rig.decisions()
                .iter()
                .map(|&(at, kind, _)| (at, kind))
                .collect::<Vec<_>>(),
            [(A, super::PUMP), (A, super::BATCH)]
        );
        (stored, values)
    }

    #[test]
    fn the_pump_records_its_pick_among_two_sources_before_the_intake() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("a1"));
        rig.shared.world.push(1, arrival("b1"));
        let mut pump = always();
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        let decisions = rig.decisions();
        let (_, kind, value) = decisions[0];
        assert_eq!((kind, value >> 32), (super::PUMP, 2), "two candidates");
        let chosen = usize::try_from(value & 0xffff_ffff).expect("an ordinal");
        let snapshot = rig.shared.world.snapshot();
        let stored = [0, 1].map(|ordinal| snapshot.sources()[&source(ordinal)].stored);
        assert_eq!(stored[chosen], 1, "the recorded source is the one taken");
        assert_eq!(stored[1 - chosen], 0);
        let seen = rig.engine.seen();
        let intakes = seen
            .iter()
            .filter(|entry| matches!(entry, Seen::Start(_, Verb::Intake(_), _)));
        assert_eq!(intakes.count(), 1);
    }

    #[test]
    fn the_batch_is_at_least_one_and_at_most_the_range_end() {
        assert_eq!(stored_after_one_step(0..=0), (1, vec![1 << 32, 1]));
        assert_eq!(stored_after_one_step(3..=3), (3, vec![1 << 32, 3]));
        let (stored, values) = stored_after_one_step(std::ops::RangeInclusive::new(4, 2));
        assert_eq!(stored, 2, "an inverted range takes its end");
        assert_eq!(values, [1 << 32, 2]);
    }
}
