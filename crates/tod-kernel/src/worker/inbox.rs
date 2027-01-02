use std::cell::Cell;
use std::collections::BTreeMap;

use tod_core::ports::record_store::{
    DueIndex, Expect, PageLimit, PendingEvent, Record, TaskRow, Transaction, Versioned,
};
use tod_core::records::{
    CorrelationId, Event, EventId, EventStatus, Key, Position, SourceId, TaskId, TaskState,
    Timestamp, Wait,
};
use tod_core::verbs::{IntakeOutcome, LEASE_TERM_MS, SANDBOX_TERM_MS, SettleOutcome, Settlement};

use super::{NOTED_WAITS, READ_ON_PAGES, TakeIn, WALK_PERIOD_MS, Worker};
use crate::intake::Taking;
use crate::leases::resting;
use crate::tasks::Reach;
use crate::{Kernel, KernelError, Plan, unpack};
use KernelError::{
    Contended, NotCorrelated, NotFound, PayloadMissing, SourceUnreadable, TooLarge, Unavailable,
    WrongTask,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ahead {
    Intake,
    Chunks,
    LaterChunks,
}

impl Worker {
    /// If the due walk fails, `take_in` preserves the observed completion. After the due walk, `take_in` attempts to
    /// read one page of open tool calls for parked tasks during an active walk, and starts a walk once
    /// `WALK_PERIOD_MS` of store time has passed since the short page that ended the last one. Between walks,
    /// `walk_open_calls` handles each wait marked `by_walk` unless the store's scope is paused.
    pub fn take_in(&mut self) -> TakeIn {
        let mut done = TakeIn::default();
        self.take(Ahead::Intake, &mut done);
        done
    }

    /// `take_chunks` attempts one chunk per source paired with a `Some` slot. `Ok(true)` keeps the slot open for
    /// another chunk; every other result clears it. `take_chunks` adds each chunk's stored event count to
    /// `done.stored` and returns the total count of stored events and duplicates across attempted chunks.
    pub(super) fn take_chunks(&mut self, open: &mut [Option<Taking>], done: &mut TakeIn) -> usize {
        let mut consumed = 0;
        for ((source, _), slot) in self.sources.iter().zip(open) {
            let Some(taking) = slot else { continue };
            let mut intake = IntakeOutcome::new(Vec::new(), 0, Position::START);
            let taken = taking.take(&self.kernel, source, &mut intake);
            keep_reached(&mut self.reached, source, &taken, &intake);
            if taken != Ok(true) {
                *slot = None;
            }
            done.stored += intake.stored.len();
            consumed += intake.stored.len() + intake.duplicates;
        }
        consumed
    }

    /// `take` skips each event with no `correlation_id` whose task is in `resting_set`. When it skips every row of a page and
    /// the source's `scan` stays set, `take` reads the source's next page only if `pages < READ_ON_PAGES`. `take` returns
    /// `false` when a pending page read fails or its page fails `in_contract`.
    /// `take` passes each page's unbound event IDs to `bind_events`.
    pub(super) fn take(&mut self, ahead: Ahead, done: &mut TakeIn) -> bool {
        let page = self.limits.page;
        let mut deferred = Vec::new();
        let known = |row: &PendingEvent| {
            goal_event_task(row).is_some_and(|task| self.resting_set.contains_key(&task))
        };
        let unbound = |row: &PendingEvent| row.task.is_none() && row.correlation_id.is_none();
        let (mut at, mut pages, mut all_read) = (0, 0, true);
        while let Some((source, scan)) = self.sources.get_mut(at) {
            if ahead == Ahead::Intake && pages == 0 {
                let mut intake = IntakeOutcome::new(Vec::new(), 0, Position::START);
                let taken = self.kernel.intake_into(source, page.get(), &mut intake);
                keep_reached(&mut self.reached, source, &taken, &intake);
                done.stored += intake.stored.len();
            }
            let store = &self.kernel.ports.record_store;
            let after = match scan {
                Some((Key::Event(id), _)) => Some(*id),
                _ => None,
            };
            let left = match scan.as_ref() {
                Some((_, left)) if *left > 0 => Some(*left),
                _ => store
                    .pending_event_summary(source)
                    .ok()
                    .map(|s| s.count().div_ceil(page.get())),
            };
            let rows = match store.pending_of(source, after, page) {
                Ok(rows) if in_contract(&rows, after.as_ref(), page, |row| Some(row.id)) => rows,
                _ => {
                    (at, pages, all_read) = (at + 1, 0, false);
                    continue;
                }
            };
            *scan = match rows.last() {
                Some(last) if rows.len() == page.get() && left.is_none_or(|left| left > 1) => {
                    Some((Key::Event(last.id), left.map_or(0, |left| left - 1)))
                }
                _ => None,
            };
            pages += 1;
            let mut read_on = scan.is_some() && pages < READ_ON_PAGES;
            let before = counts(done);
            let (fresh, rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(unbound);
            let fresh: Vec<_> = fresh.iter().map(|row| row.id).collect();
            read_on &= fresh.is_empty();
            done.bound += self.kernel.bind_events(&fresh);
            for row in rows.into_iter().filter(|row| !known(row)) {
                if let Some(task) = goal_event_task(&row) {
                    match retire(&self.kernel, row.id, task, self.taken_at) {
                        Ok(Retire::Retired) => done.retired += 1,
                        Ok(Retire::Left) => {}
                        Ok(Retire::Unclaimed) => read_on &= ahead == Ahead::Intake,
                        Err(_) => read_on = false,
                    }
                } else {
                    read_on = false;
                    if take_event(&self.kernel, &row, done).is_some() {
                        deferred.push(row);
                    }
                }
            }
            if !read_on || counts(done) != before {
                (at, pages) = (at + 1, 0);
            }
        }
        let stale = self.completion_after.take_if(|(wait, searched)| {
            deferrals_for(&deferred, wait).any(|event| event.id <= *searched)
        });
        let stale = stale.map(|(wait, _)| wait.correlation_id);
        let _ = self.settle_due_page(&deferred, stale, done);
        if ahead != Ahead::LaterChunks {
            let _ = self.walk_open_calls(&deferred, done);
        }
        self.lost.clone_from(&done.lost);
        all_read
    }

    /// Returns the `lost` list of the last take-in and leaves the worker's list empty.
    pub fn take_lost(&mut self) -> Vec<Key> {
        std::mem::take(&mut self.lost)
    }

    /// `walk_open_calls` cancels a gone call's wait through `cancel_parked`, which leaves the wait `Open` when its store
    /// clock reading is at or past the wait's deadline.
    ///
    /// On its page, `walk_open_calls` leaves a gone call's wait `Open` if the wait's deadline is after `now` and `is_clear`
    /// returns `false`. See
    /// `docs/decisions/492-the-walk-of-open-calls-cancels-a-gone-call-only-behind-every.md`.
    fn walk_open_calls(
        &mut self,
        deferred: &[PendingEvent],
        done: &mut TakeIn,
    ) -> Result<(), KernelError> {
        let now = self.kernel.now()?;
        let rest =
            |end: Timestamp| now.as_millis().saturating_sub(end.as_millis()) < WALK_PERIOD_MS;
        let at_rest = self.walk_after.is_none() && self.walk_ended.is_some_and(rest);
        let notes = self.may_have_walk_notes.then(|| self.noted.iter());
        let kept_waits = notes.into_iter().flatten().filter(|(_, note)| note.by_walk);
        let kept_waits: Vec<_> = kept_waits.map(|(id, _)| *id).collect();
        if at_rest && kept_waits.is_empty() {
            self.may_have_walk_notes = false;
            return Ok(());
        }
        let store = self.kernel.load_store_scope()?;
        if store.is_some_and(|(scope, _)| scope.paused_at.is_some()) {
            return Ok(());
        }
        let seen = |judged: &Wait| deferrals_for(deferred, judged).next().is_some();
        self.serve_kept_waits(kept_waits, seen, done);
        if at_rest {
            return Ok(());
        }
        if self.walk_after.is_none() {
            let through = now.as_millis().saturating_add(SANDBOX_TERM_MS);
            self.walk_through = Timestamp::from_millis(through);
        }
        let page = self.limits.page;
        let index = DueIndex::OpenWaitDeadline;
        let after = self.walk_after.as_ref();
        let rows = rows_due(&self.kernel, index, self.walk_through, after, page)?;
        let last = rows.len() < page.get();
        for row in rows {
            let (wait, _) = unpack::<Wait>(row)?;
            let id = wait.correlation_id;
            let is_kept = self.noted.get(&id).is_some_and(|note| note.by_walk);
            let unread = Cell::new(None);
            let holds = |judged: &Wait| {
                if seen(judged) {
                    return true;
                }
                if judged.deadline <= now {
                    return false;
                }
                if is_kept {
                    return true;
                }
                let lasts = self.last_positions();
                let clear = self.is_clear(&lasts);
                if !clear {
                    unread.set(lasts.ok());
                }
                !clear
            };
            serve(&self.kernel, &wait, holds, done);
            if let Some(lasts) = unread.take() {
                self.noted.remove(&id);
                self.reached_note(id, &mut Some(Ok(lasts)));
                if let Some(note) = self.noted.get_mut(&id) {
                    note.by_walk = true;
                    self.may_have_walk_notes = true;
                }
            }
            self.walk_after = Some((wait.deadline, Key::Wait(id)));
        }
        if last {
            self.walk_after = None;
            self.walk_ended = Some(now);
        }
        Ok(())
    }

    /// `serve_kept_waits` removes a wait's note before it calls `serve`. An `Err` from the wait lookup leaves the note in
    /// `noted`.
    fn serve_kept_waits(
        &mut self,
        kept_waits: Vec<CorrelationId>,
        seen: impl Fn(&Wait) -> bool,
        done: &mut TakeIn,
    ) {
        let mut asked = None;
        for id in kept_waits {
            let reached = self.reached_note(id, &mut asked);
            if reached
                && self.every_source_read()
                && let Ok(row) = self.kernel.load::<Wait>(&Key::Wait(id))
            {
                self.noted.remove(&id);
                if let Some((wait, _)) = row {
                    serve(&self.kernel, &wait, &seen, done);
                }
            }
        }
    }

    /// `settle_due_page` attempts timeout settlement for a due, unmatched wait only when each noted source present in
    /// `reached` has reached or passed the position that `reached_note` noted for the wait. When `last_positions` returns
    /// `Err`, `settle_due_page` skips timeout settlement for that call. At each due row, `settle_due_page` first removes a
    /// note whose `due` differs from the wait's `deadline`, so `reached_note` notes the wait's sources anew. See
    /// `docs/decisions/480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md` and
    /// `docs/decisions/492-the-walk-of-open-calls-cancels-a-gone-call-only-behind-every.md`.
    /// While `every_source_read` returns `false`, `settle_due_page` attempts timeout settlement only when `now` is at or past
    /// `deadline` plus `LEASE_TERM_MS`, or at the last millisecond of a `Timestamp` where that sum passes it, and hands
    /// `settle_event` the `deadline` that it listed. See
    /// `docs/decisions/771-a-due-wait-beside-an-unread-source-stays-open-for-one-lease.md`.
    fn settle_due_page(
        &mut self,
        deferred: &[PendingEvent],
        stale: Option<CorrelationId>,
        done: &mut TakeIn,
    ) -> Result<(), KernelError> {
        let page = self.limits.page;
        let index = DueIndex::OpenWaitDeadline;
        let now = self.kernel.now()?;
        let rows = rows_due(&self.kernel, index, now, self.due_after.as_ref(), page)?;
        let last = rows.len() < page.get();
        let every_read = self.every_source_read();
        let mut asked = None;
        for row in rows {
            let (wait, _) = unpack::<Wait>(row)?;
            let id = wait.correlation_id;
            let due = Some(wait.deadline);
            if self.noted.get(&id).is_some_and(|note| note.due != due) {
                self.noted.remove(&id);
            }
            let mut after = match self.completion_after.take() {
                Some((held, event)) if held.correlation_id == id => Some(event),
                _ => None,
            };
            let skip = deferrals_for(deferred, &wait).next().is_some();
            if stale != Some(id) {
                match self.kernel.completion_of(&wait, Reach::Resume(&mut after)) {
                    Ok(None) if let Some(next) = after => {
                        self.completion_after = Some((wait, next));
                        return Ok(());
                    }
                    Ok(Some((found, _))) if deferred.iter().any(|event| event.id == found.id) => {}
                    Ok(hit) => {
                        let result = hit.map(|(e, _)| {
                            settle(&self.kernel, id, Settlement::Completion(e.id), None, done)
                        });
                        let unmatched = matches!(
                            result,
                            None | Some(Err(NotFound(_) | NotCorrelated | WrongTask))
                        );
                        let end = wait.deadline.as_millis().saturating_add(LEASE_TERM_MS);
                        let listed = due.filter(|_| !every_read);
                        // `reached_note` notes the sources in `reached` also for a wait that `end` holds `Open`.
                        let reached = unmatched
                            && !skip
                            && (self.reached.is_empty() || self.reached_note(id, &mut asked));
                        if reached
                            && (every_read || now.as_millis() >= end)
                            && settle(&self.kernel, id, Settlement::Timeout, listed, done).is_ok()
                        {
                            self.noted.remove(&id);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(note) = self.noted.get_mut(&id) {
                note.due = due;
            }
            self.due_after = Some((wait.deadline, Key::Wait(id)));
        }
        if last {
            self.due_after = None;
            self.completion_after = None;
        }
        Ok(())
    }

    /// The first `reached_note` call with `None` in `asked` fills `asked` from `last_positions`. With `Err` in `asked`,
    /// `reached_note` returns `false` and leaves `noted` unchanged. Given `Ok` in `asked`, `reached_note` returns `true`
    /// exactly when `reached[source] >= note[source]` for every source in both maps. Before comparing positions,
    /// `reached_note` adds to the note of `id` each source of `lasts` that the note lacks.
    fn reached_note(&mut self, id: CorrelationId, asked: &mut Option<Lasts>) -> bool {
        let Ok(lasts) = asked.get_or_insert_with(|| self.last_positions()) else {
            return false;
        };
        if self.noted.len() == NOTED_WAITS && !self.noted.contains_key(&id) {
            self.noted.clear();
        }
        let note = &mut self.noted.entry(id).or_default().lasts;
        if note.len() < self.sources.len() {
            for (source, last) in lasts {
                if !note.contains_key(source) {
                    note.insert(source.clone(), *last);
                }
            }
        }
        has_reached(&self.reached, note)
    }

    /// `is_clear` returns `true` only when `reached` holds every source of the worker, each at or past the position that
    /// `last_positions` returned for it. An `Err` from `last_positions` makes `is_clear` return `false`.
    pub(super) fn is_clear(&self, lasts: &Lasts) -> bool {
        let reached = |lasts| has_reached(&self.reached, lasts);
        self.every_source_read() && lasts.as_ref().is_ok_and(reached)
    }

    fn every_source_read(&self) -> bool {
        let mut sources = self.sources.iter();
        sources.all(|(source, _)| self.reached.contains_key(source))
    }

    /// `last_positions` queries every key in `reached` even if a query fails. It returns the first error in `SourceId`
    /// order.
    pub(super) fn last_positions(&self) -> Lasts {
        let mut lasts = Ok(BTreeMap::new());
        for source in self.reached.keys() {
            let answer = self.kernel.last_position(source);
            lasts = lasts.and_then(|mut lasts: BTreeMap<_, _>| {
                lasts.insert(source.clone(), answer?);
                Ok(lasts)
            });
        }
        lasts
    }
}

type Lasts = Result<BTreeMap<SourceId, Position>, KernelError>;

#[derive(Default)]
pub(super) struct WaitNote {
    by_walk: bool,
    due: Option<Timestamp>,
    lasts: BTreeMap<SourceId, Position>,
}

/// `has_reached` returns `true` when `reached[source] >= lasts[source]` for every source in both maps. A source of `lasts`
/// with no entry in `reached` passes, so `serve_kept_waits` also requires `every_source_read()`.
fn has_reached(
    reached: &BTreeMap<SourceId, Position>,
    lasts: &BTreeMap<SourceId, Position>,
) -> bool {
    lasts
        .iter()
        .all(|(source, last)| reached.get(source).is_none_or(|at| at >= last))
}

fn keep_reached<T>(
    reached: &mut BTreeMap<SourceId, Position>,
    source: &SourceId,
    taken: &Result<T, KernelError>,
    intake: &IntakeOutcome,
) {
    if matches!(taken, Err(SourceUnreadable | TooLarge)) {
        reached.remove(source);
    } else if let Some(position) = reached.get_mut(source) {
        *position = intake.position;
    } else {
        reached.insert(source.clone(), intake.position);
    }
}

/// Take-in treats a page as a failed read unless it contains at most `page` rows and `place` yields strictly
/// increasing positions beyond `after` (when set).
fn in_contract<R, T: Ord>(
    rows: &[R],
    after: Option<&T>,
    page: PageLimit,
    place: impl Fn(&R) -> Option<T>,
) -> bool {
    let mut last = None;
    rows.len() <= page.get()
        && rows.iter().all(|row| {
            let next = place(row);
            let rises = next
                .as_ref()
                .is_some_and(|next| crate::advances(last.as_ref().or(after), next).is_ok());
            last = next;
            rises
        })
}

pub(super) fn due_page(
    kernel: &Kernel,
    index: DueIndex,
    after: Option<&(Timestamp, Key)>,
    page: PageLimit,
) -> Result<Vec<Versioned>, KernelError> {
    let through = kernel.now()?;
    rows_due(kernel, index, through, after, page)
}

fn rows_due(
    kernel: &Kernel,
    index: DueIndex,
    through: Timestamp,
    after: Option<&(Timestamp, Key)>,
    page: PageLimit,
) -> Result<Vec<Versioned>, KernelError> {
    let store = &kernel.ports.record_store;
    let rows = store
        .records_due(index, through, after, page)
        .map_err(crate::unavailable)?;
    let due = |row: &Versioned| {
        let at = index.time_of(row.record()).filter(|at| *at <= through)?;
        Some((at, row.record().key()))
    };
    if in_contract(&rows, after, page, due) {
        Ok(rows)
    } else {
        Err(Unavailable)
    }
}

impl Kernel {
    /// `due_tasks` judges the whole page ahead of the first note, by `in_contract` and by the time that `index` gives each
    /// decoded row. It returns `Unavailable` for a page that fails either.
    pub(crate) fn due_tasks(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        page: PageLimit,
    ) -> Result<Vec<(Timestamp, TaskRow)>, KernelError> {
        let store = &self.ports.record_store;
        let rows = store.due_tasks(index, through, after, page);
        let rows = rows.map_err(crate::unavailable)?;
        let due = |(at, row): &(Timestamp, TaskRow)| {
            let own = Some(*at).filter(|at| *at <= through);
            let strays = matches!(row, TaskRow::Sound(row) if index.time_of(row.record()) != own);
            own.filter(|_| !strays).map(|at| (at, row.key()))
        };
        if !in_contract(&rows, after, page, due) {
            return Err(Unavailable);
        }
        self.note_undecoded(rows.iter().map(|(_, row)| row));
        Ok(rows)
    }
}

/// For a row that carries the wait's `correlation_id`, `deferrals_for` yields the row exactly when `completes` returns
/// `Ok` for an event with the row's `compartment` and `task`.
fn deferrals_for<'a>(
    deferred: &'a [PendingEvent],
    wait: &'a Wait,
) -> impl Iterator<Item = &'a PendingEvent> {
    deferred.iter().filter(move |row| {
        row.correlation_id == Some(wait.correlation_id)
            && row.compartment == wait.compartment
            && row.task.is_none_or(|task| task == wait.task)
    })
}

fn goal_event_task(row: &PendingEvent) -> Option<TaskId> {
    row.task.filter(|_| row.correlation_id.is_none())
}

enum Retire {
    Retired,
    /// `retire` returns `Unclaimed` for a `Pending` task, and for a well-formed `Running` task whose
    /// `lease_expires_at` is below `now` and for which `resting` returns `false`.
    Unclaimed,
    /// `retire` returns `Left` for a `Running` task whose `lease_expires_at` is at or past `now`.
    Left,
}

fn counts(done: &TakeIn) -> [usize; 5] {
    let lost = done.lost.len();
    [done.bound, done.offered, done.retired, done.settled, lost]
}

fn take_event(kernel: &Kernel, event: &PendingEvent, done: &mut TakeIn) -> Option<CorrelationId> {
    match kernel.bind_event(event.id) {
        Ok((_, bound)) => done.bound += usize::from(bound),
        Err(Contended | Unavailable) => return event.correlation_id,
        Err(_) => return None,
    }
    let id = event.correlation_id?;
    let answer = settle(kernel, id, Settlement::Completion(event.id), None, done);
    matches!(answer, Err(Contended | Unavailable | PayloadMissing)).then_some(id)
}

fn serve(kernel: &Kernel, wait: &Wait, holds: impl Fn(&Wait) -> bool, done: &mut TakeIn) {
    if kernel.serve_parked(wait, holds) == Err(PayloadMissing) {
        lose(done, Key::Wait(wait.correlation_id));
    }
}

fn lose(done: &mut TakeIn, key: Key) {
    if !done.lost.contains(&key) {
        done.lost.push(key);
    }
}

fn settle(
    kernel: &Kernel,
    id: CorrelationId,
    settlement: Settlement,
    listed: Option<Timestamp>,
    done: &mut TakeIn,
) -> Result<SettleOutcome, KernelError> {
    if matches!(settlement, Settlement::Completion(_)) {
        done.offered += 1;
    }
    let settled = kernel.settle_event(id, settlement, listed);
    if let (Err(PayloadMissing), Settlement::Completion(event)) = (&settled, settlement) {
        lose(done, Key::Event(event));
    }
    let (answer, bound) = settled?;
    done.bound += usize::from(bound);
    done.settled += usize::from(answer == SettleOutcome::Settled);
    Ok(answer)
}

/// `retire` marks a `Pending` event `Handled` only when its `correlation_id` is `None`, its `task` equals `Some(task)`,
/// and that task is `Cancelled` and well formed. Each attempt loads the task first and loads the event only after the
/// task passes both checks. The commit updates the event only if the event and task versions still match the versions
/// read by the attempt.
fn retire(
    kernel: &Kernel,
    event: EventId,
    task: TaskId,
    now: Timestamp,
) -> Result<Retire, KernelError> {
    kernel.attempt(|| {
        let key = Key::Task(task);
        let Some((owner, task_version)) = kernel.load_decoded(task)? else {
            return Ok(Plan::Done(Retire::Left));
        };
        let ran_out = owner.state == TaskState::Running
            && owner.is_well_formed()
            && owner.lease_expires_at.is_some_and(|expiry| expiry < now)
            && !resting(&owner, now);
        if ran_out || owner.state == TaskState::Pending {
            return Ok(Plan::Done(Retire::Unclaimed));
        }
        if owner.state != TaskState::Cancelled || !owner.is_well_formed() {
            return Ok(Plan::Done(Retire::Left));
        }
        let Some((mut held, version)) = kernel.load::<Event>(&Key::Event(event))? else {
            return Ok(Plan::Done(Retire::Left));
        };
        let read = (held.status, held.task, held.correlation_id);
        if read != (EventStatus::Pending, Some(task), None) {
            return Ok(Plan::Done(Retire::Left));
        }
        held.status = EventStatus::Handled;
        let commit = Transaction::new()
            .put(Record::Event(held), Expect::Version(version))
            .check(key, Expect::Version(task_version));
        Ok(Plan::Commit(commit, Retire::Retired))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{
        Expect, PageLimit, PendingEvent, Record, RecordStore, Transaction,
    };
    use tod_core::ports::runner::InMemoryRunner;
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event,
        EventId, EventKind, Key, Note, Position, ScopeId, Serves, SourceId, Task, TaskId,
        TaskState, Timestamp, Trigger, Wait, WaitState,
    };
    use tod_core::verbs::{CallKind, call_note_id};

    use super::WaitNote;
    use crate::tasks::completes;
    use crate::worker::{RunLimits, TakeIn, Worker};

    #[test]
    fn a_deferred_row_counts_for_a_wait_exactly_where_completes_accepts_its_event() {
        let at = Timestamp::from_millis(1);
        let scopes = [1, 2].map(|draw| ScopeId::mint(at, draw).expect("a scope id"));
        let [own, other] = scopes.map(CompartmentId::of);
        let [waiting, stranger] = [3, 4].map(|draw| TaskId::mint(at, draw).expect("a task id"));
        let correlation = CorrelationId::mint(at, 5).expect("a correlation id");
        let deadline = Timestamp::from_millis(100);
        let wait = Wait::new(
            correlation,
            waiting,
            Trigger::CompletionEvent,
            deadline,
            CancelRule::WithTask,
            scopes[0],
            own,
            at,
        );
        let source = SourceId::new("ci").expect("a source id");
        let key = DeliveryKey::new("done").expect("a delivery key");
        let id = EventId::mint(at, 6).expect("an event id");
        let kind = EventKind::new("build").expect("an event kind");
        let hash = ContentHash::of(b"payload");
        let delivery = DeliveryId::new(source, key);
        let mut event = Event::new(id, delivery, kind, hash, scopes[0], own, at);
        event.correlation_id = Some(correlation);
        let mut accepted = 0;
        for compartment in [own, other] {
            for task in [None, Some(waiting), Some(stranger)] {
                (event.compartment, event.task) = (compartment, task);
                let rows = [PendingEvent::of(&event)];
                let counts = super::deferrals_for(&rows, &wait).count();
                let completes = usize::from(completes(&event, &wait).is_ok());
                assert_eq!(counts, completes, "{compartment:?} {task:?}");
                accepted += completes;
            }
        }
        assert_eq!(
            accepted, 2,
            "the wait's compartment, unbound or bound to its task"
        );
    }

    #[test]
    fn a_new_wait_at_4_096_notes_drops_every_note() {
        let source = SourceId::new("noted").expect("a valid source");
        let ports = InMemoryPorts::new(0).ports();
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(1, 1, PageLimit::MAX);
        let sources = vec![source.clone()];
        let mut worker = Worker::new(ports, runner, sources, limits).expect("a worker");
        worker.reached.insert(source.clone(), Position::START);
        let last = Position::new(1).expect("a position");
        let mut asked = Some(Ok(BTreeMap::from([(source, last)])));
        let id = |nth: usize| {
            CorrelationId::mint(Timestamp::from_millis(1), nth as u128).expect("an id")
        };
        let mut held = |nth: usize| {
            let reached = worker.reached_note(id(nth), &mut asked);
            assert!(!reached, "wait {nth} is held");
            worker.noted.len()
        };
        for nth in 0..4_096 {
            assert_eq!(
                held(nth),
                nth + 1,
                "each new wait below the bound adds a note"
            );
        }
        assert_eq!(held(0), 4_096, "a noted wait at the bound keeps every note");
        assert_eq!(held(4_096), 1, "a new wait at the bound drops every note");
        assert!(worker.noted.contains_key(&id(4_096)), "and is noted alone");
    }

    #[test]
    fn a_stored_timeout_takes_the_note_of_its_wait_away() {
        let wired = InMemoryPorts::new(0);
        let source = SourceId::new("noted").expect("a valid source");
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(1, 1, PageLimit::MAX);
        let sources = vec![source.clone()];
        let mut worker = Worker::new(wired.ports(), runner, sources, limits).expect("a worker");
        let (at, due) = (Timestamp::from_millis(1), Timestamp::from_millis(2));
        let scope = ScopeId::mint(at, 1).expect("an id");
        let home = CompartmentId::of(scope);
        let id = CorrelationId::mint(at, 1).expect("an id");
        let task = TaskId::mint(at, 1).expect("an id");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(id, task, trigger, due, rule, scope, home, at);
        let mut task = Task::new(task, Serves::Goal, scope, home, at);
        task.state = TaskState::Waiting;
        let rows = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Wait(wait), Expect::Absent);
        assert_eq!(wired.record_store().commit(rows), Ok(()));
        wired.record_store().set(due);
        let other = CorrelationId::mint(at, 2).expect("an id");
        assert!(worker.reached_note(other, &mut Some(Ok(BTreeMap::new()))));
        let key = DeliveryKey::new("unread").expect("a valid key");
        let kind = EventKind::new("build").expect("a valid kind");
        let last = wired
            .intake()
            .push(&source, Arrival::new(key, kind, vec![], vec![]));
        let walked = worker.settle_due_page(&[], None, &mut TakeIn::default());
        assert_eq!((walked, worker.noted.len()), (Ok(()), 1), "no source read");
        for (reached, expected) in [
            (Position::START, (WaitState::Open, 2)),
            (last, (WaitState::TimedOut, 1)),
        ] {
            worker.reached.insert(source.clone(), reached);
            let walked = worker.settle_due_page(&[], None, &mut TakeIn::default());
            assert_eq!(walked, Ok(()));
            let row = worker.kernel.load::<Wait>(&Key::Wait(id));
            let (wait, _) = row.expect("a read").expect("the wait's row");
            assert_eq!((wait.state, worker.noted.len()), expected);
            assert!(worker.noted.contains_key(&other), "the other wait's note");
        }
    }

    #[test]
    fn a_page_of_the_walk_and_a_due_page_at_4_096_notes_each_drop_every_note() {
        let wired = InMemoryPorts::new(0);
        let source = SourceId::new("noted").expect("a valid source");
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(1, 1, PageLimit::new(1).expect("a page of one row"));
        let sources = vec![source.clone()];
        let mut worker = Worker::new(wired.ports(), runner, sources, limits).expect("a worker");
        let at = Timestamp::from_millis(1);
        let id = |nth: u64| CorrelationId::mint(at, nth.into()).expect("an id");
        let due = |nth: u64| Timestamp::from_millis(nth + 1);
        let scope = ScopeId::mint(at, 1).expect("an id");
        let home = CompartmentId::of(scope);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        for nth in [1, 2] {
            let task = TaskId::mint(at, nth.into()).expect("an id");
            let wait = Wait::new(id(nth), task, trigger, due(nth), rule, scope, home, at);
            let mut parked = Task::new(task, Serves::Goal, scope, home, at);
            parked.state = TaskState::Waiting;
            let call = call_note_id(CallKind::Tool, id(nth), at).expect("an id");
            let mut call = Note::new(call, ContentHash::of(b"command"), scope, home, at);
            call.sources = vec![Key::Wait(id(nth))];
            let rows = Transaction::new()
                .put(Record::Task(parked), Expect::Absent)
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(call), Expect::Absent);
            assert_eq!(wired.record_store().commit(rows), Ok(()));
        }
        wired.record_store().set(at);
        let push = |key: &str| {
            let key = DeliveryKey::new(key).expect("a valid key");
            let kind = EventKind::new("build").expect("a valid kind");
            let arrival = Arrival::new(key, kind, vec![], vec![]);
            wired.intake().push(&source, arrival)
        };
        let first = push("first");
        let full = |from: u64| {
            let note = |by_walk| WaitNote {
                by_walk,
                lasts: BTreeMap::from([(source.clone(), first)]),
                ..WaitNote::default()
            };
            let notes = (from..from + 4_096).map(|nth| (id(nth), note(nth % 2 == 0)));
            notes.collect::<BTreeMap<_, _>>()
        };
        let read = |worker: &Worker| {
            let notes = worker.noted.iter();
            let notes = notes.map(|(id, note)| (*id, note.by_walk, note.lasts[&source]));
            let states = [1, 2].map(|nth| {
                let row = worker.kernel.load::<Wait>(&Key::Wait(id(nth)));
                row.expect("a read").expect("the wait's row").0.state
            });
            (notes.collect::<Vec<_>>(), states)
        };
        let done = &mut TakeIn::default();
        use WaitState::{Cancelled, Open};

        worker.reached.insert(source.clone(), Position::START);
        worker.noted = full(2);
        worker.may_have_walk_notes = true;
        assert_eq!(worker.walk_open_calls(&[], done), Ok(()));
        let expected = (vec![(id(1), true, first)], [Open, Open]);
        assert_eq!(read(&worker), expected, "the walk's first page");

        worker.reached.insert(source.clone(), first);
        let newer = push("newer");
        assert_eq!(worker.walk_open_calls(&[], done), Ok(()));
        let expected = (vec![(id(2), true, newer)], [Cancelled, Open]);
        let what = "the next page notes the second wait anew, whose dropped note is reached";
        assert_eq!(read(&worker), expected, "{what}");

        worker.noted = full(3);
        worker.may_have_walk_notes = true;
        wired.record_store().set(due(2));
        assert_eq!(worker.settle_due_page(&[], None, done), Ok(()));
        let expected = (vec![(id(2), false, newer)], [Cancelled, Open]);
        assert_eq!(read(&worker), expected, "the due page");
    }
}
