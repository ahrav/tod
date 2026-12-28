use tod_core::ports::record_store::{Expect, Guard, Record, TRANSACTION_BOUND, Transaction};
use tod_core::records::{Event, EventId, Key, Serves, Task, TaskId, Wait};

use crate::entries::{self, Place};
use crate::gate::expect_of;
use crate::tasks::completes;
use crate::{Kernel, KernelError, Plan};

impl Kernel {
    /// The task `event` is bound to, or `None` for an event that stays unbound. The binding, a new task and the
    /// new task's first trace entry land in one commit with the event, and a new task is stored `exposed`, since
    /// its event is untrusted content it took in. A completion binds to its wait's task only where the event's
    /// compartment is the wait's; otherwise it stays unbound and nothing is committed.
    ///
    /// Before it creates a task, `bind` reads the store's scope and then walks the event's scope chain, ahead of
    /// the mint and of the store's clock. The chain is paused while the store's scope holds a pause time, or
    /// while the walk resolves the whole chain and a scope of it holds one; on a chain the walk cannot resolve,
    /// the store's pause alone counts. The attempt that reads a paused chain leaves the event `Pending` and
    /// unbound, draws nothing and writes nothing. Otherwise the commit checks every row the walk read, at its
    /// version or as absent, and the store's scope, so a pause that lands between the reads and the commit fails
    /// it and the next attempt reads the store and the chain again; the failed attempt may have drawn its id.
    /// An attempt whose guards and three puts exceed `TRANSACTION_BOUND` answers `TooLarge` before the mint,
    /// drawing nothing, once the rows it read and the event still hold their versions, and plans again
    /// otherwise. An event that names a task and a completion read no pause.
    pub fn bind(&self, event: EventId) -> Result<Option<TaskId>, KernelError> {
        self.bind_event(event).map(|(task, _)| task)
    }

    /// Returns `(task, true)` only when this call committed the event's binding.
    pub(crate) fn bind_event(&self, event: EventId) -> Result<(Option<TaskId>, bool), KernelError> {
        self.attempt(self.bind_plan(event))
    }

    /// `bind_events` counts every event in a successfully committed group and each individually processed event
    /// for which `bind_event` returns `Ok((_, true))`. See
    /// `docs/decisions/586-a-page-s-unbound-events-are-bound-by-joined-commits.md`.
    pub(crate) fn bind_events(&self, mut events: &[EventId]) -> usize {
        let bind = |&event: &EventId| usize::from(matches!(self.bind_event(event), Ok((_, true))));
        let singly = |events: &[EventId]| events.iter().map(bind).sum::<usize>();
        let mut bound = 0;
        while events.len() > 1 {
            let (mut group, mut alone, mut rest) = (Vec::new(), None, events);
            let joined = self.attempt(|| {
                let mut transaction = Transaction::new();
                (group, alone, rest) = (Vec::new(), None, events);
                while let (None, [event, later @ ..]) = (alone, rest) {
                    match self.bind_plan(*event)() {
                        Ok(Plan::Done(_)) => {}
                        Ok(Plan::Commit(bind, _)) => {
                            if !join(&mut transaction, &bind) {
                                break;
                            }
                            group.push(*event);
                        }
                        Ok(Plan::Retry) | Err(_) => alone = Some(*event),
                    }
                    rest = later;
                }
                if group.is_empty() {
                    return Ok(Plan::Done(()));
                }
                Ok(Plan::Commit(transaction, ()))
            });
            bound += joined.map_or_else(|_| singly(&group), |()| group.len());
            bound += singly(alone.as_slice());
            events = rest;
        }
        bound + singly(events)
    }

    /// `bind_events` combines plans from multiple `bind_plan` calls into one transaction.
    fn bind_plan(
        &self,
        event: EventId,
    ) -> impl Fn() -> Result<Plan<(Option<TaskId>, bool)>, KernelError> {
        move || {
            let (mut stored, version) = self.fetch::<Event>(Key::Event(event))?;
            if let Some(task) = stored.task {
                return Ok(Plan::Done((Some(task), false)));
            }
            let mut transaction = Transaction::new();
            let task = if let Some(correlation) = stored.correlation_id {
                match self.load::<Wait>(&Key::Wait(correlation))? {
                    Some((wait, _)) if completes(&stored, &wait).is_ok() => wait.task,
                    _ => return Ok(Plan::Done((None, false))),
                }
            } else {
                let store = self.load_store_scope()?;
                let mut rows = Vec::new();
                if self
                    .judged_chain(store.as_ref(), stored.scope, &mut rows)?
                    .paused
                {
                    return Ok(Plan::Done((None, false)));
                }
                if rows.len() + 3 > TRANSACTION_BOUND {
                    rows.push((Key::Event(event), Some(version)));
                    if !self.unchanged(&rows)? {
                        return Ok(Plan::Retry);
                    }
                    return Err(KernelError::TooLarge);
                }
                for (key, version) in rows {
                    transaction = transaction.check(key, expect_of(version));
                }
                let serves = stored
                    .subjects
                    .first()
                    .map_or(Serves::Goal, |&subject| Serves::Finding(subject));
                let id = self.mint(TaskId::mint)?;
                let (scope, compartment) = (stored.scope, stored.compartment);
                let at = self.now()?;
                let mut new = Task::new(id, serves, scope, compartment, at);
                new.exposed = true;
                transaction = transaction.put(Record::Task(new), Expect::Absent);
                let place = Place {
                    task: id,
                    scope,
                    compartment,
                };
                transaction = entries::put_first(transaction, place, event, at);
                id
            };
            stored.task = Some(task);
            let transaction = transaction.put(Record::Event(stored), Expect::Version(version));
            Ok(Plan::Commit(transaction, (Some(task), true)))
        }
    }
}

/// If adding `bind` to a non-empty `joined` would exceed `TRANSACTION_BOUND`, `join` returns `false` and preserves
/// `joined`. An empty `joined` takes any `bind`, so each pass of the loop in `bind_events` shortens `events`.
fn join(joined: &mut Transaction, bind: &Transaction) -> bool {
    let held = joined.guards();
    let new = |guard: &&Guard| !held.contains(guard);
    let guards: Vec<_> = bind.guards().iter().filter(new).cloned().collect();
    if !joined.is_empty() && joined.len() + guards.len() + bind.puts().len() > TRANSACTION_BOUND {
        return false;
    }
    let mut next = std::mem::take(joined);
    for guard in guards {
        next = match guard {
            Guard::Check(key, expect) => next.check(key, expect),
            Guard::Fence(task, token) => next.fence(task, token),
        };
    }
    for put in bind.puts() {
        next = next.put(put.record().clone(), put.expect());
    }
    *joined = next;
    true
}
