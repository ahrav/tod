use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Event, EventId, Key, Serves, Task, TaskId, Wait};

use crate::gate::expect_of;
use crate::tasks::completes;
use crate::{Kernel, KernelError, Plan};

impl Kernel {
    /// The task `event` is bound to, or `None` for an event that stays unbound. The binding and a new task
    /// land in one commit with the event, and a new task is stored `exposed`, since its event is untrusted
    /// content it took in. A completion binds to its wait's task only where the event's compartment is the
    /// wait's; otherwise it stays unbound and nothing is committed.
    ///
    /// Before it creates a task, `bind` reads the store's scope and then walks the event's scope chain, ahead of
    /// the mint and of the store's clock. A paused chain leaves the event `Pending` and unbound, draws nothing
    /// and writes nothing. Otherwise the commit checks every row the walk read, at its version or as absent, and
    /// the store's scope, so a pause that lands between the reads and the commit fails it and the next plan
    /// returns no task. An event that names a task and a completion read no pause.
    pub fn bind(&self, event: EventId) -> Result<Option<TaskId>, KernelError> {
        self.bind_event(event).map(|(task, _)| task)
    }

    /// Returns `(task, true)` only when this call committed the event's binding.
    pub(crate) fn bind_event(&self, event: EventId) -> Result<(Option<TaskId>, bool), KernelError> {
        self.attempt(|| {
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
                let store = self.store_scope()?;
                let mut rows = Vec::new();
                if self
                    .judged_chain(store.as_ref(), stored.scope, &mut rows)?
                    .paused
                {
                    return Ok(Plan::Done((None, false)));
                }
                for (key, version) in rows {
                    transaction = transaction.check(key, expect_of(version));
                }
                let serves = stored
                    .subjects
                    .first()
                    .map_or(Serves::Goal, |&subject| Serves::Finding(subject));
                let id = self.mint(TaskId::mint)?;
                let mut new = Task::new(id, serves, stored.scope, stored.compartment, self.now()?);
                new.exposed = true;
                transaction = transaction.put(Record::Task(new), Expect::Absent);
                id
            };
            stored.task = Some(task);
            let transaction = transaction.put(Record::Event(stored), Expect::Version(version));
            Ok(Plan::Commit(transaction, (Some(task), true)))
        })
    }
}
