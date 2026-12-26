use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::Instance;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::ports::sandbox::{
    JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{CorrelationId, Key, WaitState};

/// One `submit` of a world's workers with the state that the store held for the wait of its id at the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submit {
    pub job: CorrelationId,
    pub command: Vec<u8>,
    pub wait: Option<WaitState>,
    pub reached: bool,
}

pub type Submits = Arc<Mutex<Vec<Submit>>>;

pub struct Jobs {
    hand: Arc<InMemoryPorts>,
    submits: Submits,
    dies: AtomicBool,
}

impl Jobs {
    pub fn new(hand: &Arc<InMemoryPorts>, submits: &Submits) -> Self {
        Self {
            hand: hand.clone(),
            submits: submits.clone(),
            dies: AtomicBool::new(false),
        }
    }

    /// The next `submit` stops the worker's store handle and reaches no sandbox.
    pub fn die_inside_the_next_submit(&self) {
        self.dies.store(true, Ordering::Relaxed);
    }
}

impl Sandbox for Jobs {
    fn submit(
        &self,
        instance: Instance,
        job: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let row = self.hand.ports().record_store.get(&Key::Wait(job));
        let row = row.expect("a store that answers");
        let wait = match row.map(Versioned::into_record) {
            Some(Record::Wait(wait)) => Some(wait.state),
            _ => None,
        };
        let command = command.to_vec();
        let mut submits = self.submits.lock().unwrap_or_else(PoisonError::into_inner);
        let reached = !self.dies.swap(false, Ordering::Relaxed);
        submits.push(Submit {
            job,
            command,
            wait,
            reached,
        });
        let command = &submits.last().expect("the submit").command;
        if !reached {
            let store = self.hand.record_store();
            store.kill_after(store.commits());
            let lost = PortErrorKind::OutcomeUnknown;
            return Err(PortError::new(lost, "the worker died inside the submit"));
        }
        self.hand.sandbox().submit(instance, job, command)
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        self.hand.sandbox().log(job, from, max)
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        self.hand.sandbox().recovery(kind)
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        self.hand.sandbox().probe(handle)
    }
}
