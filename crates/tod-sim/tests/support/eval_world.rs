use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey,
    Event, EventId, EventKind, Key, Scope, ScopeId, SourceCursor, SourceId, Task, TaskId,
    Timestamp, WorkerId,
};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
use tod_kernel::Kernel;

const START: u64 = 1_000_000;

pub struct World {
    pub ports: InMemoryPorts,
    pub kernel: Kernel,
    source: SourceId,
    elsewhere: SourceId,
}

impl World {
    pub fn new(seed: u64) -> Self {
        Self::with(seed, [1, 3])
    }

    /// `crossed` swaps the two scope draws used by `World::new`.
    pub fn crossed(seed: u64) -> Self {
        Self::with(seed, [3, 1])
    }

    fn with(seed: u64, draws: [u128; 2]) -> Self {
        let ports = InMemoryPorts::new(seed);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        let scope = ScopeId::mint(at, draws[0]).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let other = ScopeId::mint(at, draws[1]).expect("a time inside the id range");
        let other = CompartmentId::of(other);
        let authority = Authority::empty().with_read(compartment).with_read(other);
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let source = SourceId::new("ci").expect("a source name");
        let elsewhere = SourceId::new("ci-elsewhere").expect("a source name");
        let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at);
        let second = SourceCursor::new(elsewhere.clone(), 10_000, scope, other, at);
        let setup = Transaction::new()
            .put(
                Record::Scope(Scope::new(scope, authority, budget, compartment, at)),
                Expect::Absent,
            )
            .put(Record::SourceCursor(cursor), Expect::Absent)
            .put(Record::SourceCursor(second), Expect::Absent);
        assert_eq!(
            ports.record_store().commit(setup),
            Ok(()),
            "the world's rows"
        );
        let worker = WorkerId::mint(at, 2).expect("a time inside the id range");
        let kernel = Kernel::new(ports.worker().ports(), worker);
        Self {
            ports,
            kernel,
            source,
            elsewhere,
        }
    }

    pub fn arrival(key: &str, payload: &[u8]) -> Arrival {
        let key = DeliveryKey::new(key).expect("a delivery key");
        let kind = EventKind::new("build").expect("a valid label");
        Arrival::new(key, kind, Vec::new(), payload.to_vec())
    }

    #[track_caller]
    pub fn intake(&self, arrivals: Vec<Arrival>) -> Vec<EventId> {
        self.intake_from(&self.source, arrivals)
    }

    /// `intake_elsewhere` takes the arrivals through the source whose compartment differs from the task's.
    #[track_caller]
    pub fn intake_elsewhere(&self, arrivals: Vec<Arrival>) -> Vec<EventId> {
        self.intake_from(&self.elsewhere, arrivals)
    }

    #[track_caller]
    fn intake_from(&self, source: &SourceId, arrivals: Vec<Arrival>) -> Vec<EventId> {
        let count = arrivals.len();
        for arrival in arrivals {
            self.ports.intake().push(source, arrival);
        }
        let outcome = self.kernel.intake(source, 8).expect("intake answers");
        assert_eq!(outcome.stored.len(), count, "intake stores each arrival");
        outcome.stored
    }

    /// `delivered` returns the `ci` event for `key`.
    #[track_caller]
    pub fn delivered(&self, key: &str) -> Event {
        let key = DeliveryKey::new(key).expect("a delivery key");
        let delivery = DeliveryId::new(self.source.clone(), key);
        let row = self.ports.record_store().event_by_delivery(&delivery);
        let row = row.expect("a read").expect("a stored event");
        match row.into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event's delivery"),
        }
    }

    #[track_caller]
    pub fn bind(&self, event: EventId) -> TaskId {
        let bound = self.kernel.bind(event).expect("bind answers");
        bound.expect("a new task")
    }

    #[track_caller]
    pub fn step(&self, task: TaskId, handled: Vec<EventId>, waits: Vec<WaitRequest>, end: StepEnd) {
        let lease = self.kernel.claim(task).expect("claim answers");
        let step = Step::new(handled, waits, Vec::new(), end);
        self.kernel
            .commit_step(&lease, step)
            .expect("the step commits");
    }

    #[track_caller]
    pub fn finish(&self, task: TaskId, handled: Vec<EventId>) {
        self.step(task, handled, Vec::new(), StepEnd::Finish);
    }

    #[track_caller]
    pub fn event(&self, id: EventId) -> Event {
        match self.row(&Key::Event(id)) {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        }
    }

    #[track_caller]
    pub fn task(&self, id: TaskId) -> Task {
        match self.row(&Key::Task(id)) {
            Record::Task(task) => task,
            other => panic!("{other:?} under a task key"),
        }
    }

    #[track_caller]
    fn row(&self, key: &Key) -> Record {
        let row = self.ports.record_store().get(key).expect("a read");
        row.expect("a stored row").into_record()
    }

    pub fn blobs(&self, replies: &[(ContentHash, Reply)]) -> Blobs {
        let replies = replies
            .iter()
            .map(|(hash, reply)| (*hash, None, reply.clone()));
        self.blobs_at(replies.collect())
    }

    pub fn blobs_in(&self, replies: &[(CompartmentId, ContentHash, Reply)]) -> Blobs {
        let replies = replies
            .iter()
            .map(|(at, hash, reply)| (*hash, Some(*at), reply.clone()));
        self.blobs_at(replies.collect())
    }

    fn blobs_at(&self, replies: Vec<(ContentHash, Option<CompartmentId>, Reply)>) -> Blobs {
        Blobs {
            inner: self.ports.ports().blob_store,
            puts: AtomicU64::new(0),
            replies,
        }
    }
}

pub fn broken(kind: PortErrorKind, detail: &str) -> PortError {
    PortError::new(kind, detail)
}

#[derive(Debug, Clone)]
pub enum Reply {
    Missing,
    Other,
    Broken(PortError),
    Forbidden,
}

pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: AtomicU64,
    replies: Vec<(ContentHash, Option<CompartmentId>, Reply)>,
}

impl Blobs {
    pub fn puts(&self) -> u64 {
        self.puts.load(Ordering::Relaxed)
    }
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.puts.fetch_add(1, Ordering::Relaxed);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let named = |(address, at, _): &&(ContentHash, Option<CompartmentId>, Reply)| {
            address == hash && at.is_none_or(|at| at == compartment)
        };
        match self.replies.iter().find(named).map(|(_, _, reply)| reply) {
            Some(Reply::Missing) => Ok(None),
            Some(Reply::Other) => Ok(Some(b"other bytes".to_vec())),
            Some(Reply::Broken(error)) => Err(error.clone()),
            Some(Reply::Forbidden) => panic!("a read of the blob {hash:?}"),
            None => self.inner.get(compartment, hash),
        }
    }
}

pub enum RowFault {
    None,
    Closed,
    /// `GetOnly` treats every read other than `get` as `Closed`.
    GetOnly,
    /// `GetFails` returns its error from `get` and treats every read other than `get` as `Closed`.
    GetFails(PortError),
    ScanFails(PortError),
    Get(Record),
    ScanAdds(Record),
    ScanReversed,
}

pub struct Rows<'a> {
    pub inner: &'a dyn RecordStore,
    pub fault: RowFault,
}

impl Rows<'_> {
    #[track_caller]
    fn open(&self, read: &str) {
        let closed = match self.fault {
            RowFault::Closed => true,
            RowFault::Get(_) | RowFault::GetFails(_) | RowFault::GetOnly => read != "get",
            _ => false,
        };
        assert!(!closed, "a read of the record store by {read}");
    }
}

impl RecordStore for Rows<'_> {
    fn max_version(&self) -> u64 {
        self.open("max_version");
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.open("now");
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.open("get");
        match &self.fault {
            RowFault::GetFails(error) => Err(error.clone()),
            RowFault::Get(record) => Ok(Some(Versioned::new(record.clone(), 1))),
            _ => self.inner.get(key),
        }
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.open("scan");
        match &self.fault {
            RowFault::ScanFails(error) => Err(error.clone()),
            RowFault::ScanAdds(record) => {
                let mut rows = self.inner.scan(kind)?;
                rows.push(Versioned::new(record.clone(), 1));
                Ok(rows)
            }
            RowFault::ScanReversed => {
                let mut rows = self.inner.scan(kind)?;
                rows.reverse();
                Ok(rows)
            }
            _ => self.inner.scan(kind),
        }
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.open("event_by_delivery");
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.open("pending_event_summary");
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.open("pending_events_by_correlation");
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.open("open_waits_of_task");
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.open("records_with");
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.open("records_due");
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, _: Transaction) -> Result<(), CommitError> {
        panic!("a commit through the recorder's store");
    }
}
