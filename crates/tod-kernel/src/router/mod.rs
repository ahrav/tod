use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Event, EventId, Key, Serves, Task, TaskId, Wait};

use crate::{Kernel, KernelError, Plan};

impl Kernel {
    /// The task `event` is bound to, or `None` for an event that stays unbound. The binding and a new task
    /// land in one commit with the event, and the new task is stored `exposed`, since it took the event in. A
    /// correlated event binds to its wait's task only where the two share a compartment; an event of another
    /// compartment than its wait's stays unbound and commits nothing.
    pub fn bind(&self, event: EventId) -> Result<Option<TaskId>, KernelError> {
        self.attempt(|| {
            let (mut stored, version) = self.fetch::<Event>(Key::Event(event))?;
            if let Some(task) = stored.task {
                return Ok(Plan::Done(Some(task)));
            }
            let mut transaction = Transaction::new();
            let task = if let Some(correlation) = stored.correlation_id {
                match self.load::<Wait>(&Key::Wait(correlation))? {
                    Some((wait, _)) if wait.compartment == stored.compartment => wait.task,
                    Some(_) | None => return Ok(Plan::Done(None)),
                }
            } else {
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
            Ok(Plan::Commit(transaction, Some(task)))
        })
    }
}
