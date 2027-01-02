//! A case whose clause forbids a port call runs its kernel on these ports and fails at that call.
#![allow(dead_code, reason = "each test binary uses a part of it")]

use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::clock::Clock;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::model_access::{ModelAccess, ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingEvent, PendingSummary, RecordKind,
    RecordStore, TaskRow, Transaction, Versioned,
};
use tod_core::ports::sandbox::{
    JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EventId, Key, ModelVersion,
    Operation, Position, Receipt, SourceId, TaskId, Timestamp,
};

/// `Uncalled` implements the eight ports beside the record store. Each port method panics with `rule` and
/// `Port::method`.
pub struct Uncalled {
    rule: &'static str,
}

impl Uncalled {
    pub fn new(rule: &'static str) -> Arc<Self> {
        Arc::new(Self { rule })
    }
}

/// `GetOnly` delegates the two point reads `RecordStore::get` and `RecordStore::task_row` to `inner`: the kernel reads
/// a task's key by the second. Each other `RecordStore` method panics with `rule` and the method the kernel called.
pub struct GetOnly {
    inner: Arc<dyn RecordStore>,
    rule: &'static str,
}

impl GetOnly {
    pub fn over(rule: &'static str, inner: Arc<dyn RecordStore>) -> Arc<Self> {
        Arc::new(Self { inner, rule })
    }
}

/// Ports for a kernel whose verbs reach `store` alone: a call of any other port fails the case under `rule`.
pub fn ports(rule: &'static str, store: Arc<dyn RecordStore>) -> Ports {
    let uncalled = Uncalled::new(rule);
    Ports {
        record_store: store,
        blob_store: uncalled.clone(),
        clock: uncalled.clone(),
        entropy: uncalled.clone(),
        intake: uncalled.clone(),
        destination: uncalled.clone(),
        sandbox: uncalled.clone(),
        compute: uncalled.clone(),
        model_access: uncalled,
    }
}

/// `$type` holds a `rule` text. Braced methods keep their bodies; each trailing signature generates a method
/// that panics with `rule` and `Port::method`.
macro_rules! fail_on_use {
    ($type:ty, $port:ident { $($written:tt)* } $(fn $method:ident($($arg:ty),*) -> $out:ty;)*) => {
        #[deny(clippy::missing_trait_methods)]
        impl $port for $type {
            $($written)*
            $(fn $method(&self, $(_: $arg),*) -> $out {
                let method = concat!(stringify!($port), "::", stringify!($method));
                panic!("{}: the kernel called {method}", self.rule)
            })*
        }
    };
}

fail_on_use!(Uncalled, BlobStore {}
    fn put(CompartmentId, &[u8]) -> Result<ContentHash, PortError>;
    fn put_batch(CompartmentId, &[&[u8]]) -> Result<Vec<ContentHash>, PortError>;
    fn get(CompartmentId, &ContentHash) -> Result<Option<Vec<u8>>, PortError>;
    fn get_within(CompartmentId, &ContentHash, u64) -> Result<BoundedBlob, PortError>;
);
fail_on_use!(Uncalled, Clock {} fn now() -> Timestamp;);
fail_on_use!(Uncalled, Entropy {} fn next_u128() -> u128;);
fail_on_use!(Uncalled, Intake {}
    fn read(&SourceId, Position, usize) -> Result<Batch, PortError>;
    fn ack(&SourceId, Position) -> Result<(), PortError>;
    fn last(&SourceId) -> Result<Position, PortError>;
);
fail_on_use!(Uncalled, Destination {}
    fn deliver(&Operation, &[u8]) -> Result<Receipt, PortError>;
    fn lookup(&Operation) -> Result<Option<Receipt>, PortError>;
);
fail_on_use!(Uncalled, Sandbox {}
    fn submit(Instance, CorrelationId, &[u8]) -> Result<Submitted, PortError>;
    fn log(CorrelationId, u64, usize) -> Result<JobLog, PortError>;
    fn recovery(ResourceKind) -> Recovery;
    fn probe(ResourceHandle) -> Presence;
);
fail_on_use!(Uncalled, Compute {}
    fn provision(TaskId, Timestamp) -> Result<Instance, PortError>;
    fn held(TaskId) -> Result<Vec<LiveInstance>, PortError>;
    fn release(Instance) -> Result<(), PortError>;
);
fail_on_use!(Uncalled, ModelAccess {}
    fn submit(CorrelationId, &[u8]) -> Result<Submitted, PortError>;
    fn quote(&ModelVersion, u64, u32) -> Cost;
    fn call(CorrelationId, &ModelRequest<'_>) -> Result<ModelAnswer, ModelError>;
    fn forward(CorrelationId, &tod_core::ports::model_access::ProviderRequest<'_>)
        -> Result<ModelAnswer, ModelError>;
);
fail_on_use!(GetOnly, RecordStore {
    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        self.inner.task_row(task)
    }
}
    fn max_version() -> u64;
    fn now() -> Result<Timestamp, PortError>;
    fn takes(RecordKind) -> bool;
    fn scan(RecordKind) -> Result<Vec<Versioned>, PortError>;
    fn event_by_delivery(&DeliveryId) -> Result<Option<Versioned>, PortError>;
    fn pending_event_summary(&SourceId) -> Result<PendingSummary, PortError>;
    fn pending_events_by_correlation(CorrelationId, Option<EventId>, PageLimit)
        -> Result<Vec<Versioned>, PortError>;
    fn open_waits_of_task(TaskId, Option<CorrelationId>, PageLimit)
        -> Result<Vec<Versioned>, PortError>;
    fn records_with(&IndexEntry, Option<&Key>, PageLimit) -> Result<Vec<Versioned>, PortError>;
    fn pending_of(&SourceId, Option<EventId>, PageLimit) -> Result<Vec<PendingEvent>, PortError>;
    fn records_due(DueIndex, Timestamp, Option<&(Timestamp, Key)>, PageLimit)
        -> Result<Vec<Versioned>, PortError>;
    fn due_tasks(DueIndex, Timestamp, Option<&(Timestamp, Key)>, PageLimit)
        -> Result<Vec<(Timestamp, TaskRow)>, PortError>;
    fn commit(Transaction) -> Result<(), CommitError>;
);
