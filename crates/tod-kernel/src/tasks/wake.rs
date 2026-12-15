use std::cell::Cell;

use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, Versioned};
use tod_core::records::{
    self, Event, Key, Operation, OperationState, Scope, Task, TaskId, Wait, WaitState,
};
use tod_core::verbs::WakeContext;

use crate::gate::{chain_reads, run_view};
use crate::{DenialKind, Kernel, KernelError, Stored, advances, unavailable, unpack};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `WIDEST_ROW` is at least the stored length of an operation or a wait. The longest operation holds a receipt
/// of 1,024 bytes and a destination of 256 and stores 1,410 bytes; the longest wait stores 89.
const WIDEST_ROW: usize = 4096;

/// The page limit for a walk that `room` bytes bound. Each row before the page's last is at most `WIDEST_ROW`
/// bytes, so only the last row of the page can be longer than what `room` holds once the earlier rows took
/// their lengths.
fn page_within(room: usize) -> PageLimit {
    PageLimit::new(room / WIDEST_ROW + 1).unwrap_or(PageLimit::MAX)
}

/// The operations and the waits of a context, each in key order.
type Parts = (Vec<Operation>, Vec<Wait>);

/// A page of keys, and `true` where a key stands behind its last.
type Page = (Vec<Key>, bool);

/// Takes `len` bytes from `room` and returns `false` where `len` is `None` or more than `room` holds.
fn take(room: &Cell<usize>, len: Option<usize>) -> bool {
    let rest = len.and_then(|len| room.get().checked_sub(len));
    rest.inspect(|rest| room.set(*rest)).is_some()
}

/// The length of the stored body of `record`, `None` where `records::encode` refuses it.
fn stored_len(record: &Record) -> Option<usize> {
    records::encode(record).ok().map(|body| body.len())
}

/// `wake_context` orders operations by state (`Unknown`, `Dispatched`, `Intended`, `Failed`, `Confirmed`), then
/// by `id`.
const fn rank(state: OperationState) -> u8 {
    match state {
        OperationState::Unknown => 0,
        OperationState::Dispatched => 1,
        OperationState::Intended => 2,
        OperationState::Failed => 3,
        OperationState::Confirmed => 4,
    }
}

impl Kernel {
    fn readable_wake_task(
        &self,
        task: TaskId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<(Task, Vec<(Scope, u64)>), KernelError> {
        let key = Key::Task(task);
        let (task, version) = self.load::<Task>(&key)?.ok_or(DENIED)?;
        rows.push((key, Some(version)));
        let chain = self.scope_chain(task.scope, rows)?.ok_or(DENIED)?;
        if !chain_reads(&chain, task.compartment) {
            return Err(DENIED);
        }
        Ok((task, chain))
    }

    pub fn wake_context(&self, task: TaskId) -> Result<WakeContext, KernelError> {
        let mut rows = Vec::new();
        let (task, chain) = self.readable_wake_task(task, &mut rows)?;
        let operations: Vec<Operation> = self
            .holding_as(&IndexEntry::OperationTask(task.id), |(row, _)| {
                run_view(row)
            })?;
        let waits: Vec<Wait> = self.holding_as(&IndexEntry::WaitTask(task.id), |(row, _)| row)?;
        self.context_of(task, chain, &rows, operations, waits)
    }

    /// The context that `wake_context` returns for `task`, or `None` where the stored bodies of the context's
    /// task, operations and waits sum to more than `bound` bytes or `records::encode` refuses one of them. The
    /// rows are read under the read check of `wake_context`, in key order, and the walk ends at the first row
    /// that brings the sum past `bound`: the pending events and every later row stay unread. Either answer
    /// follows the version check of the task and its scope chain, which returns `Contended` on a change.
    /// `wake_context_within` returns `Denied(Read)` at an operation or a wait whose compartment differs from
    /// the task's. The compartment check precedes the length check for that row. If `unchanged(&rows)` returns
    /// `false`, `wake_context_within` returns `Contended` instead.
    pub(crate) fn wake_context_within(
        &self,
        task: TaskId,
        bound: usize,
    ) -> Result<Option<WakeContext>, KernelError> {
        let mut rows = Vec::new();
        let (task, chain) = self.readable_wake_task(task, &mut rows)?;
        let parts = self.rows_within(&task, bound);
        if matches!(parts, Ok(None) | Err(DENIED)) && !self.unchanged(&rows)? {
            return Err(KernelError::Contended);
        }
        let Some((operations, waits)) = parts? else {
            return Ok(None);
        };
        self.context_of(task, chain, &rows, operations, waits)
            .map(Some)
    }

    /// The operations and waits of the context of `task`, each in key order, or `None` at the first row whose
    /// stored body is longer than what `bound` leaves behind the task's row and the rows before it.
    /// `rows_within` returns `Denied(Read)` when it encounters an operation or wait outside the task's
    /// compartment.
    fn rows_within(&self, task: &Task, bound: usize) -> Result<Option<Parts>, KernelError> {
        let room = Cell::new(bound);
        if !take(&room, stored_len(&Record::Task(task.clone()))) {
            return Ok(None);
        }
        let home = task.compartment;
        let entry = IndexEntry::OperationTask(task.id);
        let view = |row: Operation| (row.compartment == home).then(|| run_view(row));
        let Some(operations) = self.part_within(&entry, &room, view)? else {
            return Ok(None);
        };
        let entry = IndexEntry::WaitTask(task.id);
        let view = |row: Wait| (row.compartment == home).then_some(row);
        let waits = self.part_within(&entry, &room, view)?;
        Ok(waits.map(|waits| (operations, waits)))
    }

    fn part_within<T: Stored>(
        &self,
        entry: &IndexEntry,
        room: &Cell<usize>,
        view: impl Fn(T) -> Option<T>,
    ) -> Result<Option<Vec<T>>, KernelError> {
        let mut kept = Vec::new();
        let limit = || page_within(room.get());
        let whole = self.walk(entry, None, limit, |row| {
            let len = stored_len(row.record());
            let (record, _) = unpack::<T>(row)?;
            let record = view(record).ok_or(DENIED)?;
            if !take(room, len) {
                return Ok(false);
            }
            kept.push(record);
            Ok(true)
        })?;
        Ok(whole.then_some(kept))
    }

    /// One page of the keys of the rows that `wake_context` holds for `task`: the task's key, then the keys of
    /// its operations, of its waits and of its pending events, each kind in key order. The page holds the keys
    /// behind `after`, at most `limit` of them, and `true` where a key stands behind its last. `after` is `None`
    /// for the first page and the previous page's last key thereafter. `row_keys` treats any operation, wait or
    /// event key as a cursor and returns the keys that follow it. It returns
    /// `None` for a key of another kind and for a task key other than `task`. Each page runs the read
    /// check of `wake_context` and follows the version check of the task and its scope chain, which returns
    /// `Contended` on a change. `limit` is at least 1.
    pub(crate) fn row_keys(
        &self,
        task: TaskId,
        after: Option<&Key>,
        limit: usize,
    ) -> Result<Option<Page>, KernelError> {
        let mut rows = Vec::new();
        let (task, _) = self.readable_wake_task(task, &mut rows)?;
        let own = Key::Task(task.id);
        let (from, after) = match after {
            None => (0, None),
            Some(key) if *key == own => (1, None),
            Some(key @ Key::Operation(_)) => (1, Some(key)),
            Some(key @ Key::Wait(_)) => (2, Some(key)),
            Some(key @ Key::Event(_)) => (3, Some(key)),
            Some(_) => return Ok(None),
        };
        let mut keys = Vec::from_iter((from == 0).then_some(own));
        let listed = self.keys_behind(&task, (from, after), (&mut keys, limit));
        if matches!(listed, Ok(()) | Err(DENIED)) && !self.unchanged(&rows)? {
            return Err(KernelError::Contended);
        }
        listed?;
        let more = keys.len() > limit;
        keys.truncate(limit);
        Ok(Some((keys, more)))
    }

    /// `keys_behind` returns `Denied(Read)` when it encounters an operation or wait outside the task's
    /// compartment.
    fn keys_behind(
        &self,
        task: &Task,
        (from, after): (u8, Option<&Key>),
        (keys, limit): (&mut Vec<Key>, usize),
    ) -> Result<(), KernelError> {
        let home = task.compartment;
        let behind = |part| after.filter(|_| part == from).cloned();
        if from <= 1 {
            let entry = IndexEntry::OperationTask(task.id);
            self.keys_of(&entry, behind(1), (keys, limit), |row: Operation| {
                (row.compartment == home).then_some(Key::Operation(row.id))
            })?;
        }
        if from <= 2 {
            let entry = IndexEntry::WaitTask(task.id);
            self.keys_of(&entry, behind(2), (keys, limit), |row: Wait| {
                (row.compartment == home).then_some(Key::Wait(row.correlation_id))
            })?;
        }
        let entry = IndexEntry::PendingEventTask(task.id);
        self.keys_of(&entry, behind(3), (keys, limit), |row: Event| {
            Some(Key::Event(row.id))
        })
    }

    /// Adds to `keys` the key that `key` gives for each row under `entry` behind `after`, in key order, until
    /// `keys` holds more than `limit` keys or the rows end.
    fn keys_of<T: Stored>(
        &self,
        entry: &IndexEntry,
        after: Option<Key>,
        (keys, limit): (&mut Vec<Key>, usize),
        key: impl Fn(T) -> Option<Key>,
    ) -> Result<(), KernelError> {
        if keys.len() > limit {
            return Ok(());
        }
        let full = || PageLimit::MAX;
        let listed = self.walk(entry, after, full, |row| {
            let (record, _) = unpack::<T>(row)?;
            keys.push(key(record).ok_or(DENIED)?);
            Ok(keys.len() <= limit)
        });
        listed.map(drop)
    }

    /// Hands `visit` each row under `entry` behind `after` in key order, a page of `limit()` rows at a time,
    /// until `visit` returns `false` or a page comes back shorter than its limit, and returns `false` where
    /// `visit` ended the walk. `walk` returns `Unavailable` if a key sorts at or before the preceding key.
    fn walk(
        &self,
        entry: &IndexEntry,
        mut after: Option<Key>,
        limit: impl Fn() -> PageLimit,
        mut visit: impl FnMut(Versioned) -> Result<bool, KernelError>,
    ) -> Result<bool, KernelError> {
        loop {
            let limit = limit();
            let store = &self.ports.record_store;
            let page = store.records_with(entry, after.as_ref(), limit);
            let page = page.map_err(unavailable)?;
            let last = page.len() < limit.get();
            for row in page {
                let key = row.record().key();
                advances(after.as_ref(), &key)?;
                after = Some(key);
                if !visit(row)? {
                    return Ok(false);
                }
            }
            if last {
                return Ok(true);
            }
        }
    }

    /// Sorts `operations` and `waits` into the context's order, loads the ids of the task's pending events and
    /// returns the context, or `Contended` where a row of `rows` no longer holds the version read for it.
    fn context_of(
        &self,
        task: Task,
        chain: Vec<(Scope, u64)>,
        rows: &[(Key, Option<u64>)],
        mut operations: Vec<Operation>,
        mut waits: Vec<Wait>,
    ) -> Result<WakeContext, KernelError> {
        operations.sort_unstable_by_key(|operation| (rank(operation.state), operation.id));
        waits.sort_unstable_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let pending_events = self.holding_as(
            &IndexEntry::PendingEventTask(task.id),
            |(event, _): (Event, u64)| event.id,
        )?;
        let goal_versions = chain
            .into_iter()
            .map(|(scope, _)| scope.goal_version)
            .collect();
        if !self.unchanged(rows)? {
            return Err(KernelError::Contended);
        }
        Ok(WakeContext::new(
            task,
            goal_versions,
            operations,
            waits,
            pending_events,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tod_core::ports::record_store::{PageLimit, Record};
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DestinationId, EffectKind,
        Operation, OperationId, OperationState, Receipt, ScopeId, Serves, TaskId, Timestamp,
        Trigger, Wait, WaitState,
    };

    use super::{WIDEST_ROW, page_within, stored_len, take};

    #[test]
    fn a_page_ends_at_the_first_row_that_can_pass_its_room() {
        let limit = |room| page_within(room).get();
        assert_eq!(limit(0), 1);
        assert_eq!(limit(WIDEST_ROW - 1), 1);
        assert_eq!(limit(WIDEST_ROW), 2);
        assert_eq!(limit(2 * WIDEST_ROW - 1), 2);
        let full = PageLimit::MAX.get();
        assert_eq!(limit((full - 1) * WIDEST_ROW - 1), full - 1);
        assert_eq!(limit((full - 1) * WIDEST_ROW), full);
        assert_eq!(limit(full * WIDEST_ROW), full);
        assert_eq!(limit(usize::MAX), full);
    }

    #[test]
    fn a_length_is_taken_only_where_the_room_holds_it() {
        let room = Cell::new(10);
        assert!(take(&room, Some(4)));
        assert_eq!(room.get(), 6);
        assert!(!take(&room, Some(7)), "one byte more than the room");
        assert!(!take(&room, None), "a row with no stored body");
        assert_eq!(room.get(), 6, "a refused length leaves the room");
        assert!(take(&room, Some(6)), "the bound is inclusive");
        assert_eq!(room.get(), 0);
        assert!(take(&room, Some(0)));
        assert!(!take(&room, Some(1)));
    }

    /// The longest operation and the longest wait: each id and time at its largest stored form, the
    /// destination and the receipt at their bounds.
    #[test]
    fn the_longest_operation_and_wait_are_no_longer_than_the_widest_row() {
        let last = Timestamp::from_millis((1 << 48) - 1);
        let late = Timestamp::from_millis(u64::MAX);
        let scope = ScopeId::mint(last, u128::MAX).unwrap();
        let task = TaskId::mint(last, u128::MAX).unwrap();
        let home = CompartmentId::of(scope);
        let destination = DestinationId::new(&"d".repeat(DestinationId::MAX_LEN)).unwrap();
        let kind = EffectKind::new("send").unwrap();
        let id = OperationId::derive(home, task, Serves::Goal, &kind, &destination);
        let hash = ContentHash::of(b"payload");
        let mut operation = Operation::new(id, task, hash, destination, scope, home, late);
        operation.state = OperationState::Confirmed;
        operation.receipt = Some(Receipt::new(&"r".repeat(Receipt::MAX_LEN)).unwrap());
        assert_eq!(stored_len(&Record::Operation(operation)), Some(1410));
        let id = CorrelationId::mint(last, u128::MAX).unwrap();
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(id, task, trigger, late, rule, scope, home, late);
        wait.state = WaitState::Cancelled;
        assert_eq!(stored_len(&Record::Wait(wait)), Some(89));
        const { assert!(WIDEST_ROW >= 1410) };
    }
}
