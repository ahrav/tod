use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, Event, EventId, EventKind,
    Key, Scope, ScopeId, SourceCursor, SourceId, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{Step, StepEnd};
use tod_kernel::Kernel;

const START: u64 = 1_000_000;

pub struct World {
    pub ports: InMemoryPorts,
    pub kernel: Kernel,
    source: SourceId,
}

impl World {
    pub fn new(seed: u64) -> Self {
        let ports = InMemoryPorts::new(seed);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let authority = Authority::empty().with_read(compartment);
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let source = SourceId::new("ci").expect("a source name");
        let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at);
        let setup = Transaction::new()
            .put(
                Record::Scope(Scope::new(scope, authority, budget, compartment, at)),
                Expect::Absent,
            )
            .put(Record::SourceCursor(cursor), Expect::Absent);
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
        }
    }

    pub fn arrival(key: &str, payload: &[u8]) -> Arrival {
        let key = DeliveryKey::new(key).expect("a delivery key");
        let kind = EventKind::new("build").expect("a valid label");
        Arrival::new(key, kind, Vec::new(), payload.to_vec())
    }

    #[track_caller]
    pub fn intake(&self, arrivals: Vec<Arrival>) -> Vec<EventId> {
        let count = arrivals.len();
        for arrival in arrivals {
            self.ports.intake().push(&self.source, arrival);
        }
        let outcome = self.kernel.intake(&self.source, 8).expect("intake answers");
        assert_eq!(outcome.stored.len(), count, "intake stores each arrival");
        outcome.stored
    }

    #[track_caller]
    pub fn bind(&self, event: EventId) -> TaskId {
        let bound = self.kernel.bind(event).expect("bind answers");
        bound.expect("a new task")
    }

    #[track_caller]
    pub fn finish(&self, task: TaskId, handled: Vec<EventId>) {
        let lease = self.kernel.claim(task).expect("claim answers");
        let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
        self.kernel
            .commit_step(&lease, step)
            .expect("the finish commits");
    }

    #[track_caller]
    pub fn event(&self, id: EventId) -> Event {
        let row = self
            .ports
            .record_store()
            .get(&Key::Event(id))
            .expect("a read");
        match row.expect("a stored event").into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        }
    }

    pub fn blobs(&self, fault: Fault) -> Blobs {
        let inner = self.ports.ports().blob_store;
        Blobs {
            inner,
            puts: AtomicU64::new(0),
            fault,
        }
    }
}

pub enum Fault {
    None,
    Missing(ContentHash),
    Other(ContentHash),
}

pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: AtomicU64,
    fault: Fault,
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
        match self.fault {
            Fault::Missing(address) if address == *hash => Ok(None),
            Fault::Other(address) if address == *hash => Ok(Some(b"other bytes".to_vec())),
            _ => self.inner.get(compartment, hash),
        }
    }
}
