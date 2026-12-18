use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::records::{Alert, Key, NoteId, Timestamp};
use tod_core::verbs::HealthState;
use tod_kernel::StandingAlert;

use super::Recovery;
use super::verdict::{Facts, Judge};
use super::world::{Missed, TAKE, World, arrival, draw};
use crate::serve::setup::{self, STALE_AFTER_MS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub intervals: Vec<u64>,
    pub burst: usize,
}

impl Schedule {
    pub fn draw(draws: &dyn Entropy) -> Self {
        let checks = 2 + draw(draws, 3);
        let interval = |_| 1 + draw(draws, STALE_AFTER_MS);
        let intervals = (0..checks).map(interval).collect();
        let burst = 1 + draw(draws, 8) as usize;
        Self { intervals, burst }
    }
}

pub(super) fn script(
    world: &mut World,
    judge: &mut Judge,
    draws: &dyn Entropy,
    recovery: Recovery,
    facts: &mut Facts,
) -> Result<(), Missed> {
    let (schedule, played) = (Schedule::draw(draws), recovery == Recovery::Played);
    let source = setup::source();
    world.observe(judge)?;
    for interval in &schedule.intervals {
        world.clock.advance(*interval);
        facts.missed |= reading(world, judge)? != HealthState::Quiet;
        world.kernel.intake(&source, TAKE)?;
        world.observe(judge)?;
        facts.missed |= world.cursor()?.checked_at != Some(Clock::now(&*world.clock));
    }
    let (cursor, checked) = (world.cursor()?, Clock::now(&*world.clock));
    let bound = checked.as_millis() + STALE_AFTER_MS;
    for n in 0..schedule.burst {
        world.append(&arrival(&format!("burst-{n}"))?)?;
        world.observe(judge)?;
    }
    world.clock.set(Timestamp::from_millis(bound));
    facts.missed |= reading(world, judge)? != HealthState::Quiet;
    facts.missed |= !raise(world, judge)?.is_empty();
    world.clock.set(Timestamp::from_millis(bound + 1));
    let stale = reading(world, judge)? == HealthState::Stale;
    let expected = Alert::StaleIntake {
        source: source.clone(),
        onset: Timestamp::from_millis(bound),
    };
    let id = expected.id().ok_or(Missed)?;
    let at = Timestamp::from_millis(bound + 1);
    let note = expected.note(cursor.scope, cursor.compartment, at);
    let unrecorded = StandingAlert::new(expected.clone(), false);
    let key = Key::SourceCursor(source.clone());
    let cursor_row = |judge: &Judge| judge.last()?.records().get(&key).cloned();
    let before = cursor_row(judge);
    facts.missed |= !world.kernel.status()?.alerts.contains(&unrecorded);
    world.observe(judge)?;
    facts.missed |= cursor_row(judge) != before;
    let raised = raise(world, judge)?;
    let rows = judge.last().ok_or(Missed)?.records();
    let row = rows.get(&Key::Note(id)).cloned();
    facts.missed |= row.as_ref().map(Versioned::record) != note.map(Record::Note).as_ref();
    let before = cursor_row(judge);
    let alerts = world.kernel.status()?.alerts;
    let ours =
        |alert: &Alert| matches!(alert, Alert::StaleIntake { source: of, .. } if *of == source);
    let listed = alerts.iter().filter(|held| ours(&held.alert)).count();
    facts.unseen = !(stale && raised.len() == 1 && listed == 1);
    facts.missed |= raised != [id] || !alerts.contains(&StandingAlert::new(expected, true));
    world.observe(judge)?;
    facts.missed |= cursor_row(judge) != before;
    world.clock.set(Timestamp::from_millis(bound + 2));
    facts.missed |= !raise(world, judge)?.is_empty();
    if played {
        let took = world.kernel.intake(&source, TAKE)?;
        facts.missed |= took.stored.len() != schedule.burst || took.duplicates != 0;
        world.observe(judge)?;
        for n in 0..schedule.burst {
            let found = world.stored(judge, &arrival(&format!("burst-{n}"))?)?;
            facts.missed |= !found.is_some_and(|id| took.stored.contains(&id));
        }
    }
    facts.missed |= !raise(world, judge)?.is_empty();
    let after = [HealthState::Stale, HealthState::Busy][usize::from(played)];
    facts.missed |= reading(world, judge)? != after;
    let rows = judge.last().ok_or(Missed)?.records();
    let notes = rows.keys().filter(|key| matches!(key, Key::Note(_)));
    facts.missed |= !notes.eq([&Key::Note(id)]) || rows.get(&Key::Note(id)) != row.as_ref();
    Ok(())
}

fn raise(world: &World, judge: &mut Judge) -> Result<Vec<NoteId>, Missed> {
    let raised = world.kernel.raise_alerts(&setup::source())?;
    world.observe(judge)?;
    Ok(raised)
}

pub(super) fn reading(world: &World, judge: &mut Judge) -> Result<HealthState, Missed> {
    let source = setup::source();
    let answer = world.kernel.intake_health(&source)?;
    judge.health(&source, &answer);
    world.observe(judge)?;
    Ok(answer.state)
}
