use tod_core::machines;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    CorrelationId, Key, Operation, OperationId, OperationState, Receipt, Task, TaskState, Timestamp,
};
use tod_core::verbs::{EffectRequest, Lease, Question};

use crate::{DenialKind, Kernel, KernelError, Plan, unavailable};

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
pub(crate) fn operation_id(task: &Task, request: &EffectRequest) -> OperationId {
    OperationId::derive(
        task.compartment,
        task.serves,
        &request.kind,
        &request.destination,
    )
}

/// A destination error of kind `Unavailable` took no effect, so the operation stays `Dispatched`; `Refused` is
/// the destination's definite refusal; every other kind leaves the outcome unknown.
fn delivery_outcome(
    delivered: Result<Receipt, PortError>,
) -> Result<(OperationState, Option<Receipt>), KernelError> {
    match delivered {
        Ok(receipt) => Ok((OperationState::Confirmed, Some(receipt))),
        Err(error) => match error.kind() {
            PortErrorKind::Unavailable => Err(KernelError::Unavailable),
            PortErrorKind::Refused => Ok((OperationState::Failed, None)),
            _ => Ok((OperationState::Unknown, None)),
        },
    }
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
            let id = operation_id(&task, &request);
            let current = self.stored_operation(id)?;
            let Some((operation, expect)) =
                self.plan_effect(&task, &request, self.now()?, current)?
            else {
                return Ok(Plan::Done(id));
            };
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Operation(operation), expect);
            Ok(Plan::Commit(transaction, id))
        })
    }

    /// The stored operation `id` with the expectation a put on it carries.
    pub(crate) fn stored_operation(
        &self,
        id: OperationId,
    ) -> Result<Option<(Operation, Expect)>, KernelError> {
        let stored = self.load::<Operation>(&Key::Operation(id))?;
        Ok(stored.map(|(operation, version)| (operation, Expect::Version(version))))
    }

    /// The put that `request` makes over `current`, the operation its id names as stored or as planned: a new
    /// `Intended` operation, or the replaced task, scope and payload of one still `Intended`. An operation past
    /// its dispatch mark stays as stored, and the plan is `None`.
    pub(crate) fn plan_effect(
        &self,
        task: &Task,
        request: &EffectRequest,
        now: Timestamp,
        current: Option<(Operation, Expect)>,
    ) -> Result<Option<(Operation, Expect)>, KernelError> {
        if current
            .as_ref()
            .is_some_and(|(operation, _)| operation.state != OperationState::Intended)
        {
            return Ok(None);
        }
        let payload = self
            .ports
            .blob_store
            .put(task.compartment, &request.payload)
            .map_err(unavailable)?;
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
                let id = operation_id(task, request);
                let new =
                    Operation::new(id, task.id, payload, destination, scope, compartment, now);
                (new, Expect::Absent)
            }
        };
        Ok(Some(put))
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
                let delivered = self.ports.destination.deliver(&marked, &bytes);
                let (state, receipt) = delivery_outcome(delivered)?;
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
        let marked = match operation.state {
            OperationState::Intended => Some(machines::operation(
                operation.state,
                OperationState::Dispatched,
            )?),
            OperationState::Dispatched => {
                let found = self.ports.destination.lookup(&operation);
                if let Some(receipt) = found.map_err(unavailable)? {
                    return Ok(Plan::Done(Mark::Held(receipt)));
                }
                None
            }
            OperationState::Unknown => return Err(KernelError::OutcomeUnknown),
            settled => return Ok(Plan::Done(Mark::Settled(settled))),
        };
        let mut transaction = Transaction::new().fence(lease.task, lease.token);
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
            .map_err(unavailable)?
            .ok_or(KernelError::PayloadMissing)?;
        let expect = Expect::Version(version);
        let transaction = match marked {
            Some(state) => {
                operation.state = state;
                let send = Mark::Send(operation.clone(), bytes);
                (transaction.put(Record::Operation(operation), expect), send)
            }
            None => {
                let send = Mark::Send(operation, bytes);
                (transaction.check(Key::Operation(id), expect), send)
            }
        };
        Ok(Plan::Commit(transaction.0, transaction.1))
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
            stored.state = machines::operation(stored.state, OperationState::Confirmed)?;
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
        match found.map_err(unavailable)? {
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
