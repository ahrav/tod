use std::collections::{BTreeMap, BTreeSet};
use std::sync::{MutexGuard, PoisonError};

use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, TRANSACTION_BOUND, TaskRow, Transaction,
};
use tod_core::records::{Event, EventStatus, Key, Task, TaskId, Wait, WaitState};

use crate::tasks::{End, ONE};
use crate::{Kernel, KernelError, Plan, unavailable, unpack};

const GROUP: PageLimit = PageLimit::new(TRANSACTION_BOUND - 1).expect("a group beside one check");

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

    /// `broke` is `true` only where its own read shows the row undecoded: an absent row and a failed read show nothing.
    pub(crate) fn broke(&self, task: TaskId) -> bool {
        matches!(self.task_row(task), Ok(Some(TaskRow::Undecoded { .. })))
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

    /// `holds_work` returns whether an open wait or a pending event names `task` while its row, read last, does not decode.
    fn holds_work(&self, task: TaskId) -> Result<bool, KernelError> {
        let (store, entry) = (&self.ports.record_store, IndexEntry::PendingEventTask(task));
        let waits = store.open_waits_of_task(task, None, ONE);
        let bound = || store.records_with(&entry, None, ONE).map_err(unavailable);
        let idle = waits.map_err(unavailable)?.is_empty() && bound()?.is_empty();
        let sound = matches!(self.task_row(task)?, Some(TaskRow::Sound(_)));
        Ok(!idle && !sound)
    }

    /// Plans one group of the act that sets `task` aside: the cancel of its open waits, and behind the last of them the
    /// move of its bound pending events to `Handled`. Each group checks that the row stands undecoded at `version`, and
    /// the last plan reads it again.
    pub(crate) fn aside(&self, task: TaskId, version: u64) -> Result<Plan<End>, KernelError> {
        let read = || Transaction::new().check(Key::Task(task), Expect::Undecoded(version));
        if let Plan::Commit(waits, _) = self.cancel_open_waits(read(), task)? {
            return Ok(Plan::Commit(waits, End::InPart));
        }
        let (store, entry) = (&self.ports.record_store, IndexEntry::PendingEventTask(task));
        let (mut group, mut after, mut last, mut left) = (read(), None, false, false);
        while !last && group.puts().is_empty() {
            let page = store.records_with(&entry, after.as_ref(), GROUP);
            let page = page.map_err(unavailable)?;
            last = page.len() < GROUP.get();
            for row in page {
                let (mut event, version) = unpack::<Event>(row)?;
                after = Some(Key::Event(event.id));
                // Invariant I3: a completion stays pending until its wait is settled.
                if let Some(id) = event.correlation_id {
                    let wait = self.load::<Wait>(&Key::Wait(id))?;
                    if wait.is_none_or(|(wait, _)| wait.state == WaitState::Open) {
                        left = true;
                        continue;
                    }
                }
                event.status = EventStatus::Handled;
                group = group.put(Record::Event(event), Expect::Version(version));
            }
        }
        if !group.puts().is_empty() {
            return Ok(Plan::Commit(group, End::InPart));
        }
        let row = self.task_row(task)?;
        if !matches!(row, Some(TaskRow::Undecoded { version: now, .. }) if now == version) {
            return Ok(Plan::Retry);
        }
        let whole = (!left).then_some(Plan::Done(End::SetAside));
        whole.ok_or(KernelError::NotCorrelated)
    }
}
