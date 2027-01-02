use std::collections::{BTreeMap, BTreeSet};
use std::sync::{MutexGuard, PoisonError};

use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, TRANSACTION_BOUND, TaskRow, Transaction,
};
use tod_core::records::{Event, EventStatus, Key, Task, TaskId};

use crate::tasks::Ended;
use crate::{Kernel, KernelError, Plan, unavailable, unpack};

/// `decoded` returns `None` for `TaskRow::Undecoded`, so a walk passes that row by.
pub(crate) fn decoded(row: TaskRow) -> Result<Option<(Task, u64)>, KernelError> {
    match row {
        TaskRow::Sound(row) => unpack(row).map(Some),
        TaskRow::Undecoded { .. } => Ok(None),
    }
}

impl Kernel {
    fn noted(&self) -> MutexGuard<'_, BTreeMap<TaskId, bool>> {
        let noted = self.undecoded.lock();
        noted.unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note_undecoded<'a>(&self, rows: impl IntoIterator<Item = &'a TaskRow>) {
        for row in rows {
            if let TaskRow::Undecoded { id, .. } = row {
                self.noted().entry(*id).or_default();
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

    /// `undecoded` looks again at each task whose stored body a read of this kernel met undecoded, and returns those with
    /// work that waits. It lets an id go at `Ok(false)` of `holds_work`. An `Err` leaves the id and its mark as they stand.
    #[must_use]
    pub fn undecoded(&self) -> BTreeSet<TaskId> {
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

    /// `holds_work` returns `false` for a row that decodes, and otherwise whether `plan_aside` finds a wait or an event.
    fn holds_work(&self, task: TaskId) -> Result<bool, KernelError> {
        let version = match self.task_row(task)? {
            Some(TaskRow::Sound(_)) => return Ok(false),
            Some(TaskRow::Undecoded { version, .. }) => version,
            None => 0,
        };
        let plan = self.plan_aside(task, version)?;
        Ok(matches!(plan, Plan::Commit(..)))
    }

    /// Plans one group of the act that sets `task` aside: the cancel of its open waits, and behind the last of them the
    /// move of its bound pending events to `Handled`. Each group checks that the task's row stands at `version`.
    pub(crate) fn plan_aside(
        &self,
        task: TaskId,
        version: u64,
    ) -> Result<Plan<Ended>, KernelError> {
        let read = || Transaction::new().check(Key::Task(task), Expect::Version(version));
        if let Plan::Commit(waits, _) = self.cancel_open_waits(read(), task)? {
            return Ok(Plan::Commit(waits, Ended::InPart));
        }
        let (store, entry) = (&self.ports.record_store, IndexEntry::PendingEventTask(task));
        let events = store.records_with(&entry, None, PageLimit::MAX);
        let mut group = read();
        for row in events
            .map_err(unavailable)?
            .into_iter()
            .take(TRANSACTION_BOUND - 1)
        {
            let (mut event, version) = unpack::<Event>(row)?;
            event.status = EventStatus::Handled;
            group = group.put(Record::Event(event), Expect::Version(version));
        }
        if group.puts().is_empty() {
            return Ok(Plan::Done(Ended::SetAside));
        }
        Ok(Plan::Commit(group, Ended::InPart))
    }
}
