use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::Record;
use tod_core::records::{Alert, Timestamp};
use tod_core::verbs::HealthState;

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
    for n in 0..schedule.burst {
        world.append(&arrival(&format!("burst-{n}"))?)?;
        world.observe(judge)?;
    }
    let cursor = world.cursor()?;
    let bound = cursor.checked_at.unwrap_or(cursor.created_at).as_millis() + STALE_AFTER_MS;
    world.clock.set(Timestamp::from_millis(bound));
    facts.missed |= reading(world, judge)? != HealthState::Quiet;
    facts.missed |= !world.kernel.raise_alerts(&source)?.is_empty();
    world.observe(judge)?;
    world.clock.set(Timestamp::from_millis(bound + 1));
    let stale = reading(world, judge)? == HealthState::Stale;
    let raised = world.kernel.raise_alerts(&source)?;
    world.observe(judge)?;
    let alerts = world.kernel.status()?.alerts;
    let ours =
        |alert: &Alert| matches!(alert, Alert::StaleIntake { source: of, .. } if *of == source);
    let listed = alerts.iter().filter(|held| ours(&held.alert)).count();
    world.observe(judge)?;
    facts.unseen = !(stale && raised.len() == 1 && listed == 1);
    world.clock.set(Timestamp::from_millis(bound + 2));
    facts.missed |= !world.kernel.raise_alerts(&source)?.is_empty();
    world.observe(judge)?;
    if recovery == Recovery::Played {
        let took = world.kernel.intake(&source, TAKE)?;
        facts.missed |= took.stored.len() != schedule.burst;
        world.observe(judge)?;
    }
    let again = world.kernel.raise_alerts(&source)?;
    facts.missed |= !again.is_empty();
    world.observe(judge)?;
    let after = if recovery == Recovery::Played {
        HealthState::Busy
    } else {
        HealthState::Stale
    };
    facts.missed |= reading(world, judge)? != after;
    let rows = judge.last().ok_or(Missed)?.records().values();
    let notes = rows
        .filter(|row| matches!(row.record(), Record::Note(_)))
        .count();
    facts.missed |= notes != 1;
    Ok(())
}

fn reading(world: &World, judge: &mut Judge) -> Result<HealthState, Missed> {
    let source = setup::source();
    let answer = world.kernel.intake_health(&source)?;
    world.observe(judge)?;
    judge.health(&source, &answer);
    Ok(answer.state)
}
