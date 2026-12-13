use std::collections::BTreeSet;

use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, Record, Transaction, Versioned, index_entries,
};
use tod_core::records::{
    CorrelationId, Event, EventId, EventStatus, Key, Position, Task, TaskState, Wait,
};
use tod_core::verbs::{IntakeOutcome, SettleOutcome, Settlement};

use super::{TakeIn, Worker};
use crate::tasks::Reach;
use crate::{Kernel, KernelError, Plan, unpack};
use KernelError::{Contended, NotCorrelated, NotFound, Unavailable, WrongTask};

impl Worker {
    /// If the due walk fails, `take_in` preserves the observed completion.
    pub fn take_in(&mut self) -> TakeIn {
        let mut done = TakeIn::default();
        let page = self.limits.page;
        let mut deferred = BTreeSet::new();
        for (source, scan) in &mut self.sources {
            let mut intake = IntakeOutcome::new(Vec::new(), 0, Position::START);
            let _ = self.kernel.intake_into(source, page.get(), &mut intake);
            done.stored += intake.stored.len();
            let store = &self.kernel.ports.record_store;
            let after = scan.as_ref().map(|(key, _)| key);
            let left = match scan.as_ref() {
                Some((_, left)) if *left > 0 => Some(*left),
                _ => store
                    .pending_event_summary(source)
                    .ok()
                    .map(|s| s.count().div_ceil(page.get())),
            };
            let entry = IndexEntry::PendingSource(source.clone());
            let rows = match store.records_with(&entry, after, page) {
                Ok(rows) if in_contract(&rows, &entry, after, page) => rows,
                _ => continue,
            };
            *scan = match rows.last() {
                Some(last) if rows.len() == page.get() && left.is_none_or(|left| left > 1) => {
                    Some((last.record().key(), left.map_or(0, |left| left - 1)))
                }
                _ => None,
            };
            for row in rows {
                if let Record::Event(event) = row.record() {
                    deferred.extend(take_event(&self.kernel, event, &mut done));
                }
            }
        }
        let stale = self
            .completion_after
            .take_if(|(id, _)| deferred.contains(id));
        let _ = self.settle_due_page(&deferred, stale.map(|(id, _)| id), &mut done);
        done
    }

    fn settle_due_page(
        &mut self,
        deferred: &BTreeSet<CorrelationId>,
        stale: Option<CorrelationId>,
        done: &mut TakeIn,
    ) -> Result<(), KernelError> {
        let page = self.limits.page;
        let store = &self.kernel.ports.record_store;
        let index = DueIndex::OpenWaitDeadline;
        let rows = store
            .records_due(index, self.kernel.now()?, self.due_after.as_ref(), page)
            .map_err(crate::unavailable)?;
        let last = rows.len() < page.get();
        for row in rows {
            let (wait, _) = unpack::<Wait>(row)?;
            let id = wait.correlation_id;
            let mut after = match self.completion_after.take() {
                Some((held, event)) if held == id => Some(event),
                _ => None,
            };
            let skip = deferred.contains(&id);
            if stale != Some(id) {
                match self.kernel.completion_of(&wait, Reach::Resume(&mut after)) {
                    Ok(None) if let Some(next) = after => {
                        self.completion_after = Some((id, next));
                        return Ok(());
                    }
                    Ok(hit) if !skip => {
                        let result = hit.map(|(e, _)| {
                            settle(&self.kernel, id, Settlement::Completion(e.id), done)
                        });
                        if matches!(
                            result,
                            None | Some(Err(NotFound(_) | NotCorrelated | WrongTask))
                        ) {
                            let _ = settle(&self.kernel, id, Settlement::Timeout, done);
                        }
                    }
                    _ => {}
                }
            }
            self.due_after = Some((wait.deadline, Key::Wait(id)));
        }
        if last {
            self.due_after = None;
            self.completion_after = None;
        }
        Ok(())
    }
}

/// Take-in skips the entire `records_with` page and preserves the cursor if the page violates the store
/// contract.
fn in_contract(
    rows: &[Versioned],
    entry: &IndexEntry,
    after: Option<&Key>,
    page: PageLimit,
) -> bool {
    let mut last = after.cloned();
    rows.len() <= page.get()
        && rows.iter().all(|row| {
            let key = row.record().key();
            let rises = crate::advances(last.as_ref(), &key).is_ok();
            last = Some(key);
            rises && index_entries(row.record()).contains(entry)
        })
}

fn take_event(kernel: &Kernel, event: &Event, done: &mut TakeIn) -> Option<CorrelationId> {
    if event.correlation_id.is_none() && event.task.is_some() {
        done.retired += usize::from(retire(kernel, event.id) == Ok(true));
        return None;
    }
    match kernel.bind_event(event.id) {
        Ok((_, bound)) => done.bound += usize::from(bound),
        Err(Contended | Unavailable) => return event.correlation_id,
        Err(_) => return None,
    }
    let id = event.correlation_id?;
    let answer = settle(kernel, id, Settlement::Completion(event.id), done);
    matches!(answer, Err(Contended | Unavailable)).then_some(id)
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
        if owner.state != TaskState::Cancelled || !owner.is_well_formed() {
            return Ok(Plan::Done(false));
        }
        held.status = EventStatus::Handled;
        let commit = Transaction::new()
            .put(Record::Event(held), Expect::Version(version))
            .check(key, Expect::Version(task_version));
        Ok(Plan::Commit(commit, true))
    })
}
