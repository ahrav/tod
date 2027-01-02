//! Two record stores over a worker's in-memory handle: the hooked store, which runs a case's hooks inside
//! its calls and records each applied commit, and a wrapper that states a
//! largest version, the handle's or a lower one. `scan` panics on both, so a kernel verb that scans fails its
//! case; a returned error would read as `Unavailable`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, Put,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};

use super::rig::{Hook, locked};

/// How many times each hook of a hooked store has run.
#[derive(Clone, Copy, Default)]
pub struct Ran {
    pub before_commit: usize,
    pub before_read: usize,
    pub after_read: usize,
    pub before_get: usize,
    pub after_get: usize,
    pub read_faults: usize,
    /// `clock_faults` counts `now` calls that consumed a queued fault.
    pub clock_faults: usize,
    pub repeated: usize,
    /// Applied commits handed to the commit record.
    pub recorded: usize,
    /// The count includes calls to `Hooked::now` that return `Err`.
    pub now: usize,
}

/// The function a hooked store calls with each transaction after that commit applied.
type CommitRecord = Box<dyn FnMut(&Transaction) + Send>;

/// The transactions that the `Hooked` and `NoScan` stores of one rig applied, in order.
pub type Applied = Arc<Mutex<Vec<Transaction>>>;

thread_local! {
    /// The log that the next `Hooked` or `NoScan` store of this thread takes. A rig sets its own ahead of each handle
    /// that it gives out.
    pub static APPLIED: RefCell<Applied> = RefCell::default();
}

/// A store over a worker's handle that runs a queued hook before each commit and each indexed read, last
/// first, and before or after the first `get` of a named key, so a peer's write lands between a verb's reads
/// and its commit. It logs the key of each `get` and the result of each commit attempt. The case keeps the
/// handle through `records`, to arm its kill and read its commit count.
pub struct Hooked {
    inner: InMemoryRecordStore,
    before_commit: Mutex<Vec<Hook>>,
    before_get: Mutex<Vec<(Key, Hook)>>,
    after_get: Mutex<Vec<(Key, Hook)>>,
    get_fault: Mutex<Option<(Key, PortErrorKind)>>,
    absent: Mutex<Option<Key>>,
    gets: Mutex<Vec<Key>>,
    page_reads: Mutex<Vec<(IndexEntry, usize)>>,
    due_reads: Mutex<Vec<DueIndex>>,
    lookups: Mutex<Vec<DeliveryId>>,
    clock_reads: Mutex<usize>,
    clock_faults: Mutex<Vec<PortErrorKind>>,
    commits: Mutex<Vec<Result<(), CommitError>>>,
    replies_before_loss: Mutex<Option<usize>>,
    refusal: Mutex<Option<(usize, CommitError)>>,
    refused_transaction: Mutex<Option<Transaction>>,
    before_read: Mutex<Vec<Hook>>,
    after_read: Mutex<Vec<Hook>>,
    read_faults: Mutex<Vec<PortErrorKind>>,
    entry_faults: Mutex<Vec<(IndexEntry, PortErrorKind)>>,
    faulted_at: Mutex<Vec<(IndexEntry, PortErrorKind)>>,
    pages: Mutex<Vec<(IndexEntry, Vec<Versioned>)>>,
    repeating: Mutex<bool>,
    misorder: Mutex<Option<Misorder>>,
    wait_limits: Mutex<Vec<usize>>,
    record: Mutex<Option<CommitRecord>>,
    applied: Applied,
    ran: Mutex<Ran>,
}

const REPEATS: usize = 4;

/// How a hooked store breaks the key order of each `pending_events_by_correlation` page it answers.
#[derive(Clone, Copy, Debug)]
pub enum Misorder {
    /// The page comes back in descending key order.
    Reverse,
    /// The page's last row is a copy of its first.
    RepeatHead,
}

impl Hooked {
    pub fn over(records: InMemoryRecordStore) -> Arc<Self> {
        Arc::new(Self {
            inner: records,
            before_commit: Mutex::new(vec![]),
            before_get: Mutex::new(vec![]),
            after_get: Mutex::new(vec![]),
            get_fault: Mutex::new(None),
            absent: Mutex::new(None),
            gets: Mutex::new(vec![]),
            page_reads: Mutex::new(vec![]),
            due_reads: Mutex::new(vec![]),
            lookups: Mutex::new(vec![]),
            clock_reads: Mutex::new(0),
            clock_faults: Mutex::new(vec![]),
            commits: Mutex::new(vec![]),
            replies_before_loss: Mutex::default(),
            refusal: Mutex::default(),
            refused_transaction: Mutex::default(),
            before_read: Mutex::new(vec![]),
            after_read: Mutex::new(vec![]),
            read_faults: Mutex::new(vec![]),
            entry_faults: Mutex::new(vec![]),
            faulted_at: Mutex::new(vec![]),
            pages: Mutex::new(vec![]),
            repeating: Mutex::new(false),
            misorder: Mutex::new(None),
            wait_limits: Mutex::new(vec![]),
            record: Mutex::new(None),
            applied: APPLIED.with_borrow(Applied::clone),
            ran: Mutex::new(Ran::default()),
        })
    }

    /// The worker's handle the store forwards to.
    pub fn records(&self) -> &InMemoryRecordStore {
        &self.inner
    }

    pub fn before_commit(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.before_commit).push(Box::new(hook));
    }

    /// Queues `hook` before the next indexed read, whichever of the six it is.
    pub fn before_read(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.before_read).push(Box::new(hook));
    }

    /// The next of the six indexed reads to reach `inner` runs `hook` after obtaining its result and before
    /// returning it.
    pub fn after_read(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.after_read).push(Box::new(hook));
    }

    pub fn fail_next_read(&self, kind: PortErrorKind) {
        locked(&self.read_faults).push(kind);
    }

    /// While faults remain, each `now` call through this handle consumes the most recently queued `kind` and
    /// returns it as an error.
    pub fn fail_next_clock(&self, kind: PortErrorKind) {
        locked(&self.clock_faults).push(kind);
    }

    /// The first `records_with` read of `entry` after this call fails with `kind`; reads of other entries
    /// answer as before.
    pub fn fail_read_of(&self, entry: IndexEntry, kind: PortErrorKind) {
        locked(&self.entry_faults).push((entry, kind));
    }

    /// Each entry whose `records_with` read failed by `fail_read_of`, beside the kind it failed with, in order.
    pub fn faults_at(&self) -> Vec<(IndexEntry, PortErrorKind)> {
        locked(&self.faulted_at).clone()
    }

    pub fn answer_read_of(&self, entry: IndexEntry, page: Vec<Versioned>) {
        locked(&self.pages).push((entry, page));
    }

    pub fn repeat_pages(&self) {
        *locked(&self.repeating) = true;
    }

    /// From now on, each `pending_events_by_correlation` page of two or more rows breaks key order by `how`.
    pub fn misorder_pages(&self, how: Misorder) {
        *locked(&self.misorder) = Some(how);
    }

    pub fn before_get(&self, key: Key, hook: impl FnOnce() + Send + 'static) {
        locked(&self.before_get).push((key, Box::new(hook)));
    }

    pub fn after_get(&self, key: Key, hook: impl FnOnce() + Send + 'static) {
        locked(&self.after_get).push((key, Box::new(hook)));
    }

    /// The next `get` of `key` fails with `kind`. Gets of other keys leave the fault armed, and arming a second
    /// fault while the first is armed causes `fail_get_of` to panic.
    pub fn fail_get_of(&self, key: Key, kind: PortErrorKind) {
        let armed = locked(&self.get_fault).replace((key, kind));
        assert!(armed.is_none(), "a get fault is armed while another stands");
    }

    /// `Some(k)` makes `get(&k)` return `Ok(None)` when no `get_fault` applies. `None` clears the absence
    /// override.
    pub fn answer_absent(&self, key: Option<Key>) {
        *locked(&self.absent) = key;
    }

    /// The number of reads of `key` through this handle.
    pub fn reads(&self, key: &Key) -> usize {
        locked(&self.gets)
            .iter()
            .filter(|read| *read == key)
            .count()
    }

    /// The key of each read through this handle, in the order of the reads.
    pub fn gets(&self) -> Vec<Key> {
        locked(&self.gets).clone()
    }

    /// `page_reads` returns each `records_with` call's entry and limit in call order. The list includes a call
    /// that a queued fault fails.
    pub fn page_reads(&self) -> Vec<(IndexEntry, usize)> {
        locked(&self.page_reads).clone()
    }

    /// The number of `records_due` calls on `index` through this handle. The count includes a call that a
    /// queued fault fails.
    pub fn due_reads(&self, index: DueIndex) -> usize {
        locked(&self.due_reads)
            .iter()
            .filter(|read| **read == index)
            .count()
    }

    /// The index of each `records_due` call through this handle, in call order.
    pub fn due_read_indexes(&self) -> Vec<DueIndex> {
        locked(&self.due_reads).clone()
    }

    /// `event_by_delivery` records each `DeliveryId` before `read_hook` can return an error.
    pub fn lookups(&self) -> Vec<DeliveryId> {
        locked(&self.lookups).clone()
    }

    /// `clock_reads` includes calls that return `PortError`.
    pub fn clock_reads(&self) -> usize {
        *locked(&self.clock_reads)
    }

    /// The result of each commit attempt through this handle, applied or refused, in order.
    pub fn commit_attempts(&self) -> Vec<Result<(), CommitError>> {
        locked(&self.commits).clone()
    }

    /// After `count` successful commits, the next successful commit returns `Unavailable` once.
    pub fn lose_commit_reply_after(&self, count: usize) {
        *locked(&self.replies_before_loss) = Some(count);
    }

    pub fn refuse_attempt_after(&self, count: usize, error: CommitError) {
        *locked(&self.refusal) = Some((count, error));
    }

    pub fn take_refused_transaction(&self) -> Option<Transaction> {
        locked(&self.refused_transaction).take()
    }

    /// From now on, each commit that applies hands its transaction to `record` after it applied.
    pub fn record_commits(&self, record: impl FnMut(&Transaction) + Send + 'static) {
        *locked(&self.record) = Some(Box::new(record));
    }

    pub fn wait_limits(&self) -> Vec<usize> {
        locked(&self.wait_limits).clone()
    }

    pub fn ran(&self) -> Ran {
        *locked(&self.ran)
    }

    fn read_hook(&self) -> Result<(), PortError> {
        let hook = locked(&self.before_read).pop();
        if let Some(hook) = hook {
            hook();
            locked(&self.ran).before_read += 1;
        }
        let fault = locked(&self.read_faults).pop();
        match fault {
            Some(kind) => {
                locked(&self.ran).read_faults += 1;
                Err(PortError::new(kind, "a queued read failure"))
            }
            None => Ok(()),
        }
    }

    fn read_done<T>(&self, answer: T) -> T {
        let hook = locked(&self.after_read).pop();
        if let Some(hook) = hook {
            hook();
            locked(&self.ran).after_read += 1;
        }
        answer
    }

    fn cursor<T>(&self, after: Option<T>) -> Option<T> {
        if after.is_none() || !*locked(&self.repeating) {
            return after;
        }
        let mut ran = locked(&self.ran);
        ran.repeated += 1;
        assert!(
            ran.repeated <= REPEATS,
            "a walk over a repeating store ends"
        );
        None
    }

    fn misordered(&self, mut rows: Vec<Versioned>) -> Vec<Versioned> {
        match *locked(&self.misorder) {
            Some(Misorder::Reverse) => rows.reverse(),
            Some(Misorder::RepeatHead) if rows.len() > 1 => {
                let head = rows[0].clone();
                if let Some(last) = rows.last_mut() {
                    *last = head;
                }
            }
            Some(Misorder::RepeatHead) | None => {}
        }
        rows
    }
}

/// Takes the first hook queued for `key`.
fn hook_for(hooks: &Mutex<Vec<(Key, Hook)>>, key: &Key) -> Option<Hook> {
    let mut hooks = locked(hooks);
    let at = hooks.iter().position(|(named, _)| named == key);
    at.map(|at| hooks.remove(at).1)
}

impl RecordStore for Hooked {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        locked(&self.ran).now += 1;
        *locked(&self.clock_reads) += 1;
        if let Some(kind) = locked(&self.clock_faults).pop() {
            locked(&self.ran).clock_faults += 1;
            return Err(PortError::new(kind, "a queued clock failure"));
        }
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        locked(&self.gets).push(key.clone());
        if let Some(hook) = hook_for(&self.before_get, key) {
            hook();
            locked(&self.ran).before_get += 1;
        }
        let fault = locked(&self.get_fault).take_if(|(named, _)| named == key);
        let row = match fault {
            Some((_, kind)) => {
                locked(&self.ran).read_faults += 1;
                Err(PortError::new(kind, "a get failure queued for its key"))
            }
            None if locked(&self.absent).as_ref() == Some(key) => Ok(None),
            None => self.inner.get(key),
        };
        if let Some(hook) = hook_for(&self.after_get, key) {
            hook();
            locked(&self.ran).after_get += 1;
        }
        row
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a kernel verb scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        locked(&self.lookups).push(delivery.clone());
        self.read_hook()?;
        self.read_done(self.inner.event_by_delivery(delivery))
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read_hook()?;
        self.read_done(self.inner.pending_event_summary(source))
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read_hook()?;
        let after = self.cursor(after);
        let page = self
            .inner
            .pending_events_by_correlation(correlation, after, limit);
        self.read_done(page.map(|rows| self.misordered(rows)))
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read_hook()?;
        locked(&self.wait_limits).push(limit.get());
        self.read_done(self.inner.open_waits_of_task(task, after, limit))
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        locked(&self.page_reads).push((entry.clone(), limit.get()));
        self.read_hook()?;
        let fault = {
            let mut faults = locked(&self.entry_faults);
            let at = faults.iter().position(|(named, _)| named == entry);
            at.map(|at| faults.remove(at))
        };
        if let Some((entry, kind)) = fault {
            locked(&self.ran).read_faults += 1;
            locked(&self.faulted_at).push((entry, kind));
            return Err(PortError::new(kind, "a read failure queued for its entry"));
        }
        let page = {
            let mut pages = locked(&self.pages);
            let at = pages.iter().position(|(named, _)| named == entry);
            at.map(|at| pages.remove(at).1)
        };
        if let Some(page) = page {
            return self.read_done(Ok(page));
        }
        let after = self.cursor(after);
        self.read_done(self.inner.records_with(entry, after, limit))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        locked(&self.due_reads).push(index);
        self.read_hook()?;
        self.read_done(self.inner.records_due(index, through, after, limit))
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let hook = locked(&self.before_commit).pop();
        if let Some(hook) = hook {
            hook();
            locked(&self.ran).before_commit += 1;
        }
        let kept = transaction.clone();
        let made = locked(&self.commits).len();
        let refusal = locked(&self.refusal).take_if(|(count, _)| *count == made);
        let reply = if let Some((_, error)) = refusal {
            *locked(&self.refused_transaction) = Some(transaction);
            Err(error)
        } else {
            self.inner.commit(transaction)
        };
        let reply = reply.and_then(|()| {
            locked(&self.applied).push(kept.clone());
            if let Some(record) = locked(&self.record).as_mut() {
                record(&kept);
                locked(&self.ran).recorded += 1;
            }
            let mut remaining = locked(&self.replies_before_loss);
            match remaining.as_mut() {
                Some(0) => {
                    *remaining = None;
                    Err(CommitError::Unavailable)
                }
                Some(n) => {
                    *n -= 1;
                    Ok(())
                }
                None => Ok(()),
            }
        });
        locked(&self.commits).push(reply.clone());
        reply
    }
}

/// A store over a worker's handle whose `scan` panics and which forwards every other read unchanged. It states
/// `bound` as its largest version. Under a bound below the handle's, a commit that holds a put past the bound
/// answers `Conflict` on that put's key and leaves the handle unreached; every other commit is forwarded. It
/// logs the result of each commit attempt.
pub struct NoScan {
    inner: InMemoryRecordStore,
    bound: u64,
    commits: Mutex<Vec<Result<(), CommitError>>>,
    applied: Applied,
}

impl NoScan {
    pub fn over(records: InMemoryRecordStore) -> Arc<Self> {
        let bound = records.max_version();
        Self::capped(records, bound)
    }

    /// The wrapper with `bound` as its largest version.
    pub fn capped(records: InMemoryRecordStore, bound: u64) -> Arc<Self> {
        Arc::new(Self {
            inner: records,
            bound,
            commits: Mutex::new(vec![]),
            applied: APPLIED.with_borrow(Applied::clone),
        })
    }

    /// The worker's handle the store forwards to.
    pub fn records(&self) -> &InMemoryRecordStore {
        &self.inner
    }

    /// The result of each commit attempt through this store, forwarded or answered at the bound, in order.
    pub fn commit_attempts(&self) -> Vec<Result<(), CommitError>> {
        locked(&self.commits).clone()
    }
}

impl RecordStore for NoScan {
    fn max_version(&self) -> u64 {
        self.bound
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a kernel verb scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let past = |put: &&Put| put.expect().next().is_none_or(|next| next > self.bound);
        let reply = match transaction.puts().iter().find(past) {
            Some(put) if self.bound < self.inner.max_version() => {
                Err(CommitError::Conflict(put.key()))
            }
            _ => {
                let kept = transaction.clone();
                let reply = self.inner.commit(transaction);
                reply.map(|()| locked(&self.applied).push(kept))
            }
        };
        locked(&self.commits).push(reply.clone());
        reply
    }
}
