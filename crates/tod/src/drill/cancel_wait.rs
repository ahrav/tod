use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::CancelRule::WithTask;
use tod_core::records::Trigger::CompletionEvent;
use tod_core::records::{
    CorrelationId, EventId, EventStatus, Key, TaskState, Timestamp, WaitState,
};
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
    draws: &dyn Entropy,
    recovery: Recovery,
    facts: &mut Facts,
) -> Result<(), Missed> {
    let schedule = Schedule::draw(draws);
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
    facts.missed |= judge.last().and_then(|last| last.event(event)?.task) != Some(task);
    let lease = world.kernel.claim(task)?;
    world.observe(judge)?;
    let completion = early.then(|| taken(world, judge, "completion", Some(correlation)));
    let completion = completion.transpose()?;
    let deadline =
        Timestamp::from_millis(Clock::now(&*world.clock).as_millis() + schedule.deadline_ms);
    let request = WaitRequest::new(correlation, CompletionEvent, deadline, WithTask);
    facts.missed |= world.kernel.register_wait(&lease, request)? != registered_as;
    world.observe(judge)?;
    let wait = |j: &Judge| {
        j.last()?
            .wait(correlation)
            .map(|w| (w.state, w.task, w.deadline))
    };
    let held = |judge: &Judge| judge.last()?.task(task).map(|t| (t.state, t.fencing_token));
    let row = |judge: &Judge| judge.last()?.records().get(&Key::Task(task)).cloned();
    facts.missed |= wait(judge) != Some((registered_as, task, deadline));
    let offered = |judge: &Judge, id: EventId| {
        let event = judge.last()?.event(id)?;
        Some((event.status, event.task))
    };
    let handled = Some((EventStatus::Handled, Some(task)));
    facts.missed |= completion.is_some_and(|id| offered(judge, id) != handled);
    let mut settled = 0;
    if played {
        facts.missed |= held(judge) != Some((TaskState::Running, lease.token));
        world.kernel.cancel_task(task)?;
        world.observe(judge)?;
        let (cancelled, kept) = (held(judge), row(judge));
        let fenced = cancelled.is_some_and(|(_, token)| token > lease.token);
        facts.missed |= !fenced || cancelled.map(|(state, _)| state) != Some(TaskState::Cancelled);
        facts.missed |= wait(judge) != Some((first, task, deadline));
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
            facts.missed |= row(judge) != kept;
            if let Settlement::Completion(id) = settlement {
                facts.missed |= offered(judge, id) != handled;
            }
        }
    }
    facts.missed |= wait(judge) != Some((first, task, deadline));
    facts.missed |= judge.last().map(|last| last.waits().count()) != Some(1);
    Ok(())
}

fn taken(
    world: &mut World,
    judge: &mut Judge,
    key: &str,
    correlation: Option<CorrelationId>,
) -> Result<EventId, Missed> {
    taken_in(world, judge, key, correlation, false)
}

/// When `read_error` is true, `taken_in` calls `world.observe(judge)` on the post-failure state before
/// propagating the intake error.
pub(super) fn taken_in(
    world: &mut World,
    judge: &mut Judge,
    key: &str,
    correlation: Option<CorrelationId>,
    read_error: bool,
) -> Result<EventId, Missed> {
    let arrival = match correlation {
        Some(id) => arrival(key)?.with_correlation_id(id),
        None => arrival(key)?,
    };
    world.append(&arrival)?;
    world.observe(judge)?;
    let took = world.kernel.intake(&setup::source(), TAKE);
    if read_error || took.is_ok() {
        world.observe(judge)?;
    }
    let took = took?;
    let ([id], 0) = (&took.stored[..], took.duplicates) else {
        return Err(Missed);
    };
    let found = world.stored(judge, &arrival)?;
    found.filter(|found| found == id).ok_or(Missed)
}
