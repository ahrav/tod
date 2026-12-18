use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::CancelRule::WithTask;
use tod_core::records::Trigger::CompletionEvent;
use tod_core::records::{CorrelationId, EventId, TaskState, Timestamp, WaitState};
use tod_core::verbs::{SettleOutcome, Settlement, WaitRequest};

use super::Recovery;
use super::verdict::{Facts, Judge};
use super::world::{Missed, START, TAKE, World, arrival, draw};
use crate::serve::setup::{self, STALE_AFTER_MS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub early: bool,
    pub completion_first: bool,
    pub deadline_ms: u64,
    pub correlation: u128,
}

impl Schedule {
    pub fn draw(draws: &dyn Entropy) -> Self {
        Self {
            early: draw(draws, 2) == 1,
            completion_first: draw(draws, 2) == 1,
            deadline_ms: 1 + draw(draws, STALE_AFTER_MS),
            correlation: draws.next_u128(),
        }
    }
}

pub(super) fn script(
    world: &mut World,
    judge: &mut Judge,
    schedule: &Schedule,
    recovery: Recovery,
    facts: &mut Facts,
) -> Result<(), Missed> {
    let correlation = CorrelationId::mint(START, schedule.correlation).ok_or(Missed)?;
    let played = recovery == Recovery::Played;
    let early = schedule.early && played;
    let (registered_as, first) = match (early, played) {
        (true, _) => (WaitState::Completed, WaitState::Completed),
        (false, true) => (WaitState::Open, WaitState::Cancelled),
        (false, false) => (WaitState::Open, WaitState::Open),
    };
    world.observe(judge)?;
    let event = taken(world, judge, "trigger", None)?;
    let task = world.kernel.bind(event)?.ok_or(Missed)?;
    world.observe(judge)?;
    let lease = world.kernel.claim(task)?;
    world.observe(judge)?;
    let completion = match early {
        true => Some(taken(world, judge, "completion", Some(correlation))?),
        false => None,
    };
    let deadline =
        Timestamp::from_millis(Clock::now(&*world.clock).as_millis() + schedule.deadline_ms);
    let request = WaitRequest::new(correlation, CompletionEvent, deadline, WithTask);
    facts.missed |= world.kernel.register_wait(&lease, request)? != registered_as;
    world.observe(judge)?;
    let mut settled = 0;
    if played {
        world.kernel.cancel_task(task)?;
        world.observe(judge)?;
        let held = judge.last().and_then(|last| last.task(task));
        let fenced = held.is_some_and(|held| held.fencing_token > lease.token);
        facts.missed |= !fenced || held.map(|held| held.state) != Some(TaskState::Cancelled);
        for completion_now in [schedule.completion_first, !schedule.completion_first] {
            let settlement = match (completion_now, completion) {
                (true, Some(id)) => Settlement::Completion(id),
                (true, None) => {
                    Settlement::Completion(taken(world, judge, "completion", Some(correlation))?)
                }
                (false, _) => {
                    world.clock.set(deadline);
                    Settlement::Timeout
                }
            };
            let outcome = world.kernel.settle_wait(correlation, settlement)?;
            settled += usize::from(matches!(outcome, SettleOutcome::AlreadySettled(_)));
            facts.missed |= outcome != SettleOutcome::AlreadySettled(first);
            facts.unseen = settled != 2;
            world.observe(judge)?;
        }
    }
    let stored = judge.last().and_then(|last| last.wait(correlation));
    facts.missed |= stored.map(|wait| wait.state) != Some(first);
    Ok(())
}

pub(super) fn taken(
    world: &mut World,
    judge: &mut Judge,
    key: &str,
    correlation: Option<CorrelationId>,
) -> Result<EventId, Missed> {
    let arrival = match correlation {
        Some(id) => arrival(key)?.with_correlation_id(id),
        None => arrival(key)?,
    };
    world.append(&arrival)?;
    world.observe(judge)?;
    let took = world.kernel.intake(&setup::source(), TAKE);
    world.observe(judge)?;
    let [id] = took?.stored[..] else {
        return Err(Missed);
    };
    let found = world.stored(judge, &arrival)?;
    found.filter(|found| *found == id).ok_or(Missed)
}
