use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};

/// `gets` counts calls of `get`, `pages` counts calls of `scan` and `records_with`, `commits` counts commits that
/// answered `Ok` and `refused` counts every other commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    pub gets: u64,
    pub pages: u64,
    pub commits: u64,
    pub refused: u64,
}

impl Tally {
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            gets: self.gets - earlier.gets,
            pages: self.pages - earlier.pages,
            commits: self.commits - earlier.commits,
            refused: self.refused - earlier.refused,
        }
    }

    #[must_use]
    pub fn words(self) -> String {
        let Self {
            gets,
            pages,
            commits,
            refused,
        } = self;
        format!("{gets}g {pages}p {commits}c {refused}r")
    }
}

type Hook = Box<dyn FnOnce() + Send>;

pub struct Tallied {
    inner: Arc<dyn RecordStore>,
    gets: AtomicU64,
    pages: AtomicU64,
    commits: AtomicU64,
    refused: AtomicU64,
    hook: Mutex<Option<(u64, Hook)>>,
}

impl Tallied {
    #[must_use]
    pub fn over(inner: Arc<dyn RecordStore>) -> Self {
        Self {
            inner,
            gets: AtomicU64::new(0),
            pages: AtomicU64::new(0),
            commits: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            hook: Mutex::default(),
        }
    }

    /// `inner` is the wrapped handle, whose calls the tally leaves out.
    pub fn inner(&self) -> Arc<dyn RecordStore> {
        self.inner.clone()
    }

    /// `at_get` runs `hook` once, ahead of the get that brings the count of gets to `count`.
    pub fn at_get(&self, count: u64, hook: impl FnOnce() + Send + 'static) {
        let mut held = self.hook.lock().unwrap_or_else(PoisonError::into_inner);
        *held = Some((count, Box::new(hook)));
    }

    pub fn tally(&self) -> Tally {
        Tally {
            gets: self.gets.load(SeqCst),
            pages: self.pages.load(SeqCst),
            commits: self.commits.load(SeqCst),
            refused: self.refused.load(SeqCst),
        }
    }
}

impl RecordStore for Tallied {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let count = self.gets.fetch_add(1, SeqCst) + 1;
        let hook = {
            let mut held = self.hook.lock().unwrap_or_else(PoisonError::into_inner);
            held.take_if(|held| held.0 == count)
        };
        if let Some((_, hook)) = hook {
            hook();
        }
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.pages.fetch_add(1, SeqCst);
        self.inner.scan(kind)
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
        self.pages.fetch_add(1, SeqCst);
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
        let answer = self.inner.commit(transaction);
        let count = if answer.is_ok() {
            &self.commits
        } else {
            &self.refused
        };
        count.fetch_add(1, SeqCst);
        answer
    }
}
