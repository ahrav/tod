use crate::support::{Hooked, locked};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};

pub(super) struct ReadLog {
    pub hooked: Arc<Hooked>,
    pub pages: Mutex<Vec<(IndexEntry, usize)>>,
    pub clock_reads: AtomicUsize,
}

impl ReadLog {
    pub fn over(records: InMemoryRecordStore) -> Arc<Self> {
        Arc::new(Self {
            hooked: Hooked::over(records),
            pages: Mutex::default(),
            clock_reads: AtomicUsize::new(0),
        })
    }
}

impl RecordStore for ReadLog {
    fn now(&self) -> Result<Timestamp, PortError> {
        self.clock_reads.fetch_add(1, Ordering::Relaxed);
        self.hooked.now()
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        locked(&self.pages).push((entry.clone(), limit.get()));
        self.hooked.records_with(entry, after, limit)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.hooked.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.hooked.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.hooked.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.hooked.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.hooked
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.hooked.open_waits_of_task(task, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.hooked.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.hooked.commit(transaction)
    }
}
