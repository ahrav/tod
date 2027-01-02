//! The scripted destination: a handle over a shared destination that fails on request, pauses in a hook
//! inside `deliver`, and logs each call under its label.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{Operation, OperationId, Receipt};

use super::rig::{Hook, Rig, locked};

/// One call a scripted handle took: the handle's label, `deliver` or `lookup`, the operation and the payload
/// (empty for a lookup).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub handle: &'static str,
    pub verb: &'static str,
    pub operation: OperationId,
    pub payload: Vec<u8>,
}

/// Each `deliver` logs its call, runs the next queued hook, and fails with the next queued kind, last first,
/// before it reaches the shared destination. Each `lookup` logs its call and forwards, or fails where `is_deaf` is set. Handles made by
/// `sharing` write one log.
pub struct Scripted {
    label: &'static str,
    inner: Arc<dyn Destination>,
    failures: Mutex<Vec<PortErrorKind>>,
    hooks: Mutex<Vec<Hook>>,
    log: Arc<Mutex<Vec<Call>>>,
    ran: Mutex<(usize, usize)>,
    pub is_deaf: AtomicBool,
}

impl Scripted {
    /// A handle labelled `scripted` over the rig's shared destination, with a log of its own.
    pub fn over(rig: &Rig, failures: Vec<PortErrorKind>) -> Arc<Self> {
        Self::named("scripted", rig.ports.ports().destination, failures)
    }

    /// A handle labelled `label` over `inner`, with a log of its own.
    pub fn named(
        label: &'static str,
        inner: Arc<dyn Destination>,
        failures: Vec<PortErrorKind>,
    ) -> Arc<Self> {
        Arc::new(Self {
            label,
            inner,
            failures: Mutex::new(failures),
            hooks: Mutex::new(vec![]),
            log: Arc::new(Mutex::new(vec![])),
            ran: Mutex::new((0, 0)),
            is_deaf: AtomicBool::new(false),
        })
    }

    /// A further handle labelled `label` over the same destination, writing this handle's log.
    pub fn sharing(&self, label: &'static str, failures: Vec<PortErrorKind>) -> Arc<Self> {
        Arc::new(Self {
            label,
            inner: self.inner.clone(),
            failures: Mutex::new(failures),
            hooks: Mutex::new(vec![]),
            log: self.log.clone(),
            ran: Mutex::new((0, 0)),
            is_deaf: AtomicBool::new(false),
        })
    }

    /// Queues `kind` as the answer of the next `deliver` that finds no later queued kind:
    /// `PortErrorKind::Unavailable` and `PortErrorKind::Refused` are the scripted outcomes.
    pub fn fail_next(&self, kind: PortErrorKind) {
        locked(&self.failures).push(kind);
    }

    /// Queues `hook` to run inside the next `deliver` that finds no later queued hook, after the call is
    /// logged and before its answer.
    pub fn on_deliver(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.hooks).push(Box::new(hook));
    }

    /// This handle's calls, in order, as `(verb, operation, payload)`.
    pub fn calls(&self) -> Vec<(&'static str, OperationId, Vec<u8>)> {
        let log = locked(&self.log);
        let own = log.iter().filter(|call| call.handle == self.label);
        own.map(|call| (call.verb, call.operation, call.payload.clone()))
            .collect()
    }

    /// Every call of every handle that writes this log, in order.
    pub fn log(&self) -> Vec<Call> {
        locked(&self.log).clone()
    }

    /// How many queued hooks have run.
    pub fn hooks_ran(&self) -> usize {
        locked(&self.ran).0
    }

    /// How many queued failures have been answered.
    pub fn faults_ran(&self) -> usize {
        locked(&self.ran).1
    }

    fn record(&self, verb: &'static str, operation: &Operation, payload: &[u8]) {
        locked(&self.log).push(Call {
            handle: self.label,
            verb,
            operation: operation.id,
            payload: payload.to_vec(),
        });
    }
}

impl Destination for Scripted {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.record("deliver", operation, payload);
        let hook = locked(&self.hooks).pop();
        if let Some(hook) = hook {
            hook();
            locked(&self.ran).0 += 1;
        }
        let failure = locked(&self.failures).pop();
        match failure {
            Some(kind) => {
                locked(&self.ran).1 += 1;
                Err(PortError::new(kind, "a queued failure"))
            }
            None => self.inner.deliver(operation, payload),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.record("lookup", operation, &[]);
        if self.is_deaf.load(Ordering::SeqCst) {
            return Err(PortError::new(PortErrorKind::Unavailable, "no answer"));
        }
        self.inner.lookup(operation)
    }
}
