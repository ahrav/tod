//! The model path's test support: a blob store wrapper that keeps the bytes of each put and fails one chosen
//! put or the next get, and readers of a run's stored entries.

use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EventId, Key, ModelVersion,
    PayloadRef, SourceId, TaskId, Timestamp, TraceEntry, TraceId,
};

use super::support::locked;

/// Forwards every call to `inner`. It keeps the bytes of each put in call order, refuses the first put of the
/// armed bytes, and refuses the first get after `fail_next_get`. Each refusal is counted and names its hash.
pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
    put_fault: Mutex<Option<(Vec<u8>, PortError)>>,
    get_fault: Mutex<Option<PortError>>,
    refused: Mutex<Vec<ContentHash>>,
}

impl Blobs {
    pub fn over(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            puts: Mutex::new(Vec::new()),
            put_fault: Mutex::new(None),
            get_fault: Mutex::new(None),
            refused: Mutex::new(Vec::new()),
        })
    }

    /// The bytes of every put that reached this wrapper, refused ones among them, in call order.
    pub fn puts(&self) -> Vec<Vec<u8>> {
        locked(&self.puts).clone()
    }

    pub fn fail_put_of(&self, bytes: &[u8], error: PortError) {
        *locked(&self.put_fault) = Some((bytes.to_vec(), error));
    }

    pub fn fail_next_get(&self, error: PortError) {
        *locked(&self.get_fault) = Some(error);
    }

    /// The hash of each refused put or get, in order.
    pub fn refused(&self) -> Vec<ContentHash> {
        locked(&self.refused).clone()
    }
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push(bytes.to_vec());
        let mut armed = locked(&self.put_fault);
        if armed.as_ref().is_some_and(|(chosen, _)| chosen == bytes) {
            let (_, error) = armed.take().expect("an armed put fault");
            locked(&self.refused).push(ContentHash::of(bytes));
            return Err(error);
        }
        drop(armed);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        if let Some(error) = locked(&self.get_fault).take() {
            locked(&self.refused).push(*hash);
            return Err(error);
        }
        self.inner.get(compartment, hash)
    }
}

pub type Quote = (ModelVersion, u64, u32, Cost);

/// `Quotes` records each `quote` request together with the cost returned by the wrapped model port.
pub struct Quotes {
    inner: Arc<dyn ModelAccess>,
    seen: Mutex<Vec<Quote>>,
}

impl Quotes {
    pub fn over(inner: Arc<dyn ModelAccess>) -> Arc<Self> {
        let seen = Mutex::new(Vec::new());
        Arc::new(Self { inner, seen })
    }

    pub fn seen(&self) -> Vec<Quote> {
        locked(&self.seen).clone()
    }
}

impl ModelAccess for Quotes {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let bound = self.inner.quote(model, prompt_len, max_output);
        locked(&self.seen).push((model.clone(), prompt_len, max_output, bound));
        bound
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        self.inner.call(correlation, request)
    }
}

/// `LostReply` forwards every call to `inner`. After `lose_next`, the next commit that `inner` applies returns
/// `CommitError::Unavailable`.
pub struct LostReply<S> {
    inner: Arc<S>,
    armed: Mutex<bool>,
    lost: Mutex<usize>,
}

impl<S: RecordStore> LostReply<S> {
    pub fn over(inner: Arc<S>) -> Arc<Self> {
        let (armed, lost) = (Mutex::new(false), Mutex::new(0));
        Arc::new(Self { inner, armed, lost })
    }

    pub fn lose_next(&self) {
        *locked(&self.armed) = true;
    }

    /// `lost` counts applied commits for which `LostReply` returned `CommitError::Unavailable`.
    pub fn lost(&self) -> usize {
        *locked(&self.lost)
    }
}

impl<S: RecordStore> RecordStore for LostReply<S> {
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
        self.inner.commit(transaction)?;
        if std::mem::take(&mut *locked(&self.armed)) {
            *locked(&self.lost) += 1;
            return Err(CommitError::Unavailable);
        }
        Ok(())
    }
}

/// The trace entry at `id`, read through `observer`, or `None` where it is absent.
pub fn entry_at(observer: &InMemoryRecordStore, id: TraceId) -> Option<TraceEntry> {
    let row = observer.get(&Key::TraceEntry(id)).unwrap()?;
    match row.into_record() {
        Record::TraceEntry(entry) => Some(entry),
        other => panic!("{other:?} under a trace key"),
    }
}

/// The stored payload of `entry`, read from `blobs` in the entry's compartment.
pub fn payload_of(blobs: &dyn BlobStore, entry: &TraceEntry) -> Vec<u8> {
    let PayloadRef::Stored(hash) = entry.payload_ref else {
        panic!("the entry's payload is stored: {entry:?}")
    };
    let bytes = blobs.get(entry.compartment, &hash).unwrap();
    bytes.expect("the entry's payload blob stands")
}
