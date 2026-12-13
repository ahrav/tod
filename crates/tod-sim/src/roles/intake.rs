//! The pump and probe role steps: `intake` and `intake_health`.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::{Key, SourceCursor, SourceId, Timestamp, WorkerId};

use crate::ports::{Verb, hold};
use crate::report::Failure;
use crate::roles::{Class, Did, Role, attempt, classify};
use crate::slot::{Attempt, SlotContext};
use crate::world::World;

/// The decision kind of the pump's pick: the candidate count and the chosen source's fixture ordinal.
pub const PUMP: u16 = 0x0201;
/// The decision kind of the pump's batch: the drawn batch size.
pub const BATCH: u16 = 0x0202;
/// The decision kind of the probe's pick: the candidate count and the chosen source's fixture ordinal.
pub const PROBE: u16 = 0x0400;

/// Row 8's witness: a judged probe with the store's time at the source's staleness bound and no failure stored.
pub const ROW_8_AT_BOUND: &str = "row8.at_bound";
/// Row 8's witness: a judged probe one millisecond past the source's staleness bound with no failure stored.
pub const ROW_8_PAST_BOUND: &str = "row8.past_bound";
/// The witness of I5.f: a judged probe inside the staleness bound of a source whose cursor holds a failure.
pub const PROBE_FAILURE_STORED: &str = "probe.failure_stored";

/// The run's count of applied commits and the store's time at the probe slot's last probe of each source, by
/// fixture ordinal. The probe step writes it, and a pump's hold reads it.
pub(crate) type LastProbes = Arc<Mutex<BTreeMap<usize, (u64, Timestamp)>>>;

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
            match ctx.call(verb, None, |kernel| kernel.intake(&source, max)) {
                Ok(_) => Ok(None),
                Err(error) => classify(&error, false).map(Some),
            }
        })
    }
}

/// `intake_health` on one of `sources`, fixture ordinals, where the run's count of applied commits or the
/// store's time differs from what the slot's worker saw at its last probe of that source answered other than
/// `Contended`. A probe answered `Contended` stays in the slot's attempt memory on the stamp it ended on, and
/// the source is a candidate again once that stamp moves: a commit, a move of the store's time, a push or the
/// change of phase. `Probe::new` sorts `sources` and drops repeats, so the candidates stand in fixture order,
/// and the step takes one by a draw on the slot's workload stream. The pick is recorded under `PROBE`. The step reads the count through the slot context, so it decides alike with the oracle on and
/// off. For a judged probe of a source whose cursor holds no failure it counts `ROW_8_AT_BOUND` with the
/// store's time at the staleness bound, the good check or the cursor's creation plus `stale_after_ms`, and
/// `ROW_8_PAST_BOUND` one millisecond past it; for a judged probe of a source whose cursor holds a failure it
/// counts `PROBE_FAILURE_STORED` with the store's time at or before that bound. A refill gives a fresh worker,
/// which has probed nothing.
pub struct Probe {
    sources: Vec<usize>,
    worker: Option<WorkerId>,
    /// What the worker saw at its last probe of each source. A hold that waits for a probe shares it.
    pub(crate) seen: LastProbes,
}

impl Probe {
    #[must_use]
    pub fn new(mut sources: Vec<usize>) -> Self {
        sources.sort_unstable();
        sources.dedup();
        Self {
            sources,
            worker: None,
            seen: LastProbes::default(),
        }
    }
}

impl Role for Probe {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if self.worker != Some(ctx.worker()) {
            self.worker = Some(ctx.worker());
            hold(&self.seen, "the probe's last reads").clear();
        }
        let now = (ctx.applied(), ctx.world().store_time());
        let mut candidates = Vec::new();
        let last = hold(&self.seen, "the probe's last reads").clone();
        for &ordinal in &self.sources {
            let key = Attempt("probe", ordinal, 0);
            if last.get(&ordinal) != Some(&now) && !ctx.tried(key) {
                candidates.push((ordinal, (ordinal, key)));
            }
        }
        let Some((ordinal, key)) = ctx.pick(PROBE, candidates) else {
            return Ok(Did::Idle);
        };
        let source = ctx.world().fixture().sources[ordinal].source.clone();
        let seen = &self.seen;
        attempt(ctx, key, |ctx| {
            let class = match ctx.probe(&source) {
                Ok((_, judged)) => {
                    if judged {
                        count_bound(ctx, &source);
                    }
                    None
                }
                Err(error) => Some(classify(&error, false)?),
            };
            // After `Class::Contended`, `ctx.tried` blocks the probe while its attempt key stays marked.
            if class != Some(Class::Contended) {
                hold(seen, "the probe's last reads").insert(ordinal, now);
            }
            Ok(class)
        })
    }
}

/// The cursor of `source` as the store holds it, read through the world's host handle.
#[must_use]
pub fn cursor(world: &World, source: &SourceId) -> Option<SourceCursor> {
    let row = world
        .host()
        .record_store()
        .get(&Key::SourceCursor(source.clone()));
    let row = row.expect("the in-memory store answers every read");
    match row.map(|row| row.record().clone()) {
        Some(Record::SourceCursor(cursor)) => Some(cursor),
        _ => None,
    }
}

/// Counts the witnesses of a judged probe of `source`, from its cursor as the store holds it after the probe,
/// which moved neither the store nor its time: `PROBE_FAILURE_STORED` where the cursor holds a failure, else
/// row 8's two.
fn count_bound(ctx: &mut SlotContext, source: &SourceId) {
    let Some(cursor) = cursor(ctx.world(), source) else {
        return;
    };
    let since = cursor.checked_at.unwrap_or(cursor.created_at).as_millis();
    let Some(bound) = since.checked_add(cursor.stale_after_ms) else {
        return;
    };
    let at = ctx.world().store_time().as_millis();
    if cursor.last_failure.is_some() {
        if at <= bound {
            ctx.count(PROBE_FAILURE_STORED);
        }
    } else if at == bound {
        ctx.count(ROW_8_AT_BOUND);
    } else if bound.checked_add(1) == Some(at) {
        ctx.count(ROW_8_PAST_BOUND);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{FencingToken, IntakeFailure, Key, Position, SourceCursor, TaskId};
    use tod_core::verbs::Lease;

    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::ports::intake::COMMIT_BOUND;

    use super::Pump;
    use crate::ports::Verb;
    use crate::ports::scripted::Seen;
    use crate::roles::{Did, Role};
    use crate::seed::below;
    use crate::world::testing::{A, START, arrival, rig, source};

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

    use crate::roles::fixture::always;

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

    /// One pump step over `arrivals` deliveries of source 0 with `batch`: the stored count and the recorded
    /// values. The step draws twice from the slot's stream, the pick's draw and the batch's draw, whatever the
    /// range.
    fn stored_after_one_step(
        batch: std::ops::RangeInclusive<usize>,
        arrivals: usize,
    ) -> (usize, Vec<u64>) {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        for ordinal in 0..arrivals {
            rig.shared.world.push(0, arrival(&format!("k{ordinal}")));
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
        let reference = InMemoryEntropy::new(u64::from(A.0));
        for _ in 0..2 {
            let _ = reference.next_u128();
        }
        assert_eq!(
            slot.draw(u64::MAX),
            below(&reference, u64::MAX),
            "the step takes the pick's draw and the batch's draw and no other"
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
        let reference = InMemoryEntropy::new(u64::from(A.0));
        let drawn = below(&reference, 2);
        assert_eq!(
            u64::try_from(chosen).expect("an ordinal"),
            drawn,
            "the draw indexes the sources in fixture order"
        );
        let _ = below(&reference, 1);
        assert_eq!(
            slot.draw(u64::MAX),
            below(&reference, u64::MAX),
            "the step draws for its pick and its batch and no other"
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

    #[test]
    fn the_batch_is_at_least_one_and_at_most_the_range_end() {
        assert_eq!(stored_after_one_step(0..=0, 5), (1, vec![1 << 32, 1]));
        assert_eq!(stored_after_one_step(3..=3, 5), (3, vec![1 << 32, 3]));
        let (stored, values) = stored_after_one_step(std::ops::RangeInclusive::new(4, 2), 5);
        assert_eq!(stored, 2, "an inverted range takes its end");
        assert_eq!(values, [1 << 32, 2]);
    }

    /// The slot's stream gives the pick's draw, then the batch's draw below the range's length.
    #[test]
    fn the_batch_is_the_range_start_plus_one_draw_below_the_range_length() {
        let mut draws = Vec::new();
        for (batch, length) in [(1..=2, 2), (2..=4, 3), (1..=1000, 1000)] {
            let reference = InMemoryEntropy::new(u64::from(A.0));
            let _ = below(&reference, 1);
            let draw = below(&reference, length);
            draws.push(draw);
            let drawn = *batch.start() + usize::try_from(draw).expect("fits");
            let (stored, values) = stored_after_one_step(batch, 5);
            assert_eq!(stored, drawn.min(5), "five deliveries stand at the source");
            assert_eq!(values, [1 << 32, u64::try_from(drawn).expect("fits")]);
        }
        assert!(
            draws[..2].iter().any(|&draw| draw > 0),
            "the draws the first two cases used tell the range's end from its start: {draws:?}"
        );
    }

    /// A batch one above the commit bound reaches the intake verb whole: one pump step stores it, in the
    /// kernel's chunks, and records it under `BATCH`.
    #[test]
    fn a_batch_above_the_commit_bound_is_stored_by_one_step() {
        use crate::ports::{Keys, Method, Outcome};
        use tod_core::records::Key;

        let wide = COMMIT_BOUND + 1;
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        for ordinal in 0..=wide {
            rig.shared.world.push(0, arrival(&format!("k{ordinal}")));
        }
        let mut pump = Pump {
            batch: wide..=wide,
            hold: Box::new(|_| false),
        };
        assert_eq!(pump.step(&mut slot), Ok(Did::Acted));
        let stored = rig.shared.world.snapshot().sources()[&source(0)].stored;
        assert_eq!(stored, wide, "the whole batch, not one commit's bound");
        let values: Vec<u64> = rig.decisions().iter().map(|&(_, _, value)| value).collect();
        assert_eq!(values, [1 << 32, u64::try_from(wide).expect("fits")]);
        let seen = rig.engine.seen();
        let intakes = seen
            .iter()
            .filter(|entry| matches!(entry, Seen::Start(A, Verb::Intake(marked), _) if *marked == source(0)))
            .count();
        assert_eq!(intakes, 1, "one intake verb takes the batch");
        let chunks: Vec<usize> = seen
            .iter()
            .filter_map(|entry| match entry {
                Seen::After(A, call, Outcome::Done) if call.method == Method::Commit => {
                    match &call.keys {
                        Keys::Puts(keys) => Some(
                            keys.iter()
                                .filter(|key| matches!(key, Key::Event(_)))
                                .count(),
                        ),
                        _ => None,
                    }
                }
                _ => None,
            })
            .filter(|&events| events > 0)
            .collect();
        assert_eq!(
            chunks,
            [COMMIT_BOUND, 1],
            "the kernel stores the batch in chunks of the commit bound"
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

    use super::{PROBE, PROBE_FAILURE_STORED, Probe, ROW_8_AT_BOUND, ROW_8_PAST_BOUND};
    use tod_core::records::Timestamp;

    fn probes(rig: &crate::world::testing::Rig) -> Vec<SourceIdOf> {
        let seen = rig.engine.seen();
        seen.iter()
            .filter_map(|entry| match entry {
                Seen::End(_, Verb::IntakeHealth(probed), Some(probe)) => {
                    Some((probed.clone(), probe.judged))
                }
                _ => None,
            })
            .collect()
    }

    type SourceIdOf = (tod_core::records::SourceId, bool);

    #[test]
    fn the_probe_checks_each_source_once_until_a_commit_applies_or_the_store_time_moves() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut probe = Probe::new(vec![0, 1]);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle), "both sources probed");
        let mut checked: Vec<_> = probes(&rig).into_iter().map(|(source, _)| source).collect();
        checked.sort();
        assert_eq!(checked, [source(0), source(1)]);
        rig.shared.world.push(0, arrival("k1"));
        assert_eq!(
            probe.step(&mut slot),
            Ok(Did::Idle),
            "a push moves neither the applied count nor the store's time"
        );
        let at = rig.shared.world.store_time();
        rig.shared
            .world
            .move_store(Timestamp::from_millis(at.as_millis() + 1));
        assert_eq!(
            probe.step(&mut slot),
            Ok(Did::Acted),
            "the store's time moved"
        );
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        assert_eq!(always().step(&mut slot), Ok(Did::Acted), "the pump commits");
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted), "a commit applied");
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        assert_eq!(probes(&rig).len(), 6);
        assert!(probes(&rig).iter().all(|&(_, judged)| judged));
        let picks = rig.decisions();
        let picks: Vec<_> = picks
            .iter()
            .filter(|&&(_, kind, _)| kind == PROBE)
            .collect();
        assert_eq!(picks.len(), 6, "each probe records its pick");
        assert_eq!(picks[0].2 >> 32, 2, "two candidates at the first pick");
        assert_eq!(picks[1].2 >> 32, 1, "one candidate at the second");
    }

    #[test]
    fn a_refilled_worker_probes_again_on_unchanged_state() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut probe = Probe::new(vec![0]);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        slot.refill(0);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted), "a fresh worker");
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
    }

    /// Probes source 0 with the store's time `past` milliseconds past its staleness bound, from the cursor's
    /// creation, and returns the slot's counts of row 8's two witnesses.
    fn bound_witnesses(past: i64, failed: bool, nested_move: bool) -> (u64, u64) {
        let (at, beyond, _) = probe_witnesses(past, failed, nested_move);
        (at, beyond)
    }

    /// `bound_witnesses` with the slot's count of `PROBE_FAILURE_STORED` as the third value.
    fn probe_witnesses(past: i64, failed: bool, nested_move: bool) -> (u64, u64, u64) {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let stale = rig.shared.world.fixture().sources[0].stale_after_ms;
        let start = rig.shared.world.store_time().as_millis();
        if failed {
            let reason = PortError::new(PortErrorKind::Unavailable, "a failed read");
            let at = rig.shared.world.store_time();
            cursor(&rig.shared.world, |cursor| {
                cursor.last_failure = Some(IntakeFailure::new(at, reason))
            });
        }
        let bound = (start + stale).checked_add_signed(past).expect("a time");
        rig.shared.world.move_store(Timestamp::from_millis(bound));
        if nested_move {
            let world = std::sync::Arc::clone(&rig.shared.world);
            rig.engine.nest(A, 1, move || {
                world.move_store(Timestamp::from_millis(bound + 1));
            });
        }
        let mut probe = Probe::new(vec![0]);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        let count = |name| slot.counters().get(name).copied().unwrap_or(0);
        (
            count(ROW_8_AT_BOUND),
            count(ROW_8_PAST_BOUND),
            count(PROBE_FAILURE_STORED),
        )
    }

    /// A judged probe of a source whose cursor holds a failure counts `PROBE_FAILURE_STORED` with the store's
    /// time at or before the staleness bound, and nothing past it. A probe of a source with no stored failure
    /// and a probe that is not judged count nothing.
    #[test]
    fn a_judged_probe_of_a_failed_source_counts_up_to_its_staleness_bound() {
        assert_eq!(probe_witnesses(-1, true, false), (0, 0, 1));
        assert_eq!(probe_witnesses(0, true, false), (0, 0, 1), "at the bound");
        assert_eq!(probe_witnesses(1, true, false), (0, 0, 0), "past the bound");
        assert_eq!(probe_witnesses(-1, false, false), (0, 0, 0), "no failure");
        assert_eq!(
            probe_witnesses(-2, true, true),
            (0, 0, 0),
            "the store's time moved inside the call to one millisecond before the bound: not judged"
        );
    }

    /// After a good read at `read_at`, the bound runs from the cursor's check time and no longer from its
    /// creation.
    #[test]
    fn row_8_counts_from_the_good_check_once_a_read_stored_one() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let stale = rig.shared.world.fixture().sources[0].stale_after_ms;
        let created = rig.shared.world.store_time().as_millis();
        let read_at = created + 500;
        rig.shared.world.move_store(Timestamp::from_millis(read_at));
        rig.shared.world.push(0, arrival("k1"));
        assert_eq!(always().step(&mut slot), Ok(Did::Acted), "a good read");
        let mut probe = Probe::new(vec![0]);
        let count =
            |slot: &crate::slot::SlotContext, name| slot.counters().get(name).copied().unwrap_or(0);
        for (at, witnesses) in [
            (created + stale, (0, 0)),
            (read_at + stale, (1, 0)),
            (read_at + stale + 1, (1, 1)),
        ] {
            rig.shared.world.move_store(Timestamp::from_millis(at));
            assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
            let counted = (count(&slot, ROW_8_AT_BOUND), count(&slot, ROW_8_PAST_BOUND));
            assert_eq!(counted, witnesses, "at {at}");
        }
    }

    #[test]
    fn a_judged_probe_counts_row_8_at_the_bound_and_one_millisecond_past_it() {
        assert_eq!(bound_witnesses(0, false, false), (1, 0));
        assert_eq!(bound_witnesses(1, false, false), (0, 1));
        assert_eq!(bound_witnesses(-1, false, false), (0, 0));
        assert_eq!(bound_witnesses(2, false, false), (0, 0));
        assert_eq!(bound_witnesses(0, true, false), (0, 0), "a stored failure");
        assert_eq!(bound_witnesses(1, true, false), (0, 0), "a stored failure");
        assert_eq!(
            bound_witnesses(0, false, true),
            (0, 0),
            "the store's time moved inside the call, so the probe is not judged"
        );
    }

    /// Each plan of `intake_health` makes five port calls: the cursor's read, the store's time, the pending
    /// summary, the store's time and the cursor's read again. A nested step ahead of each of the eight last reads
    /// puts both sources' cursors again, so the probe answers `Contended`; the first also moves the store clock
    /// where `moved` holds.
    fn contend(rig: &crate::world::testing::Rig, moved: bool) {
        let first = crate::roles::fixture::before_calls(rig, A);
        for plan in 0..8 {
            let world = Arc::clone(&rig.shared.world);
            rig.engine.nest(A, first + 5 * plan + 4, move || {
                for ordinal in [0, 1] {
                    let key = Key::SourceCursor(source(ordinal));
                    crate::world::testing::put_again(&world, &key);
                }
                if moved && plan == 0 {
                    world.move_store(crate::roles::fixture::past(world.store_time()));
                }
            });
        }
    }

    fn picks(rig: &crate::world::testing::Rig) -> Vec<u64> {
        let decisions = rig.decisions();
        let picks = decisions.iter().filter(|&&(_, kind, _)| kind == PROBE);
        picks.map(|&(_, _, value)| value).collect()
    }

    /// A probe answered `Contended` in the fault phase is held, with no pick, until the stamp moves; the
    /// liveness phase moves it, and a second `Contended` answer holds it on the liveness stamp, where the
    /// run's not-live check reads it. A retry that succeeds leaves nothing held.
    #[test]
    fn a_contended_probe_is_held_until_the_phase_moves_and_then_probes_again() {
        for again in [true, false] {
            let rig = rig();
            let mut slot = rig.slot(A, 0);
            let mut probe = Probe::new(vec![0]);
            contend(&rig, false);
            assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
            assert!(
                rig.engine.unused().is_empty(),
                "each plan met a moved cursor"
            );
            assert_eq!(slot.held_contended().len(), 1, "answered Contended");
            assert_eq!(probe.step(&mut slot), Ok(Did::Idle), "held on its stamp");
            assert_eq!(picks(&rig).len(), 1, "a held probe records no pick");
            slot.set_phase(crate::slot::Phase::Liveness);
            if again {
                contend(&rig, false);
            }
            assert_eq!(probe.step(&mut slot), Ok(Did::Acted), "the phase moved");
            assert_eq!(picks(&rig).len(), 2);
            let held = slot.held_contended().len();
            assert_eq!(held, usize::from(again), "again: {again}");
            assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        }
    }

    /// `Probe::new` sorts and deduplicates its list: `[1, 0, 1]` gives the pick of `[0, 1]`, two candidates in
    /// fixture order indexed by the slot stream's first draw.
    #[test]
    fn the_probe_picks_among_its_sorted_distinct_sources_by_the_first_draw() {
        let reference = InMemoryEntropy::new(u64::from(A.0));
        let drawn = below(&reference, 2);
        for list in [vec![0, 1], vec![1, 0, 1]] {
            let rig = rig();
            let mut slot = rig.slot(A, 0);
            let mut probe = Probe::new(list.clone());
            assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
            assert_eq!(picks(&rig), [(2 << 32) | drawn], "{list:?}");
            let probed: Vec<_> = probes(&rig).into_iter().map(|(source, _)| source).collect();
            let ordinal = usize::try_from(drawn).expect("an ordinal");
            assert_eq!(probed, [source(ordinal)], "{list:?}");
        }
    }

    /// A `Contended` probe whose call moved the store clock leaves the other source the one candidate, and the
    /// liveness phase probes the held source once on the state the call ended on. The list's repeat and order
    /// leave two candidates in fixture order.
    #[test]
    fn a_contended_probe_over_a_moved_state_leaves_the_other_source_and_runs_in_liveness() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let mut probe = Probe::new(vec![1, 0, 1]);
        contend(&rig, true);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty());
        assert_eq!(slot.held_contended().len(), 1);
        assert_eq!(picks(&rig)[0] >> 32, 2, "two candidates");
        let held = picks(&rig)[0] & 0xffff_ffff;
        let other = 1 - held;
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted), "the other source");
        assert_eq!(picks(&rig)[1], (1 << 32) | other, "one candidate");
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        assert_eq!(picks(&rig).len(), 2, "the held probe records no pick");
        slot.set_phase(crate::slot::Phase::Liveness);
        assert_eq!(probe.step(&mut slot), Ok(Did::Acted));
        assert_eq!(
            picks(&rig)[2],
            (1 << 32) | held,
            "one candidate, the held one"
        );
        assert_eq!(probe.step(&mut slot), Ok(Did::Idle));
        assert!(slot.held_contended().is_empty());
    }
}
