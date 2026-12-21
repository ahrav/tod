//! `Tapped` wraps a model, destination, compute or sandbox adapter. Its `Tap` runs ahead of each tapped call of
//! the adapter and behind it, so a test or a program reads what stood in the store when a call left the host.

use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::destination::Destination;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelRequest, Submitted,
};
use tod_core::ports::sandbox::{JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox};
use tod_core::records::{CorrelationId, Cost, ModelVersion, Operation, Receipt, TaskId, Timestamp};

pub const MODEL_CALL: &str = "model.call";
pub const DELIVER: &str = "destination.deliver";
pub const LOOKUP: &str = "destination.lookup";
pub const PROVISION: &str = "compute.provision";
pub const HELD: &str = "compute.held";
pub const RELEASE: &str = "compute.release";
pub const SUBMIT: &str = "sandbox.submit";

pub trait Tap: Send + Sync {
    /// `ahead` runs before the adapter's call starts.
    fn ahead(&self, port: &'static str);

    /// `behind` runs after the adapter's call returned; `answer` is `Ok` with a detail, or the error's debug
    /// text.
    fn behind(&self, port: &'static str, answer: &str);
}

pub struct Tapped<P: ?Sized>(pub Arc<P>, pub Arc<dyn Tap>);

impl<P: ?Sized> Tapped<P> {
    fn tap<T, E: std::fmt::Debug>(
        &self,
        port: &'static str,
        act: impl FnOnce(&P) -> Result<T, E>,
        detail: impl Fn(&T) -> String,
    ) -> Result<T, E> {
        self.1.ahead(port);
        let answer = act(&self.0);
        let name = match &answer {
            Ok(value) => format!("Ok{}", detail(value)),
            Err(error) => format!("{error:?}"),
        };
        self.1.behind(port, &name);
        answer
    }
}

impl ModelAccess for Tapped<dyn ModelAccess> {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.0.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.0.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        self.tap(
            MODEL_CALL,
            |model| model.call(correlation, request),
            |answer| format!(", cost {}", answer.cost.billionths()),
        )
    }
}

impl Destination for Tapped<dyn Destination> {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.tap(
            DELIVER,
            |sink| sink.deliver(operation, payload),
            |_| String::new(),
        )
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.tap(
            LOOKUP,
            |sink| sink.lookup(operation),
            |found| match found {
                Some(_) => ", a held write".to_owned(),
                None => ", no write".to_owned(),
            },
        )
    }
}

impl Compute for Tapped<dyn Compute> {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.tap(
            PROVISION,
            |fleet| fleet.provision(owner, until),
            |_| String::new(),
        )
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        self.tap(
            HELD,
            |fleet| fleet.held(owner),
            |held| format!(", {} held", held.len()),
        )
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.tap(RELEASE, |fleet| fleet.release(instance), |_| String::new())
    }
}

impl Sandbox for Tapped<dyn Sandbox> {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        self.tap(
            SUBMIT,
            |jobs| jobs.submit(sandbox, correlation, command),
            |submitted| format!(", {submitted:?}"),
        )
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        self.0.log(job, from, max)
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        self.0.recovery(kind)
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        self.0.probe(handle)
    }
}
