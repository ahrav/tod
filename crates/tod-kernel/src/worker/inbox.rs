use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::records::{
    CorrelationId, Event, EventId, EventStatus, Key, Position, SourceId, Task, TaskState,
};
use tod_core::verbs::{DueWait, IntakeOutcome, SettleOutcome, Settlement};

use super::{TakeIn, Worker};
use crate::{Kernel, KernelError, Plan};

/// A source retains at most one pending page's transiently failed completion offers.
pub(super) type Retries = BTreeMap<SourceId, Vec<(CorrelationId, EventId)>>;

impl Worker {
    /// Scans at most one pending page per source in list order before settling due waits. A source retries
    /// failed completions before reading its next page. A transient failure defers the wait's due offer.
    pub fn take_in(&mut self) -> TakeIn {
        let mut done = TakeIn::default();
        let page = self.limits.page;
        let mut deferred = BTreeSet::new();
        for (source, scan) in &mut self.sources {
            let mut intake = IntakeOutcome::new(Vec::new(), 0, Position::START);
            let _ = self.kernel.intake_into(source, page.get(), &mut intake);
            done.stored += intake.stored.len();
            if let Some(failed) = self.retry.get_mut(source) {
                failed.retain(|&(id, event)| {
                    transient(settle(
                        &self.kernel,
                        id,
                        Settlement::Completion(event),
                        &mut done,
                    ))
                });
                if !failed.is_empty() {
                    deferred.extend(failed.iter().map(|&(id, _)| id));
                    continue;
                }
                self.retry.remove(source);
            }
            let store = &self.kernel.ports.record_store;
            let after = scan.as_ref().map(|(key, _)| key);
            let left = scan
                .as_ref()
                .map(|(_, left)| *left)
                .filter(|&left| left != 0)
                .or_else(|| {
                    store
                        .pending_event_summary(source)
                        .ok()
                        .map(|summary| summary.count().div_ceil(page.get()))
                });
            let entry = IndexEntry::PendingSource(source.clone());
            let Ok(rows) = store.records_with(&entry, after, page) else {
                continue;
            };
            *scan = match rows.last() {
                Some(last) if rows.len() == page.get() && left.is_none_or(|left| left > 1) => {
                    Some((last.record().key(), left.map_or(0, |left| left - 1)))
                }
                _ => None,
            };
            for row in rows {
                if let Record::Event(event) = row.into_record()
                    && let Some(id) = take_event(&self.kernel, &event, &mut done)
                {
                    self.retry
                        .entry(source.clone())
                        .or_default()
                        .push((id, event.id));
                    deferred.insert(id);
                }
            }
        }
        if let Ok(work) = self.kernel.next_work(page) {
            for due in work.due {
                if !deferred.contains(&due.correlation_id) {
                    settle_due(&self.kernel, &due, &mut done);
                }
            }
        }
        done
    }
}

fn transient<T>(answer: Result<T, KernelError>) -> bool {
    matches!(
        answer,
        Err(KernelError::Contended | KernelError::Unavailable)
    )
}

fn take_event(kernel: &Kernel, event: &Event, done: &mut TakeIn) -> Option<CorrelationId> {
    if event.correlation_id.is_none() && event.task.is_some() {
        done.retired += usize::from(retire(kernel, event.id) == Ok(true));
        return None;
    }
    match kernel.bind_event(event.id) {
        Ok((_, bound)) => done.bound += usize::from(bound),
        Err(KernelError::Contended | KernelError::Unavailable) => return event.correlation_id,
        Err(_) => return None,
    }
    event
        .correlation_id
        .filter(|&id| transient(settle(kernel, id, Settlement::Completion(event.id), done)))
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
    let (answer, bound) = kernel.settle_event(id, settlement)?;
    done.bound += usize::from(bound);
    done.settled += usize::from(answer == SettleOutcome::Settled);
    Ok(answer)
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
