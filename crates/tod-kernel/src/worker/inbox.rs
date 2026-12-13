use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::records::{CorrelationId, Event, EventId, EventStatus, Key, Task, TaskState};
use tod_core::verbs::{DueWait, SettleOutcome, Settlement};

use super::{TakeIn, Worker};
use crate::{Kernel, KernelError, Plan};

impl Worker {
    /// `take_in` calls `intake` and reads one pending page per source, in list order, before it settles the due
    /// waits that `next_work` lists. After an `intake` error, `take_in` still reads the source's pending page.
    /// After a `records_with` error, `take_in` preserves the source's cursor and continues to the next source.
    ///
    /// Each source scan starts at the first page and advances in key order.
    pub fn take_in(&mut self) -> TakeIn {
        let mut done = TakeIn::default();
        let page = self.limits.page;
        for (source, scan) in &mut self.sources {
            if let Ok(outcome) = self.kernel.intake(source, page.get()) {
                done.stored += outcome.stored.len();
            }
            let store = &self.kernel.ports.record_store;
            let (after, left) = match scan {
                Some((after, left)) => (Some(&*after), *left),
                None => {
                    let summary = store.pending_event_summary(source);
                    let pages = summary.map(|summary| summary.count().div_ceil(page.get()));
                    (None, pages.unwrap_or(usize::MAX))
                }
            };
            let entry = IndexEntry::PendingSource(source.clone());
            let Ok(rows) = store.records_with(&entry, after, page) else {
                continue;
            };
            *scan = match rows.last() {
                Some(last) if rows.len() == page.get() && left > 1 => {
                    Some((last.record().key(), left - 1))
                }
                _ => None,
            };
            for row in rows {
                if let Record::Event(event) = row.into_record() {
                    take_event(&self.kernel, &event, &mut done);
                }
            }
        }
        if let Ok(work) = self.kernel.next_work(page) {
            for due in work.due {
                settle_due(&self.kernel, &due, &mut done);
            }
        }
        done
    }
}

fn take_event(kernel: &Kernel, event: &Event, done: &mut TakeIn) {
    match (event.task, event.correlation_id) {
        (None, None) => {
            if matches!(kernel.bind(event.id), Ok(Some(_))) {
                done.bound += 1;
            }
        }
        (bound, Some(id)) => {
            let Ok(task) = kernel.bind(event.id) else {
                return;
            };
            if bound.is_none() && task.is_some() {
                done.bound += 1;
            }
            drop(settle(kernel, id, Settlement::Completion(event.id), done));
        }
        (Some(_), None) => {
            if retire(kernel, event.id) == Ok(true) {
                done.retired += 1;
            }
        }
    }
}

fn settle(
    kernel: &Kernel,
    id: CorrelationId,
    settlement: Settlement,
    done: &mut TakeIn,
) -> Result<SettleOutcome, KernelError> {
    if matches!(settlement, Settlement::Completion(_)) {
        done.offered += 1;
    }
    let answer = kernel.settle_wait(id, settlement);
    if answer == Ok(SettleOutcome::Settled) {
        done.settled += 1;
    }
    answer
}

/// `settle_due` offers `Timeout` when a completion offer returns `NotFound`, `NotCorrelated` or `WrongTask`.
fn settle_due(kernel: &Kernel, due: &DueWait, done: &mut TakeIn) {
    let answer = settle(kernel, due.correlation_id, due.offer, done);
    let unmatched = matches!(
        answer,
        Err(KernelError::NotFound(_) | KernelError::NotCorrelated | KernelError::WrongTask)
    );
    if matches!(due.offer, Settlement::Completion(_)) && unmatched {
        drop(settle(
            kernel,
            due.correlation_id,
            Settlement::Timeout,
            done,
        ));
    }
}

/// `retire` marks a `Pending` bound event `Handled` only when `correlation_id` is `None` and the bound task is
/// `Cancelled`. Each attempt rereads both rows. The unfenced commit conditions the event update on both
/// versions.
fn retire(kernel: &Kernel, event: EventId) -> Result<bool, KernelError> {
    kernel.attempt(|| {
        let Some((mut held, version)) = kernel.load::<Event>(&Key::Event(event))? else {
            return Ok(Plan::Done(false));
        };
        let (EventStatus::Pending, Some(task), None) =
            (held.status, held.task, held.correlation_id)
        else {
            return Ok(Plan::Done(false));
        };
        let key = Key::Task(task);
        let Some((owner, task_version)) = kernel.load::<Task>(&key)? else {
            return Ok(Plan::Done(false));
        };
        if owner.state != TaskState::Cancelled {
            return Ok(Plan::Done(false));
        }
        held.status = EventStatus::Handled;
        let commit = Transaction::new()
            .put(Record::Event(held), Expect::Version(version))
            .check(key, Expect::Version(task_version));
        Ok(Plan::Commit(commit, true))
    })
}
