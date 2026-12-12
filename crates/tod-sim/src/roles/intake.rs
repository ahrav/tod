//! The pump and probe role steps: `intake` and `intake_health`.

use std::ops::RangeInclusive;

use crate::ports::Verb;
use crate::report::Failure;
use crate::roles::{Did, Role, attempt, classify};
use crate::slot::{Attempt, SlotContext};

/// `intake` on a source that is unread, unacknowledged or failed, for a batch size drawn from `batch`. The step
/// rests while `hold` holds.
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
            let key = Attempt::new("pump", ordinal, 0);
            let log = &snapshot.sources()[&plan.source];
            let cursor = snapshot.cursor(plan.source.clone());
            let failed = cursor.is_some_and(|cursor| cursor.last_failure.is_some());
            let enabled = log.pushed.len() > log.stored || log.acked < log.stored || failed;
            if enabled && !ctx.tried(key) {
                candidates.push((key, plan.source.clone()));
            }
        }
        let Some(count) = u64::try_from(candidates.len())
            .ok()
            .filter(|&count| count > 0)
        else {
            return Ok(Did::Idle);
        };
        let pick = usize::try_from(ctx.draw(count)).expect("a draw below the count fits");
        let (key, source) = candidates.swap_remove(pick);
        let (low, high) = (*self.batch.start(), *self.batch.end());
        let span = u64::try_from(high - low).expect("a batch range fits in u64");
        let extra = usize::try_from(ctx.draw(span + 1)).expect("a draw inside the range fits");
        let max = low + extra;
        attempt(ctx, key, |ctx| {
            let verb = Verb::Intake(source.clone());
            if let Err(error) = ctx.call(verb, None, |kernel| kernel.intake(&source, max)) {
                classify(&error, false)?;
            }
            Ok(Did::Acted)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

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
        let snapshot = rig.shared.world.snapshot();
        let log = &snapshot.sources()[&source(0)];
        assert_eq!((log.pushed.len(), log.stored, log.acked), (3, 3, 3));
        assert_eq!(snapshot.events().count(), 3);
        assert_eq!(pump.step(&mut slot), Ok(Did::Idle));
    }
}
