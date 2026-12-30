//! `crates/tod/src/triage/inputs.rs` loads this file as the test-only module `doubles`. See
//! `docs/decisions/655-no-text-under-the-package-tod-s-src-implements-a-port-of-the.md`.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId,
    Timestamp,
};

pub(super) struct Bounded<'a>(pub(super) Option<&'a InMemoryBlobStore>);

impl BlobStore for Bounded<'_> {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        panic!("a read puts a blob")
    }

    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        panic!("a blob is read with no bound")
    }

    fn get_within(
        &self,
        home: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        let blobs = self.0.expect("no blob is read");
        blobs.get_within(home, hash, bound)
    }
}

pub(super) struct Away {
    pub(super) rows: InMemoryRecordStore,
    pub(super) task: bool,
    pub(super) sources: Vec<Versioned>,
    pub(super) pending: Rows,
}

pub(super) fn away() -> PortError {
    PortError::new(PortErrorKind::Unavailable, "the store is away")
}

type Rows = Result<Vec<Versioned>, PortError>;

impl RecordStore for Away {
    fn max_version(&self) -> u64 {
        self.rows.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.rows.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        if self.task {
            return Err(away());
        }
        self.rows.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Rows {
        self.rows.scan(kind)
    }

    fn event_by_delivery(&self, id: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.rows.event_by_delivery(id)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.rows.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Rows {
        let rows = &self.rows;
        rows.pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Rows {
        self.rows.open_waits_of_task(task, after, limit)
    }

    fn records_with(&self, entry: &IndexEntry, _: Option<&Key>, _: PageLimit) -> Rows {
        if *entry == IndexEntry::Source {
            return Ok(self.sources.clone());
        }
        self.pending.clone()
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Rows {
        self.rows.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.rows.commit(transaction)
    }
}

pub(super) struct Bounds<'a>(pub(super) &'a InMemoryBlobStore, pub(super) AtomicU64);

impl BlobStore for Bounds<'_> {
    fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.0.put(home, bytes)
    }

    fn get(&self, home: CompartmentId, hash: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        self.0.get(home, hash)
    }

    fn get_within(
        &self,
        home: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        self.1.store(bound, Ordering::Relaxed);
        self.0.get_within(home, hash, bound)
    }
}

pub(super) struct Down;

impl BlobStore for Down {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        Err(away())
    }

    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        Err(away())
    }
}

pub(super) struct Unscanned {
    pub(super) rows: InMemoryRecordStore,
    pub(super) gets: AtomicUsize,
}

impl RecordStore for Unscanned {
    fn max_version(&self) -> u64 {
        self.rows.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.rows.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.rows.get(key)
    }

    fn scan(&self, _: RecordKind) -> Rows {
        Err(away())
    }

    fn event_by_delivery(&self, id: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.rows.event_by_delivery(id)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.rows.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Rows {
        let rows = &self.rows;
        rows.pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Rows {
        self.rows.open_waits_of_task(task, after, limit)
    }

    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Rows {
        self.rows.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Rows {
        self.rows.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.rows.commit(transaction)
    }
}
