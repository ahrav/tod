use std::collections::BTreeMap;
use std::sync::{MutexGuard, PoisonError};

use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, TRANSACTION_BOUND, TaskRow, Transaction,
};
use tod_core::records::{Event, EventStatus, Key, Task, TaskId};

use crate::tasks::ONE;
use crate::{Kernel, KernelError, Plan, unavailable, unpack};

/// `note_undecoded` adds an id to `Kernel::undecoded` only while it holds fewer than `NOTED_TASKS` ids.
const NOTED_TASKS: usize = 4_096;

/// A commit of `plan_aside` holds one guard beside at most `GROUP` puts.
const GROUP: PageLimit =
    PageLimit::new(TRANSACTION_BOUND - 1).expect("63 lies inside the page bound");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    /// The task's body does not decode, so `cancel` left the row as it stands.
    SetAside,
}

/// `decoded` returns `None` for `TaskRow::Undecoded`, so a walk passes that row by.
pub(crate) fn decoded(row: TaskRow) -> Result<Option<(Task, u64)>, KernelError> {
    match row {
        TaskRow::Sound(row) => unpack(row).map(Some),
        TaskRow::Undecoded { .. } => Ok(None),
    }
}

impl Kernel {
    fn noted(&self) -> MutexGuard<'_, BTreeMap<TaskId, bool>> {
        self.undecoded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note_undecoded<'a>(&self, rows: impl IntoIterator<Item = &'a TaskRow>) {
        for row in rows {
            if let TaskRow::Undecoded { id, .. } = row {
                let mut noted = self.noted();
                if noted.len() < NOTED_TASKS {
                    noted.entry(*id).or_default();
                }
            }
        }
    }

    pub(crate) fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, KernelError> {
        let row = self.ports.record_store.task_row(task);
        let row = row.map_err(unavailable)?;
        self.note_undecoded(&row);
        Ok(row)
    }

    /// `load_decoded` returns `None` for a task with no row and for one whose body does not decode.
    pub(crate) fn load_decoded(&self, task: TaskId) -> Result<Option<(Task, u64)>, KernelError> {
        self.task_row(task)?.map_or(Ok(None), decoded)
    }

    /// `held_undecoded` looks at each noted id again. It removes an id when `holds_work` returns `Ok(false)` and marks it
    /// held at `Ok(true)`. An `Err` leaves the id and its mark as they stand. The answer lists the held ids.
    pub(crate) fn held_undecoded(&self) -> Vec<TaskId> {
        let noted: Vec<_> = self.noted().keys().copied().collect();
        for task in noted {
            match self.holds_work(task) {
                Ok(true) => drop(self.noted().insert(task, true)),
                Ok(false) => drop(self.noted().remove(&task)),
                Err(_) => {}
            }
        }
        let noted = self.noted();
        let held = noted.iter().filter(|(_, held)| **held);
        held.map(|(task, _)| *task).collect()
    }

    /// `holds_work` returns `false` for a row that decodes. For any other task it returns whether an open wait or a
    /// pending event names the task.
    fn holds_work(&self, task: TaskId) -> Result<bool, KernelError> {
        if let Some(TaskRow::Sound(_)) = self.task_row(task)? {
            return Ok(false);
        }
        let store = &self.ports.record_store;
        let waits = store.open_waits_of_task(task, None, ONE);
        if !waits.map_err(unavailable)?.is_empty() {
            return Ok(true);
        }
        let events = store.records_with(&IndexEntry::PendingEventTask(task), None, ONE);
        Ok(!events.map_err(unavailable)?.is_empty())
    }

    /// `cancel` sets a task aside when its stored body does not decode: it cancels the task's open waits and then marks
    /// each pending event bound to the task `Handled`. The task's row keeps its bytes and its version. Every other task
    /// goes to `cancel_task`.
    pub fn cancel(&self, task: TaskId) -> Result<CancelOutcome, KernelError> {
        loop {
            match self.attempt(|| self.plan_aside(task))? {
                Some(true) => return Ok(CancelOutcome::SetAside),
                Some(false) => break,
                None => {}
            }
        }
        self.cancel_task(task).map(|()| CancelOutcome::Cancelled)
    }

    /// Each planned commit checks the version of the task's row that the plan read. `Some(false)` says that the row
    /// decodes or is absent, `Some(true)` that no open wait and no pending event is left, and `None` that a group commits.
    fn plan_aside(&self, task: TaskId) -> Result<Plan<Option<bool>>, KernelError> {
        let Some(TaskRow::Undecoded { version, .. }) = self.task_row(task)? else {
            return Ok(Plan::Done(Some(false)));
        };
        let read = || Transaction::new().check(Key::Task(task), Expect::Version(version));
        if let Plan::Commit(waits, _) = self.cancel_open_waits(read(), task)? {
            return Ok(Plan::Commit(waits, None));
        }
        let (store, entry) = (&self.ports.record_store, IndexEntry::PendingEventTask(task));
        let events = store.records_with(&entry, None, GROUP);
        let mut group = read();
        for row in events.map_err(unavailable)? {
            let (mut event, version) = unpack::<Event>(row)?;
            event.status = EventStatus::Handled;
            group = group.put(Record::Event(event), Expect::Version(version));
        }
        if group.puts().is_empty() {
            return Ok(Plan::Done(Some(true)));
        }
        Ok(Plan::Commit(group, None))
    }
}

#[cfg(test)]
mod tests {
    use tod_core::ports::record_store::TaskRow;
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{TaskId, Timestamp, WorkerId};

    use super::NOTED_TASKS;
    use crate::Kernel;

    #[test]
    fn a_row_past_the_bound_is_not_noted_and_a_noted_one_keeps_its_mark() {
        let at = Timestamp::from_millis(1);
        let row = |draw: usize| TaskRow::Undecoded {
            id: TaskId::mint(at, draw as u128).expect("a task id"),
            version: 1,
        };
        let worker = WorkerId::mint(at, 1).expect("a worker id");
        let kernel = Kernel::new(InMemoryPorts::new(0).ports(), worker);
        let rows = Vec::from_iter((0..=NOTED_TASKS).map(row));
        kernel.note_undecoded(&rows[..1]);
        kernel.noted().values_mut().for_each(|held| *held = true);
        kernel.note_undecoded(&rows);
        let noted = kernel.noted();
        assert_eq!(noted.len(), NOTED_TASKS);
        assert_eq!(noted.values().filter(|held| **held).count(), 1);
    }
}
