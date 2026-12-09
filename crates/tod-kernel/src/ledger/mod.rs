use std::collections::BTreeMap;

use tod_core::machines;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    CorrelationId, Key, Operation, OperationId, OperationState, Receipt, Task, TaskState, Timestamp,
};
use tod_core::verbs::{EffectRequest, Lease, Question};

use crate::{DenialKind, Kernel, KernelError, Plan};

/// What `dispatch` found before any destination call.
enum Mark {
    /// The operation's state stands, and the call returns it.
    Settled(OperationState),
    /// The destination already holds the write of a dispatched operation.
    Held(Receipt),
    /// The fenced commit landed; the call sends `bytes` for the operation as stored.
    Send(Operation, Vec<u8>),
}

/// The operation id of `request` for `task`, from the compartment and the `serves` value of the task's
/// stored record, so the id holds across attempts, workers and wordings.
fn operation_id(task: &Task, request: &EffectRequest) -> OperationId {
    OperationId::derive(
        task.compartment,
        task.serves,
        &request.kind,
        &request.destination,
    )
}

impl Kernel {
    /// Creates the operation `Intended` in a fenced commit, or returns the id the same action already has.
    /// While the operation is `Intended` a later request replaces its task, its scope and its payload.
    pub fn request_effect(
        &self,
        lease: &Lease,
        request: EffectRequest,
    ) -> Result<OperationId, KernelError> {
        self.attempt(|| {
            let (task, _) = self.leased(lease)?;
            let mut planned = BTreeMap::new();
            let id = self.plan_effect(&task, &request, self.now()?, &mut planned)?;
            let Some((operation, expect)) = planned.remove(&id) else {
                return Ok(Plan::Done(id));
            };
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Operation(operation), expect);
            Ok(Plan::Commit(transaction, id))
        })
    }

    /// Adds to `planned` the put that `request` makes, keyed by its operation id: a new `Intended` operation,
    /// or the replaced task, scope and payload of one still `Intended`. An operation past its dispatch mark
    /// stays as stored.
    pub(crate) fn plan_effect(
        &self,
        task: &Task,
        request: &EffectRequest,
        now: Timestamp,
        planned: &mut BTreeMap<OperationId, (Operation, Expect)>,
    ) -> Result<OperationId, KernelError> {
        let id = operation_id(task, request);
        let current = match planned.remove(&id) {
            Some(held) => Some(held),
            None => self
                .load::<Operation>(&Key::Operation(id))?
                .map(|(operation, version)| (operation, Expect::Version(version))),
        };
        if current
            .as_ref()
            .is_some_and(|(operation, _)| operation.state != OperationState::Intended)
        {
            return Ok(id);
        }
        let payload = self
            .ports
            .blob_store
            .put(task.compartment, &request.payload)
            .map_err(|_| KernelError::Unavailable)?;
        let put = match current {
            Some((mut operation, expect)) => {
                operation.task = task.id;
                operation.scope = task.scope;
                operation.payload_hash = payload;
                (operation, expect)
            }
            None => {
                let destination = request.destination.clone();
                let (scope, compartment) = (task.scope, task.compartment);
                let new =
                    Operation::new(id, task.id, payload, destination, scope, compartment, now);
                (new, Expect::Absent)
            }
        };
        planned.insert(id, put);
        Ok(id)
    }

    /// Refuses a cancelled task before the fence is consulted. Then it checks the fence, the operation's task
    /// and its state; it checks the publish set of the task's effective authority, and commits the fenced
    /// mark with a guard on each scope version it read, before the destination call. The call that meets an
    /// outcome it cannot establish stores `Unknown` and returns it.
    pub fn dispatch(
        &self,
        lease: &Lease,
        operation: OperationId,
    ) -> Result<OperationState, KernelError> {
        match self.attempt(|| self.mark(lease, operation))? {
            Mark::Settled(state) => Ok(state),
            Mark::Held(receipt) => {
                self.store_outcome(operation, OperationState::Confirmed, Some(receipt))
            }
            Mark::Send(marked, bytes) => {
                let (state, receipt) = match self.ports.destination.deliver(&marked, &bytes) {
                    Ok(receipt) => (OperationState::Confirmed, Some(receipt)),
                    Err(error) => match error.kind() {
                        PortErrorKind::Unavailable => return Err(KernelError::Unavailable),
                        PortErrorKind::Refused => (OperationState::Failed, None),
                        _ => (OperationState::Unknown, None),
                    },
                };
                self.store_outcome(operation, state, receipt)
            }
        }
    }

    fn mark(&self, lease: &Lease, id: OperationId) -> Result<Plan<Mark>, KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        let (task, _) = self.fenced(lease, held)?;
        let (mut operation, version) = self.fetch::<Operation>(Key::Operation(id))?;
        if operation.task != task.id {
            return Err(KernelError::WrongTask);
        }
        let mut transaction = Transaction::new().fence(lease.task, lease.token);
        let resend = match operation.state {
            OperationState::Intended => {
                operation.state = machines::operation(operation.state, OperationState::Dispatched)
                    .map_err(|_| KernelError::IllegalTransition)?;
                false
            }
            OperationState::Dispatched => {
                let found = self.ports.destination.lookup(&operation);
                if let Some(receipt) = found.map_err(|_| KernelError::Unavailable)? {
                    return Ok(Plan::Done(Mark::Held(receipt)));
                }
                transaction = transaction.check(Key::Operation(id), Expect::Version(version));
                true
            }
            OperationState::Unknown => return Err(KernelError::OutcomeUnknown),
            settled => return Ok(Plan::Done(Mark::Settled(settled))),
        };
        let denied = KernelError::Denied(DenialKind::Publish);
        let chain = self.scope_chain(task.scope)?.ok_or(denied.clone())?;
        let to = &operation.destination;
        if !chain
            .iter()
            .all(|(scope, _)| scope.authority.can_publish(to))
        {
            return Err(denied);
        }
        for (scope, at) in chain {
            transaction = transaction.check(Key::Scope(scope.id), Expect::Version(at));
        }
        let bytes = self
            .ports
            .blob_store
            .get(operation.compartment, &operation.payload_hash)
            .map_err(|_| KernelError::Unavailable)?
            .ok_or(KernelError::PayloadMissing)?;
        let send = Mark::Send(operation.clone(), bytes);
        if !resend {
            transaction = transaction.put(Record::Operation(operation), Expect::Version(version));
        }
        Ok(Plan::Commit(transaction, send))
    }

    /// Stores the outcome a destination call established, under the operation's version and with no fence, as
    /// a receipt is stored. Where another handle stored an outcome first, the stored state stands whenever the
    /// state machine refuses the move from it.
    fn store_outcome(
        &self,
        id: OperationId,
        outcome: OperationState,
        receipt: Option<Receipt>,
    ) -> Result<OperationState, KernelError> {
        self.attempt(|| {
            let (mut operation, version) = self.fetch::<Operation>(Key::Operation(id))?;
            if operation.state == outcome {
                return Ok(Plan::Done(outcome));
            }
            let Ok(state) = machines::operation(operation.state, outcome) else {
                return Ok(Plan::Done(operation.state));
            };
            operation.state = state;
            if receipt.is_some() {
                operation.receipt.clone_from(&receipt);
            }
            let put =
                Transaction::new().put(Record::Operation(operation), Expect::Version(version));
            Ok(Plan::Commit(put, state))
        })
    }

    /// Writes the receipt under the operation's version with no fence, so a receipt lands after a cancel or a
    /// takeover. A repeated receipt changes nothing.
    pub fn record_receipt(
        &self,
        operation: OperationId,
        receipt: Receipt,
    ) -> Result<OperationState, KernelError> {
        self.attempt(|| {
            let (mut stored, version) = self.fetch::<Operation>(Key::Operation(operation))?;
            if stored.state == OperationState::Confirmed {
                return Ok(Plan::Done(stored.state));
            }
            stored.state = machines::operation(stored.state, OperationState::Confirmed)
                .map_err(|_| KernelError::IllegalTransition)?;
            stored.receipt = Some(receipt.clone());
            let put = Transaction::new().put(Record::Operation(stored), Expect::Version(version));
            Ok(Plan::Commit(put, OperationState::Confirmed))
        })
    }

    /// Looks the write up and never sends. A held write confirms a `Dispatched` or `Unknown` operation with its
    /// receipt; a lookup that finds none leaves the state as stored.
    pub fn reconcile(&self, operation: OperationId) -> Result<OperationState, KernelError> {
        let (stored, _) = self.fetch::<Operation>(Key::Operation(operation))?;
        if !matches!(
            stored.state,
            OperationState::Dispatched | OperationState::Unknown
        ) {
            return Ok(stored.state);
        }
        let found = self.ports.destination.lookup(&stored);
        match found.map_err(|_| KernelError::Unavailable)? {
            Some(receipt) => {
                self.store_outcome(operation, OperationState::Confirmed, Some(receipt))
            }
            None => Ok(stored.state),
        }
    }
}

#[expect(
    unused_variables,
    reason = "ask_person stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    pub fn ask_person(
        &self,
        lease: &Lease,
        question: Question,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
