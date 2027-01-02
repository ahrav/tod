use std::collections::{BTreeMap, BTreeSet};
use std::sync::{MutexGuard, PoisonError};

use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, RecordKind, TRANSACTION_BOUND, TaskRow, Transaction,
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

/// The tasks whose bodies `note_undecoded` met undecoded.
#[derive(Debug, Default)]
pub(crate) struct Noted {
    /// `true` once `undecoded` found work that waits on the task.
    marks: BTreeMap<TaskId, bool>,
    /// The id that `undecoded` looked at last.
    last: Option<TaskId>,
}

impl Kernel {
    fn noted(&self) -> MutexGuard<'_, Noted> {
        let noted = self.undecoded.lock();
        noted.unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note_undecoded<'a>(&self, rows: impl IntoIterator<Item = &'a TaskRow>) {
        for row in rows {
            if let TaskRow::Undecoded { id, .. } = row {
                self.noted().marks.entry(*id).or_default();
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

    /// `undecoded` looks again at the tasks whose stored bodies a read of this kernel met undecoded, and returns each that is
    /// marked as holding work. It looks at one id at least and ends its looks once `ended` answers `true`. The next call
    /// begins behind the last id looked at, round the set. An id goes at `Ok(false)` of `holds_work`. An `Err`, and an id
    /// that this call did not reach, leave the mark as it stands.
    #[must_use]
    pub fn undecoded(&self, ended: impl Fn() -> bool) -> BTreeSet<TaskId> {
        let noted = self.noted();
        let ids = noted.marks.keys().copied();
        let (behind, ahead): (Vec<_>, Vec<_>) = ids.partition(|id| Some(*id) <= noted.last);
        drop(noted);
        for task in ahead.into_iter().chain(behind) {
            let work = self.holds_work(task);
            let mut noted = self.noted();
            noted.last = Some(task);
            match work {
                Ok(true) => drop(noted.marks.insert(task, true)),
                Ok(false) => drop(noted.marks.remove(&task)),
                Err(_) => {}
            }
            drop(noted);
            if ended() {
                break;
            }
        }
        let noted = self.noted();
        let held = noted.marks.iter().filter(|(_, held)| **held);
        held.map(|(task, _)| *task).collect()
    }

    /// `holds_work` returns whether an open wait or a pending event names `task` while its row, read last, is absent or does
    /// not decode. It makes at most three reads: an open wait leaves out the read of the events.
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
    /// the last plan reads it again. A pending event of `task` is `FormLevel`, ahead of any commit, where the store takes no
    /// put of an event. An open wait of `task` that `WaitTask` lists and `OpenWaitTask` leaves out is `WaitOpen`, ahead of the
    /// first event.
    pub(crate) fn aside(&self, task: TaskId, version: u64) -> Result<Plan<End>, KernelError> {
        let (store, entry) = (&self.ports.record_store, IndexEntry::PendingEventTask(task));
        if !store.takes(RecordKind::Event) {
            let pending = store.records_with(&entry, None, ONE);
            if !pending.map_err(unavailable)?.is_empty() {
                return Err(KernelError::FormLevel);
            }
        }
        let read = || Transaction::new().check(Key::Task(task), Expect::Undecoded(version));
        if let Plan::Commit(waits, _) = self.cancel_open_waits(read(), task)? {
            return Ok(Plan::Commit(waits, End::InPart));
        }
        let stands = || {
            let undecoded = |row| matches!(row, Some(TaskRow::Undecoded { version: now, .. }) if now == version);
            self.task_row(task).map(undecoded)
        };
        let look = self.visit_rows(&IndexEntry::WaitTask(task), |row| {
            let (wait, _) = unpack::<Wait>(row)?;
            let open = wait.state == WaitState::Open;
            if open {
                Err(KernelError::WaitOpen)
            } else {
                Ok(())
            }
        });
        if look == Err(KernelError::WaitOpen) {
            let listed = || store.open_waits_of_task(task, None, ONE);
            if !stands()? || !listed().map_err(unavailable)?.is_empty() {
                return Ok(Plan::Retry);
            }
        }
        look?;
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
        if !stands()? {
            return Ok(Plan::Retry);
        }
        let whole = (!left).then_some(Plan::Done(End::SetAside));
        whole.ok_or(KernelError::WaitUnsettled)
    }
}
