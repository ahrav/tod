//! The intake, blob store and record store wrappers can share one `Seam`. After a wrapped `read`, `ack`, `put`
//! or `commit` returns, the seam counts the call by its kind and passes the kind, the ordinal and whether the
//! call succeeded to its action. A failed call consumes its ordinal, so a retry receives a later ordinal.

use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::{Batch, COMMIT_BOUND, Intake};
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, EventId, Key, Position, SourceId,
    TaskId, Timestamp,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cut {
    Read,
    Put,
    Commit,
    Ack,
}

impl Cut {
    pub const ALL: [Self; 4] = [Self::Read, Self::Put, Self::Commit, Self::Ack];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Put => "put",
            Self::Commit => "commit",
            Self::Ack => "ack",
        }
    }

    pub fn parse(name: &str) -> Self {
        let found = Self::ALL.into_iter().find(|cut| cut.name() == name);
        found.unwrap_or_else(|| panic!("no cut is named {name}"))
    }
}

/// The action takes the kind of the call that returned, its ordinal among the seam's calls of that kind, counted
/// from 1, whether the call returned `Ok`, and the `through` of an acknowledgement, which is `None` for the other
/// kinds.
pub type Action = Box<dyn Fn(Cut, usize, bool, Option<Position>) + Send + Sync>;

pub struct Seam {
    counts: Mutex<[usize; 4]>,
    action: Action,
    report_calls: bool,
}

impl Seam {
    pub fn new(action: Action) -> Arc<Self> {
        Self::with_reports(action, false)
    }

    fn with_reports(action: Action, report_calls: bool) -> Arc<Self> {
        Arc::new(Self {
            counts: Mutex::new([0; 4]),
            action,
            report_calls,
        })
    }

    /// For the armed cut and ordinal, the seam reports and blocks on `Ok` or panics before reporting on `Err`.
    pub fn child(armed: Option<(Cut, usize)>) -> Arc<Self> {
        let action: Action = Box::new(move |cut, ordinal, ok, _| {
            if armed == Some((cut, ordinal)) {
                assert!(
                    ok,
                    "the armed {} {ordinal} call returned an error",
                    cut.name()
                );
                crate::kill::report(&format!("cut {} {ordinal}", cut.name()));
                crate::kill::block();
            }
        });
        Self::with_reports(action, crate::kill::role().is_some())
    }

    fn after<T, E>(
        &self,
        cut: Cut,
        through: Option<Position>,
        answer: Result<T, E>,
        line: impl FnOnce(&T) -> String,
    ) -> Result<T, E> {
        let ordinal = {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            counts[cut as usize] += 1;
            counts[cut as usize]
        };
        if self.report_calls {
            let value = answer
                .as_ref()
                .unwrap_or_else(|_| panic!("{} {ordinal} failed", cut.name()));
            crate::kill::report(&line(value));
        }
        (self.action)(cut, ordinal, answer.is_ok(), through);
        answer
    }
}
pub struct SeamIntake {
    inner: Arc<dyn Intake>,
    seam: Arc<Seam>,
}

impl Intake for SeamIntake {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        assert!(
            max <= COMMIT_BOUND,
            "a read asks for {max}, above COMMIT_BOUND"
        );
        let answer = self.inner.read(source, after, max);
        self.seam.after(Cut::Read, None, answer, |batch| {
            format!(
                "read {} {} {max} {} {:?}",
                source.as_str(),
                after.get(),
                batch.position().get(),
                batch.arrivals()
            )
        })
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let answer = self.inner.ack(source, through);
        self.seam.after(Cut::Ack, Some(through), answer, |()| {
            format!("ack {} {}", source.as_str(), through.get())
        })
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.inner.last(source)
    }
}

pub struct SeamBlobs {
    inner: Arc<dyn BlobStore>,
    seam: Arc<Seam>,
}

impl BlobStore for SeamBlobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let answer = self.inner.put(compartment, bytes);
        self.seam.after(Cut::Put, None, answer, |hash| {
            format!("put {compartment:?} {hash:?}")
        })
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

pub struct SeamRecords {
    inner: Arc<dyn RecordStore>,
    seam: Arc<Seam>,
}

impl RecordStore for SeamRecords {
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
        self.seam
            .after(Cut::Commit, None, answer, |()| String::from("commit"))
    }
}

pub fn ports(
    seam: &Arc<Seam>,
    records: Arc<dyn RecordStore>,
    blobs: Arc<dyn BlobStore>,
    intake: Arc<dyn Intake>,
    entropy: u64,
) -> Ports {
    let seam = || Arc::clone(seam);
    let compute = Arc::new(InMemoryCompute::default());
    Ports {
        record_store: Arc::new(SeamRecords {
            inner: records,
            seam: seam(),
        }),
        blob_store: Arc::new(SeamBlobs {
            inner: blobs,
            seam: seam(),
        }),
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(1))),
        entropy: Arc::new(InMemoryEntropy::new(entropy)),
        intake: Arc::new(SeamIntake {
            inner: intake,
            seam: seam(),
        }),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    }
}
