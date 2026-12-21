use std::time::Duration;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::sandbox::{
    COMMAND_V1, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::records::{CorrelationId, DeliveryKey, EventKind, TaskId, Timestamp};

pub mod backend;
#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod far;
pub mod further;
pub mod rig;

use backend::{Ask, Id, Line, Lost, Reply};

pub const BOUND: Duration = Duration::from_secs(5);

/// `Instance` orders by the handle that `Instance::new` took, so 64 comparisons find that handle.
#[must_use]
pub fn handle_of(instance: Instance) -> u64 {
    let (mut low, mut high) = (0_u64, u64::MAX);
    while low < high {
        let middle = low + (high - low) / 2;
        if Instance::new(middle) < instance {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

#[must_use]
pub fn correlation(id: Id) -> CorrelationId {
    let text = format!("{:032x}", u128::from_be_bytes(id));
    text.parse().expect("32 hexadecimal digits make an id")
}

#[must_use]
pub fn arrival(id: Id, result: &[u8]) -> Arrival {
    let job = correlation(id);
    let key = DeliveryKey::new(&job.to_string()).expect("32 hexadecimal digits make a valid key");
    let kind = EventKind::new("tool-result").expect("a valid label");
    Arrival::new(key, kind, Vec::new(), result.to_vec()).with_correlation_id(job)
}

fn failed(kind: PortErrorKind, detail: &str) -> PortError {
    PortError::new(kind, detail)
}

pub(crate) fn lost(answer: Result<Reply, Lost>) -> PortError {
    match answer {
        Err(Lost::Unreached) => failed(PortErrorKind::Unavailable, "the backend was not reached"),
        Ok(Reply::Declined) => failed(PortErrorKind::Unavailable, "the backend declined the call"),
        Ok(_) | Err(Lost::NoAnswer) => failed(
            PortErrorKind::OutcomeUnknown,
            "the request left and no valid answer came back",
        ),
    }
}

pub struct WireCompute {
    line: Line,
    bound: Duration,
}

impl WireCompute {
    #[must_use]
    pub const fn new(line: Line, bound: Duration) -> Self {
        Self { line, bound }
    }
}

impl Compute for WireCompute {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        let ask = Ask::Start {
            owner: owner.to_bytes(),
            until: until.as_millis(),
        };
        match self.line.ask(ask, self.bound) {
            Ok(Reply::Started(handle)) => Ok(Instance::new(handle)),
            Ok(Reply::Full) => Err(failed(
                PortErrorKind::Refused,
                "every instance handle is used",
            )),
            other => Err(lost(other)),
        }
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        let owner = Some(owner.to_bytes());
        match self.line.ask(Ask::List { owner }, self.bound) {
            Ok(Reply::Listed(mut rows)) => {
                rows.sort_unstable();
                let live = rows.into_iter().map(|(handle, until)| LiveInstance {
                    instance: Instance::new(handle),
                    until: Timestamp::from_millis(until),
                });
                Ok(live.collect())
            }
            other => Err(lost(other)),
        }
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        let handle = handle_of(instance);
        match self.line.ask(Ask::Stop { handle }, self.bound) {
            Ok(Reply::Stopped) => Ok(()),
            other => Err(lost(other)),
        }
    }
}

pub struct WireSandbox {
    line: Line,
    bound: Duration,
}

impl WireSandbox {
    #[must_use]
    pub const fn new(line: Line, bound: Duration) -> Self {
        Self { line, bound }
    }

    fn page(&self, id: Id, from: u64, max: usize) -> Result<Vec<u8>, PortError> {
        let room = u32::try_from(max).unwrap_or(u32::MAX);
        let ask = Ask::Output {
            id,
            from,
            max: room,
        };
        match self.line.ask(ask, self.bound) {
            Ok(Reply::Bytes(bytes)) if bytes.len() <= max => Ok(bytes),
            Ok(Reply::NoJob) => Err(failed(
                PortErrorKind::Refused,
                "the sandbox holds no such job",
            )),
            Ok(Reply::PastEnd) => Err(failed(
                PortErrorKind::Refused,
                "the offset is past the log's end",
            )),
            other => Err(lost(other)),
        }
    }
}

impl Sandbox for WireSandbox {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let id = correlation.to_bytes();
        let Some((&COMMAND_V1, body)) = command.split_first() else {
            return match self.line.ask(Ask::Has { id }, self.bound) {
                Ok(Reply::Has(true)) => Ok(Submitted::Duplicate),
                Ok(Reply::Has(false)) => Err(failed(
                    PortErrorKind::Refused,
                    "the command is not of version 1",
                )),
                Err(Lost::NoAnswer) => Err(failed(
                    PortErrorKind::Unavailable,
                    "the read of the accepted ids got no answer",
                )),
                other => Err(lost(other)),
            };
        };
        let ask = Ask::Run {
            handle: handle_of(sandbox),
            id,
            body: body.to_vec(),
        };
        match self.line.ask(ask, self.bound) {
            Ok(Reply::Accepted) => Ok(Submitted::New),
            Ok(Reply::Known) => Ok(Submitted::Duplicate),
            Ok(Reply::NoInstance) => {
                Err(failed(PortErrorKind::Refused, "the instance is not live"))
            }
            other => Err(lost(other)),
        }
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        let id = job.to_bytes();
        let mut bytes = self.page(id, from, max)?;
        while !bytes.is_empty() && bytes.len() < max {
            let next = from + bytes.len() as u64;
            match self.page(id, next, max - bytes.len()) {
                Ok(more) if !more.is_empty() => bytes.extend(more),
                _ => break,
            }
        }
        let next = from + bytes.len() as u64;
        Ok(JobLog { bytes, next })
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        match kind {
            ResourceKind::Job => Recovery::Reattach,
            ResourceKind::Workspace => Recovery::Rebuild,
            ResourceKind::Cache => Recovery::Recompute,
        }
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        let ask = match handle {
            ResourceHandle::Job(id) => Ask::Job { id: id.to_bytes() },
            ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance) => {
                Ask::Instance {
                    handle: handle_of(instance),
                }
            }
        };
        match self.line.ask(ask, self.bound) {
            Ok(Reply::Up) => Presence::Live,
            Ok(Reply::Down | Reply::Never) => Presence::Gone,
            _ => Presence::Unknown,
        }
    }
}
