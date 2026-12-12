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
    use tod_core::records::{
        FencingToken, IntakeFailure, Key, Position, SourceCursor, TaskId, Timestamp,
    };
    use tod_core::verbs::Lease;

    use tod_core::ports::entropy::InMemoryEntropy;

    use super::Pump;
    use crate::ports::scripted::Seen;
    use crate::ports::{Grant, Method, Verb};
    use crate::roles::{Did, Role};
    use crate::seed::below;
    use crate::world::testing::{A, START, arrival, put_again, rig, source};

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
        assert!(rig.decisions().is_empty(), "a resting pump records nothing");
        let reference = InMemoryEntropy::new(u64::from(A.0));
        assert_eq!(
            slot.draw(u64::MAX),
            below(&reference, u64::MAX),
            "a resting pump draws nothing"
        );
        let intakes = || {
            let seen = rig.engine.seen();
            let intake = |entry: &&Seen| matches!(entry, Seen::Start(_, Verb::Intake(_), _));
            seen.iter().filter(intake).count()
        };
        assert_eq!(intakes(), 0);
        resting.store(false, Ordering::Relaxed);
        let task = TaskId::mint(START, 2).expect("a time inside the id range");
        slot.keep_lease(Lease::new(task, FencingToken::INITIAL, START));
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
        assert!(
            slot.lease().is_some(),
            "the pump runs beside a held lease value and leaves it"
        );
    }

    fn cursor(world: &crate::world::World, change: impl FnOnce(&mut SourceCursor)) {
        cursor_of(world, 0, change);
    }

    fn cursor_of(
        world: &crate::world::World,
        ordinal: usize,
        change: impl FnOnce(&mut SourceCursor),
    ) {
        let store = world.host().record_store();
        let key = Key::SourceCursor(source(ordinal));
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
        let drawn = below(&InMemoryEntropy::new(u64::from(A.0)), 2);
        assert_eq!(
            u64::try_from(chosen).expect("an ordinal"),
            drawn,
            "the draw indexes the sources in fixture order"
        );
        let snapshot = rig.shared.world.snapshot();
        let stored = [0, 1].map(|ordinal| snapshot.sources()[&source(ordinal)].stored);
        assert_eq!(stored[chosen], 1, "the recorded source is the one taken");
        assert_eq!(stored[1 - chosen], 0);
        let seen = rig.engine.seen();
        let intakes = seen.iter().filter_map(|entry| match entry {
            Seen::Start(_, Verb::Intake(marked), _) => Some(marked.clone()),
            _ => None,
        });
        assert_eq!(
            intakes.collect::<Vec<_>>(),
            [source(chosen)],
            "the one intake's mark names the source it reads"
        );
    }

    /// A twin rig counts the port calls of one plan of the intake, the commit last. In the judged rig a nested
    /// step ahead of each of the eight commits puts the cursor again and moves the store clock, so the intake
    /// answers `Contended` over a state that moved.
    #[test]
    fn a_contended_intake_is_held_on_the_state_it_ended_on() {
        let plan_calls = {
            let twin = rig();
            let mut slot = twin.slot(A, 0);
            twin.shared.world.push(0, arrival("a1"));
            assert_eq!(always().step(&mut slot), Ok(Did::Acted));
            let seen = twin.engine.seen();
            let commit = |entry: &&Seen| matches!(entry, Seen::Before(A, call) if call.method == Method::Commit);
            let before = |entry: &&Seen| matches!(entry, Seen::Before(A, _));
            let calls = seen.iter().filter(before);
            let to_commit = calls.take_while(|entry| !commit(entry)).count();
            u32::try_from(to_commit).expect("a small count") + 1
        };
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("a1"));
        let mut pump = always();
        for plan in 0..8 {
            let world = Arc::clone(&rig.shared.world);
            let commit = plan_calls * plan + plan_calls - 1;
            rig.engine.nest(A, commit, move || {
                put_again(&world, &Key::SourceCursor(source(0)));
                let later = world.store_time().as_millis() + 1;
                world.move_store(Timestamp::from_millis(later));
            });
        }
        let began = slot.stamp();
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        assert!(
            rig.engine.unused().is_empty(),
            "each of the eight plans met its conflict"
        );
        assert_ne!(slot.stamp(), began, "the state moved under the intake");
        let stored = |rig: &crate::world::testing::Rig| {
            rig.shared.world.snapshot().sources()[&source(0)].stored
        };
        assert_eq!(stored(&rig), 0);
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Idle),
            "the Contended intake waits for another change"
        );
        let later = rig.shared.world.store_time().as_millis() + 1;
        rig.shared.world.move_store(Timestamp::from_millis(later));
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        assert_eq!(stored(&rig), 1);
        rig.engine.release();
    }

    #[test]
    fn the_batch_is_at_least_one_and_at_most_the_range_end() {
        assert_eq!(stored_after_one_step(0..=0), (1, vec![1 << 32, 1]));
        assert_eq!(stored_after_one_step(3..=3), (3, vec![1 << 32, 3]));
        let (stored, values) = stored_after_one_step(std::ops::RangeInclusive::new(4, 2));
        assert_eq!(stored, 2, "an inverted range takes its end");
        assert_eq!(values, [1 << 32, 2]);
    }

    /// The slot's stream gives the pick's draw, then the batch's draw below the range's length.
    #[test]
    fn the_batch_is_the_range_start_plus_one_draw_below_the_range_length() {
        for (batch, length) in [(1..=2, 2), (2..=4, 3), (1..=1000, 1000)] {
            let reference = InMemoryEntropy::new(u64::from(A.0));
            let _ = below(&reference, 1);
            let drawn = *batch.start() + usize::try_from(below(&reference, length)).expect("fits");
            let (stored, values) = stored_after_one_step(batch);
            assert_eq!(stored, drawn.min(5), "five deliveries stand at the source");
            assert_eq!(values, [1 << 32, u64::try_from(drawn).expect("fits")]);
        }
        let reference = InMemoryEntropy::new(u64::from(A.0));
        let _ = below(&reference, 1);
        let ends: Vec<u64> = [2, 3].map(|length| below(&reference, length)).to_vec();
        assert!(
            ends.iter().any(|&draw| draw > 0),
            "the cases above tell the range's end from its start: {ends:?}"
        );
    }

    #[test]
    fn the_pump_takes_up_the_second_source_by_its_own_stored_failure() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut pump = always();
        let reason = PortError::new(PortErrorKind::Unavailable, "a failed read");
        let at = rig.shared.world.store_time();
        cursor_of(&rig.shared.world, 1, |cursor| {
            cursor.last_failure = Some(IntakeFailure::new(at, reason))
        });
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        assert_eq!(
            rig.decisions()[0],
            (A, super::PUMP, (1 << 32) | 1),
            "the failed source is the one candidate"
        );
        let cleared = rig.shared.world.snapshot().cursor(source(1)).cloned();
        assert!(cleared.expect("the cursor").last_failure.is_none());
        assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
    }

    /// The intake's second port call is the source's read. The failed read stores its failure, so the state
    /// moved and the pump takes the failed source up again at once.
    #[test]
    fn a_read_that_failed_through_the_wrapper_is_made_again_at_the_next_step() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("a1"));
        let mut pump = always();
        rig.engine.grant(A, 1, Grant::FailBefore);
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Acted),
            "SourceUnreadable is a refusal"
        );
        assert!(rig.engine.unused().is_empty(), "the read met its grant");
        let failed = rig.shared.world.snapshot().cursor(source(0)).cloned();
        assert!(failed.expect("the cursor").last_failure.is_some());
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        let snapshot = rig.shared.world.snapshot();
        assert_eq!(snapshot.sources()[&source(0)].stored, 1);
        let cursor = snapshot.cursor(source(0)).expect("the cursor");
        assert!(cursor.last_failure.is_none());
    }

    #[test]
    fn a_held_source_is_left_out_and_the_other_source_is_taken() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("a1"));
        rig.shared.world.push(1, arrival("b1"));
        let mut pump = always();
        let calls = rig.engine.seen();
        let calls = calls
            .iter()
            .filter(|entry| matches!(entry, Seen::Before(A, _)));
        let next = u32::try_from(calls.count()).expect("a small count");
        rig.engine.grant(A, next, Grant::FailBefore);
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Acted),
            "an Unavailable intake is a classified attempt"
        );
        let (_, kind, value) = rig.decisions()[0];
        assert_eq!((kind, value >> 32), (super::PUMP, 2), "two candidates");
        let failed = usize::try_from(value & 0xffff_ffff).expect("an ordinal");
        let other = 1 - failed;
        let stored = |rig: &crate::world::testing::Rig| {
            let snapshot = rig.shared.world.snapshot();
            [0, 1].map(|ordinal| snapshot.sources()[&source(ordinal)].stored)
        };
        assert_eq!(stored(&rig), [0, 0], "the failed read stored nothing");
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        let (_, kind, value) = rig.decisions()[2];
        let lone = (1 << 32) | u64::try_from(other).expect("an ordinal");
        assert_eq!(
            (kind, value),
            (super::PUMP, lone),
            "the held source is no candidate"
        );
        assert_eq!(stored(&rig)[other], 1);
        assert_eq!(stored(&rig)[failed], 0);
        assert_eq!(
            pump.step(&mut slot),
            Ok(Did::Acted),
            "the other source's commit releases the held attempt"
        );
        assert_eq!(stored(&rig), [1, 1]);
        assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
        let seen = rig.engine.seen();
        let marked = seen.iter().filter_map(|entry| match entry {
            Seen::Start(_, Verb::Intake(marked), _) => Some(marked.clone()),
            _ => None,
        });
        assert_eq!(
            marked.collect::<Vec<_>>(),
            [failed, other, failed].map(source),
            "each intake's mark names the source it reads"
        );
    }
}
