use tod_core::machines;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    CorrelationId, Key, Operation, OperationId, OperationState, Receipt, Task, TaskState,
};
use tod_core::verbs::{EffectRequest, Lease, Question};

use crate::leases::guarded;
use crate::{DenialKind, Kernel, KernelError, Plan, unavailable};

/// What `dispatch` found before any destination call.
#[expect(
    clippy::large_enum_variant,
    reason = "a mark lives for one call on the stack and is matched at once"
)]
enum Mark {
    /// The operation's state stands, and the call returns it.
    Settled(OperationState),
    /// The destination already holds the write of a dispatched operation.
    Held(Receipt),
    /// `admitted` holds the version a first send's mark gives the operation, and is `None` for a send again.
    Send {
        operation: Operation,
        bytes: Vec<u8>,
        admitted: Option<u64>,
    },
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
            let (task, version) = self.leased(lease)?;
            let id = operation_id(&task, &request);
            let current = self.stored_operation(id)?;
            let Some((operation, expect)) = self.plan_effect(&task, &request, current)? else {
                return Ok(Plan::Done(id));
            };
            let transaction = guarded(lease, version).put(Record::Operation(operation), expect);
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
                let now = self.now()?;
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
                self.store_outcome(operation, OperationState::Confirmed, Some(receipt), None)
            }
            Mark::Send {
                operation: marked,
                bytes,
                admitted,
            } => {
                let delivered = self.ports.destination.deliver(&marked, &bytes);
                let (state, receipt) = delivery_outcome(delivered)?;
                self.store_outcome(operation, state, receipt, admitted)
            }
        }
    }

    fn mark(&self, lease: &Lease, id: OperationId) -> Result<Plan<Mark>, KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        let (task, task_version) = self.fenced(lease, held)?;
        let (mut operation, version) = self.fetch::<Operation>(Key::Operation(id))?;
        if operation.task != task.id {
            return Err(KernelError::WrongTask);
        }
        let marked = match operation.state {
            OperationState::Intended => {
                machines::operation(operation.state, OperationState::Dispatched)?
            }
            OperationState::Dispatched => OperationState::Dispatched,
            OperationState::Unknown => return Err(KernelError::OutcomeUnknown),
            OperationState::Confirmed | OperationState::Failed => {
                return Ok(Plan::Done(Mark::Settled(operation.state)));
            }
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
        if operation.state == OperationState::Dispatched {
            let found = self.ports.destination.lookup(&operation);
            if let Some(receipt) = found.map_err(unavailable)? {
                return Ok(Plan::Done(Mark::Held(receipt)));
            }
        }
        let mut transaction = guarded(lease, task_version);
        for (scope, scope_version) in chain {
            transaction = transaction.check(Key::Scope(scope.id), Expect::Version(scope_version));
        }
        let bytes = self
            .ports
            .blob_store
            .get(operation.compartment, &operation.payload_hash)
            .map_err(unavailable)?
            .ok_or(KernelError::PayloadMissing)?;
        let first = operation.state == OperationState::Intended;
        operation.state = marked;
        let send = Mark::Send {
            operation: operation.clone(),
            bytes,
            admitted: first.then(|| version.saturating_add(1)),
        };
        let put = Record::Operation(operation);
        Ok(Plan::Commit(
            transaction.put(put, Expect::Version(version)),
            send,
        ))
    }

    /// Stores the outcome a destination call established, under the operation's version and with no fence, as
    /// a receipt is stored. Where another handle stored an outcome first, the stored state stands whenever the
    /// state machine refuses the move from it. A refusal stores `Failed` only for a first send whose mark
    /// still holds the operation's version, since every other admitted send of the id can still land; it
    /// stores `Unknown` otherwise.
    fn store_outcome(
        &self,
        id: OperationId,
        outcome: OperationState,
        receipt: Option<Receipt>,
        admitted: Option<u64>,
    ) -> Result<OperationState, KernelError> {
        self.attempt(|| {
            let (mut operation, version) = self.fetch::<Operation>(Key::Operation(id))?;
            let outcome = match outcome {
                OperationState::Failed if admitted != Some(version) => OperationState::Unknown,
                outcome => outcome,
            };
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
        let confirmed = OperationState::Confirmed;
        match self.store_outcome(operation, confirmed, Some(receipt), None)? {
            OperationState::Confirmed => Ok(confirmed),
            _ => Err(KernelError::IllegalTransition),
        }
    }

    /// Looks the write up and never sends. A held write confirms a `Dispatched` or `Unknown` operation with its
    /// receipt; a lookup that finds none leaves the state as stored.
    pub fn reconcile(&self, operation: OperationId) -> Result<OperationState, KernelError> {
        let (stored, _) = self.fetch::<Operation>(Key::Operation(operation))?;
        match stored.state {
            OperationState::Dispatched | OperationState::Unknown => {}
            OperationState::Intended | OperationState::Confirmed | OperationState::Failed => {
                return Ok(stored.state);
            }
        }
        let found = self.ports.destination.lookup(&stored);
        match found.map_err(unavailable)? {
            Some(receipt) => {
                self.store_outcome(operation, OperationState::Confirmed, Some(receipt), None)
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
