//! The model path's test support: a blob store wrapper that keeps the bytes of each put and fails one chosen
//! put or the next get, and readers of a run's stored entries.

use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::ProviderRequest;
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
/// armed bytes, refuses the first get after `fail_next_get`, and answers the first get after `lose_next_get`
/// as an absent blob. Each refusal and each lost get is counted and names its hash. After `answer_put_of`, the
/// first put of the chosen bytes stores other bytes and answers with their hash.
pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
    gets: Mutex<usize>,
    put_fault: Mutex<Option<(Vec<u8>, PortError)>>,
    put_swaps: Mutex<Vec<(Vec<u8>, Vec<u8>)>>,
    get_fault: Mutex<Option<Option<PortError>>>,
    refused: Mutex<Vec<ContentHash>>,
}

impl Blobs {
    pub fn over(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            puts: Mutex::new(Vec::new()),
            gets: Mutex::new(0),
            put_fault: Mutex::new(None),
            put_swaps: Mutex::new(Vec::new()),
            get_fault: Mutex::new(None),
            refused: Mutex::new(Vec::new()),
        })
    }

    /// The bytes of every put that reached this wrapper, refused ones among them, in call order.
    pub fn puts(&self) -> Vec<Vec<u8>> {
        locked(&self.puts).clone()
    }

    pub fn gets(&self) -> usize {
        *locked(&self.gets)
    }

    pub fn fail_put_of(&self, bytes: &[u8], error: PortError) {
        *locked(&self.put_fault) = Some((bytes.to_vec(), error));
    }

    /// The first put of `bytes` stores `stored` in their place and answers with the hash of `stored`.
    pub fn answer_put_of(&self, bytes: &[u8], stored: &[u8]) {
        locked(&self.put_swaps).push((bytes.to_vec(), stored.to_vec()));
    }

    pub fn fail_next_get(&self, error: PortError) {
        *locked(&self.get_fault) = Some(Some(error));
    }

    pub fn lose_next_get(&self) {
        *locked(&self.get_fault) = Some(None);
    }

    /// The hash of each refused put, refused get or lost get, in order.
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
        let mut swaps = locked(&self.put_swaps);
        let chosen = swaps.iter().position(|(chosen, _)| chosen == bytes);
        let stored = chosen.map(|at| swaps.remove(at).1);
        drop(swaps);
        self.inner
            .put(compartment, stored.as_deref().unwrap_or(bytes))
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        *locked(&self.gets) += 1;
        if let Some(fault) = locked(&self.get_fault).take() {
            locked(&self.refused).push(*hash);
            return fault.map_or(Ok(None), Err);
        }
        self.inner.get(compartment, hash)
    }
}

pub type Quote = (ModelVersion, u64, u32, Cost);

/// `Quotes` records each `quote` request together with the cost returned by the wrapped model port.
pub struct Quotes {
    inner: Arc<dyn ModelAccess>,
    seen: Mutex<Vec<Quote>>,
    invoked: Mutex<usize>,
    answer: Mutex<Option<ModelAnswer>>,
    next_cost: Mutex<Option<Cost>>,
    next_len: Mutex<Option<usize>>,
}

impl Quotes {
    pub fn over(inner: Arc<dyn ModelAccess>) -> Arc<Self> {
        let seen = Mutex::new(Vec::new());
        Arc::new(Self {
            inner,
            seen,
            invoked: Mutex::new(0),
            answer: Mutex::default(),
            next_cost: Mutex::default(),
            next_len: Mutex::default(),
        })
    }

    pub fn seen(&self) -> Vec<Quote> {
        locked(&self.seen).clone()
    }

    /// The count of `call` and `forward` invocations that reached this wrapper.
    pub fn invoked(&self) -> usize {
        *locked(&self.invoked)
    }

    pub fn last_answer(&self) -> ModelAnswer {
        locked(&self.answer).clone().expect("the adapter answered")
    }

    pub fn price_next_answer(&self, cost: Cost) {
        *locked(&self.next_cost) = Some(cost);
    }

    pub fn pad_next_forward(&self, len: usize) {
        *locked(&self.next_len) = Some(len);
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
        *locked(&self.invoked) += 1;
        let result = self.inner.call(correlation, request).map(|mut answer| {
            if let Some(cost) = locked(&self.next_cost).take() {
                assert!(cost <= answer.cost);
                answer.cost = cost;
            }
            answer
        });
        *locked(&self.answer) = result.as_ref().ok().cloned();
        result
    }

    fn forward(
        &self,
        correlation: CorrelationId,
        request: &ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        *locked(&self.invoked) += 1;
        let mut result = self.inner.forward(correlation, request);
        if let Ok(answer) = &mut result
            && let Some(len) = locked(&self.next_len).take()
        {
            answer.output.resize(len, 0x2a);
        }
        *locked(&self.answer) = result.as_ref().ok().cloned();
        result
    }
}

/// `Draws` forwards every draw to `inner` and counts the draws, so a case shows how many ids a verb minted.
pub struct Draws {
    inner: Arc<dyn Entropy>,
    drawn: Mutex<usize>,
}

impl Draws {
    pub fn over(inner: Arc<dyn Entropy>) -> Arc<Self> {
        let drawn = Mutex::new(0);
        Arc::new(Self { inner, drawn })
    }

    /// The count of draws taken through this wrapper.
    pub fn drawn(&self) -> usize {
        *locked(&self.drawn)
    }
}

impl Entropy for Draws {
    fn next_u128(&self) -> u128 {
        *locked(&self.drawn) += 1;
        self.inner.next_u128()
    }
}

/// `LostReply` forwards every call to `inner`. After `lose_next`, the next commit that `inner` applies returns
/// `CommitError::Unavailable`. After `refuse_get_of`, the next `get` of the armed key returns the armed error.
pub struct LostReply<S> {
    inner: Arc<S>,
    armed: Mutex<bool>,
    lost: Mutex<usize>,
    get_fault: Mutex<Option<(Key, PortError)>>,
    applied: Mutex<Option<Vec<Transaction>>>,
}

impl<S: RecordStore> LostReply<S> {
    pub fn over(inner: Arc<S>) -> Arc<Self> {
        let (armed, lost) = (Mutex::new(false), Mutex::new(0));
        let get_fault = Mutex::new(None);
        Arc::new(Self {
            inner,
            armed,
            lost,
            get_fault,
            applied: Mutex::default(),
        })
    }

    pub fn lose_next(&self) {
        *locked(&self.armed) = true;
    }

    pub fn record_applied(&self) {
        *locked(&self.applied) = Some(Vec::new());
    }

    pub fn take_applied(&self) -> Vec<Transaction> {
        locked(&self.applied).take().expect("recording is enabled")
    }

    pub fn refuse_get_of(&self, key: Key, error: PortError) {
        *locked(&self.get_fault) = Some((key, error));
    }

    /// `true` while a `get` armed by `refuse_get_of` has not fired.
    pub fn get_armed(&self) -> bool {
        locked(&self.get_fault).is_some()
    }

    /// `lost` counts applied commits for which `LostReply` returned `CommitError::Unavailable`.
    pub fn lost(&self) -> usize {
        *locked(&self.lost)
    }
}

impl<S: RecordStore> RecordStore for LostReply<S> {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let mut armed = locked(&self.get_fault);
        if armed.as_ref().is_some_and(|(chosen, _)| chosen == key) {
            let (_, error) = armed.take().expect("an armed get fault");
            return Err(error);
        }
        drop(armed);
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
        let copy = locked(&self.applied).is_some().then(|| transaction.clone());
        self.inner.commit(transaction)?;
        if let Some(copy) = copy {
            locked(&self.applied).as_mut().unwrap().push(copy);
        }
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
