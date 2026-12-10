//! Tod's kernel: the verbs over the core's called ports.

use std::fmt;

use tod_core::ports::wiring::Ports;
use tod_core::records::WorkerId;

mod gate;
mod intake;
mod leases;
mod ledger;
mod router;
mod tasks;

#[derive(Debug)]
#[expect(
    dead_code,
    reason = "the refusing verb bodies read neither field; the reference kernel's bodies read both"
)]
pub struct Kernel {
    ports: Ports,
    worker: WorkerId,
}

impl Kernel {
    #[must_use]
    pub const fn new(ports: Ports, worker: WorkerId) -> Self {
        Self { ports, worker }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KernelError {
    NotBuilt,
    Denied(DenialKind),
    /// A finish whose task fails the named check stage.
    Unproven(CheckStage),
    LeaseLost,
    LeaseHeld,
    TaskCancelled,
    OutcomeUnknown,
    SourceUnreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DenialKind {
    Read,
    Publish,
    /// A run's request to change a scope or a judge record.
    Oversight,
}

/// The stages a finishing `commit_step` judges from stored records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CheckStage {
    /// Each operation of the task is `Confirmed`.
    Evidence,
    /// Each owner `judges` link to the task's finding that the task may read has a `Verified` result on its
    /// own copy.
    ProtectedCheck,
    /// Each other owner `judges` link to the task's finding has a `Verified` result on its own copy.
    UnseenRun,
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt => f.write_str("the verb is not built"),
            Self::Denied(DenialKind::Read) => f.write_str("read denied"),
            Self::Denied(DenialKind::Publish) => f.write_str("publish denied"),
            Self::Denied(DenialKind::Oversight) => f.write_str("the change needs the owner"),
            Self::Unproven(stage) => write!(f, "the finish fails the {stage:?} stage"),
            Self::LeaseLost => f.write_str("the lease is lost"),
            Self::LeaseHeld => f.write_str("another worker holds the lease"),
            Self::TaskCancelled => f.write_str("the task is cancelled"),
            Self::OutcomeUnknown => f.write_str("the outcome of the send is unknown"),
            Self::SourceUnreadable => f.write_str("the source's read failed"),
        }
    }
}

impl std::error::Error for KernelError {}

#[cfg(test)]
mod tests {
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CancelRule, CompartmentId, CorrelationId, DeliveryKey, DestinationId, EffectKind, EventId,
        EventKind, FencingToken, Key, OperationId, Position, Receipt, ScopeId, Serves, SourceId,
        Statement, TaskId, Timestamp, Trigger, WorkerId,
    };
    use tod_core::verbs::{
        ChangeRequest, EffectRequest, Lease, Question, Settlement, Step, StepEnd, ToolRequest,
        WaitRequest,
    };

    use super::{Kernel, KernelError};

    fn assert_store_empty(ports: &InMemoryPorts) {
        let store = ports.record_store();
        for kind in RecordKind::ALL {
            assert_eq!(store.scan(kind), Ok(vec![]), "the store holds no {kind:?}");
        }
        assert_eq!(store.commits(), 0);
    }

    /// A crate outside the core builds `Ports` from six trait objects through its public fields.
    fn kernel_over(ports: &InMemoryPorts, at: Timestamp) -> Kernel {
        let held = ports.ports();
        let wired = Ports {
            record_store: held.record_store,
            blob_store: held.blob_store,
            clock: held.clock,
            entropy: held.entropy,
            intake: held.intake,
            destination: held.destination,
        };
        Kernel::new(
            wired,
            WorkerId::mint(at, 1).expect("a time inside the 48-bit range"),
        )
    }

    #[test]
    fn a_tool_call_and_a_question_refuse_and_write_nothing() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let lease = Lease::new(
            TaskId::mint(at, 2).expect("a time inside the 48-bit range"),
            FencingToken::INITIAL,
            at,
        );
        let tool = ToolRequest::new(b"tool input".to_vec());
        assert_eq!(kernel.run_tool(&lease, tool), Err(KernelError::NotBuilt));
        let question = Question::new(Statement::new("which build?").unwrap());
        assert_eq!(
            kernel.ask_person(&lease, question),
            Err(KernelError::NotBuilt)
        );
        assert_store_empty(&ports);
    }

    #[test]
    fn a_change_proposal_refuses_and_writes_nothing() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let task = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        let lease = Lease::new(task, FencingToken::INITIAL, at);
        let target = Key::Scope(ScopeId::mint(at, 3).expect("a time inside the 48-bit range"));
        let request = ChangeRequest::new(target.clone(), b"widen the scope".to_vec());
        assert_eq!(
            (&request.target, &request.payload[..]),
            (&target, &b"widen the scope"[..])
        );
        assert_eq!(
            kernel.propose_change(&lease, request),
            Err(KernelError::NotBuilt)
        );
        assert_store_empty(&ports);
    }

    #[test]
    fn an_audit_refuses_and_writes_nothing() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let task = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        assert_eq!(kernel.audit(task), Err(KernelError::NotBuilt));
        assert_store_empty(&ports);
    }

    #[test]
    fn every_other_verb_refuses_as_not_built_and_writes_nothing() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let source = SourceId::new("ci").unwrap();
        let arrival = Arrival::new(
            DeliveryKey::new("d1").unwrap(),
            EventKind::new("build").unwrap(),
            vec![],
            vec![1],
        );
        ports.intake().push(&source, arrival);
        let task = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        let lease = Lease::new(task, FencingToken::INITIAL, at);
        let correlation = CorrelationId::mint(at, 3).expect("a time inside the 48-bit range");
        let event = EventId::mint(at, 4).expect("a time inside the 48-bit range");
        let destination = DestinationId::new("tracker").unwrap();
        let kind = EffectKind::new("comment").unwrap();
        let operation = OperationId::derive(
            CompartmentId::of(ScopeId::mint(at, 5).expect("a time inside the 48-bit range")),
            task,
            Serves::Goal,
            &kind,
            &destination,
        );
        let wait = WaitRequest::new(
            correlation,
            Trigger::CompletionEvent,
            at,
            CancelRule::WithTask,
        );
        let effect = EffectRequest::new(kind, destination.clone(), b"body".to_vec());
        let step = Step::new(
            vec![event],
            vec![wait.clone()],
            vec![effect.clone()],
            StepEnd::Park,
        );
        let receipt = Receipt::new("receipt-1").unwrap();
        let refused = KernelError::NotBuilt;
        assert_eq!(kernel.intake(&source, 8).unwrap_err(), refused);
        assert_eq!(kernel.intake_health(&source).unwrap_err(), refused);
        assert_eq!(kernel.bind(event).unwrap_err(), refused);
        assert_eq!(kernel.claim(task).unwrap_err(), refused);
        assert_eq!(kernel.commit_step(&lease, step).unwrap_err(), refused);
        assert_eq!(kernel.register_wait(&lease, wait).unwrap_err(), refused);
        let settled = kernel.settle_wait(correlation, Settlement::Completion(event));
        assert_eq!(settled.unwrap_err(), refused);
        assert_eq!(
            kernel
                .settle_wait(correlation, Settlement::Timeout)
                .unwrap_err(),
            refused
        );
        assert_eq!(kernel.cancel_task(task).unwrap_err(), refused);
        assert_eq!(kernel.request_effect(&lease, effect).unwrap_err(), refused);
        assert_eq!(kernel.dispatch(&lease, operation).unwrap_err(), refused);
        assert_eq!(
            kernel.record_receipt(operation, receipt).unwrap_err(),
            refused
        );
        assert_eq!(kernel.reconcile(operation).unwrap_err(), refused);
        assert_eq!(kernel.read(task, &Key::Task(task)).unwrap_err(), refused);
        assert_store_empty(&ports);
        assert_eq!(ports.destination().sends(&destination), vec![]);
        assert_eq!(
            ports.intake().acked(&source),
            Position::START,
            "the source stays unacknowledged"
        );
        let unread = ports
            .ports()
            .intake
            .read(&source, Position::START, 4)
            .unwrap();
        assert_eq!(unread.arrivals().len(), 1, "the arrival stays readable");
    }
}
