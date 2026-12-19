use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};

pub const LONGEST: usize = 8;

#[derive(Debug, Default)]
pub struct Tally {
    commits: AtomicU64,
    conflicts: AtomicU64,
    unavailable: AtomicU64,
    streaks: [AtomicU64; LONGEST],
    spend_conflicts: AtomicU64,
    spend_streaks: [AtomicU64; LONGEST],
}

impl Tally {
    #[must_use]
    pub fn commits(&self) -> u64 {
        self.commits.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn conflicts(&self) -> u64 {
        self.conflicts.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn unavailable(&self) -> u64 {
        self.unavailable.load(Ordering::SeqCst)
    }

    /// `streaks()[n - 1]` counts the runs of `n` commits in a row that one handle heard answered `Conflict`,
    /// each run ended by another answer on that handle. The last entry also counts every longer run.
    #[must_use]
    pub fn streaks(&self) -> Vec<u64> {
        let read = |count: &AtomicU64| count.load(Ordering::SeqCst);
        self.streaks.iter().map(read).collect()
    }
}

impl Tally {
    #[must_use]
    pub fn spend_conflicts(&self) -> u64 {
        self.spend_conflicts.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn spend_streaks(&self) -> Vec<u64> {
        let read = |count: &AtomicU64| count.load(Ordering::SeqCst);
        self.spend_streaks.iter().map(read).collect()
    }
}

pub struct Counted {
    inner: Arc<dyn RecordStore>,
    tally: Arc<Tally>,
    streak: AtomicUsize,
    spend_streak: AtomicUsize,
}

impl Counted {
    #[must_use]
    pub fn new(inner: Arc<dyn RecordStore>, tally: Arc<Tally>) -> Self {
        Self {
            inner,
            tally,
            streak: AtomicUsize::new(0),
            spend_streak: AtomicUsize::new(0),
        }
    }
}
impl RecordStore for Counted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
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
        if matches!(answer, Err(CommitError::Conflict(Key::Spend(_)))) {
            self.tally.spend_conflicts.fetch_add(1, Ordering::SeqCst);
            self.spend_streak.fetch_add(1, Ordering::SeqCst);
        } else {
            let ended = self.spend_streak.swap(0, Ordering::SeqCst);
            if ended > 0 {
                self.tally.spend_streaks[ended.min(LONGEST) - 1].fetch_add(1, Ordering::SeqCst);
            }
        }
        self.tally.commits.fetch_add(1, Ordering::SeqCst);
        if matches!(answer, Err(CommitError::Conflict(_))) {
            self.tally.conflicts.fetch_add(1, Ordering::SeqCst);
            self.streak.fetch_add(1, Ordering::SeqCst);
            return answer;
        }
        if matches!(answer, Err(CommitError::Unavailable)) {
            self.tally.unavailable.fetch_add(1, Ordering::SeqCst);
        }
        let ended = self.streak.swap(0, Ordering::SeqCst);
        if ended > 0 {
            self.tally.streaks[ended.min(LONGEST) - 1].fetch_add(1, Ordering::SeqCst);
        }
        answer
    }
}
