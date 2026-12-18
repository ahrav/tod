use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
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
        let intervals = (0..checks)
            .map(|_| 1 + draw(draws, STALE_AFTER_MS))
            .collect();
        let burst = 1 + draw(draws, 8) as usize;
        Self { intervals, burst }
    }
}

pub(super) fn script(
    world: &mut World,
    judge: &mut Judge,
    schedule: &Schedule,
    recovery: Recovery,
    facts: &mut Facts,
) -> Result<(), Missed> {
    let source = setup::source();
    world.observe(judge)?;
    for interval in &schedule.intervals {
        world.clock.advance(*interval);
        facts.missed |= reading(world, judge)? != HealthState::Quiet;
        world.kernel.intake(&source, TAKE)?;
        world.observe(judge)?;
    }
    let checked = Clock::now(&*world.clock);
    facts.missed |= world.cursor()?.checked_at != Some(checked);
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
    let raised = raise(world, judge)?;
    let alerts = world.kernel.status()?.alerts;
    let ours =
        |alert: &Alert| matches!(alert, Alert::StaleIntake { source: of, .. } if *of == source);
    let listed = alerts.iter().filter(|held| ours(&held.alert)).count();
    facts.unseen = !(stale && raised.len() == 1 && listed == 1);
    facts.missed |= raised != [id] || !alerts.contains(&StandingAlert::new(expected, true));
    world.observe(judge)?;
    world.clock.set(Timestamp::from_millis(bound + 2));
    facts.missed |= !raise(world, judge)?.is_empty();
    if recovery == Recovery::Played {
        let took = world.kernel.intake(&source, TAKE)?;
        facts.missed |= took.stored.len() != schedule.burst;
        world.observe(judge)?;
        for n in 0..schedule.burst {
            facts.missed |= world
                .stored(judge, &arrival(&format!("burst-{n}"))?)?
                .is_none();
        }
    }
    facts.missed |= !raise(world, judge)?.is_empty();
    let after = if recovery == Recovery::Played {
        HealthState::Busy
    } else {
        HealthState::Stale
    };
    facts.missed |= reading(world, judge)? != after;
    let last = judge.last().ok_or(Missed)?;
    let keys = last.records().keys();
    let notes = keys.filter(|key| matches!(key, Key::Note(_)));
    facts.missed |= !notes.eq([&Key::Note(id)]);
    Ok(())
}

fn raise(world: &World, judge: &mut Judge) -> Result<Vec<NoteId>, Missed> {
    let raised = world.kernel.raise_alerts(&setup::source())?;
    world.observe(judge)?;
    Ok(raised)
}

fn reading(world: &World, judge: &mut Judge) -> Result<HealthState, Missed> {
    let source = setup::source();
    let answer = world.kernel.intake_health(&source)?;
    world.observe(judge)?;
    judge.health(&source, &answer);
    Ok(answer.state)
}
